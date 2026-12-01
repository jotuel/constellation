//! End-to-end automated integration tests for every Constellation login method:
//! - Legacy password login (`m.login.password`)
//! - Account registration (`/_matrix/client/v3/register`)
//! - OIDC / OAuth 2.0 authorization code flow with dynamic client registration (RFC 7591)
//! - MSC4108 QR code login with ECIES secure channel, device authorization grant, and E2EE secret transfer
//! - Session persistence, restoration across restarts, and logout cleanup
//!
//! All tests run completely offline against in-process `wiremock` / `MatrixMockServer`
//! instances and use `MatrixEngine::new_for_testing` so the host desktop keyring is
//! never touched.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use constellation::matrix::{
    MatrixEngine, OIDC_NOT_SUPPORTED_SENTINEL, QrLoginProgress, SyncError,
};
use futures::StreamExt;
use matrix_sdk::authentication::oauth::qrcode::{GrantLoginProgress, QrCodeData, QrProgress};
use matrix_sdk::test_utils::mocks::MatrixMockServer;
use serde_json::json;
use tempfile::tempdir;
use url::Url;
use wiremock::matchers::{body_partial_json, method, path, path_regex};
use wiremock::{Mock, MockGuard, MockServer, ResponseTemplate};

// ---------------------------------------------------------------------------
// Shared mock helpers
// ---------------------------------------------------------------------------

async fn mount_versions_v11(server: &MatrixMockServer) {
    Mock::given(method("GET"))
        .and(path("/_matrix/client/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "versions": [
                "v1.1", "v1.2", "v1.3", "v1.4", "v1.5", "v1.6",
                "v1.7", "v1.8", "v1.9", "v1.10", "v1.11"
            ],
            "unstable_features": {
                "org.matrix.msc4186": true
            }
        })))
        .mount(server.server())
        .await;
}

async fn mount_versions_without_sliding_sync(server: &MatrixMockServer) {
    Mock::given(method("GET"))
        .and(path("/_matrix/client/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "versions": ["v1.1", "v1.5", "v1.10"],
            "unstable_features": {}
        })))
        .mount(server.server())
        .await;
}

async fn mount_encryption_bootstrap_mocks(server: &MatrixMockServer) {
    server.mock_upload_keys().ok().mount().await;
    server.mock_query_keys().ok().mount().await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/(v3|unstable)/keys/device_signing/upload$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
        .mount(server.server())
        .await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/(v3|unstable)/keys/signatures/upload$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "failures": {}
        })))
        .mount(server.server())
        .await;

    Mock::given(method("GET"))
        .and(path_regex(r"^/_matrix/client/v3/room_keys/version$"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "errcode": "M_NOT_FOUND",
            "error": "No backup found"
        })))
        .mount(server.server())
        .await;
}

async fn mount_sliding_sync_noop(server: &MatrixMockServer) {
    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/unstable/org\.matrix\.simplified_msc3575/sync$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pos": "1",
            "lists": {},
            "rooms": {}
        })))
        .mount(server.server())
        .await;
}

/// Stateful in-process mock of an MSC4108 HTTP rendezvous server.
///
/// Mirrors the wire protocol expected by `matrix-sdk`'s MSC4108 channel:
/// - `POST /_matrix/client/unstable/org.matrix.msc4108/rendezvous` creates the
///   session and returns `{ "url": "<rendezvous_url>" }` with `ETag: 1`.
/// - `PUT /<location>` stores the encrypted payload and bumps `ETag`.
/// - `GET /<location>` returns `200` when the peer's `If-None-Match` matches
///   the latest written `ETag` (or is absent), and `304 Not Modified` while
///   waiting for the next message.
struct MockRendezvousServer {
    _post_guard: MockGuard,
    _put_guard: MockGuard,
    _get_guard: MockGuard,
}

impl MockRendezvousServer {
    async fn mount(server: &MockServer, location: &str, expiration: Duration) -> Self {
        let content: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        let created: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
        let etag = Arc::new(AtomicU8::new(0));

        let homeserver_url = Url::parse(&server.uri()).expect("valid mock server URI");
        let rendezvous_url = homeserver_url.join(location).expect("valid rendezvous URL");
        let location_path = format!("/{location}");

        let post_guard = server
            .register_as_scoped(
                Mock::given(method("POST"))
                    .and(path(
                        "/_matrix/client/unstable/org.matrix.msc4108/rendezvous",
                    ))
                    .respond_with({
                        let created = created.clone();
                        let rendezvous_url = rendezvous_url.clone();
                        move |_: &wiremock::Request| {
                            *created.lock().unwrap() = Some(Instant::now());
                            ResponseTemplate::new(200)
                                .append_header("X-Max-Bytes", "10240")
                                .append_header("ETag", "1")
                                .append_header("Expires", "Wed, 07 Sep 2022 14:28:51 GMT")
                                .append_header("Last-Modified", "Wed, 07 Sep 2022 14:27:51 GMT")
                                .set_body_json(json!({
                                    "url": rendezvous_url,
                                }))
                        }
                    }),
            )
            .await;

        let put_guard = server
            .register_as_scoped(
                Mock::given(method("PUT"))
                    .and(path(location_path.clone()))
                    .respond_with({
                        let content = content.clone();
                        let created = created.clone();
                        let etag = etag.clone();

                        move |request: &wiremock::Request| {
                            if created
                                .lock()
                                .unwrap()
                                .is_some_and(|t| t.elapsed() > expiration)
                            {
                                return ResponseTemplate::new(404).set_body_json(json!({
                                    "errcode": "M_NOT_FOUND",
                                    "error": "This rendezvous session does not exist.",
                                }));
                            }

                            *content.lock().unwrap() =
                                Some(String::from_utf8(request.body.clone()).unwrap());
                            let current_etag = etag.fetch_add(1, Ordering::SeqCst);

                            ResponseTemplate::new(200)
                                .append_header("ETag", (current_etag + 2).to_string())
                                .append_header("Expires", "Wed, 07 Sep 2022 14:28:51 GMT")
                                .append_header("Last-Modified", "Wed, 07 Sep 2022 14:27:51 GMT")
                        }
                    }),
            )
            .await;

        let get_guard = server
            .register_as_scoped(
                Mock::given(method("GET"))
                    .and(path(location_path))
                    .respond_with({
                        let content = content.clone();
                        let created = created.clone();
                        let etag = etag.clone();

                        move |request: &wiremock::Request| {
                            if created
                                .lock()
                                .unwrap()
                                .is_some_and(|t| t.elapsed() > expiration)
                            {
                                return ResponseTemplate::new(404).set_body_json(json!({
                                    "errcode": "M_NOT_FOUND",
                                    "error": "This rendezvous session does not exist.",
                                }));
                            }

                            let requested_etag = request.headers.get("if-none-match").map(|v| {
                                std::str::from_utf8(v.as_bytes())
                                    .unwrap()
                                    .parse::<u8>()
                                    .unwrap()
                            });

                            let mut content = content.lock().unwrap();
                            let current_etag = etag.load(Ordering::SeqCst);

                            if requested_etag == Some(current_etag) || requested_etag.is_none() {
                                let body = content.take().unwrap_or_default();
                                ResponseTemplate::new(200)
                                    .append_header("ETag", current_etag.to_string())
                                    .append_header("Expires", "Wed, 07 Sep 2022 14:28:51 GMT")
                                    .append_header("Last-Modified", "Wed, 07 Sep 2022 14:27:51 GMT")
                                    .set_body_string(body)
                            } else {
                                let reply_etag = requested_etag.unwrap_or_default();
                                ResponseTemplate::new(304)
                                    .append_header("ETag", reply_etag.to_string())
                                    .append_header("Expires", "Wed, 07 Sep 2022 14:28:51 GMT")
                                    .append_header("Last-Modified", "Wed, 07 Sep 2022 14:27:51 GMT")
                            }
                        }
                    }),
            )
            .await;

        Self {
            _post_guard: post_guard,
            _put_guard: put_guard,
            _get_guard: get_guard,
        }
    }
}

// ---------------------------------------------------------------------------
// 1. Password Login
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_password_login_restore_and_logout_roundtrip() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    mount_sliding_sync_noop(&server).await;

    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .and(body_partial_json(json!({
            "type": "m.login.password",
            "identifier": {
                "type": "m.id.user",
                "user": "alice"
            },
            "password": "correct-horse-battery-staple",
            "initial_device_display_name": "Constellation Matrix Client"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@alice:localhost",
            "access_token": "pw_access_token_123",
            "refresh_token": "pw_refresh_token_456",
            "device_id": "PWDEV01",
            "expires_in_ms": 600_000
        })))
        .expect(1)
        .mount(server.server())
        .await;

    let logout_guard = server
        .server()
        .register_as_scoped(
            Mock::given(method("POST"))
                .and(path("/_matrix/client/v3/logout"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
                .expect(1),
        )
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let data_dir = tmp_dir.path().to_path_buf();

    // 1. Login with username + password.
    let engine = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init engine");
    engine
        .login(&server.uri(), "alice", "correct-horse-battery-staple")
        .await
        .expect("password login should succeed");

    let client = engine.client().await;
    assert_eq!(
        client.user_id().map(|u| u.as_str()),
        Some("@alice:localhost")
    );
    assert_eq!(client.device_id().map(|d| d.as_str()), Some("PWDEV01"));
    assert!(client.matrix_auth().session().is_some());
    assert!(client.oauth().full_session().is_none());

    engine
        .start_sync()
        .await
        .expect("start_sync should succeed with v1.11");
    drop(engine);

    // 2. Simulate app restart: fresh MatrixEngine on the same data_dir restores session.
    let restarted = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init restarted engine");
    assert!(
        restarted
            .restore_session()
            .await
            .expect("restore_session should not error"),
        "saved password session must restore"
    );
    let restored_client = restarted.client().await;
    assert_eq!(
        restored_client.user_id().map(|u| u.as_str()),
        Some("@alice:localhost")
    );
    assert_eq!(
        restored_client.device_id().map(|d| d.as_str()),
        Some("PWDEV01")
    );

    // 3. Logout clears keyring entry, calls server /logout, and removes matrix-store.
    restarted.logout().await.expect("logout should succeed");
    drop(logout_guard);
    assert!(
        !data_dir.join("matrix-store").exists(),
        "logout must delete local matrix-store"
    );

    // 4. Subsequent restart has no session to restore.
    let after_logout = MatrixEngine::new_for_testing(data_dir, &server.uri())
        .await
        .expect("init post-logout engine");
    assert!(
        !after_logout
            .restore_session()
            .await
            .expect("restore after logout should return Ok(false)"),
        "no session should remain after logout"
    );
}

#[tokio::test]
async fn test_password_login_invalid_credentials_fails_without_saving_session() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;

    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({
            "errcode": "M_FORBIDDEN",
            "error": "Invalid username or password"
        })))
        .expect(1)
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let err = engine
        .login(&server.uri(), "alice", "wrong-password")
        .await
        .expect_err("invalid credentials must fail");
    assert!(
        format!("{err:#}").contains("Invalid username or password")
            || format!("{err:#}").contains("M_FORBIDDEN")
            || format!("{err:#}").contains("Failed to login"),
        "unexpected error: {err:#}"
    );
    assert!(
        !engine.restore_session().await.unwrap(),
        "failed login must not persist a session"
    );
}

#[tokio::test]
async fn test_password_login_reports_missing_sliding_sync_support() {
    let server = MatrixMockServer::new().await;
    mount_versions_without_sliding_sync(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;

    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@legacy:localhost",
            "access_token": "legacy_token",
            "device_id": "LEGACYDEV"
        })))
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    engine
        .login(&server.uri(), "legacy", "password")
        .await
        .expect("login itself succeeds");

    let sync_err = engine
        .start_sync()
        .await
        .expect_err("homeserver without v1.11 / MSC4186 must fail start_sync");
    assert!(
        matches!(sync_err, SyncError::MissingSlidingSyncSupport),
        "expected MissingSlidingSyncSupport, got: {sync_err:?}"
    );
}

// ---------------------------------------------------------------------------
// 2. Account Registration
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_register_account_and_restore_session() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    mount_sliding_sync_noop(&server).await;

    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .and(body_partial_json(json!({
            "username": "newbie",
            "password": "super-secret-password",
            "initial_device_display_name": "Constellation Matrix Client"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@newbie:localhost",
            "access_token": "reg_access_token",
            "device_id": "REGDEV01"
        })))
        .expect(1)
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let data_dir = tmp_dir.path().to_path_buf();

    let engine = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init engine");
    engine
        .register(&server.uri(), "newbie", "super-secret-password")
        .await
        .expect("registration should succeed");

    let client = engine.client().await;
    assert_eq!(
        client.user_id().map(|u| u.as_str()),
        Some("@newbie:localhost")
    );
    assert_eq!(client.device_id().map(|d| d.as_str()), Some("REGDEV01"));
    engine
        .start_sync()
        .await
        .expect("start_sync should succeed");
    drop(engine);

    // Reopen and verify registered session restores cleanly.
    let restarted = MatrixEngine::new_for_testing(data_dir, &server.uri())
        .await
        .expect("init restarted engine");
    assert!(restarted.restore_session().await.unwrap());
    assert_eq!(
        restarted.client().await.user_id().map(|u| u.as_str()),
        Some("@newbie:localhost")
    );
}

#[tokio::test]
async fn test_register_username_in_use_fails() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;

    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "errcode": "M_USER_IN_USE",
            "error": "User ID already taken."
        })))
        .expect(1)
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let err = engine
        .register(&server.uri(), "alice", "password123")
        .await
        .expect_err("duplicate username must fail");
    assert!(
        format!("{err:#}").contains("User ID already taken")
            || format!("{err:#}").contains("Failed to register"),
        "unexpected error: {err:#}"
    );
    assert!(!engine.restore_session().await.unwrap());
}

#[tokio::test]
async fn test_register_account_completes_uiaa_dummy_flow() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    mount_sliding_sync_noop(&server).await;

    // Step 1: First /v3/register without `auth` receives 401 UIAA offering m.login.dummy.
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "flows": [{ "stages": ["m.login.dummy"] }],
            "params": {},
            "session": "uiaa_sess_123"
        })))
        .up_to_n_times(1)
        .expect(1)
        .mount(server.server())
        .await;

    // Step 2: Retry with `auth: { type: "m.login.dummy", session: "uiaa_sess_123" }` succeeds.
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/register"))
        .and(body_partial_json(json!({
            "username": "uiaa_user",
            "password": "password123",
            "auth": {
                "type": "m.login.dummy",
                "session": "uiaa_sess_123"
            }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "user_id": "@uiaa_user:localhost",
            "access_token": "uiaa_reg_token",
            "device_id": "UIAADEV01"
        })))
        .expect(1)
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    engine
        .register(&server.uri(), "uiaa_user", "password123")
        .await
        .expect("registration must complete UIAA m.login.dummy handshake");

    assert_eq!(
        engine.client().await.user_id().map(|u| u.as_str()),
        Some("@uiaa_user:localhost")
    );
}

// ---------------------------------------------------------------------------
// 3. OIDC / OAuth 2.0 Login
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_oidc_login_full_flow_restore_and_logout() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    mount_sliding_sync_noop(&server).await;
    server.mock_who_am_i().ok().mount().await;

    let oauth = server.oauth();
    oauth.mock_server_metadata().ok().mount().await;
    oauth.mock_registration().ok().expect(1).mount().await;
    oauth.mock_token().ok().expect(1).mount().await;
    // Legacy Matrix /v3/logout must NOT be called for an OAuth 2.0 session.
    let legacy_logout_guard = server
        .server()
        .register_as_scoped(
            Mock::given(method("POST"))
                .and(path("/_matrix/client/v3/logout"))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({})))
                .expect(0),
        )
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let data_dir = tmp_dir.path().to_path_buf();

    let engine = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init engine");

    // 1. Initiate OIDC login (performs auth_metadata discovery + RFC 7591 registration).
    let auth_url = engine
        .login_oidc(&server.uri())
        .await
        .expect("login_oidc should return authorization URL");
    assert_eq!(auth_url.path(), "/oauth2/authorize");

    let query: std::collections::HashMap<String, String> = auth_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(
        query.get("client_id").map(String::as_str),
        Some("test_client_id")
    );
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some("fi.joonastuomi.constellation:/callback")
    );
    assert_eq!(
        query.get("code_challenge_method").map(String::as_str),
        Some("S256")
    );
    let state = query
        .get("state")
        .expect("authorization URL must include CSRF state");

    // 2. Simulate the desktop custom URI scheme callback from the browser.
    let callback_str =
        format!("fi.joonastuomi.constellation:/callback?code=mock_auth_code_99&state={state}");
    assert!(
        constellation::is_launch_uri(&callback_str),
        "OIDC callback must be accepted as a launch URI"
    );
    let callback_url = Url::parse(&callback_str).expect("valid callback URI");

    engine
        .complete_oidc_login(callback_url)
        .await
        .expect("complete_oidc_login should exchange code for tokens");

    let client = engine.client().await;
    assert_eq!(
        client.user_id().map(|u| u.as_str()),
        Some("@alice:server.name")
    );
    assert!(client.oauth().user_session().is_some());
    assert_eq!(
        client.oauth().client_id().map(|id| id.as_str()),
        Some("test_client_id")
    );
    engine
        .start_sync()
        .await
        .expect("start_sync should succeed");
    drop(engine);

    // 3. Restart and verify OIDC session restores with the dynamically registered client_id.
    let restarted = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init restarted engine");
    assert!(
        restarted.restore_session().await.unwrap(),
        "saved OIDC session must restore"
    );
    let restored_client = restarted.client().await;
    assert_eq!(
        restored_client.user_id().map(|u| u.as_str()),
        Some("@alice:server.name")
    );
    assert_eq!(
        restored_client.oauth().client_id().map(|id| id.as_str()),
        Some("test_client_id")
    );

    // 4. Logout takes the OAuth branch (does not hit legacy /v3/logout) and wipes local state.
    restarted
        .logout()
        .await
        .expect("OIDC logout should succeed");
    drop(legacy_logout_guard);
    assert!(!data_dir.join("matrix-store").exists());

    let after_logout = MatrixEngine::new_for_testing(data_dir, &server.uri())
        .await
        .expect("init post-logout engine");
    assert!(!after_logout.restore_session().await.unwrap());
}

#[tokio::test]
async fn test_oidc_login_unsupported_homeserver_returns_sentinel() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;

    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/client/(v1|unstable/org\.matrix\.msc2965)/auth_metadata$",
        ))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "errcode": "M_UNRECOGNIZED",
            "error": "Unrecognized request"
        })))
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let err = engine
        .login_oidc(&server.uri())
        .await
        .expect_err("server without OAuth metadata must fail");
    assert_eq!(
        err.to_string(),
        OIDC_NOT_SUPPORTED_SENTINEL,
        "UI relies on OIDC_NOT_SUPPORTED_SENTINEL to show targeted guidance"
    );
}

#[tokio::test]
async fn test_oidc_login_access_denied_and_state_mismatch_callbacks() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;
    server.oauth().mock_server_metadata().ok().mount().await;
    server.oauth().mock_registration().ok().mount().await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    // Case A: User denies consent in browser (`error=access_denied`).
    let auth_url = engine.login_oidc(&server.uri()).await.unwrap();
    let state = auth_url
        .query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
        .unwrap();
    let denied_cb = Url::parse(&format!(
        "fi.joonastuomi.constellation:/callback?error=access_denied&state={state}"
    ))
    .unwrap();
    assert!(
        engine.complete_oidc_login(denied_cb).await.is_err(),
        "access_denied callback must fail"
    );

    // Case B: CSRF state mismatch must be rejected.
    let _auth_url = engine.login_oidc(&server.uri()).await.unwrap();
    let tampered_cb =
        Url::parse("fi.joonastuomi.constellation:/callback?code=abc&state=wrong_state").unwrap();
    assert!(
        engine.complete_oidc_login(tampered_cb).await.is_err(),
        "mismatched CSRF state must be rejected"
    );

    // Case C: Cancelling discards the in-progress client cleanly.
    let _auth_url = engine.login_oidc(&server.uri()).await.unwrap();
    engine.cancel_oidc_login().await;
    let late_cb =
        Url::parse("fi.joonastuomi.constellation:/callback?code=abc&state=anything").unwrap();
    let err = engine.complete_oidc_login(late_cb).await.unwrap_err();
    assert_eq!(err.to_string(), "No OIDC login in progress");
}

// ---------------------------------------------------------------------------
// 4. QR Code Login (MSC4108)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_qr_login_msc4108_full_handshake_and_restore() {
    let server = MatrixMockServer::new().await;
    let _rendezvous =
        MockRendezvousServer::mount(server.server(), "qrtest12345", Duration::from_secs(60)).await;

    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    mount_sliding_sync_noop(&server).await;
    server.mock_who_am_i().ok().mount().await;

    // Track whether the OAuth token endpoint has been hit yet:
    // - Before token issuance, Alice checks GET /v3/devices/{id} expecting 404 (not in use).
    // - After token issuance, Alice checks GET /v3/devices/{id} expecting 200 (device created).
    let token_issued = Arc::new(AtomicBool::new(false));
    let token_issued_for_token = token_issued.clone();
    let token_issued_for_devices = token_issued.clone();

    let oauth = server.oauth();
    oauth.mock_server_metadata().ok().mount().await;
    oauth.mock_registration().ok().mount().await;
    oauth.mock_device_authorization().ok().mount().await;

    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(move |_: &wiremock::Request| {
            token_issued_for_token.store(true, Ordering::SeqCst);
            ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "1234",
                "expires_in": 300,
                "refresh_token": "ZYXWV",
                "token_type": "Bearer"
            }))
        })
        .mount(server.server())
        .await;

    Mock::given(method("GET"))
        .and(path_regex(r"^/_matrix/client/v3/devices/[^/]+$"))
        .respond_with(move |request: &wiremock::Request| {
            if token_issued_for_devices.load(Ordering::SeqCst) {
                let device_id = request
                    .url
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .unwrap_or("QRDEV");
                ResponseTemplate::new(200).set_body_json(json!({
                    "device_id": device_id,
                    "display_name": "Constellation"
                }))
            } else {
                ResponseTemplate::new(404).set_body_json(json!({
                    "errcode": "M_NOT_FOUND",
                    "error": "Device not found"
                }))
            }
        })
        .mount(server.server())
        .await;

    // Existing logged-in device ("Alice") that will scan Constellation's QR code.
    let alice = server.client_builder().logged_in_with_oauth().build().await;
    alice
        .encryption()
        .bootstrap_cross_signing(None)
        .await
        .expect("Alice must bootstrap cross-signing to export secrets bundle");

    let tmp_dir = tempdir().expect("create tempdir");
    let data_dir = tmp_dir.path().to_path_buf();
    let engine = MatrixEngine::new_for_testing(data_dir.clone(), &server.uri())
        .await
        .expect("init engine");

    let mut progress_rx = engine
        .start_qr_login(&server.uri())
        .await
        .expect("start_qr_login should spawn task");

    // Step 1: Receive QR code bytes from Constellation.
    let qr_bytes = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .expect("timed out waiting for QrReady")
        .expect("channel closed before QrReady")
    {
        QrLoginProgress::QrReady(bytes) => bytes,
        other => panic!("expected QrReady first, got {other:?}"),
    };

    // Ensure the raw MSC4108 payload decodes cleanly AND encodes into a renderable QR matrix.
    let qr_data =
        QrCodeData::from_bytes(&qr_bytes).expect("QR bytes must be valid MSC4108 QrCodeData");
    assert!(
        qrcode::QrCode::new(&qr_bytes).is_ok(),
        "QrCodeWidget must be able to render the QR bytes"
    );

    // Step 2: Spawn Alice scanning the QR code and approving the device authorization.
    let (check_code_tx, check_code_rx) = tokio::sync::oneshot::channel::<u8>();
    let alice_handle = tokio::spawn(async move {
        let oauth = alice.oauth();
        let grant = oauth.grant_login_with_qr_code().scan(&qr_data);
        let mut updates = grant.subscribe_to_progress();

        let mut check_code_tx = Some(check_code_tx);
        let grant_fut = async move { grant.await };
        let updates_fut = async {
            while let Some(update) = updates.next().await {
                match update {
                    GrantLoginProgress::EstablishingSecureChannel(QrProgress { check_code }) => {
                        if let Some(tx) = check_code_tx.take() {
                            let _ = tx.send(check_code);
                        }
                    }
                    GrantLoginProgress::WaitingForAuth {
                        verification_uri,
                        continuation_sender,
                    } => {
                        assert!(
                            verification_uri.path().contains("link"),
                            "expected device auth verification_uri, got {verification_uri}"
                        );
                        continuation_sender
                            .confirm()
                            .await
                            .expect("confirming device auth must succeed");
                    }
                    GrantLoginProgress::Done => break,
                    _ => {}
                }
            }
        };

        let (res, ()) = tokio::join!(grant_fut, updates_fut);
        res.expect("Alice QR grant should succeed");
    });

    // Step 3: Receive QrScanned and feed Alice's 2-digit check code into Constellation.
    let check_code_sender = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .expect("timed out waiting for QrScanned")
        .expect("channel closed before QrScanned")
    {
        QrLoginProgress::QrScanned(sender) => sender,
        other => panic!("expected QrScanned after Alice scanned QR, got {other:?}"),
    };

    let check_code = tokio::time::timeout(Duration::from_secs(10), check_code_rx)
        .await
        .expect("timed out waiting for Alice's check code")
        .expect("Alice dropped check_code sender");
    check_code_sender
        .send(check_code)
        .await
        .expect("sending check code to Constellation must succeed");

    // Step 4: Drain remaining progress events until Finished(Ok(user_id)).
    let mut saw_waiting_for_token = false;
    let mut saw_syncing_secrets = false;
    let logged_in_user = loop {
        let event = tokio::time::timeout(Duration::from_secs(15), progress_rx.recv())
            .await
            .expect("timed out waiting for QR login progress")
            .expect("QR progress stream closed before Finished");
        match event {
            QrLoginProgress::WaitingForToken { user_code } => {
                assert!(!user_code.is_empty(), "user_code should be populated");
                saw_waiting_for_token = true;
            }
            QrLoginProgress::SyncingSecrets => {
                saw_syncing_secrets = true;
            }
            QrLoginProgress::Finished(Ok(uid)) => break uid,
            QrLoginProgress::Finished(Err(e)) => panic!("QR login failed unexpectedly: {e}"),
            other => panic!("unexpected QR login progress event: {other:?}"),
        }
    };

    alice_handle
        .await
        .expect("Alice task must complete without panicking");

    assert!(saw_waiting_for_token, "expected WaitingForToken progress");
    assert!(saw_syncing_secrets, "expected SyncingSecrets progress");
    assert_eq!(logged_in_user, "@alice:server.name");

    let client = engine.client().await;
    assert_eq!(
        client.user_id().map(|u| u.as_str()),
        Some("@alice:server.name")
    );
    assert!(
        client
            .encryption()
            .cross_signing_status()
            .await
            .expect("cross-signing status")
            .is_complete(),
        "E2EE cross-signing keys must have been imported from Alice's secrets bundle"
    );
    drop(engine);

    // Step 5: Verify QR-logged-in OAuth session restores across restart.
    let restarted = MatrixEngine::new_for_testing(data_dir, &server.uri())
        .await
        .expect("init restarted engine");
    assert!(restarted.restore_session().await.unwrap());
    assert_eq!(
        restarted.client().await.user_id().map(|u| u.as_str()),
        Some("@alice:server.name")
    );
    assert_eq!(
        restarted
            .client()
            .await
            .oauth()
            .client_id()
            .map(|id| id.as_str()),
        Some("test_client_id")
    );
}

#[tokio::test]
async fn test_qr_login_wrong_check_code_fails() {
    let server = MatrixMockServer::new().await;
    let _rendezvous =
        MockRendezvousServer::mount(server.server(), "qrbadcode99", Duration::from_secs(60)).await;

    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;

    let alice = server.client_builder().logged_in_with_oauth().build().await;
    alice
        .encryption()
        .bootstrap_cross_signing(None)
        .await
        .unwrap();

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let mut progress_rx = engine.start_qr_login(&server.uri()).await.unwrap();

    let qr_bytes = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .unwrap()
        .unwrap()
    {
        QrLoginProgress::QrReady(bytes) => bytes,
        other => panic!("expected QrReady, got {other:?}"),
    };
    let qr_data = QrCodeData::from_bytes(&qr_bytes).unwrap();

    let (check_code_tx, check_code_rx) = tokio::sync::oneshot::channel::<u8>();
    let _alice_handle = tokio::spawn(async move {
        let oauth = alice.oauth();
        let grant = oauth.grant_login_with_qr_code().scan(&qr_data);
        let mut updates = grant.subscribe_to_progress();
        let mut check_code_tx = Some(check_code_tx);
        let grant_fut = async move { grant.await };
        let updates_fut = async {
            while let Some(update) = updates.next().await {
                if let GrantLoginProgress::EstablishingSecureChannel(QrProgress { check_code }) =
                    update
                    && let Some(tx) = check_code_tx.take()
                {
                    let _ = tx.send(check_code);
                }
            }
        };
        let _ = tokio::join!(grant_fut, updates_fut);
    });

    let check_code_sender = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .unwrap()
        .unwrap()
    {
        QrLoginProgress::QrScanned(sender) => sender,
        other => panic!("expected QrScanned, got {other:?}"),
    };

    let real_code = tokio::time::timeout(Duration::from_secs(10), check_code_rx)
        .await
        .unwrap()
        .unwrap();
    // Deliberately send a wrong two-digit check code.
    let wrong_code = (real_code + 1) % 100;
    check_code_sender.send(wrong_code).await.unwrap();

    let finished = tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .expect("timed out waiting for Finished(Err)")
        .expect("channel closed unexpectedly");
    assert!(
        matches!(finished, QrLoginProgress::Finished(Err(_))),
        "wrong check code must terminate QR login with an error, got {finished:?}"
    );
}

#[tokio::test]
async fn test_qr_login_rendezvous_unsupported_reports_error() {
    let server = MatrixMockServer::new().await;
    mount_versions_v11(&server).await;

    Mock::given(method("POST"))
        .and(path(
            "/_matrix/client/unstable/org.matrix.msc4108/rendezvous",
        ))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "errcode": "M_UNRECOGNIZED",
            "error": "Rendezvous not supported"
        })))
        .mount(server.server())
        .await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let mut progress_rx = engine.start_qr_login(&server.uri()).await.unwrap();
    let event = tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .expect("timed out waiting for QR error")
        .expect("channel closed before error");
    assert!(
        matches!(event, QrLoginProgress::Finished(Err(_))),
        "unsupported rendezvous endpoint must yield Finished(Err), got {event:?}"
    );
}

#[tokio::test]
async fn test_qr_login_cancel_aborts_task_cleanly() {
    let server = MatrixMockServer::new().await;
    let _rendezvous =
        MockRendezvousServer::mount(server.server(), "qrcancel123", Duration::from_secs(60)).await;
    mount_versions_v11(&server).await;

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let mut progress_rx = engine.start_qr_login(&server.uri()).await.unwrap();

    // Wait until QR code is displayed, then cancel before anyone scans it.
    let first = tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(first, QrLoginProgress::QrReady(_)));

    engine.cancel_qr_login().await;

    // Aborting the background task drops the senders and closes the stream promptly.
    let next = tokio::time::timeout(Duration::from_secs(5), progress_rx.recv())
        .await
        .expect("cancelling QR login must close progress stream without hanging");
    assert!(
        next.is_none(),
        "expected stream closure after cancel, got {next:?}"
    );
}

#[tokio::test]
async fn test_qr_login_oauth_access_denied_fails() {
    let server = MatrixMockServer::new().await;
    let _rendezvous =
        MockRendezvousServer::mount(server.server(), "qrdenied123", Duration::from_secs(60)).await;

    mount_versions_v11(&server).await;
    mount_encryption_bootstrap_mocks(&server).await;
    server.mock_who_am_i().ok().mount().await;

    let oauth = server.oauth();
    oauth.mock_server_metadata().ok().mount().await;
    oauth.mock_registration().ok().mount().await;
    oauth.mock_device_authorization().ok().mount().await;
    oauth.mock_token().access_denied().mount().await;

    Mock::given(method("GET"))
        .and(path_regex(r"^/_matrix/client/v3/devices/[^/]+$"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "errcode": "M_NOT_FOUND",
            "error": "Device not found"
        })))
        .mount(server.server())
        .await;

    let alice = server.client_builder().logged_in_with_oauth().build().await;
    alice
        .encryption()
        .bootstrap_cross_signing(None)
        .await
        .unwrap();

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &server.uri())
        .await
        .expect("init engine");

    let mut progress_rx = engine.start_qr_login(&server.uri()).await.unwrap();
    let qr_bytes = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .unwrap()
        .unwrap()
    {
        QrLoginProgress::QrReady(bytes) => bytes,
        other => panic!("expected QrReady, got {other:?}"),
    };
    let qr_data = QrCodeData::from_bytes(&qr_bytes).unwrap();

    let (check_code_tx, check_code_rx) = tokio::sync::oneshot::channel::<u8>();
    let _alice_handle = tokio::spawn(async move {
        let oauth = alice.oauth();
        let grant = oauth.grant_login_with_qr_code().scan(&qr_data);
        let mut updates = grant.subscribe_to_progress();
        let mut check_code_tx = Some(check_code_tx);
        let grant_fut = async move { grant.await };
        let updates_fut = async {
            while let Some(update) = updates.next().await {
                match update {
                    GrantLoginProgress::EstablishingSecureChannel(QrProgress { check_code }) => {
                        if let Some(tx) = check_code_tx.take() {
                            let _ = tx.send(check_code);
                        }
                    }
                    GrantLoginProgress::WaitingForAuth {
                        continuation_sender,
                        ..
                    } => {
                        let _ = continuation_sender.confirm().await;
                    }
                    GrantLoginProgress::Done => break,
                    _ => {}
                }
            }
        };
        let _ = tokio::join!(grant_fut, updates_fut);
    });

    let check_code_sender = match tokio::time::timeout(Duration::from_secs(10), progress_rx.recv())
        .await
        .unwrap()
        .unwrap()
    {
        QrLoginProgress::QrScanned(sender) => sender,
        other => panic!("expected QrScanned, got {other:?}"),
    };
    let code = tokio::time::timeout(Duration::from_secs(10), check_code_rx)
        .await
        .unwrap()
        .unwrap();
    check_code_sender.send(code).await.unwrap();

    // Expect WaitingForToken, then Finished(Err(...)) after OAuth returns access_denied.
    let err_msg = loop {
        let event = tokio::time::timeout(Duration::from_secs(15), progress_rx.recv())
            .await
            .expect("timed out waiting for access_denied error")
            .expect("stream closed before Finished(Err)");
        match event {
            QrLoginProgress::WaitingForToken { .. } => continue,
            QrLoginProgress::Finished(Err(msg)) => break msg,
            other => panic!("unexpected event: {other:?}"),
        }
    };
    assert!(
        !err_msg.is_empty(),
        "OAuth access_denied should surface a non-empty error"
    );
}
