use secrecy::ExposeSecret;

use super::*;

/// Process-local session store keyed by `data_dir`, used whenever keyring
/// access is bypassed (unit tests, `MatrixEngine::new_for_testing`, or
/// `CONSTELLATION_IN_MEMORY_KEYRING=1`). Keying by `data_dir` isolates
/// parallel tests while allowing session-restore round-trips that reopen the
/// same `data_dir`.
static IN_MEMORY_SESSION_STORAGE: std::sync::LazyLock<
    parking_lot::Mutex<HashMap<PathBuf, Vec<u8>>>,
> = std::sync::LazyLock::new(|| parking_lot::Mutex::new(HashMap::new()));

impl MatrixEngine {
    pub(crate) fn should_bypass_keyring() -> bool {
        if std::env::var("CONSTELLATION_TEST_KEYRING").is_ok() {
            return false;
        }
        cfg!(test) || std::env::var("CONSTELLATION_IN_MEMORY_KEYRING").is_ok()
    }

    pub(super) async fn save_session_to_keyring(
        data_dir: &std::path::Path,
        bypass_keyring: bool,
        session_data: &SessionData,
    ) -> Result<()> {
        let secret = serde_json::to_vec(session_data)?;

        if bypass_keyring || Self::should_bypass_keyring() {
            IN_MEMORY_SESSION_STORAGE
                .lock()
                .insert(data_dir.to_path_buf(), secret);
            return Ok(());
        }

        let keyring = match Keyring::new().await.map_err(|e| e.into()) {
            Ok(k) => k,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize Keyring: {}. Session storage disabled.",
                    e
                );
                return Err(e);
            }
        };

        let mut attributes = HashMap::new();
        attributes.insert("app_id", "fi.joonastuomi.Constellation");
        attributes.insert("type", "matrix-session");

        match keyring
            .create_item("Constellation Matrix Session", &attributes, &secret, true)
            .await
        {
            Ok(_) => Ok(()),
            Err(e) => {
                tracing::warn!(
                    "Failed to create session item in Keyring: {}. Session storage disabled.",
                    e
                );
                Err(e.into())
            }
        }
    }

    pub(super) async fn spawn_session_change_handler(&self, client: Client) {
        let mut subscriber = client.subscribe_to_session_changes();
        let homeserver = client.homeserver().to_string();
        let (data_dir, bypass_keyring) = {
            let inner = self.inner.read().await;
            (inner.data_dir.clone(), inner.bypass_keyring)
        };

        let handle = tokio::spawn(async move {
            loop {
                match subscriber.recv().await {
                    Ok(change) => match change {
                        SessionChange::TokensRefreshed => {
                            info!("Session tokens refreshed, updating keyring...");

                            if let Some(session) = client.oauth().full_session() {
                                let session_data = SessionData {
                                    homeserver: homeserver.clone(),
                                    user_id: session.user.meta.user_id.to_string(),
                                    access_token: SecretString::from(
                                        session.user.tokens.access_token.to_string(),
                                    ),
                                    refresh_token: session
                                        .user
                                        .tokens
                                        .refresh_token
                                        .clone()
                                        .map(SecretString::from),
                                    id_token: None,
                                    device_id: session.user.meta.device_id.to_string(),
                                    is_oidc: true,
                                    client_id: Some(session.client_id.to_string()),
                                };

                                if let Err(e) = Self::save_session_to_keyring(
                                    &data_dir,
                                    bypass_keyring,
                                    &session_data,
                                )
                                .await
                                {
                                    error!("Failed to update session in keyring: {}", e);
                                } else {
                                    info!("Successfully updated session in keyring.");
                                }
                            } else if let Some(session) = client.matrix_auth().session() {
                                let session_data = SessionData {
                                    homeserver: homeserver.clone(),
                                    user_id: session.meta.user_id.to_string(),
                                    access_token: SecretString::from(
                                        session.tokens.access_token.to_string(),
                                    ),
                                    refresh_token: session
                                        .tokens
                                        .refresh_token
                                        .clone()
                                        .map(SecretString::from),
                                    id_token: None,
                                    device_id: session.meta.device_id.to_string(),
                                    is_oidc: false,
                                    client_id: None,
                                };

                                if let Err(e) = Self::save_session_to_keyring(
                                    &data_dir,
                                    bypass_keyring,
                                    &session_data,
                                )
                                .await
                                {
                                    error!("Failed to update session in keyring: {}", e);
                                } else {
                                    info!("Successfully updated session in keyring.");
                                }
                            } else {
                                error!("Session tokens refreshed but client has no session!");
                            }
                        }
                        SessionChange::UnknownToken { .. } => {
                            error!("Session token is no longer valid!");
                        }
                    },
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                        error!("Session change subscriber lagged by {} messages", n);
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                        info!("Session change subscriber closed.");
                        break;
                    }
                }
            }
        });

        let mut inner = self.inner.write().await;
        if let Some(old_handle) = inner.session_change_handle.take() {
            old_handle.abort();
        }
        inner.session_change_handle = Some(handle);
        drop(inner);
    }

    /// Stop active sync/background tasks and release all SQLite store
    /// connections cleanly before deleting or replacing the on-disk store.
    ///
    /// Stopping `SyncService` before aborting handles and pausing the `Client`
    /// prevents in-flight SQLite `deadpool_sync::interact` calls (such as
    /// encryption sync E2EE uploads) from racing with dropped connections or
    /// unlinked database files (`SQLITE_ABORT` / `OperationAborted`).
    async fn shutdown_current_session(inner: &mut MatrixEngineInner, call_remote_logout: bool) {
        if let Some(sync_service) = inner.sync_service.take() {
            let _ = sync_service.stop().await;
        }
        if let Some(handle) = inner.sync_handle.take() {
            handle.abort();
        }
        if let Some(handle) = inner.session_change_handle.take() {
            handle.abort();
        }
        if let Some(handle) = inner.qr_login_handle.take() {
            handle.abort();
        }
        inner.room_list_service = None;
        inner.room_list_controller = None;
        inner.timelines.clear();
        inner.threaded_timelines.clear();
        inner.event_timelines.clear();
        inner.active_threads_cache.clear();
        inner.space_hierarchy = SpaceHierarchy::new();

        if call_remote_logout {
            // Try logging out properly from Matrix.
            // Note: `client.oauth().user_session()` returns `Some` even for legacy
            // Matrix auth sessions; `full_session()` distinguishes true OAuth 2.0
            // sessions from legacy password/register sessions.
            if inner.client.oauth().full_session().is_some() {
                let _ = inner.client.oauth().logout().await;
            } else {
                let _ = inner.client.matrix_auth().logout().await;
            }
        }

        // Flush WAL and drain all SQLite read/write connections before removing
        // or recreating `matrix-store/`. Idempotent if already paused.
        let _ = inner.client.pause().await;
    }

    pub async fn register(&self, homeserver: &str, username: &str, password: &str) -> Result<()> {
        let homeserver_url = sanitize_homeserver_url(homeserver);

        let (client, data_dir, bypass_keyring) = {
            let mut inner = self.inner.write().await;
            Self::shutdown_current_session(&mut inner, false).await;
            let data_dir = inner.data_dir.clone();
            let bypass_keyring = inner.bypass_keyring;
            Self::reset_store(&data_dir).await;
            let new_client =
                Self::setup_client(data_dir.clone(), &homeserver_url, None, bypass_keyring).await?;
            inner.client = new_client.clone();
            (new_client, data_dir, bypass_keyring)
        };

        use matrix_sdk::ruma::api::client::account::register::v3::Request as RegisterRequest;
        use matrix_sdk::ruma::api::client::uiaa::{AuthData, AuthType, Dummy};

        let make_request = |auth: Option<AuthData>| {
            let mut request = RegisterRequest::new();
            request.username = Some(username.to_string());
            request.password = Some(password.to_string());
            request.initial_device_display_name = Some("Constellation Matrix Client".to_string());
            request.auth = auth;
            request
        };

        if let Err(err) = client.matrix_auth().register(make_request(None)).await {
            // Most Matrix homeservers (including Synapse) require a UIAA
            // round-trip even for open registration: the initial request
            // returns 401 with `flows: [{ stages: ["m.login.dummy"] }]` and a
            // session token. Complete the dummy stage automatically when
            // offered; otherwise surface the original error.
            let dummy_session = err.as_uiaa_response().and_then(|uiaa| {
                let supports_dummy = uiaa
                    .flows
                    .iter()
                    .any(|flow| flow.stages.as_slice() == [AuthType::Dummy]);
                supports_dummy.then(|| uiaa.session.clone())
            });

            if let Some(session) = dummy_session {
                let mut dummy = Dummy::new();
                dummy.session = session;
                client
                    .matrix_auth()
                    .register(make_request(Some(AuthData::Dummy(dummy))))
                    .await
                    .context("Failed to register")?;
            } else {
                return Err(err).context("Failed to register");
            }
        }

        let sync_service: Arc<SyncService> = Arc::new(
            SyncService::builder(client.clone())
                .with_offline_mode()
                .build()
                .await?,
        );
        let room_list_service = sync_service.room_list_service();

        // Save session to oo7
        if let Some(session) = client.matrix_auth().session() {
            let session_data = SessionData {
                homeserver: homeserver_url,
                user_id: session.meta.user_id.to_string(),
                access_token: SecretString::from(session.tokens.access_token.to_string()),
                refresh_token: session.tokens.refresh_token.clone().map(SecretString::from),
                id_token: None,
                device_id: session.meta.device_id.to_string(),
                is_oidc: false,
                client_id: None,
            };

            Self::save_session_to_keyring(&data_dir, bypass_keyring, &session_data).await?;
        }

        self.setup_event_handlers(&client);
        Self::spawn_try_bootstrap_cross_signing(&client);

        let mut inner = self.inner.write().await;
        inner.client = client.clone();
        // New client → possibly new homeserver → reset the cached search
        // support decision so it's probed again on the next search.
        inner.server_search_supported = None;
        inner.sync_service = Some(sync_service);
        inner.room_list_service = Some(room_list_service);

        drop(inner);
        self.notify_services_ready();
        self.spawn_session_change_handler(client).await;

        Ok(())
    }

    pub async fn login(&self, homeserver: &str, username: &str, password: &str) -> Result<()> {
        let homeserver_url = sanitize_homeserver_url(homeserver);

        let (client, data_dir, bypass_keyring) = {
            let mut inner = self.inner.write().await;
            Self::shutdown_current_session(&mut inner, false).await;
            let data_dir = inner.data_dir.clone();
            let bypass_keyring = inner.bypass_keyring;
            // Fresh login → drop any stale Olm account from a previous session
            // so matrix-sdk can create a new device identity cleanly.
            Self::reset_store(&data_dir).await;
            let new_client =
                Self::setup_client(data_dir.clone(), &homeserver_url, None, bypass_keyring).await?;
            inner.client = new_client.clone();
            (new_client, data_dir, bypass_keyring)
        };

        client
            .matrix_auth()
            .login_username(username, password)
            .initial_device_display_name("Constellation Matrix Client")
            .send()
            .await
            .context("Failed to login")?;

        let sync_service: Arc<SyncService> = Arc::new(
            SyncService::builder(client.clone())
                .with_offline_mode()
                .build()
                .await?,
        );
        let room_list_service = sync_service.room_list_service();

        // Save session to oo7
        if let Some(session) = client.matrix_auth().session() {
            let session_data = SessionData {
                homeserver: homeserver_url,
                user_id: session.meta.user_id.to_string(),
                access_token: SecretString::from(session.tokens.access_token.to_string()),
                refresh_token: session.tokens.refresh_token.clone().map(SecretString::from),
                id_token: None,
                device_id: session.meta.device_id.to_string(),
                is_oidc: false,
                client_id: None,
            };

            Self::save_session_to_keyring(&data_dir, bypass_keyring, &session_data).await?;
        }

        self.setup_event_handlers(&client);
        Self::spawn_try_bootstrap_cross_signing(&client);

        let mut inner = self.inner.write().await;
        inner.client = client.clone();
        // New client → possibly new homeserver → reset the cached search
        // support decision so it's probed again on the next search.
        inner.server_search_supported = None;
        inner.sync_service = Some(sync_service);
        inner.room_list_service = Some(room_list_service);

        drop(inner);
        self.notify_services_ready();
        self.spawn_session_change_handler(client).await;

        Ok(())
    }

    async fn load_session_from_keyring(keyring: &Keyring) -> Option<Vec<u8>> {
        let mut attributes = HashMap::new();
        attributes.insert("app_id", "fi.joonastuomi.Constellation");
        attributes.insert("type", "matrix-session");

        match keyring.search_items(&attributes).await {
            Ok(items) => {
                if let Some(item) = items.first()
                    && let Ok(secret) = item.secret().await
                {
                    return Some(secret.to_vec());
                }
            }
            Err(e) => {
                tracing::warn!(
                    "Failed to search Keyring items for restore: {}. File-based fallback disabled.",
                    e
                );
            }
        }

        None
    }

    async fn load_session_secret(
        data_dir: &std::path::Path,
        bypass_keyring: bool,
    ) -> Option<Vec<u8>> {
        if bypass_keyring || Self::should_bypass_keyring() {
            return IN_MEMORY_SESSION_STORAGE.lock().get(data_dir).cloned();
        }

        let keyring = match Keyring::new().await {
            Ok(k) => k,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize Keyring for restore: {}. File-based fallback disabled.",
                    e
                );
                return None;
            }
        };

        Self::load_session_from_keyring(&keyring).await
    }

    /// Fetch both the store passphrase and any saved session over a single
    /// Keyring connection in parallel, avoiding 3 sequential D-Bus round-trips
    /// during startup.
    async fn load_startup_secrets(
        data_dir: &std::path::Path,
        bypass_keyring: bool,
    ) -> Result<(String, Option<SessionData>)> {
        if bypass_keyring || Self::should_bypass_keyring() {
            let passphrase = Self::get_or_create_store_passphrase_with_bypass(true).await?;
            let session = IN_MEMORY_SESSION_STORAGE
                .lock()
                .get(data_dir)
                .and_then(|bytes| match serde_json::from_slice::<SessionData>(bytes) {
                    Ok(data) => Some(data),
                    Err(e) => {
                        tracing::warn!("Failed to parse in-memory session data: {e}");
                        None
                    }
                });
            return Ok((passphrase, session));
        }

        let keyring = match Keyring::new().await {
            Ok(k) => k,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize Keyring: {}. Passphrase storage disabled.",
                    e
                );
                return Err(anyhow::Error::from(e));
            }
        };

        let (passphrase_res, session_bytes) = tokio::join!(
            Self::get_or_create_store_passphrase_from_keyring(&keyring),
            Self::load_session_from_keyring(&keyring),
        );
        let passphrase = passphrase_res?;
        let session =
            session_bytes.and_then(
                |bytes| match serde_json::from_slice::<SessionData>(&bytes) {
                    Ok(data) => Some(data),
                    Err(e) => {
                        tracing::warn!("Failed to parse saved session data from keyring: {e}");
                        None
                    }
                },
            );
        Ok((passphrase, session))
    }

    pub(crate) async fn try_bootstrap_cross_signing(client: &Client) {
        match client
            .encryption()
            .bootstrap_cross_signing_if_needed(None)
            .await
        {
            Ok(()) => {
                tracing::info!("Cross-signing keys verified or successfully bootstrapped");
            }
            Err(e) => {
                if e.as_uiaa_response().is_some() {
                    tracing::info!(
                        "Cross-signing bootstrap requires interactive authentication (UIAA); user can bootstrap in Settings: {e}"
                    );
                } else {
                    tracing::warn!("Could not automatically bootstrap cross-signing: {e}");
                }
            }
        }
    }

    /// Run `try_bootstrap_cross_signing` in the background so startup/login
    /// never blocks on network key-query or UIAA round-trips.
    pub(crate) fn spawn_try_bootstrap_cross_signing(client: &Client) {
        let client = client.clone();
        tokio::spawn(async move {
            Self::try_bootstrap_cross_signing(&client).await;
        });
    }

    pub(crate) async fn restore_client_session(
        client: &Client,
        session_data: SessionData,
    ) -> Result<()> {
        if session_data.is_oidc {
            let client_id = session_data
                .client_id
                .unwrap_or_else(|| OIDC_CLIENT_ID.to_string());
            let client_id = matrix_sdk::authentication::oauth::ClientId::new(client_id);

            client
                .oauth()
                .restore_session(
                    matrix_sdk::authentication::oauth::OAuthSession {
                        client_id,
                        user: matrix_sdk::authentication::oauth::UserSession {
                            meta: matrix_sdk::SessionMeta {
                                user_id: UserId::parse(session_data.user_id)?,
                                device_id: OwnedDeviceId::from(session_data.device_id),
                            },
                            tokens: SessionTokens {
                                access_token: session_data.access_token.expose_secret().to_string(),
                                refresh_token: session_data
                                    .refresh_token
                                    .as_ref()
                                    .map(|t| t.expose_secret().to_string()),
                            },
                        },
                    },
                    matrix_sdk::store::RoomLoadSettings::default(),
                )
                .await?;
        } else {
            let matrix_session = MatrixSession {
                meta: matrix_sdk::SessionMeta {
                    user_id: UserId::parse(session_data.user_id)?,
                    device_id: OwnedDeviceId::from(session_data.device_id),
                },
                tokens: SessionTokens {
                    access_token: session_data.access_token.expose_secret().to_string(),
                    refresh_token: session_data
                        .refresh_token
                        .as_ref()
                        .map(|t| t.expose_secret().to_string()),
                },
            };
            client
                .matrix_auth()
                .restore_session(
                    matrix_session,
                    matrix_sdk::store::RoomLoadSettings::default(),
                )
                .await?;
        }
        Self::spawn_try_bootstrap_cross_signing(client);
        Ok(())
    }

    /// Single-pass startup: reads keyring secrets once in parallel, builds the
    /// SQLite-backed `Client` once for the actual homeserver (avoiding a
    /// throwaway `matrix.org` client + duplicate store open), restores the
    /// session locally, and starts sync without blocking on network RTTs.
    pub async fn open_and_restore(data_dir: PathBuf) -> Result<StartupResult> {
        Self::open_and_restore_with_bypass(data_dir, Self::should_bypass_keyring()).await
    }

    pub(crate) async fn open_and_restore_with_bypass(
        data_dir: PathBuf,
        bypass_keyring: bool,
    ) -> Result<StartupResult> {
        let t_start = std::time::Instant::now();
        let (passphrase, session_data) =
            Self::load_startup_secrets(&data_dir, bypass_keyring).await?;
        let t_keyring = t_start.elapsed();

        let Some(session_data) = session_data else {
            let client = Self::setup_client(
                data_dir.clone(),
                "https://matrix.org",
                Some(passphrase),
                bypass_keyring,
            )
            .await?;
            let engine = Self::with_client_and_keyring(data_dir, client, bypass_keyring).await;
            tracing::info!(
                "Startup (no saved session) ready in {:?} (keyring: {:?})",
                t_start.elapsed(),
                t_keyring
            );
            return Ok(StartupResult {
                engine,
                user_id: None,
                sync_res: Err(SyncError::Generic("No session to restore".to_string())),
            });
        };

        let homeserver = session_data.homeserver.clone();
        let client = match Self::setup_client(
            data_dir.clone(),
            &homeserver,
            Some(passphrase.clone()),
            bypass_keyring,
        )
        .await
        {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize client for saved homeserver, falling back to login screen: {e}"
                );
                let fallback_client = Self::setup_client(
                    data_dir.clone(),
                    "https://matrix.org",
                    Some(passphrase),
                    bypass_keyring,
                )
                .await?;
                let engine =
                    Self::with_client_and_keyring(data_dir, fallback_client, bypass_keyring).await;
                return Ok(StartupResult {
                    engine,
                    user_id: None,
                    sync_res: Err(SyncError::Generic("No session to restore".to_string())),
                });
            }
        };
        let t_client = t_start.elapsed();

        if let Err(e) = Self::restore_client_session(&client, session_data).await {
            tracing::warn!("Failed to restore saved session, falling back to login screen: {e}");
            let engine = Self::with_client_and_keyring(data_dir, client, bypass_keyring).await;
            return Ok(StartupResult {
                engine,
                user_id: None,
                sync_res: Err(SyncError::Generic("No session to restore".to_string())),
            });
        }
        let t_restore = t_start.elapsed();

        let sync_service: Arc<SyncService> = match SyncService::builder(client.clone())
            .with_offline_mode()
            .build()
            .await
        {
            Ok(s) => Arc::new(s),
            Err(e) => {
                tracing::warn!(
                    "Failed to build SyncService for restored session, falling back to login screen: {e}"
                );
                let engine = Self::with_client_and_keyring(data_dir, client, bypass_keyring).await;
                return Ok(StartupResult {
                    engine,
                    user_id: None,
                    sync_res: Err(SyncError::Generic("No session to restore".to_string())),
                });
            }
        };
        let room_list_service = sync_service.room_list_service();
        let t_sync_service = t_start.elapsed();

        let engine = Self::with_client_services(
            data_dir,
            client.clone(),
            bypass_keyring,
            Some(sync_service),
            Some(room_list_service),
        )
        .await;
        engine.notify_services_ready();

        let user_id = client.user_id().map(|u| u.to_string());
        let sync_res = engine.start_sync_restored().await;

        tracing::info!(
            "Startup restore ready in {:?} (keyring: {:?}, stores/client: {:?}, restore: {:?}, sync_service: {:?})",
            t_start.elapsed(),
            t_keyring,
            t_client.saturating_sub(t_keyring),
            t_restore.saturating_sub(t_client),
            t_sync_service.saturating_sub(t_restore),
        );

        Ok(StartupResult {
            engine,
            user_id,
            sync_res,
        })
    }

    pub async fn restore_session(&self) -> Result<bool> {
        let (data_dir, bypass_keyring) = {
            let inner = self.inner.read().await;
            (inner.data_dir.clone(), inner.bypass_keyring)
        };
        let Some(secret) = Self::load_session_secret(&data_dir, bypass_keyring).await else {
            return Ok(false);
        };

        let session_data: SessionData = serde_json::from_slice(&secret)?;

        let client =
            Self::setup_client(data_dir, &session_data.homeserver, None, bypass_keyring).await?;

        Self::restore_client_session(&client, session_data).await?;

        let sync_service: Arc<SyncService> = Arc::new(
            SyncService::builder(client.clone())
                .with_offline_mode()
                .build()
                .await?,
        );
        let room_list_service = sync_service.room_list_service();

        self.setup_event_handlers(&client);

        let mut inner = self.inner.write().await;
        inner.client = client.clone();
        // New client → possibly new homeserver → reset the cached search
        // support decision so it's probed again on the next search.
        inner.server_search_supported = None;
        inner.sync_service = Some(sync_service);
        inner.room_list_service = Some(room_list_service);

        drop(inner);
        self.notify_services_ready();
        self.spawn_session_change_handler(client).await;

        Ok(true)
    }

    pub async fn logout(&self) -> Result<()> {
        let (data_dir, bypass_keyring) = {
            let inner = self.inner.read().await;
            (inner.data_dir.clone(), inner.bypass_keyring)
        };

        if bypass_keyring || Self::should_bypass_keyring() {
            IN_MEMORY_SESSION_STORAGE.lock().remove(&data_dir);
        } else {
            match Keyring::new().await {
                Ok(keyring) => {
                    let mut session_attributes = HashMap::new();
                    session_attributes.insert("app_id", "fi.joonastuomi.Constellation");
                    session_attributes.insert("type", "matrix-session");

                    if let Ok(items) = keyring.search_items(&session_attributes).await {
                        let futures = items.iter().map(|item| item.delete());
                        let _ = futures::future::join_all(futures).await;
                    }

                    let mut pass_attributes = HashMap::new();
                    pass_attributes.insert("app_id", "fi.joonastuomi.Constellation");
                    pass_attributes.insert("type", "store-passphrase");

                    if let Ok(items) = keyring.search_items(&pass_attributes).await {
                        let futures = items.iter().map(|item| item.delete());
                        let _ = futures::future::join_all(futures).await;
                    }
                }
                Err(e) => {
                    tracing::warn!("Failed to initialize Keyring for logout: {}.", e);
                }
            }
        }

        let mut inner = self.inner.write().await;
        Self::shutdown_current_session(&mut inner, true).await;

        let store_path = inner.data_dir.join("matrix-store");
        let search_index_path = inner.data_dir.join("search-index");
        let _ = tokio::fs::remove_dir_all(&store_path).await;
        let _ = tokio::fs::remove_dir_all(&search_index_path).await;

        Ok(())
    }

    pub async fn login_oidc(&self, homeserver: &str) -> Result<Url> {
        let homeserver_url = sanitize_homeserver_url(homeserver);

        let client = {
            let mut inner = self.inner.write().await;
            Self::shutdown_current_session(&mut inner, false).await;
            let data_dir = inner.data_dir.clone();
            let bypass_keyring = inner.bypass_keyring;
            Self::reset_store(&data_dir).await;
            let new_client =
                Self::setup_client(data_dir, &homeserver_url, None, bypass_keyring).await?;
            inner.client = new_client.clone();
            new_client
        };

        // Register the OAuth client dynamically (RFC 7591). We must NOT call
        // `restore_registered_client()` here with a hardcoded ID: that sets the
        // ID locally without contacting the server, which makes the SDK skip
        // registration, and the homeserver (MAS on matrix.org, etc.) then
        // rejects the unknown `client_id` in the authorization URL. Passing the
        // registration data to `login()` lets the SDK POST our metadata to the
        // server's registration endpoint and use the server-assigned client ID.
        let redirect_uri = Url::parse(OIDC_CALLBACK_URL)?;
        let registration_data = oauth_registration_data()?;
        let login_url = client
            .oauth()
            .login(redirect_uri, None, Some(registration_data), None)
            .build()
            .await
            .map_err(classify_oidc_start_error)?
            .url;

        let mut inner = self.inner.write().await;
        inner.oidc_client = Some(client);

        Ok(login_url)
    }

    pub async fn complete_oidc_login(&self, callback_url: Url) -> Result<()> {
        let client = {
            let mut inner = self.inner.write().await;
            inner
                .oidc_client
                .take()
                .context("No OIDC login in progress")?
        };

        client
            .oauth()
            .finish_login(callback_url.into())
            .await
            .context("Failed to complete OIDC login")?;

        self.finalize_oauth_login(client).await?;
        Ok(())
    }

    async fn finalize_oauth_login(&self, client: Client) -> Result<String> {
        let sync_service: Arc<SyncService> = Arc::new(
            SyncService::builder(client.clone())
                .with_offline_mode()
                .build()
                .await?,
        );
        let room_list_service = sync_service.room_list_service();

        self.setup_event_handlers(&client);
        Self::spawn_try_bootstrap_cross_signing(&client);

        let user_id = client
            .user_id()
            .context("OAuth login finished but client has no user id")?
            .to_string();

        let (data_dir, bypass_keyring) = {
            let inner = self.inner.read().await;
            (inner.data_dir.clone(), inner.bypass_keyring)
        };

        // Save session to oo7
        if let Some(session) = client.oauth().user_session() {
            let session_data = SessionData {
                homeserver: client.homeserver().to_string(),
                user_id: session.meta.user_id.to_string(),
                access_token: SecretString::from(session.tokens.access_token.to_string()),
                refresh_token: session.tokens.refresh_token.clone().map(SecretString::from),
                id_token: None,
                device_id: session.meta.device_id.to_string(),
                is_oidc: true,
                client_id: client.oauth().client_id().map(|id| id.to_string()),
            };

            Self::save_session_to_keyring(&data_dir, bypass_keyring, &session_data).await?;
        }

        let mut inner = self.inner.write().await;
        inner.client = client.clone();
        // New client → possibly new homeserver → reset the cached search
        // support decision so it's probed again on the next search.
        inner.server_search_supported = None;
        inner.sync_service = Some(sync_service);
        inner.room_list_service = Some(room_list_service);

        drop(inner);
        self.notify_services_ready();
        self.spawn_session_change_handler(client).await;

        Ok(user_id)
    }

    pub async fn start_qr_login(
        &self,
        homeserver: &str,
    ) -> Result<mpsc::UnboundedReceiver<QrLoginProgress>> {
        let homeserver_url = sanitize_homeserver_url(homeserver);

        let client = {
            let mut inner = self.inner.write().await;
            Self::shutdown_current_session(&mut inner, false).await;
            let data_dir = inner.data_dir.clone();
            let bypass_keyring = inner.bypass_keyring;
            Self::reset_store(&data_dir).await;
            let new_client =
                Self::setup_client(data_dir, &homeserver_url, None, bypass_keyring).await?;
            inner.client = new_client.clone();
            new_client
        };

        // Register the OAuth client dynamically (see `login_oidc` for why a
        // hardcoded static client ID does not work).
        let registration_data = oauth_registration_data()?;

        let (tx, rx) = mpsc::unbounded_channel::<QrLoginProgress>();
        let engine = self.clone();
        let tx_result = tx.clone();

        let handle = tokio::spawn(async move {
            enum QrTaskAbort {
                Login(matrix_sdk::authentication::oauth::qrcode::QRCodeLoginError),
                Cancelled,
            }

            // `login` borrows `oauth` which borrows `client`, so both must
            // outlive the login future. Keep them on this task's stack.
            let oauth = client.oauth();
            let login = oauth
                .login_with_qr_code(Some(&registration_data))
                .generate();
            let mut progress = login.subscribe_to_progress();

            // Drive `login` and forward SDK progress concurrently: `login` is
            // lazy and won't emit progress updates until polled. When `login`
            // finishes, its future (and the underlying `SharedObservable`) is
            // dropped immediately, closing `progress` cleanly.
            let login_fut = async move { login.await.map_err(QrTaskAbort::Login) };
            let progress_fut = async {
                while let Some(state) = progress.next().await {
                    if let Some(mapped) = QrLoginProgress::from_sdk(state)
                        && tx.send(mapped).is_err()
                    {
                        // Receiver dropped (UI cancelled); abort login cleanly.
                        return Err(QrTaskAbort::Cancelled);
                    }
                }
                Ok(())
            };

            let finished = match tokio::try_join!(login_fut, progress_fut) {
                Ok(((), ())) => match engine.finalize_oauth_login(client).await {
                    Ok(user_id) => match engine.start_sync().await {
                        Ok(()) => QrLoginProgress::Finished(Ok(user_id)),
                        Err(e) => QrLoginProgress::Finished(Err(e.to_string())),
                    },
                    Err(e) => QrLoginProgress::Finished(Err(e.to_string())),
                },
                Err(QrTaskAbort::Login(e)) => QrLoginProgress::Finished(Err(e.to_string())),
                Err(QrTaskAbort::Cancelled) => return,
            };
            let _ = tx_result.send(finished);
        });

        let mut inner = self.inner.write().await;
        inner.qr_login_handle = Some(handle);

        Ok(rx)
    }

    pub async fn cancel_qr_login(&self) {
        let mut inner = self.inner.write().await;
        if let Some(handle) = inner.qr_login_handle.take() {
            handle.abort();
        }
    }

    pub async fn cancel_oidc_login(&self) {
        let mut inner = self.inner.write().await;
        inner.oidc_client = None;
    }

    #[cfg(test)]
    pub(crate) async fn get_or_create_store_passphrase() -> Result<String> {
        Self::get_or_create_store_passphrase_with_bypass(Self::should_bypass_keyring()).await
    }

    async fn get_or_create_store_passphrase_from_keyring(keyring: &Keyring) -> Result<String> {
        let mut attributes = HashMap::new();
        attributes.insert("app_id", "fi.joonastuomi.Constellation");
        attributes.insert("type", "store-passphrase");

        match keyring.search_items(&attributes).await {
            Ok(items) => {
                if let Some(item) = items.first()
                    && let Ok(secret) = item.secret().await
                    && let Ok(passphrase) = String::from_utf8(secret.to_vec())
                {
                    return Ok(passphrase);
                }
            }
            Err(e) => {
                tracing::warn!(
                    "Failed to search items in Keyring: {}. Passphrase storage disabled.",
                    e
                );
                return Err(e.into());
            }
        }

        let mut buf = [0u8; 32];
        SysRng
            .try_fill_bytes(&mut buf)
            .context("Failed to generate secure random bytes for store passphrase")?;

        let passphrase: String = buf.iter().map(|b| format!("{:02x}", b)).collect();

        match keyring
            .create_item(
                "Constellation Store Passphrase",
                &attributes,
                passphrase.as_bytes(),
                true,
            )
            .await
        {
            Ok(_) => Ok(passphrase),
            Err(e) => {
                tracing::warn!(
                    "Failed to create item in Keyring: {}. Passphrase storage disabled.",
                    e
                );
                Err(e.into())
            }
        }
    }

    async fn get_or_create_store_passphrase_with_bypass(bypass_keyring: bool) -> Result<String> {
        if bypass_keyring || Self::should_bypass_keyring() {
            return Ok(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
            );
        }

        let keyring = match Keyring::new().await {
            Ok(k) => k,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize Keyring: {}. Passphrase storage disabled.",
                    e
                );
                return Err(anyhow::Error::from(e));
            }
        };

        Self::get_or_create_store_passphrase_from_keyring(&keyring).await
    }

    /// Decode a 64-character hex-encoded 256-bit random key into raw 32 bytes.
    /// Returns `None` for human-chosen or non-hex passphrases so callers keep
    /// PBKDF2 brute-force protection for low-entropy passphrases.
    pub(crate) fn decode_hex_key_32(passphrase: &str) -> Option<secrecy::SecretBox<[u8; 32]>> {
        fn hex_nibble(b: u8) -> Option<u8> {
            match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            }
        }

        let bytes = passphrase.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = Box::new([0u8; 32]);
        for (i, &[hi_b, lo_b]) in bytes.as_chunks::<2>().0.iter().enumerate() {
            let hi = hex_nibble(hi_b)?;
            let lo = hex_nibble(lo_b)?;
            out[i] = (hi << 4) | lo;
        }
        Some(secrecy::SecretBox::new(out))
    }

    /// Open all four SQLite stores concurrently on separate Tokio tasks so any
    /// CPU-bound cipher derivation (e.g. legacy PBKDF2 stores) runs across
    /// multiple CPU cores instead of serially on a single task.
    async fn open_four_sqlite_stores(
        config: matrix_sdk_sqlite::SqliteStoreConfig,
    ) -> std::result::Result<matrix_sdk::config::StoreConfig, matrix_sdk_sqlite::OpenStoreError>
    {
        let state_cfg = config.clone();
        let event_cfg = config.clone();
        let media_cfg = config.clone();
        let crypto_cfg = config;

        let state_task = tokio::spawn(async move {
            matrix_sdk_sqlite::SqliteStateStore::open_with_config(&state_cfg).await
        });
        let event_task = tokio::spawn(async move {
            matrix_sdk_sqlite::SqliteEventCacheStore::open_with_config(&event_cfg).await
        });
        let media_task = tokio::spawn(async move {
            matrix_sdk_sqlite::SqliteMediaStore::open_with_config(&media_cfg).await
        });
        let crypto_task = tokio::spawn(async move {
            matrix_sdk_sqlite::SqliteCryptoStore::open_with_config(&crypto_cfg).await
        });

        let (state_res, event_res, media_res, crypto_res) =
            tokio::join!(state_task, event_task, media_task, crypto_task);

        let state_store = state_res.expect("SQLite state store task panicked")?;
        let event_cache_store = event_res.expect("SQLite event cache store task panicked")?;
        let media_store = media_res.expect("SQLite media store task panicked")?;
        let crypto_store = crypto_res.expect("SQLite crypto store task panicked")?;

        let lock_config =
            matrix_sdk::cross_process_lock::CrossProcessLockConfig::multi_process("main");
        Ok(matrix_sdk::config::StoreConfig::new(lock_config)
            .state_store(state_store)
            .event_cache_store(event_cache_store)
            .media_store(media_store)
            .crypto_store(crypto_store))
    }

    /// Open the four SQLite stores for `store_path`.
    ///
    /// For high-entropy 32-byte random keys (generated by Constellation), uses
    /// `SqliteStoreConfig::key()` (HKDF-SHA256, ~microseconds) instead of
    /// `passphrase()` (200,000 PBKDF2 rounds per store). Existing stores
    /// encrypted under the legacy passphrase KDF are detected immediately via
    /// `KdfMismatch` (zero KDF work) and opened in parallel across 4 tasks.
    async fn open_sqlite_stores_parallel(
        store_path: &std::path::Path,
        passphrase: &str,
    ) -> std::result::Result<matrix_sdk::config::StoreConfig, matrix_sdk_sqlite::OpenStoreError>
    {
        if let Some(key_bytes) = Self::decode_hex_key_32(passphrase) {
            let key_config = matrix_sdk_sqlite::SqliteStoreConfig::new(store_path)
                .key(Some(key_bytes.expose_secret()));
            let state_db_path = store_path.join(matrix_sdk_sqlite::STATE_STORE_DATABASE_NAME);

            if !tokio::fs::try_exists(&state_db_path).await.unwrap_or(false) {
                return Self::open_four_sqlite_stores(key_config).await;
            }

            match matrix_sdk_sqlite::SqliteStateStore::open_with_config(&key_config).await {
                Ok(state_store) => {
                    let event_cfg = key_config.clone();
                    let media_cfg = key_config.clone();
                    let crypto_cfg = key_config;

                    let event_task = tokio::spawn(async move {
                        matrix_sdk_sqlite::SqliteEventCacheStore::open_with_config(&event_cfg).await
                    });
                    let media_task = tokio::spawn(async move {
                        matrix_sdk_sqlite::SqliteMediaStore::open_with_config(&media_cfg).await
                    });
                    let crypto_task = tokio::spawn(async move {
                        matrix_sdk_sqlite::SqliteCryptoStore::open_with_config(&crypto_cfg).await
                    });

                    let (event_res, media_res, crypto_res) =
                        tokio::join!(event_task, media_task, crypto_task);

                    let event_cache_store =
                        event_res.expect("SQLite event cache store task panicked")?;
                    let media_store = media_res.expect("SQLite media store task panicked")?;
                    let crypto_store = crypto_res.expect("SQLite crypto store task panicked")?;

                    let lock_config =
                        matrix_sdk::cross_process_lock::CrossProcessLockConfig::multi_process(
                            "main",
                        );
                    return Ok(matrix_sdk::config::StoreConfig::new(lock_config)
                        .state_store(state_store)
                        .event_cache_store(event_cache_store)
                        .media_store(media_store)
                        .crypto_store(crypto_store));
                }
                Err(matrix_sdk_sqlite::OpenStoreError::InitCipher(
                    matrix_sdk_store_encryption::Error::KdfMismatch,
                )) => {
                    tracing::debug!(
                        "Existing SQLite store uses legacy passphrase KDF; opening stores in parallel."
                    );
                }
                Err(e) => return Err(e),
            }
        }

        let pass_config =
            matrix_sdk_sqlite::SqliteStoreConfig::new(store_path).passphrase(Some(passphrase));
        Self::open_four_sqlite_stores(pass_config).await
    }

    async fn reset_store(data_dir: &std::path::Path) {
        let store_path = data_dir.join("matrix-store");
        let search_index_path = data_dir.join("search-index");
        if tokio::fs::try_exists(&store_path).await.unwrap_or(false) {
            tracing::info!(
                "Resetting crypto store at {} before a fresh login.",
                store_path.display()
            );
            if let Err(e) = tokio::fs::remove_dir_all(&store_path).await {
                tracing::warn!("Failed to remove crypto store: {e}");
            }
        }
        if tokio::fs::try_exists(&search_index_path)
            .await
            .unwrap_or(false)
            && let Err(e) = tokio::fs::remove_dir_all(&search_index_path).await
        {
            tracing::warn!("Failed to remove search index: {e}");
        }
    }

    pub(super) async fn setup_client(
        data_dir: PathBuf,
        homeserver_url: &str,
        passphrase_override: Option<String>,
        bypass_keyring: bool,
    ) -> Result<Client> {
        let store_path = data_dir.join("matrix-store");
        let search_index_path = data_dir.join("search-index");

        if !tokio::fs::try_exists(&data_dir).await.unwrap_or(false) {
            tokio::fs::create_dir_all(&data_dir).await?;
        }

        if !tokio::fs::try_exists(&store_path).await.unwrap_or(false)
            && tokio::fs::try_exists(&search_index_path)
                .await
                .unwrap_or(false)
        {
            tracing::info!(
                "Fresh SQLite store, clearing existing search index path to prevent mismatched keys."
            );
            let _ = tokio::fs::remove_dir_all(&search_index_path).await;
        }

        let passphrase = match passphrase_override {
            Some(p) => p,
            None => Self::get_or_create_store_passphrase_with_bypass(bypass_keyring).await?,
        };

        let build_client =
            |store_config: matrix_sdk::config::StoreConfig, search_path: PathBuf, pass: String| {
                Client::builder()
                    .homeserver_url(homeserver_url)
                    .store_config(store_config)
                    .search_index_store(
                        matrix_sdk::search_index::SearchIndexStoreKind::EncryptedDirectory(
                            search_path,
                            pass,
                        ),
                    )
                    .with_threading_support(matrix_sdk::ThreadingSupport::Enabled {
                        with_subscriptions: false,
                    })
                    .handle_refresh_tokens()
                    .with_room_key_recipient_strategy(
                        matrix_sdk_base::crypto::CollectStrategy::IdentityBasedStrategy,
                    )
                    .with_decryption_settings(matrix_sdk_base::crypto::DecryptionSettings {
                        sender_device_trust_requirement:
                            matrix_sdk_base::crypto::TrustRequirement::CrossSignedOrLegacy,
                    })
            };

        let store_config = match Self::open_sqlite_stores_parallel(&store_path, &passphrase).await {
            Ok(cfg) => cfg,
            Err(e) => {
                tracing::warn!(
                    "Failed to initialize stores (possibly corrupted cipher): {}. Recreating store.",
                    e
                );
                let _ = tokio::fs::remove_dir_all(&store_path).await;
                let _ = tokio::fs::remove_dir_all(&search_index_path).await;
                Self::open_sqlite_stores_parallel(&store_path, &passphrase).await?
            }
        };

        let client = build_client(store_config, search_index_path, passphrase)
            .build()
            .await?;

        // Room key requests/forwarding are enabled by default in matrix-sdk-crypto
        // when the `automatic-room-key-forwarding` feature is active (which this
        // crate enables), so no explicit configuration is needed here.
        Ok(client)
    }
}
