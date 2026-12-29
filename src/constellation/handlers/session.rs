use crate::matrix;
use crate::{AuthFlow, Constellation, MediaSource, Message, QrLoginStep, Url, redact_url};
use cosmic::{Action, Application, Task};
use futures::stream::StreamExt;

impl Constellation {
    pub fn handle_startup_ready(
        &mut self,
        res: Result<matrix::StartupResult, matrix::SyncError>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok(startup) => {
                self.matrix = Some(startup.engine.clone());
                if !crate::matrix::MatrixEngine::should_bypass_keyring() {
                    crate::unified_push::start_unified_push_listener(startup.engine.clone());
                }
                let mut tasks = Vec::new();
                if let Some(url) = self.pending_oidc_callback.take() {
                    tasks.push(Task::done(Action::from(Message::OidcCallback(url))));
                }
                tasks.push(self.handle_user_ready(startup.user_id, startup.sync_res));
                Task::batch(tasks)
            }
            Err(e) => self.handle_engine_ready(Err(e)),
        }
    }

    pub fn handle_engine_ready(
        &mut self,
        res: Result<matrix::MatrixEngine, matrix::SyncError>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok(engine) => {
                self.matrix = Some(engine.clone());
                if !crate::matrix::MatrixEngine::should_bypass_keyring() {
                    crate::unified_push::start_unified_push_listener(engine.clone());
                }
                let mut tasks = Vec::new();
                if let Some(url) = self.pending_oidc_callback.take() {
                    tasks.push(Task::done(Action::from(Message::OidcCallback(url))));
                }
                tasks.push(Task::perform(
                    async move {
                        let did_restore = engine.restore_session().await.unwrap_or(false);
                        if did_restore {
                            let user_id = engine.client().await.user_id().map(|u| u.to_string());
                            let sync_res = engine.start_sync_restored().await;
                            (user_id, sync_res)
                        } else {
                            (
                                None,
                                Err(matrix::SyncError::Generic(
                                    "No session to restore".to_string(),
                                )),
                            )
                        }
                    },
                    |(user_id, sync_res)| {
                        if let Some(uid) = user_id {
                            Action::from(Message::UserReady(Some(uid), sync_res))
                        } else {
                            Action::from(Message::UserReady(None, sync_res))
                        }
                    },
                ));
                Task::batch(tasks)
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-init-engine", error = e.to_string()).to_string(),
                );
                self.is_initializing = false;
                Task::none()
            }
        }
    }

    pub fn handle_user_ready(
        &mut self,
        user_id: Option<String>,
        sync_res: Result<(), matrix::SyncError>,
    ) -> Task<Action<Message>> {
        self.user_id = user_id;
        self.is_initializing = false;
        let title_task = self.update_title();
        if self.user_id.is_none() {
            if self.pending_link.is_some() {
                self.set_error(crate::fl!("sign-in-to-open-link").to_string());
            }
            return title_task;
        }
        self.session_generation = self.session_generation.wrapping_add(1);

        match sync_res {
            Ok(_) => {}
            Err(matrix::SyncError::MissingSlidingSyncSupport) => {
                self.sync_status = matrix::SyncStatus::MissingSlidingSyncSupport;
            }
            Err(e) => {
                self.sync_status = matrix::SyncStatus::Error(e.to_string());
            }
        }
        let mut tasks = Vec::new();
        tasks.push(title_task);

        // Populate the space nav bar with the "All rooms" entry right away;
        // RoomDiff events append joined spaces later.
        self.rebuild_space_nav_model();
        tasks.push(Task::done(Action::from(Message::LoadAccountImagePacks)));

        if let Some(matrix) = &self.matrix {
            let matrix_ignored = matrix.clone();
            tasks.push(Task::perform(
                async move { matrix_ignored.ignored_users().await.unwrap_or_default() },
                |users| {
                    Message::UserSettings(crate::settings::user::Message::IgnoredUsersLoaded(Ok(
                        users,
                    )))
                    .into()
                },
            ));

            let mut media_fetches = Vec::new();
            for room in self.room_list.iter() {
                if let Some(avatar_url) = &room.avatar_url
                    && !self.media_cache.contains_key(avatar_url)
                {
                    let matrix_clone = matrix.clone();
                    let url_str = avatar_url.clone();
                    let uri = matrix_sdk::ruma::OwnedMxcUri::from(avatar_url.as_str());
                    let source = MediaSource::Plain(uri);
                    media_fetches.push(async move {
                        let res = matrix_clone
                            .fetch_media(source)
                            .await
                            .map_err(|e| e.to_string());
                        (url_str, res)
                    });
                }
            }
            if !media_fetches.is_empty() {
                tasks.push(Task::perform(
                    async move {
                        futures::stream::iter(media_fetches)
                            .buffer_unordered(10)
                            .collect::<Vec<_>>()
                            .await
                    },
                    |results| Message::MediaFetchedBatch(results).into(),
                ));
            }
        }

        // Restore previously opened room tabs and scroll anchors before any
        // cold-start permalink takes precedence.
        tasks.push(self.restore_session_state());

        // Replay a permalink that arrived before the session was restored.
        if let Some(link) = self.pending_link.take()
            && self.matrix.is_some()
        {
            tasks.push(Task::done(Action::from(Message::OpenMatrixLink(link))));
        }

        Task::batch(tasks)
    }

    pub fn handle_toggle_login_mode(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.is_registering_mode = !self.login.is_registering_mode;
        self.error = None;
        Task::none()
    }

    pub fn handle_submit_register(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            self.login.is_registering = true;
            self.error = None;
            self.sync_status = matrix::SyncStatus::Disconnected;
            let matrix = matrix.clone();
            let homeserver = self.login.homeserver.clone();
            let username = self.login.username.clone();
            let password = std::mem::take(&mut self.login.password);

            Task::perform(
                async move {
                    matrix.register(&homeserver, &username, &password).await?;
                    let user_id = matrix
                        .client()
                        .await
                        .user_id()
                        .map(|u| u.to_string())
                        .ok_or_else(|| {
                            anyhow::anyhow!("Failed to get user ID after registration")
                        })?;
                    matrix.start_sync().await?;
                    Ok(user_id)
                },
                |res: Result<String, anyhow::Error>| {
                    Action::from(Message::RegisterFinished(
                        res.map_err(matrix::SyncError::from),
                    ))
                },
            )
        } else {
            Task::none()
        }
    }

    pub fn handle_register_finished(
        &mut self,
        res: Result<String, matrix::SyncError>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.is_registering = false;
        match res {
            Ok(user_id) => {
                self.login.homeserver.clear();
                self.login.username.clear();
                self.handle_login_finished(Ok(user_id))
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-registration", error = e.to_string()).to_string(),
                );
                Task::none()
            }
        }
    }

    pub fn handle_submit_login(&mut self) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            self.login.auth_flow = AuthFlow::Password;
            self.error = None;
            self.sync_status = matrix::SyncStatus::Disconnected;
            let matrix = matrix.clone();
            let homeserver = self.login.homeserver.clone();
            let username = self.login.username.clone();
            let password = std::mem::take(&mut self.login.password);

            Task::perform(
                async move {
                    matrix.login(&homeserver, &username, &password).await?;
                    let user_id = matrix
                        .client()
                        .await
                        .user_id()
                        .map(|u| u.to_string())
                        .ok_or_else(|| anyhow::anyhow!("Failed to get user ID after login"))?;
                    matrix.start_sync().await?;
                    Ok(user_id)
                },
                |res: Result<String, anyhow::Error>| {
                    Action::from(Message::LoginFinished(res.map_err(matrix::SyncError::from)))
                },
            )
        } else {
            Task::none()
        }
    }

    pub fn handle_login_finished(
        &mut self,
        res: Result<String, matrix::SyncError>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.auth_flow = AuthFlow::Idle;
        match res {
            Ok(user_id) => {
                self.user_id = Some(user_id);
                self.session_generation = self.session_generation.wrapping_add(1);
                self.login.password.clear();
                self.error = None;
                let title_task = self.update_title();
                let mut tasks = Vec::new();
                tasks.push(title_task);

                // Populate the space nav bar with the "All rooms" entry right away;
                // RoomDiff events append joined spaces later.
                self.rebuild_space_nav_model();
                tasks.push(Task::done(Action::from(Message::LoadAccountImagePacks)));

                if let Some(matrix) = &self.matrix {
                    let matrix_ignored = matrix.clone();
                    tasks.push(Task::perform(
                        async move { matrix_ignored.ignored_users().await.unwrap_or_default() },
                        |users| {
                            Message::UserSettings(
                                crate::settings::user::Message::IgnoredUsersLoaded(Ok(users)),
                            )
                            .into()
                        },
                    ));

                    let mut media_fetches = Vec::new();
                    for room in self.room_list.iter() {
                        if let Some(avatar_url) = &room.avatar_url
                            && !self.media_cache.contains_key(avatar_url)
                        {
                            let matrix_clone = matrix.clone();
                            let url_str = avatar_url.clone();
                            let uri = matrix_sdk::ruma::OwnedMxcUri::from(avatar_url.as_str());
                            let source = MediaSource::Plain(uri);
                            media_fetches.push(async move {
                                let res = matrix_clone
                                    .fetch_media(source)
                                    .await
                                    .map_err(|e| e.to_string());
                                (url_str, res)
                            });
                        }
                    }
                    if !media_fetches.is_empty() {
                        tasks.push(Task::perform(
                            async move {
                                futures::stream::iter(media_fetches)
                                    .buffer_unordered(10)
                                    .collect::<Vec<_>>()
                                    .await
                            },
                            |results| Message::MediaFetchedBatch(results).into(),
                        ));
                    }
                }

                // Replay a permalink that arrived before the session was restored/logged in.
                if let Some(link) = self.pending_link.take()
                    && self.matrix.is_some()
                {
                    tasks.push(Task::done(Action::from(Message::OpenMatrixLink(link))));
                }

                Task::batch(tasks)
            }
            Err(matrix::SyncError::MissingSlidingSyncSupport) => {
                self.sync_status = matrix::SyncStatus::MissingSlidingSyncSupport;
                Task::none()
            }
            Err(e) => {
                self.set_error(crate::fl!("error-failed-login", error = e.to_string()).to_string());
                Task::none()
            }
        }
    }

    pub fn handle_submit_oidc_login(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            self.login.auth_flow = AuthFlow::Oidc;
            self.error = None;
            let matrix = matrix.clone();
            let homeserver = self.login.homeserver.clone();
            Task::perform(
                async move {
                    matrix
                        .login_oidc(&homeserver)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::OidcLoginStarted(res)),
            )
        } else {
            Task::none()
        }
    }

    pub fn handle_oidc_login_started(
        &mut self,
        res: Result<Url, String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok(url) => {
                tracing::info!("Opening URL: {}", redact_url(&url));
                if let Err(e) = open::that(url.as_str()) {
                    tracing::error!("Failed to open browser: {e}");
                    self.login.auth_flow = AuthFlow::Idle;
                    self.set_error(
                        crate::fl!(
                            "error-failed-open-browser",
                            error = e.to_string(),
                            url = url.as_str()
                        )
                        .to_string(),
                    );
                }
            }
            Err(e) => {
                self.login.auth_flow = AuthFlow::Idle;
                // Distinguish "OAuth not supported by this homeserver" from
                // other failures so the message can guide the user (e.g. use a
                // password login instead).
                if e == crate::matrix::OIDC_NOT_SUPPORTED_SENTINEL {
                    self.set_error(crate::fl!("error-oidc-not-supported").to_string());
                } else {
                    self.set_error(
                        crate::fl!("error-failed-oidc-login", error = e.to_string()).to_string(),
                    );
                }
            }
        }
        Task::none()
    }

    pub fn handle_oidc_callback(
        &mut self,
        url: Url,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            self.login.auth_flow = AuthFlow::Oidc;
            self.error = None;
            let matrix = matrix.clone();
            Task::perform(
                async move {
                    matrix.complete_oidc_login(url).await?;
                    let user_id = matrix
                        .client()
                        .await
                        .user_id()
                        .map(|u| u.to_string())
                        .ok_or_else(|| anyhow::anyhow!("Failed to get user ID after OIDC login"))?;
                    matrix.start_sync().await?;
                    Ok(user_id)
                },
                |res: Result<String, anyhow::Error>| {
                    Action::from(Message::LoginFinished(res.map_err(matrix::SyncError::from)))
                },
            )
        } else {
            self.pending_oidc_callback = Some(url);
            Task::none()
        }
    }

    /// Open a Matrix permalink (room/alias/user/event/join) handed to us via
    /// argv, the URI scheme, or (later) in-app paste.
    ///
    /// For not-yet-loaded event targets this only scrolls if the event is
    /// already in `timeline_items`; the not-yet-loaded fetch path is Phase 3.
    pub fn handle_logout(&mut self) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            let matrix = matrix.clone();
            return Task::perform(
                async move {
                    let _ = matrix.logout().await;
                },
                |_| Action::from(Message::LogoutFinished),
            );
        }
        Task::none()
    }

    pub fn handle_logout_finished(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.user_id = None;
        self.session_generation = self.session_generation.wrapping_add(1);
        self.sync_status = matrix::SyncStatus::Disconnected;
        self.room_list.clear();
        self.room_index.clear();
        self.filtered_room_list.clear();
        self.other_rooms.clear();
        self.filtered_other_rooms.clear();
        self.room_name_cache.clear();
        self.visited_room_ids.clear();
        self.room_scroll_memory.clear();
        self.pending_room_restore = None;
        self.session_state_save_deadline = None;
        if let Some(path) = &self.session_state_path {
            crate::constellation::session_state::clear_at(path);
        }
        self.call_participants.clear();
        self.list_selection = None;
        self.space_nav_model.clear();
        self.space_nav_fingerprint = None;
        self.selected_room = None;
        self.active_thread_root = None;
        self.pending_event_focus = None;
        self.active_event_focus = None;
        self.highlighted_event = None;
        self.open_tabs.clear();
        self.tab_model.clear();
        self.timeline_items.clear();
        self.threaded_timeline_items.clear();
        self.recompute_timeline_metadata();
        self.login.auth_flow = AuthFlow::Idle;
        self.login.password.clear();
        self.error = None;
        self.selected_space = None;
        self.is_sync_indicator_active = false;
        self.is_loading_more = false;
        self.joined_room_ids.clear();
        self.session_verification_prompt = None;
        self.identity_violations.clear();
        self.pending_oidc_callback = None;
        self.update_title()
    }

    pub fn handle_start_qr_login(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.auth_flow = AuthFlow::Qr {
            step: QrLoginStep::Initiating,
        };
        self.error = None;
        self.login.qr_code_bytes = None;
        self.login.qr_check_code_sender = None;
        self.login.qr_user_code = None;
        self.login.qr_check_code_input.clear();

        let Some(matrix) = self.matrix.clone() else {
            return Task::none();
        };
        let mut hs = self.login.homeserver.trim().to_string();
        if hs.is_empty() {
            hs = "https://matrix.org".to_string();
        }
        if !hs.starts_with("http://") && !hs.starts_with("https://") {
            hs = format!("https://{}", hs);
        }

        // Stream MSC4108 QR-login progress from the background task into the
        // MVU loop. The state machine first awaits `start_qr_login` (which
        // builds the client and spawns the login task), then drains the
        // progress receiver until it closes.
        enum QrStreamState {
            Starting(matrix::MatrixEngine, String),
            Draining(tokio::sync::mpsc::UnboundedReceiver<matrix::QrLoginProgress>),
            Done,
        }

        let stream = cosmic::iced::futures::stream::unfold(
            QrStreamState::Starting(matrix, hs),
            |state| async move {
                match state {
                    QrStreamState::Starting(matrix, hs) => match matrix.start_qr_login(&hs).await {
                        Ok(rx) => Some((None, QrStreamState::Draining(rx))),
                        Err(e) => Some((
                            Some(matrix::QrLoginProgress::Finished(Err(e.to_string()))),
                            QrStreamState::Done,
                        )),
                    },
                    QrStreamState::Draining(mut rx) => match rx.recv().await {
                        Some(progress) => Some((Some(progress), QrStreamState::Draining(rx))),
                        None => Some((None, QrStreamState::Done)),
                    },
                    QrStreamState::Done => None,
                }
            },
        )
        .filter_map(|opt| async move { opt });

        Task::run(stream, |progress| {
            Action::from(Message::QrLoginProgress(progress))
        })
    }

    pub fn handle_cancel_qr_login(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.auth_flow = AuthFlow::Idle;
        self.login.qr_code_bytes = None;
        self.login.qr_check_code_sender = None;
        self.login.qr_user_code = None;
        self.login.qr_check_code_input.clear();

        if let Some(matrix) = self.matrix.clone() {
            Task::perform(async move { matrix.cancel_qr_login().await }, |_| {
                Action::from(Message::NoOp)
            })
        } else {
            Task::none()
        }
    }

    pub fn handle_cancel_oidc_login(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.login.auth_flow = AuthFlow::Idle;
        self.pending_oidc_callback = None;
        if let Some(matrix) = self.matrix.clone() {
            Task::perform(async move { matrix.cancel_oidc_login().await }, |_| {
                Action::from(Message::NoOp)
            })
        } else {
            Task::none()
        }
    }

    pub fn handle_qr_login_progress(
        &mut self,
        progress: matrix::QrLoginProgress,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        use matrix::QrLoginProgress as P;
        match progress {
            P::QrReady(bytes) => {
                self.login.qr_code_bytes = Some(bytes);
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::ShowingQr,
                };
                Task::none()
            }
            P::QrScanned(sender) => {
                self.login.qr_check_code_sender = Some(sender);
                self.login.qr_check_code_input.clear();
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::AwaitingCheckCode,
                };
                Task::none()
            }
            P::WaitingForToken { user_code } => {
                self.login.qr_user_code = Some(user_code);
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::Authenticating,
                };
                Task::none()
            }
            P::SyncingSecrets => {
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::SyncingSecrets,
                };
                Task::none()
            }
            P::Finished(res) => {
                self.login.qr_code_bytes = None;
                self.login.qr_check_code_sender = None;
                self.login.qr_user_code = None;
                self.login.qr_check_code_input.clear();
                match res {
                    Ok(user_id) => {
                        self.login.auth_flow = AuthFlow::Qr {
                            step: QrLoginStep::Success,
                        };
                        // Sliding sync already started inside the background
                        // task (after finalize_oauth_login). Route through the
                        // shared login-finished path: sets user_id and resets
                        // auth_flow to Idle.
                        self.handle_login_finished(Ok(user_id))
                    }
                    Err(e) => {
                        self.login.auth_flow = AuthFlow::Qr {
                            step: QrLoginStep::Error,
                        };
                        self.set_error(
                            crate::fl!("error-failed-qr-login", error = e.to_string()).to_string(),
                        );
                        Task::none()
                    }
                }
            }
        }
    }

    pub fn handle_qr_check_code_changed(
        &mut self,
        code: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        // Keep only digits, max two.
        let filtered: String = code
            .chars()
            .filter(|c| c.is_ascii_digit())
            .take(2)
            .collect();
        self.login.qr_check_code_input = filtered;
        Task::none()
    }

    pub fn handle_submit_qr_check_code(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let Some(sender) = self.login.qr_check_code_sender.take() else {
            return Task::none();
        };
        let code_str = std::mem::take(&mut self.login.qr_check_code_input);
        // Parse the two-digit check code; on failure, surface an error and
        // return to the QR-display step so the user can retry.
        let parsed: Result<u8, _> = code_str.parse();
        match parsed {
            Ok(code) => {
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::Authenticating,
                };
                Task::perform(async move { sender.send(code).await }, |res| match res {
                    Ok(()) => Action::from(Message::NoOp),
                    Err(e) => {
                        tracing::warn!("Failed to submit QR check code: {e}");
                        Action::from(Message::NoOp)
                    }
                })
            }
            Err(_) => {
                self.set_error(crate::fl!("login-qr-check-code-invalid").to_string());
                self.login.auth_flow = AuthFlow::Qr {
                    step: QrLoginStep::ShowingQr,
                };
                Task::none()
            }
        }
    }
}
