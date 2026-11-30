//! Live integration smoke tests against the local Docker/Podman Synapse + MAS
//! harness (`dev/login-harness/`).
//!
//! All tests are marked `#[ignore]` so regular offline `cargo test` runs never
//! require Docker or network access. Start the harness and run them with:
//!
//! ```sh
//! ./dev/login-harness/harness.sh up
//! ./dev/login-harness/harness.sh smoke
//! ```

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use constellation::matrix::{MatrixEngine, OIDC_NOT_SUPPORTED_SENTINEL, QrLoginProgress};
use matrix_sdk::authentication::oauth::qrcode::QrCodeData;
use tempfile::tempdir;

fn legacy_hs() -> String {
    std::env::var("CONSTELLATION_LEGACY_HS").unwrap_or_else(|_| "http://localhost:8008".to_string())
}

fn mas_hs() -> String {
    std::env::var("CONSTELLATION_MAS_HS").unwrap_or_else(|_| "http://localhost:8009".to_string())
}

fn test_user() -> String {
    std::env::var("CONSTELLATION_TEST_USER").unwrap_or_else(|_| "alice".to_string())
}

fn test_pass() -> String {
    std::env::var("CONSTELLATION_TEST_PASS").unwrap_or_else(|_| "password123".to_string())
}

#[tokio::test]
#[ignore = "requires running dev/login-harness containers (`./dev/login-harness/harness.sh up`)"]
async fn live_password_login_sync_restore_and_logout() {
    let hs = legacy_hs();
    let user = test_user();
    let pass = test_pass();

    let tmp_dir = tempdir().expect("create tempdir");
    let data_dir = tmp_dir.path().to_path_buf();

    let engine = MatrixEngine::new_for_testing(data_dir.clone(), &hs)
        .await
        .expect("init engine");

    engine
        .login(&hs, &user, &pass)
        .await
        .expect("password login against synapse-legacy must succeed");
    engine
        .start_sync()
        .await
        .expect("synapse-legacy must support native sliding sync");

    let expected_uid = format!("@{user}:legacy.localhost");
    assert_eq!(
        engine.client().await.user_id().map(|u| u.as_str()),
        Some(expected_uid.as_str())
    );
    drop(engine);

    // Restore across restart
    let restarted = MatrixEngine::new_for_testing(data_dir.clone(), &hs)
        .await
        .expect("reopen engine");
    assert!(
        restarted.restore_session().await.unwrap(),
        "password session should restore"
    );
    assert_eq!(
        restarted.client().await.user_id().map(|u| u.as_str()),
        Some(expected_uid.as_str())
    );

    // Logout cleanly
    restarted.logout().await.expect("logout should succeed");
    let post_logout = MatrixEngine::new_for_testing(data_dir, &hs)
        .await
        .expect("reopen engine after logout");
    assert!(!post_logout.restore_session().await.unwrap());
}

#[tokio::test]
#[ignore = "requires running dev/login-harness containers (`./dev/login-harness/harness.sh up`)"]
async fn live_register_new_account_on_legacy_synapse() {
    let hs = legacy_hs();
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let username = format!("testuser_{suffix}");

    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &hs)
        .await
        .expect("init engine");

    engine
        .register(&hs, &username, "password123")
        .await
        .expect("open registration on synapse-legacy must succeed");
    engine
        .start_sync()
        .await
        .expect("registered user must be able to start sliding sync");

    let expected_uid = format!("@{username}:legacy.localhost");
    assert_eq!(
        engine.client().await.user_id().map(|u| u.as_str()),
        Some(expected_uid.as_str())
    );

    engine.logout().await.expect("logout should succeed");
}

#[tokio::test]
#[ignore = "requires running dev/login-harness containers (`./dev/login-harness/harness.sh up`)"]
async fn live_oidc_not_supported_on_legacy_synapse() {
    let hs = legacy_hs();
    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &hs)
        .await
        .expect("init engine");

    let err = engine
        .login_oidc(&hs)
        .await
        .expect_err("legacy Synapse without MAS must report OIDC unsupported");
    assert_eq!(err.to_string(), OIDC_NOT_SUPPORTED_SENTINEL);
}

#[tokio::test]
#[ignore = "requires running dev/login-harness containers (`./dev/login-harness/harness.sh up`)"]
async fn live_oidc_discovery_and_dynamic_registration_against_mas() {
    let hs = mas_hs();
    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &hs)
        .await
        .expect("init engine");

    // Verifies auth_metadata discovery, RFC 7591 dynamic client registration with
    // MAS, and authorization URL construction with Constellation's custom URI scheme.
    let auth_url = engine
        .login_oidc(&hs)
        .await
        .expect("OIDC initiation against synapse-mas + MAS must succeed");

    let query: std::collections::HashMap<String, String> = auth_url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(query.get("response_type").map(String::as_str), Some("code"));
    assert_eq!(
        query.get("redirect_uri").map(String::as_str),
        Some("fi.joonastuomi.constellation:/callback")
    );
    assert!(
        query.get("client_id").is_some_and(|v| !v.is_empty()),
        "MAS must assign a non-empty dynamic client_id"
    );
    assert!(
        query.get("state").is_some_and(|v| !v.is_empty()),
        "authorization URL must include CSRF state"
    );

    engine.cancel_oidc_login().await;
}

#[tokio::test]
#[ignore = "requires running dev/login-harness containers (`./dev/login-harness/harness.sh up`)"]
async fn live_qr_login_rendezvous_creation_against_synapse_mas() {
    let hs = mas_hs();
    let tmp_dir = tempdir().expect("create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &hs)
        .await
        .expect("init engine");

    let mut progress_rx = engine
        .start_qr_login(&hs)
        .await
        .expect("start_qr_login must spawn task");

    let qr_bytes = match tokio::time::timeout(Duration::from_secs(15), progress_rx.recv())
        .await
        .expect("timed out waiting for MSC4108 QrReady from synapse-mas")
        .expect("QR progress stream closed before QrReady")
    {
        QrLoginProgress::QrReady(bytes) => bytes,
        other => panic!("expected QrReady from synapse-mas, got {other:?}"),
    };

    assert!(
        QrCodeData::from_bytes(&qr_bytes).is_ok(),
        "MSC4108 payload from real synapse-mas must parse as QrCodeData"
    );
    assert!(
        qrcode::QrCode::new(&qr_bytes).is_ok(),
        "QR payload must encode for QrCodeWidget"
    );

    engine.cancel_qr_login().await;
}
