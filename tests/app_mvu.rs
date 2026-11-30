use constellation::constellation::{AuthFlow, Message, QrLoginStep, Tab, app};
use constellation::matrix::{
    MatrixEngine, OIDC_NOT_SUPPORTED_SENTINEL, QrLoginProgress, RoomData, SyncError, SyncStatus,
};
use constellation::settings::config::Config;
use cosmic::{Application, Core};
use tempfile::tempdir;
use url::Url;
use wiremock::MockServer;

#[tokio::test]
async fn test_app_init_and_engine_ready() {
    let mock_server = MockServer::start().await;
    let tmp_dir = tempdir().expect("failed to create tempdir");
    let client = matrix_sdk::test_utils::logged_in_client(Some(mock_server.uri())).await;
    let engine = MatrixEngine::with_client(tmp_dir.path().to_path_buf(), client).await;

    let mut application = app(Core::default(), Config::default());
    assert!(application.matrix().is_none());

    let _task = application.update(Message::EngineReady(Ok(engine)));
    assert!(application.matrix().is_some());
}

#[test]
fn test_app_room_selection_and_tab_lifecycle() {
    let mut application = app(Core::default(), Config::default());

    let room1_id: std::sync::Arc<str> = std::sync::Arc::from("!room1:example.com");
    let room2_id: std::sync::Arc<str> = std::sync::Arc::from("!room2:example.com");

    let room1 = RoomData {
        id: room1_id.clone(),
        name: Some("General".to_string()),
        last_message: None,
        unread_count: 0,
        unread_count_str: None,
        avatar_url: None,
        room_type: None,
        is_space: false,
        parent_space_id: None,
        order: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        suggested: false,
    };

    let room2 = RoomData {
        id: room2_id.clone(),
        name: Some("Random".to_string()),
        last_message: None,
        unread_count: 0,
        unread_count_str: None,
        avatar_url: None,
        room_type: None,
        is_space: false,
        parent_space_id: None,
        order: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        suggested: false,
    };

    application.set_rooms_for_test(vec![room1, room2]);
    assert_eq!(application.room_list().len(), 2);

    // 1. Select a room -> room is selected and room tab is opened
    let _ = application.update(Message::RoomSelected(room1_id.clone()));
    assert_eq!(application.selected_room(), Some(&room1_id));
    assert_eq!(application.open_tabs(), &[Tab::Room(room1_id.clone())]);

    // 2. Select a second room -> tabs grow
    let _ = application.update(Message::RoomSelected(room2_id.clone()));
    assert_eq!(application.selected_room(), Some(&room2_id));
    assert_eq!(
        application.open_tabs(),
        &[Tab::Room(room1_id.clone()), Tab::Room(room2_id.clone())]
    );

    // 3. Close first room tab -> activates adjacent tab
    let _ = application.update(Message::CloseRoom(room1_id));
    assert_eq!(application.open_tabs(), &[Tab::Room(room2_id.clone())]);
    assert_eq!(application.selected_room(), Some(&room2_id));
}

#[test]
fn test_app_search_and_tab_flow() {
    let mut application = app(Core::default(), Config::default());

    // Enter search query
    let _ = application.update(Message::SearchQueryChanged("matrix client".to_string()));
    assert_eq!(application.search_query(), "matrix client");

    // Launch search -> creates search tab
    let _ = application.update(Message::SubmitSearch);
    assert_eq!(
        application.open_tabs(),
        &[Tab::Search {
            room_id: None,
            query: "matrix client".to_string()
        }]
    );

    // Close the search tab
    let search_tab = application.open_tabs()[0].clone();
    let _ = application.update(Message::CloseTab(search_tab));
    assert!(application.open_tabs().is_empty());
}

#[test]
fn test_app_logout_clears_session_state() {
    let mut application = app(Core::default(), Config::default());

    let room_id: std::sync::Arc<str> = std::sync::Arc::from("!room:example.com");
    application.set_rooms_for_test(vec![RoomData {
        id: room_id.clone(),
        name: Some("Room".to_string()),
        last_message: None,
        unread_count: 0,
        unread_count_str: None,
        avatar_url: None,
        room_type: None,
        is_space: false,
        parent_space_id: None,
        order: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        suggested: false,
    }]);
    application.set_selected_room_for_test(Some(room_id));
    application.set_user_id_for_test(Some("@alice:example.com".to_string()));

    assert!(application.user_id().is_some());
    assert!(!application.room_list().is_empty());
    assert!(application.selected_room().is_some());
    assert!(!application.open_tabs().is_empty());

    // Dispatch logout
    let _ = application.update(Message::LogoutFinished);
    assert!(application.user_id().is_none());
    assert!(application.room_list().is_empty());
    assert!(application.selected_room().is_none());
    assert!(application.open_tabs().is_empty());
}

#[tokio::test]
async fn test_app_password_login_mvu_flow() {
    let mock_server = MockServer::start().await;
    let tmp_dir = tempdir().expect("failed to create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &mock_server.uri())
        .await
        .expect("init test engine");

    let mut application = app(Core::default(), Config::default());
    let _ = application.update(Message::EngineReady(Ok(engine)));

    // Fill password login form and submit
    let _ = application.update(Message::LoginHomeserverChanged(mock_server.uri()));
    let _ = application.update(Message::LoginUsernameChanged("alice".to_string()));
    let _ = application.update(Message::LoginPasswordChanged("secret".to_string()));
    let _ = application.update(Message::SubmitLogin);
    assert_eq!(application.auth_flow(), AuthFlow::Password);
    assert!(application.error().is_none());

    // Missing Sliding Sync error sets dedicated SyncStatus
    let _ = application.update(Message::LoginFinished(Err(
        SyncError::MissingSlidingSyncSupport,
    )));
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
    assert_eq!(
        *application.sync_status(),
        SyncStatus::MissingSlidingSyncSupport
    );
    assert!(application.user_id().is_none());

    // Generic error surfaces an error banner
    let _ = application.update(Message::LoginFinished(Err(SyncError::Generic(
        "Invalid password".to_string(),
    ))));
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
    assert!(application.error().is_some());

    // Successful completion clears error and records user_id
    let _ = application.update(Message::LoginFinished(Ok("@alice:example.com".to_string())));
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
    assert_eq!(application.user_id(), Some("@alice:example.com"));
    assert!(application.error().is_none());
}

#[tokio::test]
async fn test_app_register_mvu_flow() {
    let mock_server = MockServer::start().await;
    let tmp_dir = tempdir().expect("failed to create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &mock_server.uri())
        .await
        .expect("init test engine");

    let mut application = app(Core::default(), Config::default());
    let _ = application.update(Message::EngineReady(Ok(engine)));

    assert!(!application.is_registering_mode());
    let _ = application.update(Message::ToggleLoginMode);
    assert!(application.is_registering_mode());

    let _ = application.update(Message::LoginHomeserverChanged(mock_server.uri()));
    let _ = application.update(Message::LoginUsernameChanged("newuser".to_string()));
    let _ = application.update(Message::LoginPasswordChanged("password123".to_string()));
    let _ = application.update(Message::SubmitRegister);
    assert!(application.is_registering());

    // Failed registration resets flag and reports error
    let _ = application.update(Message::RegisterFinished(Err(SyncError::Generic(
        "M_USER_IN_USE".to_string(),
    ))));
    assert!(!application.is_registering());
    assert!(application.error().is_some());
    assert!(application.user_id().is_none());

    // Successful registration logs the user in
    let _ = application.update(Message::RegisterFinished(Ok(
        "@newuser:example.com".to_string()
    )));
    assert!(!application.is_registering());
    assert_eq!(application.user_id(), Some("@newuser:example.com"));
    assert!(application.error().is_none());
}

#[tokio::test]
async fn test_app_oidc_mvu_flow_and_cold_start_callback() {
    let mock_server = MockServer::start().await;
    let tmp_dir = tempdir().expect("failed to create tempdir");
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &mock_server.uri())
        .await
        .expect("init test engine");

    // 1. Cold-start OIDC callback arriving before MatrixEngine is ready is buffered.
    let mut application = app(Core::default(), Config::default());
    let cb = Url::parse("fi.joonastuomi.constellation:/callback?code=abc&state=xyz").unwrap();
    let _ = application.update(Message::OidcCallback(cb.clone()));
    assert_eq!(application.pending_oidc_callback(), Some(&cb));

    // 2. EngineReady drains the buffered callback.
    let _ = application.update(Message::EngineReady(Ok(engine)));
    assert!(application.pending_oidc_callback().is_none());

    // 3. SubmitOidcLogin enters AuthFlow::Oidc.
    let _ = application.update(Message::LoginHomeserverChanged(mock_server.uri()));
    let _ = application.update(Message::SubmitOidcLogin);
    assert_eq!(application.auth_flow(), AuthFlow::Oidc);

    // 4. Unsupported OIDC sentinel resets to Idle with dedicated guidance error.
    let _ = application.update(Message::OidcLoginStarted(Err(
        OIDC_NOT_SUPPORTED_SENTINEL.to_string()
    )));
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
    assert!(application.error().is_some());

    // 5. Cancelling OIDC login resets flow back to Idle.
    let _ = application.update(Message::SubmitOidcLogin);
    assert_eq!(application.auth_flow(), AuthFlow::Oidc);
    let _ = application.update(Message::CancelOidcLogin);
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
}

#[test]
fn test_app_qr_login_mvu_flow() {
    let mut application = app(Core::default(), Config::default());

    let _ = application.update(Message::StartQrLogin);
    assert_eq!(
        application.auth_flow(),
        AuthFlow::Qr {
            step: QrLoginStep::Initiating,
        }
    );

    let _ = application.update(Message::QrLoginProgress(QrLoginProgress::QrReady(vec![
        1, 2, 3,
    ])));
    assert_eq!(
        application.auth_flow(),
        AuthFlow::Qr {
            step: QrLoginStep::ShowingQr,
        }
    );

    // Check-code input filters to max 2 ASCII digits.
    let _ = application.update(Message::QrCheckCodeChanged("a9x2z5".to_string()));
    assert_eq!(application.qr_check_code_input(), "92");

    let _ = application.update(Message::QrLoginProgress(QrLoginProgress::WaitingForToken {
        user_code: "ABCD-1234".to_string(),
    }));
    assert_eq!(
        application.auth_flow(),
        AuthFlow::Qr {
            step: QrLoginStep::Authenticating,
        }
    );

    let _ = application.update(Message::QrLoginProgress(QrLoginProgress::SyncingSecrets));
    assert_eq!(
        application.auth_flow(),
        AuthFlow::Qr {
            step: QrLoginStep::SyncingSecrets,
        }
    );

    let _ = application.update(Message::QrLoginProgress(QrLoginProgress::Finished(Ok(
        "@qruser:example.com".to_string(),
    ))));
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
    assert_eq!(application.user_id(), Some("@qruser:example.com"));

    // Cancelling an active QR flow returns to Idle cleanly.
    let _ = application.update(Message::StartQrLogin);
    let _ = application.update(Message::CancelQrLogin);
    assert_eq!(application.auth_flow(), AuthFlow::Idle);
}
