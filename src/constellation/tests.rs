use super::subscriptions::get_room_data;
use super::*;
use crate::matrix;
use crate::settings;
use cosmic::Application;
use std::collections::HashMap;

fn create_test_app() -> Constellation {
    Constellation {
        core: cosmic::app::Core::default(),
        matrix: None,
        sync_status: matrix::SyncStatus::Disconnected,
        room_list: Vec::new(),
        room_index: std::collections::HashMap::new(),
        filtered_room_list: Vec::new(),
        other_rooms: Vec::new(),
        filtered_other_rooms: Vec::new(),
        selected_room: None,
        open_tabs: Vec::new(),
        active_search: None,
        search_results: std::collections::HashMap::new(),
        tab_model: cosmic::widget::segmented_button::SingleSelectModel::default(),
        pending_link: None,
        pending_oidc_callback: None,
        pending_event_focus: None,
        active_event_focus: None,
        highlighted_event: None,
        open_link_dialog: None,
        pending_alias_op: None,
        timeline_items: eyeball_im::Vector::new(),
        composer_content: cosmic::widget::text_editor::Content::new(),
        composer_preview_events: Vec::new(),
        composer_preview_markdown: Vec::new(),
        composer_preview_links: Vec::new(),
        composer_is_preview: false,
        composer_attachments: Vec::new(),
        user_id: None,
        media_cache: std::collections::HashMap::new(),
        og_cache: std::collections::HashMap::new(),
        #[cfg(feature = "video-player")]
        video_cache: std::collections::HashMap::new(),
        #[cfg(feature = "video-player")]
        loading_videos: std::collections::HashSet::new(),
        creating_room: false,
        creating_space: false,
        new_room_name: String::new(),
        inviting_to_space: false,
        invite_to_space_id: String::new(),
        inviting_to_room: false,
        invite_to_room_id: String::new(),
        session_verification_prompt: None,
        identity_violations: Vec::new(),
        error: None,
        error_autoclose_deadline: None,
        login_homeserver: String::new(),
        login_username: String::new(),
        login_password: String::new(),
        auth_flow: AuthFlow::Idle,
        qr_code_bytes: None,
        qr_check_code_sender: None,
        qr_user_code: None,
        qr_check_code_input: String::new(),
        is_registering_mode: false,
        is_registering: false,
        is_initializing: false,
        session_generation: 0,
        is_sync_indicator_active: false,
        search_query: String::new(),
        is_search_active: false,
        search_suggestions: Vec::new(),
        show_search_suggestions: false,
        public_search_results: Vec::new(),
        is_searching_messages: false,
        search_has_more: false,
        is_searching_more_messages: false,
        message_search_results: Vec::new(),
        search_generation: 0,
        global_message_search_results: Vec::new(),
        is_searching_global_messages: false,
        global_search_scope: matrix::GlobalSearchScope::All,
        is_searching_public: false,
        new_room_is_video: false,
        active_reaction_picker: None,
        joined_room_ids: std::collections::HashSet::new(),
        visited_room_ids: std::collections::HashSet::new(),
        is_first_time_joining: false,
        needs_initial_scroll: false,
        needs_scroll_restoration: false,
        needs_threaded_scroll_restoration: false,
        is_timeline_at_bottom: true,
        is_threaded_timeline_at_bottom: true,
        is_timeline_initialized: false,
        is_threaded_timeline_initialized: false,
        last_content_height: 0.0,
        last_threaded_content_height: 0.0,
        last_viewport_width: 0.0,
        last_viewport_height: 0.0,
        last_threaded_viewport_width: 0.0,
        last_threaded_viewport_height: 0.0,
        needs_layout_scroll_restoration: false,
        needs_threaded_layout_scroll_restoration: false,
        needs_scroll_adjustment: false,
        needs_threaded_scroll_adjustment: false,
        scroll_main: Default::default(),
        scroll_thread: Default::default(),
        room_scroll_memory: HashMap::new(),
        pending_room_restore: None,
        session_state_path: None,
        session_state_save_deadline: None,
        scroll_generation: 0,
        is_room_list_open: true,
        selected_space: None,
        space_nav_model: cosmic::widget::nav_bar::Model::default(),
        space_nav_fingerprint: None,
        space_nav_dirty: false,
        settings_stack: Vec::new(),
        user_settings: settings::user::State::default(),
        room_settings: settings::room::State::default(),
        space_settings: settings::space::State::default(),
        app_settings: settings::app::State::default(),
        active_thread_root: None,
        threaded_timeline_items: eyeball_im::Vector::new(),
        is_loading_more: false,
        replying_to: None,
        editing_item: None,
        call_participants: HashMap::new(),
        last_timeline_offset: Default::default(),
        last_threaded_timeline_offset: Default::default(),
        fullscreen_image: None,
        emoji_search_query: String::new(),
        selected_emoji_group: None,
        is_composer_emoji_picker_active: false,
        emoji_picker_tab: Default::default(),
        room_image_packs: std::collections::HashMap::new(),
        user_image_packs: Vec::new(),
        global_pack_rooms: std::collections::BTreeMap::new(),
        active_custom_emojis: Vec::new(),
        active_stickers: Vec::new(),
        room_name_cache: std::collections::HashMap::new(),
        thread_counts: std::collections::HashMap::new(),
        event_id_to_index: std::collections::HashMap::new(),
        thread_root_to_last_index: std::collections::HashMap::new(),
        show_pinned_panel: false,
        is_loading_pinned: false,
        pinned_events: std::collections::HashSet::new(),
        pinned_events_details: Vec::new(),
        show_members_panel: false,
        room_members: Vec::new(),
        is_loading_members: false,
        show_active_threads_panel: false,
        is_loading_active_threads: false,
        active_threads: Vec::new(),
        thread_unreads: std::collections::HashMap::new(),
        panes: create_main_panes(DEFAULT_SIDEBAR_RATIO),
        keybinds: crate::constellation::keybind::Bindings::defaults(),
        shortcuts: crate::settings::shortcuts::State::default(),
        list_selection: None,
        sidebar_ratio: DEFAULT_SIDEBAR_RATIO,
    }
}

#[test]
fn test_update_filtered_rooms_no_search_no_space() {
    let mut app = create_test_app();
    app.room_list = vec![
        matrix::RoomData {
            id: std::sync::Arc::from("!room1:matrix.org"),
            name: Some("Room 1".to_string()),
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
        },
        matrix::RoomData {
            id: std::sync::Arc::from("!space1:matrix.org"),
            name: Some("Space 1".to_string()),
            last_message: None,
            unread_count: 0,
            unread_count_str: None,
            avatar_url: None,
            room_type: None,
            is_space: true,
            parent_space_id: None,
            order: None,
            join_rule: None,
            allowed_spaces: Vec::new(),
            suggested: false,
        },
    ];

    app.update_filtered_rooms();

    assert_eq!(app.filtered_room_list.len(), 1);
    assert_eq!(
        app.room_list[app.filtered_room_list[0]].id.as_ref(),
        "!room1:matrix.org"
    );
}

#[test]
fn test_update_filtered_rooms_search_by_name() {
    let mut app = create_test_app();
    app.room_list = vec![
        matrix::RoomData {
            id: std::sync::Arc::from("!room1:matrix.org"),
            name: Some("Alpha Room".to_string()),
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
        },
        matrix::RoomData {
            id: std::sync::Arc::from("!room2:matrix.org"),
            name: Some("Beta Room".to_string()),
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
        },
    ];

    app.search_query = "alpha".to_string();
    app.update_filtered_rooms();

    assert_eq!(app.filtered_room_list.len(), 1);
    assert_eq!(
        app.room_list[app.filtered_room_list[0]].id.as_ref(),
        "!room1:matrix.org"
    );
}
#[test]
fn test_update_filtered_rooms_stops_filtering_when_search_tab_active() {
    let mut app = create_test_app();
    app.room_list = vec![
        matrix::RoomData {
            id: std::sync::Arc::from("!room1:matrix.org"),
            name: Some("Alpha Room".to_string()),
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
        },
        matrix::RoomData {
            id: std::sync::Arc::from("!room2:matrix.org"),
            name: Some("Beta Room".to_string()),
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
        },
    ];

    // While search is not launched into a tab, query filters rooms:
    app.search_query = "alpha".to_string();
    app.update_filtered_rooms();
    assert_eq!(app.filtered_room_list.len(), 1);

    // Once search is launched in a tab (active_search is Some), it stops filtering rooms (#507):
    app.active_search = Some(crate::constellation::Tab::Search {
        room_id: None,
        query: "alpha".to_string(),
    });
    app.update_filtered_rooms();
    assert_eq!(app.filtered_room_list.len(), 2);
}

#[test]
fn test_update_filtered_rooms_search_by_id() {
    let mut app = create_test_app();
    app.room_list = vec![
        matrix::RoomData {
            id: std::sync::Arc::from("!room1:matrix.org"),
            name: Some("Alpha Room".to_string()),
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
        },
        matrix::RoomData {
            id: std::sync::Arc::from("!room2:matrix.org"),
            name: Some("Beta Room".to_string()),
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
        },
    ];

    app.search_query = "!ROOM2".to_string();
    app.update_filtered_rooms();

    assert_eq!(app.filtered_room_list.len(), 1);
    assert_eq!(
        app.room_list[app.filtered_room_list[0]].id.as_ref(),
        "!room2:matrix.org"
    );
}

#[test]
fn test_update_filtered_rooms_search_no_match() {
    let mut app = create_test_app();
    app.room_list = vec![matrix::RoomData {
        id: std::sync::Arc::from("!room1:matrix.org"),
        name: Some("Alpha Room".to_string()),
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
    }];

    app.search_query = "gamma".to_string();
    app.update_filtered_rooms();

    assert_eq!(app.filtered_room_list.len(), 0);
}

#[test]
fn test_update_filtered_rooms_with_selected_space_no_matrix() {
    let mut app = create_test_app();
    app.room_list = vec![matrix::RoomData {
        id: std::sync::Arc::from("!room1:matrix.org"),
        name: Some("Alpha Room".to_string()),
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
    }];

    app.selected_space = Some(matrix_sdk::ruma::RoomId::parse("!space1:matrix.org").unwrap());

    app.update_filtered_rooms();

    assert_eq!(app.filtered_room_list.len(), 0);
}

#[tokio::test]
async fn test_update_filtered_rooms_with_selected_space_and_matrix() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let engine = match matrix::MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(_) => return, // Skip if engine fails to init (e.g. no dbus)
    };

    let mut app = create_test_app();
    app.matrix = Some(engine);

    app.room_list = vec![matrix::RoomData {
        id: std::sync::Arc::from("!room1:matrix.org"),
        name: Some("Alpha Room".to_string()),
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
    }];

    app.other_rooms = vec![
        matrix::RoomData {
            id: std::sync::Arc::from("!room2:matrix.org"),
            name: Some("Beta Room".to_string()),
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
        },
        matrix::RoomData {
            id: std::sync::Arc::from("!room3:matrix.org"),
            name: Some("Gamma Room".to_string()),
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
        },
    ];

    // Mark !room2 as already joined
    app.joined_room_ids
        .insert(std::sync::Arc::from("!room2:matrix.org"));

    app.selected_space = Some(matrix_sdk::ruma::RoomId::parse("!space1:matrix.org").unwrap());

    // Test without search query first
    app.update_filtered_rooms();

    // other_rooms should be filtered to remove joined ones, leaving only Gamma Room (!room3)
    assert_eq!(app.other_rooms.len(), 1);
    assert_eq!(app.other_rooms[0].id.as_ref(), "!room3:matrix.org");

    // filtered_other_rooms should contain the index of Gamma Room
    assert_eq!(app.filtered_other_rooms.len(), 1);
    assert_eq!(app.filtered_other_rooms[0], 0); // index 0 in the newly retained `other_rooms` vector

    // Now test with search query
    app.search_query = "beta".to_string(); // Note: room2 was removed, so this should return empty
    app.update_filtered_rooms();
    assert_eq!(app.filtered_other_rooms.len(), 0);

    app.search_query = "gamma".to_string();
    app.update_filtered_rooms();
    assert_eq!(app.filtered_other_rooms.len(), 1);
}

#[tokio::test]
async fn test_get_room_data_not_found() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let engine = match matrix::MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            tracing::info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let room_id = matrix_sdk::ruma::RoomId::parse("!nonexistent:example.com").unwrap();

    let result = get_room_data(&engine, &room_id).await;

    assert!(result.is_none());
}

#[test]
fn test_update_room_joined_error() {
    let mut app = create_test_app();
    let _ = app.update(Message::RoomJoined(
        Err("some connection error".to_string()),
    ));

    assert_eq!(
        app.error,
        Some(crate::fl!("error-failed-join-room", error = "some connection error").to_string())
    );
}

#[test]
fn test_room_name_cache() {
    let mut app = create_test_app();
    let room_id: std::sync::Arc<str> = std::sync::Arc::from("!room1:matrix.org");

    assert_eq!(app.get_room_name(&room_id), None);

    app.room_name_cache
        .insert(room_id.clone(), "Cached Room Name".to_string());
    assert_eq!(app.get_room_name(&room_id), Some("Cached Room Name"));

    app.room_list = vec![matrix::RoomData {
        id: room_id.clone(),
        name: Some("Active Room Name".to_string()),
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
    }];
    app.rebuild_room_index();
    assert_eq!(app.get_room_name(&room_id), Some("Active Room Name"));
}

#[test]
fn test_search_query_changed_does_not_launch_search() {
    let mut app = create_test_app();
    assert_eq!(app.search_generation, 0);

    // Typing a search query should only update search_query and NOT increment search_generation
    let _ = app.update(Message::SearchQueryChanged("hello".to_string()));
    assert_eq!(app.search_query, "hello");
    assert_eq!(app.search_generation, 0);
    assert!(!app.is_searching_public);
    assert!(!app.is_searching_messages);
    assert!(!app.is_searching_global_messages);

    // Typing more should still not launch search
    let _ = app.update(Message::SearchQueryChanged("hello world".to_string()));
    assert_eq!(app.search_query, "hello world");
    assert_eq!(app.search_generation, 0);
    assert!(!app.is_searching_public);
    assert!(!app.is_searching_messages);
    assert!(!app.is_searching_global_messages);

    // Submitting the search launches it and increments generation
    let _ = app.update(Message::SubmitSearch);
    assert_eq!(app.search_generation, 1);
    assert!(app.active_search.is_some());
}

#[test]
fn test_dnd_data_received_uri_list() {
    let mut app = create_test_app();
    let temp_dir = tempfile::tempdir().unwrap();
    let temp_file_path = temp_dir.path().join("dropped_file.txt");
    std::fs::write(&temp_file_path, "test").unwrap();

    let uri = format!("file://{}\r\n", temp_file_path.to_str().unwrap());
    let data = uri.into_bytes();

    let _ = app.update(Message::DndDataReceived("text/uri-list".to_string(), data));

    assert_eq!(app.composer_attachments.len(), 1);
    assert_eq!(app.composer_attachments[0], temp_file_path);
}

fn space_room(id: &str, name: Option<&str>) -> matrix::RoomData {
    matrix::RoomData {
        id: std::sync::Arc::from(id),
        name: name.map(str::to_string),
        last_message: None,
        unread_count: 0,
        unread_count_str: None,
        avatar_url: None,
        room_type: None,
        is_space: true,
        parent_space_id: None,
        order: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        suggested: false,
    }
}

fn nav_space_ids(app: &Constellation) -> Vec<Option<std::sync::Arc<str>>> {
    app.space_nav_model
        .iter()
        .map(|entity| {
            app.space_nav_model
                .data::<std::sync::Arc<str>>(entity)
                .cloned()
        })
        .collect()
}

#[test]
fn test_rebuild_space_nav_model_lists_all_rooms_and_spaces() {
    let mut app = create_test_app();
    app.room_list = vec![
        space_room("!space1:matrix.org", Some("Space One")),
        space_room("!space2:matrix.org", None),
    ];

    app.rebuild_space_nav_model();

    // Position 0 is the "All rooms" pseudo-entry (no room id data); the two
    // joined spaces follow with their ids attached.
    let ids = nav_space_ids(&app);
    assert_eq!(ids.len(), 3);
    assert_eq!(ids[0], None);
    assert_eq!(ids[1].as_deref(), Some("!space1:matrix.org"));
    assert_eq!(ids[2].as_deref(), Some("!space2:matrix.org"));

    let texts: Vec<String> = app
        .space_nav_model
        .iter()
        .map(|e| app.space_nav_model.text(e).unwrap_or("").to_string())
        .collect();
    assert_eq!(texts[1], "Space One");
    assert!(!texts[2].is_empty());
}

#[test]
fn test_rebuild_space_nav_model_skips_invalid_room_ids() {
    let mut app = create_test_app();
    app.room_list = vec![space_room("not-a-valid-room-id", Some("Bad"))];

    app.rebuild_space_nav_model();

    // Only the "All rooms" entry survives.
    assert_eq!(nav_space_ids(&app), vec![None]);
}

#[test]
fn test_rebuild_space_nav_model_ignores_plain_rooms() {
    let mut app = create_test_app();
    app.room_list = vec![matrix::RoomData {
        id: std::sync::Arc::from("!room:matrix.org"),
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
    }];

    app.rebuild_space_nav_model();

    assert_eq!(nav_space_ids(&app), vec![None]);
}

#[test]
fn test_select_space_activates_matching_nav_entry() {
    let mut app = create_test_app();
    app.room_list = vec![space_room("!space1:matrix.org", Some("Space One"))];
    app.rebuild_space_nav_model();

    // Select the space through the same message path the nav bar uses.
    let _ = app.update(Message::SelectSpace(Some(std::sync::Arc::from(
        "!space1:matrix.org",
    ))));

    let active = app.space_nav_model.active();
    let active_id = app
        .space_nav_model
        .data::<std::sync::Arc<str>>(active)
        .cloned();
    assert_eq!(active_id.as_deref(), Some("!space1:matrix.org"));
}

#[test]
fn test_select_all_rooms_activates_first_nav_entry() {
    let mut app = create_test_app();
    app.room_list = vec![space_room("!space1:matrix.org", Some("Space One"))];
    app.rebuild_space_nav_model();

    // Switch away then back to "All rooms".
    let _ = app.update(Message::SelectSpace(Some(std::sync::Arc::from(
        "!space1:matrix.org",
    ))));
    let _ = app.update(Message::SelectSpace(None));

    let active = app.space_nav_model.active();
    assert_eq!(app.space_nav_model.position(active), Some(0));
    assert_eq!(
        app.space_nav_model.data::<std::sync::Arc<str>>(active),
        None
    );
}

#[test]
fn test_rebuild_space_nav_model_stable_fingerprint() {
    let mut app = create_test_app();
    app.room_list = vec![space_room("!space1:matrix.org", Some("Space One"))];

    app.rebuild_space_nav_model();
    let first = app.space_nav_model.iter().collect::<Vec<_>>();

    // Rebuild with no change: entity ids stay identical (scroll/selection
    // state is not invalidated).
    app.rebuild_space_nav_model();
    let second = app.space_nav_model.iter().collect::<Vec<_>>();
    assert_eq!(first, second);

    // Adding a space changes the fingerprint and rebuilds.
    app.room_list
        .push(space_room("!space2:matrix.org", Some("Space Two")));
    app.rebuild_space_nav_model();
    assert_eq!(nav_space_ids(&app).len(), 3);
}

#[test]
fn test_create_main_panes_default_and_custom_ratio() {
    let panes = create_main_panes(0.30);
    assert_eq!(panes.len(), 2);
    match panes.layout() {
        cosmic::widget::pane_grid::Node::Split { ratio, .. } => {
            assert!((*ratio - 0.30).abs() < 1e-5);
        }
        _ => panic!("expected a split node"),
    }

    // Out of bounds and non-finite ratios fall back to default
    let fallback_nan = create_main_panes(f32::NAN);
    match fallback_nan.layout() {
        cosmic::widget::pane_grid::Node::Split { ratio, .. } => {
            assert!((*ratio - DEFAULT_SIDEBAR_RATIO).abs() < 1e-5);
        }
        _ => panic!("expected a split node"),
    }

    let fallback_neg = create_main_panes(-0.5);
    match fallback_neg.layout() {
        cosmic::widget::pane_grid::Node::Split { ratio, .. } => {
            assert!((*ratio - DEFAULT_SIDEBAR_RATIO).abs() < 1e-5);
        }
        _ => panic!("expected a split node"),
    }
}

#[test]
fn test_pane_resized_updates_state_and_config() {
    let mut app = create_test_app();
    assert!((app.sidebar_ratio - DEFAULT_SIDEBAR_RATIO).abs() < 1e-5);
    assert!((app.current_sidebar_ratio() - DEFAULT_SIDEBAR_RATIO).abs() < 1e-5);

    let split_id = match app.panes.layout() {
        cosmic::widget::pane_grid::Node::Split { id, .. } => *id,
        _ => panic!("expected split node in main panes"),
    };

    let _ = app.update(Message::PaneResized(
        cosmic::widget::pane_grid::ResizeEvent {
            split: split_id,
            ratio: 0.38,
        },
    ));

    assert!((app.sidebar_ratio - 0.38).abs() < 1e-5);
    assert!((app.current_sidebar_ratio() - 0.38).abs() < 1e-5);

    let config = app.build_config();
    assert!((config.sidebar_ratio - 0.38).abs() < 1e-5);
}
#[test]
fn test_room_settings_open_panel_routes_to_settings_panel() {
    let mut app = create_test_app();

    // #423: permissions moved out of Room settings into its own page.
    let _ = app.update(Message::RoomSettings(settings::room::Message::OpenPanel(
        SettingsPanel::Permissions,
    )));
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::Permissions)
    );

    // #424: Room settings button opens the manage members page.
    let _ = app.update(Message::RoomSettings(settings::room::Message::OpenPanel(
        SettingsPanel::ManageRoomMembers,
    )));
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::ManageRoomMembers)
    );
}

#[test]
fn test_handle_media_fetched_defers_space_nav_rebuild() {
    let mut app = create_test_app();
    app.room_list = vec![
        space_room("!space1:matrix.org", Some("Space One")),
        matrix::RoomData {
            id: std::sync::Arc::from("!room1:matrix.org"),
            name: Some("Plain Room".to_string()),
            last_message: None,
            unread_count: 0,
            unread_count_str: None,
            avatar_url: Some("mxc://matrix.org/plain_avatar".to_string()),
            room_type: None,
            is_space: false,
            parent_space_id: None,
            order: None,
            join_rule: None,
            allowed_spaces: Vec::new(),
            suggested: false,
        },
    ];
    app.room_list[0].avatar_url = Some("mxc://matrix.org/space_avatar".to_string());

    // Non-space avatar fetch does not set space_nav_dirty
    let _ = app.handle_media_fetched(
        "mxc://matrix.org/plain_avatar".to_string(),
        Ok(vec![1, 2, 3]),
    );
    assert!(!app.space_nav_dirty);

    // Space avatar fetch sets space_nav_dirty to true without immediately rebuilding model
    let _ = app.handle_media_fetched(
        "mxc://matrix.org/space_avatar".to_string(),
        Ok(vec![4, 5, 6]),
    );
    assert!(app.space_nav_dirty);

    // handle_update processes space_nav_dirty and rebuilds model, resetting space_nav_dirty to false
    let _ = app.handle_update(Message::RestoreTick);
    assert!(!app.space_nav_dirty);
}

#[test]
fn test_settings_stack_push_pop_clear() {
    let mut app = create_test_app();

    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);

    // Open User settings overview
    let _ = app.update(Message::OpenSettings(SettingsPanel::User));
    assert_eq!(app.settings_stack, vec![SettingsPanel::User]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::User));
    assert!(app.is_user_settings_open());

    // Drill down to UserProfile subpage
    let _ = app.update(Message::UserSettings(
        crate::settings::user::Message::OpenPanel(SettingsPanel::UserProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserProfile]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::UserProfile)
    );
    assert!(app.is_user_settings_open());

    // Navigate to another subpage (UserNotifications) replaces top subpage
    let _ = app.update(Message::UserSettings(
        crate::settings::user::Message::OpenPanel(SettingsPanel::UserNotifications),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserNotifications]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::UserNotifications)
    );

    // Back pops to User overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::User]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::User));

    // Back on stack depth 1 is a no-op
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::User]);

    // Close clears the stack
    let _ = app.update(Message::CloseSettings);
    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_user_settings_open());
}

#[test]
fn test_settings_stack_deep_linking() {
    let mut app = create_test_app();

    // Directly opening a user subpage deep-links with [User, Subpage]
    let _ = app.update(Message::OpenSettings(SettingsPanel::UserSessions));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserSessions]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::UserSessions)
    );
    assert!(app.is_user_settings_open());

    // Back navigates to User overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::User]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::User));
}

#[test]
fn test_settings_stack_escape_handling() {
    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());
    // Open User overview, then drill down into UserPrivacy
    let _ = app.update(Message::OpenSettings(SettingsPanel::User));
    let _ = app.update(Message::UserSettings(
        crate::settings::user::Message::OpenPanel(SettingsPanel::UserPrivacy),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserPrivacy]
    );

    // Escape pops subpage to parent overview first
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert_eq!(app.settings_stack, vec![SettingsPanel::User]);

    // Second Escape on root closes settings drawer
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert!(app.settings_stack.is_empty());
}

#[test]
fn test_user_verification_subpage_back_and_cancel_navigation() {
    use crate::settings::user::{Message as UserMsg, VerificationUIState};

    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());

    // Deep-linking to UserVerification builds [User, UserSessions, UserVerification]
    app.user_settings.verification_ui_state = VerificationUIState::WaitingForOtherDevice;
    let _ = app.update(Message::OpenSettings(SettingsPanel::UserVerification));
    assert_eq!(
        app.settings_stack,
        vec![
            SettingsPanel::User,
            SettingsPanel::UserSessions,
            SettingsPanel::UserVerification,
        ]
    );
    assert!(app.is_user_settings_open());

    // Clicking Back cancels verification and returns to UserSessions
    let _ = app.update(Message::SettingsBack);
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserSessions]
    );
    assert_eq!(
        app.user_settings.verification_ui_state,
        VerificationUIState::None
    );

    // Re-enter UserVerification and verify Escape also cancels and pops
    app.user_settings.verification_ui_state =
        VerificationUIState::ShowingEmojis(vec![("🐶".to_string(), "Dog".to_string())]);
    let _ = app.update(Message::OpenSettings(SettingsPanel::UserVerification));
    assert_eq!(
        app.settings_stack,
        vec![
            SettingsPanel::User,
            SettingsPanel::UserSessions,
            SettingsPanel::UserVerification,
        ]
    );
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserSessions]
    );
    assert_eq!(
        app.user_settings.verification_ui_state,
        VerificationUIState::None
    );

    // Clicking Cancel on UserVerification cancels and navigates back to UserSessions
    app.user_settings.verification_ui_state = VerificationUIState::WaitingForOtherDevice;
    let _ = app.update(Message::OpenSettings(SettingsPanel::UserVerification));
    let _ = app.update(Message::UserSettings(UserMsg::CancelVerification));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserSessions]
    );
    assert_eq!(
        app.user_settings.verification_ui_state,
        VerificationUIState::None
    );

    // Clicking Done/Dismiss on UserVerification clears state and navigates back
    app.user_settings.verification_ui_state = VerificationUIState::Done;
    let _ = app.update(Message::OpenSettings(SettingsPanel::UserVerification));
    let _ = app.update(Message::UserSettings(UserMsg::DismissVerification));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::User, SettingsPanel::UserSessions]
    );
    assert_eq!(
        app.user_settings.verification_ui_state,
        VerificationUIState::None
    );

    // Cancelling outside UserVerification (e.g. floating overlay card) keeps Cancelled state
    let _ = app.update(Message::CloseSettings);
    app.user_settings.verification_ui_state = VerificationUIState::WaitingForOtherDevice;
    let _ = app.update(Message::UserSettings(UserMsg::CancelVerification));
    assert!(app.settings_stack.is_empty());
    assert_eq!(
        app.user_settings.verification_ui_state,
        VerificationUIState::Cancelled
    );
}

#[test]
fn test_room_settings_stack_push_pop_clear() {
    let mut app = create_test_app();

    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_room_settings_open());

    // Open Room settings overview
    let _ = app.update(Message::OpenSettings(SettingsPanel::Room));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Room));
    assert!(app.is_room_settings_open());

    // Drill down to RoomProfile subpage
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomProfile]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::RoomProfile)
    );
    assert!(app.is_room_settings_open());

    // Navigate to another subpage (RoomNotifications) replaces top subpage
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomNotifications),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomNotifications]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::RoomNotifications)
    );

    // Navigate to RoomSecurity
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomSecurity),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomSecurity]
    );

    // Navigate to RoomPacks
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomPacks),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomPacks]
    );

    // Navigate to Permissions
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::Permissions),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::Permissions]
    );

    // Navigate to ManageRoomMembers
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::ManageRoomMembers),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::ManageRoomMembers]
    );

    // Truncate stack when opening Room overview
    let _ = app.update(Message::OpenSettings(SettingsPanel::Room));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Room));

    // Drill down again to test Back
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomProfile]
    );

    // Back pops to Room overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Room));

    // Back on stack depth 1 is a no-op
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);

    // Close clears the stack
    let _ = app.update(Message::CloseSettings);
    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_room_settings_open());
}

#[test]
fn test_room_settings_stack_deep_linking() {
    let mut app = create_test_app();

    // Directly opening a room subpage deep-links with [Room, Subpage]
    let _ = app.update(Message::OpenSettings(SettingsPanel::RoomSecurity));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomSecurity]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::RoomSecurity)
    );
    assert!(app.is_room_settings_open());

    // Back navigates to Room overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Room));
}

#[test]
fn test_room_settings_stack_escape_handling() {
    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());

    // Open Room overview, then drill down into RoomNotifications
    let _ = app.update(Message::OpenSettings(SettingsPanel::Room));
    let _ = app.update(Message::RoomSettings(
        crate::settings::room::Message::OpenPanel(SettingsPanel::RoomNotifications),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Room, SettingsPanel::RoomNotifications]
    );

    // Escape pops subpage to parent overview first
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Room]);

    // Second Escape on root closes settings drawer
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert!(app.settings_stack.is_empty());
}

#[test]
fn test_space_settings_stack_push_pop_clear() {
    let mut app = create_test_app();

    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_space_settings_open());

    // Open Space settings overview
    let _ = app.update(Message::OpenSettings(SettingsPanel::Space));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Space));
    assert!(app.is_space_settings_open());

    // Drill down to SpaceProfile via OpenPanel
    let _ = app.update(Message::SpaceSettings(
        crate::settings::space::Message::OpenPanel(SettingsPanel::SpaceProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::SpaceProfile]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::SpaceProfile)
    );
    assert!(app.is_space_settings_open());

    // Switch directly to SpaceAccess (replaces top subpage)
    let _ = app.update(Message::SpaceSettings(
        crate::settings::space::Message::OpenPanel(SettingsPanel::SpaceAccess),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::SpaceAccess]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::SpaceAccess)
    );

    // Switch to ManageSpaceRooms
    let _ = app.update(Message::SpaceSettings(
        crate::settings::space::Message::OpenPanel(SettingsPanel::ManageSpaceRooms),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::ManageSpaceRooms]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::ManageSpaceRooms)
    );

    // Re-opening overview truncates stack back to [Space]
    let _ = app.update(Message::OpenSettings(SettingsPanel::Space));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Space));

    // Drill down again to test Back
    let _ = app.update(Message::SpaceSettings(
        crate::settings::space::Message::OpenPanel(SettingsPanel::SpaceProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::SpaceProfile]
    );

    // Back pops subpage to root overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Space));

    // Back on stack depth 1 is a no-op
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);

    // Close clears the stack
    let _ = app.update(Message::CloseSettings);
    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_space_settings_open());
}

#[test]
fn test_space_settings_stack_deep_linking() {
    let mut app = create_test_app();

    // Directly opening a space subpage deep-links with [Space, Subpage]
    let _ = app.update(Message::OpenSettings(SettingsPanel::SpaceAccess));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::SpaceAccess]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::SpaceAccess)
    );
    assert!(app.is_space_settings_open());

    // Back navigates to parent overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::Space));

    // Deep-linking to ManageSpaceRooms also roots with [Space, ManageSpaceRooms]
    let _ = app.update(Message::CloseSettings);
    let _ = app.update(Message::OpenSettings(SettingsPanel::ManageSpaceRooms));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::ManageSpaceRooms]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::ManageSpaceRooms)
    );
}

#[test]
fn test_space_settings_stack_escape_handling() {
    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());

    // Open Space overview, then drill down into SpaceProfile
    let _ = app.update(Message::OpenSettings(SettingsPanel::Space));
    let _ = app.update(Message::SpaceSettings(
        crate::settings::space::Message::OpenPanel(SettingsPanel::SpaceProfile),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::Space, SettingsPanel::SpaceProfile]
    );

    // Escape pops subpage to parent overview first
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert_eq!(app.settings_stack, vec![SettingsPanel::Space]);

    // Second Escape on root closes settings drawer
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert!(app.settings_stack.is_empty());
}

#[test]
fn test_app_settings_stack_push_pop_clear() {
    let mut app = create_test_app();

    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_app_settings_open());

    // Open App settings overview
    let _ = app.update(Message::OpenSettings(SettingsPanel::App));
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::App));
    assert!(app.is_app_settings_open());

    // Drill down to AppAppearance subpage via OpenPanel
    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenPanel(SettingsPanel::AppAppearance),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppAppearance]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppAppearance)
    );
    assert!(app.is_app_settings_open());

    // Navigate to another subpage (AppNotifications) replaces top subpage
    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenPanel(SettingsPanel::AppNotifications),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppNotifications]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppNotifications)
    );

    // Navigate to AppMaintenance
    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenPanel(SettingsPanel::AppMaintenance),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppMaintenance]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppMaintenance)
    );

    // Back pops to App overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::App));

    // Back on stack depth 1 is a no-op
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);

    // Close clears the stack
    let _ = app.update(Message::CloseSettings);
    assert!(app.settings_stack.is_empty());
    assert_eq!(app.current_settings_panel(), None);
    assert!(!app.is_app_settings_open());
}

#[test]
fn test_app_settings_stack_deep_linking() {
    let mut app = create_test_app();

    // Directly opening an app subpage deep-links with [App, Subpage]
    let _ = app.update(Message::OpenSettings(SettingsPanel::AppAppearance));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppAppearance]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppAppearance)
    );
    assert!(app.is_app_settings_open());

    // Back navigates to parent overview
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::App));

    // Deep-linking to AppNotifications also roots with [App, AppNotifications]
    let _ = app.update(Message::CloseSettings);
    let _ = app.update(Message::OpenSettings(SettingsPanel::AppNotifications));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppNotifications]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppNotifications)
    );

    // Deep-linking to AppMaintenance also roots with [App, AppMaintenance]
    let _ = app.update(Message::CloseSettings);
    let _ = app.update(Message::OpenSettings(SettingsPanel::AppMaintenance));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppMaintenance]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppMaintenance)
    );
}

#[test]
fn test_app_settings_stack_escape_handling() {
    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());

    // Open App overview, then drill down into AppAppearance
    let _ = app.update(Message::OpenSettings(SettingsPanel::App));
    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenPanel(SettingsPanel::AppAppearance),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppAppearance]
    );

    // Escape pops subpage to parent overview first
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);

    // Second Escape on root closes settings drawer
    let _ = app.update(Message::ShortcutTriggered(
        crate::constellation::keybind::ShortcutAction::CloseThread,
    ));
    assert!(app.settings_stack.is_empty());
}

#[test]
fn test_app_settings_shortcuts_stack_integration() {
    let mut app = create_test_app();

    // Open App Maintenance subpage
    let _ = app.update(Message::OpenSettings(SettingsPanel::AppMaintenance));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppMaintenance]
    );

    // Click shortcuts button in maintenance page
    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenShortcuts,
    ));
    assert_eq!(
        app.settings_stack,
        vec![
            SettingsPanel::App,
            SettingsPanel::AppMaintenance,
            SettingsPanel::Shortcuts,
        ]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::Shortcuts)
    );

    // Pop shortcuts via SettingsBack -> returns to AppMaintenance
    let _ = app.update(Message::SettingsBack);
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::AppMaintenance]
    );
    assert_eq!(
        app.current_settings_panel(),
        Some(&SettingsPanel::AppMaintenance)
    );

    // Pop AppMaintenance via SettingsBack -> returns to App root
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::App));
}

#[test]
fn test_about_settings_panel_and_menu_action() {
    let mut app = create_test_app();
    app.user_id = Some("@user:matrix.org".to_string());

    // Verify MenuAct::About maps to Message::OpenSettings(SettingsPanel::About)
    use cosmic::widget::menu::action::MenuAction;
    assert!(matches!(
        MenuAct::About.message(),
        Message::OpenSettings(SettingsPanel::About)
    ));

    // Opening About via MenuAct opens settings stack with [SettingsPanel::About]
    let _ = app.update(MenuAct::About.message());
    assert_eq!(app.settings_stack, vec![SettingsPanel::About]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::About));
    assert!(app.is_app_settings_open());
    assert!(app.context_drawer().is_some());

    // Close settings clears the stack
    let _ = app.update(Message::CloseSettings);
    assert_eq!(app.settings_stack, vec![]);
    assert_eq!(app.current_settings_panel(), None);

    // Navigating from App overview to About subpage roots with [App, About]
    let _ = app.update(Message::OpenSettings(SettingsPanel::App));
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);

    let _ = app.update(Message::AppSettings(
        crate::settings::app::Message::OpenPanel(SettingsPanel::About),
    ));
    assert_eq!(
        app.settings_stack,
        vec![SettingsPanel::App, SettingsPanel::About]
    );
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::About));
    assert!(app.is_app_settings_open());
    assert!(app.context_drawer().is_some());

    // SettingsBack pops back to [App]
    let _ = app.update(Message::SettingsBack);
    assert_eq!(app.settings_stack, vec![SettingsPanel::App]);
    assert_eq!(app.current_settings_panel(), Some(&SettingsPanel::App));
}

#[test]
fn test_session_state_persist_restore_and_logout_cleanup() {
    let dir = tempfile::tempdir().unwrap();
    let state_path = dir.path().join("session_state.json");

    let room_a: std::sync::Arc<str> = std::sync::Arc::from("!room_a:example.org");
    let room_b: std::sync::Arc<str> = std::sync::Arc::from("!room_b:example.org");

    // App 1: open two rooms, memorize scroll anchors for both, and persist on exit
    let mut app1 = create_test_app();
    app1.session_state_path = Some(state_path.clone());
    app1.user_id = Some("@alice:example.org".to_string());
    app1.room_name_cache
        .insert(room_a.clone(), "General".to_string());
    app1.room_name_cache
        .insert(room_b.clone(), "Random".to_string());
    app1.open_tabs = vec![Tab::Room(room_a.clone()), Tab::Room(room_b.clone())];
    app1.selected_room = Some(room_b.clone());
    app1.room_scroll_memory
        .insert(room_a.clone(), ("$evt_a".to_string(), 14.0));
    // Active room (room_b) is scrolled away from bottom with measured rows
    app1.is_timeline_at_bottom = false;
    app1.last_timeline_offset = 125.0;
    app1.scroll_main.children = vec![("$evt_b1".to_string(), 0.0), ("$evt_b2".to_string(), 100.0)];

    app1.persist_session_state_sync();
    assert!(state_path.exists());

    // App 2: different user ignores @alice's saved state
    let mut app_other = create_test_app();
    app_other.session_state_path = Some(state_path.clone());
    let _ = app_other.update(Message::UserReady(
        Some("@bob:example.org".to_string()),
        Ok(()),
    ));
    assert!(app_other.open_tabs.is_empty());
    assert_eq!(app_other.selected_room, None);

    // App 3: same user restores tabs, names, active room, and both scroll anchors
    let mut app2 = create_test_app();
    app2.session_state_path = Some(state_path.clone());
    let _ = app2.update(Message::UserReady(
        Some("@alice:example.org".to_string()),
        Ok(()),
    ));
    assert_eq!(
        app2.open_tabs,
        vec![Tab::Room(room_a.clone()), Tab::Room(room_b.clone())]
    );
    assert_eq!(app2.selected_room, Some(room_b.clone()));
    assert_eq!(
        app2.room_name_cache.get(&room_a).map(String::as_str),
        Some("General")
    );
    assert_eq!(
        app2.room_scroll_memory.get(&room_a),
        Some(&("$evt_a".to_string(), 14.0))
    );
    assert_eq!(
        app2.room_scroll_memory.get(&room_b),
        Some(&("$evt_b2".to_string(), 25.0))
    );
    assert_eq!(
        app2.pending_room_restore,
        Some(("$evt_b2".to_string(), 25.0))
    );

    // Cold-start permalink keeps restored tabs without overriding active room
    let mut app_link = create_test_app();
    app_link.session_state_path = Some(state_path.clone());
    app_link.pending_link = Some("https://matrix.to/#/!other:example.org".to_string());
    let _ = app_link.update(Message::UserReady(
        Some("@alice:example.org".to_string()),
        Ok(()),
    ));
    assert_eq!(
        app_link.open_tabs,
        vec![Tab::Room(room_a.clone()), Tab::Room(room_b.clone())]
    );
    assert_eq!(app_link.selected_room, None);

    // Debounced save deadline fires on RestoreTick and clears itself
    app2.session_state_save_deadline =
        Some(std::time::Instant::now() - std::time::Duration::from_secs(1));
    let _ = app2.handle_update(Message::RestoreTick);
    assert!(app2.session_state_save_deadline.is_none());

    // Logout removes the persisted file and clears in-memory restore state
    let _ = app2.handle_logout_finished();
    assert!(!state_path.exists());
    assert!(app2.pending_room_restore.is_none());
    assert!(app2.session_state_save_deadline.is_none());
}
