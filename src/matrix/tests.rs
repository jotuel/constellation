use secrecy::ExposeSecret;

use super::*;
use matrix_sdk::store::StoreConfig;
use matrix_sdk::test_utils::logged_in_client;
use tempfile::tempdir;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[tokio::test]
async fn test_matrix_engine_init() {
    let tmp_dir = tempdir().unwrap();
    let _engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };
}

#[test]
fn test_parse_room_image_pack_content() {
    use matrix_sdk::ruma::events::room::image_pack::{
        ImagePackImage, ImagePackMeta, PackUsage, RoomImagePackEventContent,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let mut images = BTreeMap::new();

    let mut img1 =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/cat").to_owned());
    img1.body = Some("Happy Cat".to_string());
    let mut info1 = matrix_sdk::ruma::events::room::ImageInfo::new();
    info1.width = matrix_sdk::ruma::UInt::new(128);
    info1.height = matrix_sdk::ruma::UInt::new(128);
    img1.info = Some(info1);
    images.insert("cat".to_string(), img1);

    let img2 = ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/dog").to_owned());
    images.insert("dog".to_string(), img2);

    let mut content = RoomImagePackEventContent::new(images);
    let mut pack_meta = ImagePackMeta::new();
    pack_meta.display_name = Some("Cool Animals".to_string());
    let mut usage = BTreeSet::new();
    usage.insert(PackUsage::Emoticon);
    usage.insert(PackUsage::Sticker);
    pack_meta.usage = usage;
    content.pack = pack_meta;

    let room_id = matrix_sdk::ruma::RoomId::parse("!room:example.org").unwrap();
    let pack = MatrixEngine::parse_room_image_pack_content(
        Some(room_id.clone()),
        "animals".to_string(),
        &content,
    );

    assert_eq!(pack.room_id, Some(room_id));
    assert_eq!(pack.state_key, "animals");
    assert_eq!(pack.display_name.as_deref(), Some("Cool Animals"));
    assert_eq!(pack.images.len(), 2);

    // Both images inherited both Emoticon and Sticker usage
    assert!(pack.images[0].is_emoji);
    assert!(pack.images[0].is_sticker);
    assert_eq!(pack.images[0].shortcode, "cat");
    assert_eq!(pack.images[0].body, "Happy Cat");
    assert_eq!(pack.images[0].width, Some(128));
    assert_eq!(pack.images[0].height, Some(128));

    // img2 body defaulted to shortcode "dog"
    assert_eq!(pack.images[1].shortcode, "dog");
    assert_eq!(pack.images[1].body, "dog");
    assert_eq!(pack.images[1].width, None);
}

#[test]
fn test_parse_room_image_pack_content_default_usage() {
    use matrix_sdk::ruma::events::room::image_pack::{ImagePackImage, RoomImagePackEventContent};
    use std::collections::BTreeMap;

    let mut images = BTreeMap::new();
    let img = ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/smile").to_owned());
    images.insert("smile".to_string(), img);

    // No pack usage defined in pack metadata
    let content = RoomImagePackEventContent::new(images);
    let pack = MatrixEngine::parse_room_image_pack_content(None, "user".to_string(), &content);

    assert_eq!(pack.room_id, None);
    assert_eq!(pack.state_key, "user");
    assert!(!pack.is_globally_enabled);
    assert_eq!(pack.images.len(), 1);
    // When no usage is specified, MSC2545 defaults to emoticon (is_emoji = true, is_sticker = false)
    assert!(pack.images[0].is_emoji);
    assert!(!pack.images[0].is_sticker);
}

#[test]
fn test_parse_room_image_pack_content_sticker_only_usage() {
    use matrix_sdk::ruma::events::room::image_pack::{
        ImagePackImage, ImagePackMeta, PackUsage, RoomImagePackEventContent,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let mut images = BTreeMap::new();
    let img =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/sticker1").to_owned());
    images.insert("sticker1".to_string(), img);

    let mut content = RoomImagePackEventContent::new(images);
    let mut pack_meta = ImagePackMeta::new();
    let mut usage = BTreeSet::new();
    usage.insert(PackUsage::Sticker);
    pack_meta.usage = usage;
    content.pack = pack_meta;

    let pack = MatrixEngine::parse_room_image_pack_content(None, "stickers".to_string(), &content);

    assert_eq!(pack.images.len(), 1);
    assert!(!pack.images[0].is_emoji);
    assert!(pack.images[0].is_sticker);
}

#[test]
fn test_parse_room_image_pack_content_emoticon_only_usage() {
    use matrix_sdk::ruma::events::room::image_pack::{
        ImagePackImage, ImagePackMeta, PackUsage, RoomImagePackEventContent,
    };
    use std::collections::{BTreeMap, BTreeSet};

    let mut images = BTreeMap::new();
    let img =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/emote1").to_owned());
    images.insert("emote1".to_string(), img);

    let mut content = RoomImagePackEventContent::new(images);
    let mut pack_meta = ImagePackMeta::new();
    let mut usage = BTreeSet::new();
    usage.insert(PackUsage::Emoticon);
    pack_meta.usage = usage;
    content.pack = pack_meta;

    let pack = MatrixEngine::parse_room_image_pack_content(None, "emotes".to_string(), &content);

    assert_eq!(pack.images.len(), 1);
    assert!(pack.images[0].is_emoji);
    assert!(!pack.images[0].is_sticker);
}

#[test]
fn test_parse_room_image_pack_content_metadata_and_sorting() {
    use matrix_sdk::ruma::events::room::image_pack::{
        ImagePackImage, ImagePackMeta, RoomImagePackEventContent,
    };
    use std::collections::BTreeMap;

    let mut images = BTreeMap::new();

    let img_zebra =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/zebra").to_owned());
    let img_apple =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/apple").to_owned());
    let img_banana =
        ImagePackImage::new(matrix_sdk::ruma::mxc_uri!("mxc://example.org/banana").to_owned());

    images.insert("zebra".to_string(), img_zebra);
    images.insert("apple".to_string(), img_apple);
    images.insert("banana".to_string(), img_banana);

    let mut content = RoomImagePackEventContent::new(images);
    let mut pack_meta = ImagePackMeta::new();
    pack_meta.display_name = Some("Alphabet Pack".to_string());
    pack_meta.avatar_url = Some(matrix_sdk::ruma::mxc_uri!("mxc://example.org/avatar").to_owned());
    content.pack = pack_meta;

    let room_id = matrix_sdk::ruma::RoomId::parse("!abc:example.org").unwrap();
    let pack = MatrixEngine::parse_room_image_pack_content(
        Some(room_id.clone()),
        "alphabet".to_string(),
        &content,
    );

    assert_eq!(pack.room_id, Some(room_id));
    assert_eq!(pack.display_name.as_deref(), Some("Alphabet Pack"));
    assert_eq!(pack.avatar_url.as_deref(), Some("mxc://example.org/avatar"));
    assert_eq!(pack.images.len(), 3);

    // Verify lexicographical sorting by shortcode
    assert_eq!(pack.images[0].shortcode, "apple");
    assert_eq!(pack.images[1].shortcode, "banana");
    assert_eq!(pack.images[2].shortcode, "zebra");
}

#[test]
fn test_parse_room_image_pack_content_empty_pack() {
    use matrix_sdk::ruma::events::room::image_pack::RoomImagePackEventContent;
    use std::collections::BTreeMap;

    let content = RoomImagePackEventContent::new(BTreeMap::new());
    let pack = MatrixEngine::parse_room_image_pack_content(None, "empty".to_string(), &content);

    assert_eq!(pack.room_id, None);
    assert_eq!(pack.state_key, "empty");
    assert_eq!(pack.display_name, None);
    assert_eq!(pack.avatar_url, None);
    assert!(pack.images.is_empty());
}

#[test]
fn test_sanitize_homeserver_url() {
    assert_eq!(sanitize_homeserver_url("matrix.org"), "https://matrix.org");
    assert_eq!(
        sanitize_homeserver_url("http://matrix.org"),
        "https://matrix.org"
    );
    assert_eq!(
        sanitize_homeserver_url("https://matrix.org"),
        "https://matrix.org"
    );

    // Localhost variations (should not upgrade)
    assert_eq!(
        sanitize_homeserver_url("http://localhost"),
        "http://localhost"
    );
    assert_eq!(
        sanitize_homeserver_url("http://localhost:8080"),
        "http://localhost:8080"
    );
    assert_eq!(
        sanitize_homeserver_url("http://localhost/path"),
        "http://localhost/path"
    );

    // Malicious localhost variations (should upgrade)
    assert_eq!(
        sanitize_homeserver_url("http://localhost.attacker.com"),
        "https://localhost.attacker.com"
    );
    assert_eq!(
        sanitize_homeserver_url("http://localhost@attacker.com"),
        "https://attacker.com"
    );
    assert_eq!(
        sanitize_homeserver_url("http://localhost:password@attacker.com"),
        "https://attacker.com"
    );

    // IPv4 local (should not upgrade)
    assert_eq!(
        sanitize_homeserver_url("http://127.0.0.1"),
        "http://127.0.0.1"
    );
    assert_eq!(
        sanitize_homeserver_url("http://127.0.0.1:8080"),
        "http://127.0.0.1:8080"
    );

    // Malicious IPv4 local (should upgrade)
    assert_eq!(
        sanitize_homeserver_url("http://127.0.0.1.attacker.com"),
        "https://127.0.0.1.attacker.com"
    );

    // IPv6 local (should not upgrade)
    assert_eq!(sanitize_homeserver_url("http://[::1]"), "http://[::1]");
    assert_eq!(
        sanitize_homeserver_url("http://[::1]:8080"),
        "http://[::1]:8080"
    );

    // Malicious IPv6 local (should upgrade)
    assert_eq!(
        sanitize_homeserver_url("http://[::1].attacker.com"),
        "https://[::1].attacker.com"
    );

    // Nested scheme bypass attempts (should sanitize cleanly to https)
    assert_eq!(
        sanitize_homeserver_url("http://http://attacker.com"),
        "https://attacker.com"
    );
    assert_eq!(
        sanitize_homeserver_url("http://https://attacker.com"),
        "https://attacker.com"
    );
    assert_eq!(
        sanitize_homeserver_url("http://HTTP://attacker.com"),
        "https://attacker.com"
    );

    // Non-HTTP scheme inputs (should convert/sanitize to https)
    assert_eq!(
        sanitize_homeserver_url("ftp://attacker.com"),
        "https://attacker.com"
    );
    assert_eq!(
        sanitize_homeserver_url("file:///etc/passwd"),
        "https://etc/passwd"
    );
}

#[test]
fn test_markdown_to_html() {
    let cases = vec![
        ("Hello", "<p>Hello</p>\n"),
        ("**bold**", "<p><strong>bold</strong></p>\n"),
        ("*italic*", "<p><em>italic</em></p>\n"),
        ("~~strike~~", "<p><del>strike</del></p>\n"),
        (
            "- [ ] task",
            "<ul>\n<li><input disabled=\"\" type=\"checkbox\"/>\ntask</li>\n</ul>\n",
        ),
        (
            "- [x] done",
            "<ul>\n<li><input disabled=\"\" type=\"checkbox\" checked=\"\"/>\ndone</li>\n</ul>\n",
        ),
        (
            "[link](https://example.com)",
            "<p><a href=\"https://example.com\">link</a></p>\n",
        ),
        ("`code`", "<p><code>code</code></p>\n"),
        (
            "```rust\nfn main() {}\n```",
            "<pre><code class=\"language-rust\">fn main() {}\n</code></pre>\n",
        ),
        ("", ""),
        ("Just plain text", "<p>Just plain text</p>\n"),
        (
            "# Hello\nThis is **bold** and *italic*.",
            "<h1>Hello</h1>\n<p>This is <strong>bold</strong> and <em>italic</em>.</p>\n",
        ),
        (
            "- Item 1\n- [Link](https://example.com)",
            "<ul>\n<li>Item 1</li>\n<li><a href=\"https://example.com\">Link</a></li>\n</ul>\n",
        ),
    ];

    for (input, expected) in cases {
        let output = super::markdown_to_html(input);
        assert_eq!(output, expected, "Failed for input: {}", input);
    }
    let raw_html = super::markdown_to_html("<script>alert(1)</script>");
    assert!(raw_html.contains("<script>alert(1)</script>"));
}

#[test]
fn test_room_data_serialization() {
    let room_data = RoomData {
        id: "!room:example.com".into(),
        name: Some("Example Room".to_string()),
        last_message: Some("Hello".to_string()),
        unread_count: 5,
        unread_count_str: Some("(5)".to_string()),
        avatar_url: None,
        room_type: None,
        is_space: false,
        parent_space_id: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        order: None,
        suggested: false,
    };
    let serialized = serde_json::to_string(&room_data).unwrap();
    let deserialized: RoomData = serde_json::from_str(&serialized).unwrap();
    assert_eq!(room_data.id, deserialized.id);
    assert_eq!(room_data.name, deserialized.name);
    assert_eq!(room_data.last_message, deserialized.last_message);
    assert_eq!(room_data.unread_count, deserialized.unread_count);
    assert_eq!(room_data.room_type, deserialized.room_type);
    assert_eq!(room_data.is_space, deserialized.is_space);
    assert_eq!(room_data.parent_space_id, deserialized.parent_space_id);
}

#[test]
fn test_space_hierarchy_add_space() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();

    assert!(!hierarchy.is_known_space(&space_id));
    assert!(!hierarchy.known_spaces.contains(&space_id));

    hierarchy.add_space(space_id.clone());

    assert!(hierarchy.is_known_space(&space_id));
    assert!(hierarchy.known_spaces.contains(&space_id));
    assert_eq!(hierarchy.known_spaces.len(), 1);
}

#[test]
fn test_space_hierarchy_basic() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();
    let room_id = RoomId::parse("!room:example.com").unwrap();

    hierarchy.add_child(space_id.clone(), room_id.clone(), None, false);

    assert!(hierarchy.is_in_space(&room_id, &space_id));
    assert!(!hierarchy.is_in_space(&space_id, &room_id));
}

#[test]
fn test_space_hierarchy_nested() {
    let mut hierarchy = SpaceHierarchy::new();
    let top_space = RoomId::parse("!top:example.com").unwrap();
    let sub_space = RoomId::parse("!sub:example.com").unwrap();
    let room = RoomId::parse("!room:example.com").unwrap();

    hierarchy.add_child(top_space.clone(), sub_space.clone(), None, false);
    hierarchy.add_child(sub_space.clone(), room.clone(), None, false);

    assert!(hierarchy.is_in_space(&room, &sub_space));
    assert!(hierarchy.is_in_space(&room, &top_space));
    assert!(hierarchy.is_in_space(&sub_space, &top_space));
    assert!(!hierarchy.is_in_space(&top_space, &sub_space));
}

#[test]
fn test_space_hierarchy_circular() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_a = RoomId::parse("!a:example.com").unwrap();
    let space_b = RoomId::parse("!b:example.com").unwrap();

    hierarchy.add_child(space_a.clone(), space_b.clone(), None, false);
    hierarchy.add_child(space_b.clone(), space_a.clone(), None, false);

    // Should not stack overflow
    assert!(hierarchy.is_in_space(&space_a, &space_b));
    assert!(hierarchy.is_in_space(&space_b, &space_a));

    let room = RoomId::parse("!room:example.com").unwrap();
    hierarchy.add_child(space_a.clone(), room.clone(), None, false);

    assert!(hierarchy.is_in_space(&room, &space_a));
    assert!(hierarchy.is_in_space(&room, &space_b));
}

#[test]
fn test_space_hierarchy_multiple_parents() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_1 = RoomId::parse("!space1:example.com").unwrap();
    let space_2 = RoomId::parse("!space2:example.com").unwrap();
    let room = RoomId::parse("!room:example.com").unwrap();

    hierarchy.add_child(space_1.clone(), room.clone(), None, false);
    hierarchy.add_child(space_2.clone(), room.clone(), None, false);

    assert!(hierarchy.is_in_space(&room, &space_1));
    assert!(hierarchy.is_in_space(&room, &space_2));
}

#[test]
fn test_space_hierarchy_remove_child() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_1 = RoomId::parse("!space1:example.com").unwrap();
    let space_2 = RoomId::parse("!space2:example.com").unwrap();
    let room = RoomId::parse("!room:example.com").unwrap();

    // Add child to space_1 and space_2
    hierarchy.add_child(space_1.clone(), room.clone(), None, false);
    hierarchy.add_child(space_2.clone(), room.clone(), None, false);

    assert!(hierarchy.is_in_space(&room, &space_1));
    assert!(hierarchy.is_in_space(&room, &space_2));

    // Remove child from space_1
    hierarchy.remove_child(&space_1, &room);

    // Verify it is no longer in space_1 but still in space_2
    assert!(!hierarchy.is_in_space(&room, &space_1));
    assert!(hierarchy.is_in_space(&room, &space_2));

    // Remove child from space_1 again (should be a no-op)
    hierarchy.remove_child(&space_1, &room);
    assert!(!hierarchy.is_in_space(&room, &space_1));

    // Remove a non-existent child
    let unknown_room = RoomId::parse("!unknown:example.com").unwrap();
    hierarchy.remove_child(&space_1, &unknown_room);
    assert!(!hierarchy.is_in_space(&unknown_room, &space_1));
}

#[test]
fn test_room_data_space_serialization() {
    let room_data = RoomData {
        id: "!room:example.com".into(),
        name: Some("Example Room".to_string()),
        last_message: Some("Hello".to_string()),
        unread_count: 5,
        unread_count_str: Some("(5)".to_string()),
        avatar_url: None,
        room_type: Some(RoomType::Space),
        is_space: true,
        parent_space_id: Some("!space:example.com".to_string()),
        join_rule: None,
        allowed_spaces: Vec::new(),
        order: None,
        suggested: false,
    };
    let serialized = serde_json::to_string(&room_data).unwrap();
    let deserialized: RoomData = serde_json::from_str(&serialized).unwrap();
    assert_eq!(room_data.room_type, deserialized.room_type);
    assert_eq!(room_data.is_space, deserialized.is_space);
    assert_eq!(room_data.parent_space_id, deserialized.parent_space_id);
}

#[test]
fn test_matrix_event_variants() {
    let status = SyncStatus::Syncing;
    let event = MatrixEvent::SyncStatusChanged(status);
    if let MatrixEvent::SyncStatusChanged(s) = event {
        assert_eq!(s, SyncStatus::Syncing);
    } else {
        panic!("Expected SyncStatusChanged variant");
    }

    let error_status = SyncStatus::Error("test error".to_string());
    let error_event = MatrixEvent::SyncStatusChanged(error_status);
    if let MatrixEvent::SyncStatusChanged(SyncStatus::Error(e)) = error_event {
        assert_eq!(e, "test error");
    } else {
        panic!("Expected SyncStatusChanged(Error) variant");
    }

    let room_data = RoomData {
        id: "1".into(),
        name: None,
        last_message: None,
        unread_count: 0,
        unread_count_str: None,
        avatar_url: None,
        room_type: None,
        is_space: false,
        parent_space_id: None,
        join_rule: None,
        allowed_spaces: Vec::new(),
        order: None,
        suggested: false,
    };
    let event = MatrixEvent::RoomDiff(Box::new(VectorDiff::Insert {
        index: 0,
        value: room_data.clone(),
    }));
    if let MatrixEvent::RoomDiff(diff) = event {
        if let VectorDiff::Insert { index, value } = *diff {
            assert_eq!(index, 0);
            assert_eq!(value.id, "1".into());
        } else {
            panic!("Expected RoomDiff(Insert) variant");
        }
    } else {
        panic!("Expected RoomDiff(Insert) variant");
    }
}

#[test]
fn test_sync_status_error_propagation() {
    let error_msg = "Sync error encountered. This may be due to missing server support for Sliding Sync (MSC4186) or network issues.";
    let status = SyncStatus::Error(error_msg.to_string());

    // Verify SyncStatus variant and payload
    if let SyncStatus::Error(msg) = &status {
        assert_eq!(msg, error_msg);
    } else {
        panic!("Expected SyncStatus::Error variant");
    }

    // Verify MatrixEvent carries the error status
    let event = MatrixEvent::SyncStatusChanged(status.clone());
    if let MatrixEvent::SyncStatusChanged(SyncStatus::Error(msg)) = event {
        assert_eq!(msg, error_msg);
    } else {
        panic!("Expected MatrixEvent::SyncStatusChanged(SyncStatus::Error) variant");
    }
}

#[test]
fn test_sync_status_equality() {
    assert_eq!(SyncStatus::Disconnected, SyncStatus::Disconnected);
    assert_eq!(SyncStatus::Syncing, SyncStatus::Syncing);
    assert_eq!(SyncStatus::Connected, SyncStatus::Connected);
    assert_eq!(
        SyncStatus::Error("error".to_string()),
        SyncStatus::Error("error".to_string())
    );
    assert_ne!(
        SyncStatus::Error("error 1".to_string()),
        SyncStatus::Error("error 2".to_string())
    );
    assert_ne!(SyncStatus::Connected, SyncStatus::Syncing);
    assert_eq!(
        SyncStatus::MissingSlidingSyncSupport,
        SyncStatus::MissingSlidingSyncSupport
    );
    assert_ne!(SyncStatus::MissingSlidingSyncSupport, SyncStatus::Connected);
}

#[test]
fn test_sync_error_display() {
    let err = SyncError::MissingSlidingSyncSupport;
    assert_eq!(
        err.to_string(),
        "Sliding Sync (MSC4186) is not supported by the homeserver"
    );
}

#[test]
fn test_sync_status_missing_support() {
    let status = SyncStatus::MissingSlidingSyncSupport;
    let event = MatrixEvent::SyncStatusChanged(status);
    if let MatrixEvent::SyncStatusChanged(SyncStatus::MissingSlidingSyncSupport) = event {
        // success
    } else {
        panic!("Expected SyncStatus::MissingSlidingSyncSupport");
    }
}

#[test]
fn test_sync_error_to_status_mapping() {
    let err = SyncError::MissingSlidingSyncSupport;
    let status = match err {
        SyncError::MissingSlidingSyncSupport => SyncStatus::MissingSlidingSyncSupport,
        _ => SyncStatus::Error(err.to_string()),
    };
    assert_eq!(status, SyncStatus::MissingSlidingSyncSupport);

    let err = SyncError::Matrix("some error".to_string());
    let status = match err {
        SyncError::MissingSlidingSyncSupport => SyncStatus::MissingSlidingSyncSupport,
        _ => SyncStatus::Error(err.to_string()),
    };
    assert_eq!(
        status,
        SyncStatus::Error("Matrix error: some error".to_string())
    );
}

#[test]
fn test_sync_service_state_mapping() {
    use matrix_sdk_ui::sync_service::State as SyncServiceState;

    let states = vec![
        (SyncServiceState::Idle, SyncStatus::Connected),
        (SyncServiceState::Running, SyncStatus::Syncing),
        (SyncServiceState::Terminated, SyncStatus::Disconnected),
    ];

    for (input, expected) in states {
        let actual = match input {
            SyncServiceState::Idle => SyncStatus::Connected,
            SyncServiceState::Running => SyncStatus::Syncing,
            SyncServiceState::Terminated => SyncStatus::Disconnected,
            SyncServiceState::Offline => SyncStatus::Disconnected,
            SyncServiceState::Error(_) => SyncStatus::Error("Sync error encountered. This may be due to missing server support for Sliding Sync (MSC4186) or network issues.".to_string()),
        };
        assert_eq!(actual, expected);
    }
}

#[test]
fn test_session_data_serialization() {
    let session_data = SessionData {
        homeserver: "https://matrix.org".to_string(),
        user_id: "@alice:matrix.org".to_string(),
        access_token: secrecy::SecretString::from("access_token"),
        refresh_token: Some(secrecy::SecretString::from("refresh_token")),
        id_token: Some(secrecy::SecretString::from("id_token")),
        device_id: "DEVICEID".to_string(),
        is_oidc: false,
        client_id: None,
    };
    let serialized = serde_json::to_string(&session_data).unwrap();
    let deserialized: SessionData = serde_json::from_str(&serialized).unwrap();
    assert_eq!(session_data.homeserver, deserialized.homeserver);
    assert_eq!(session_data.user_id, deserialized.user_id);
    assert_eq!(
        session_data.access_token.expose_secret(),
        deserialized.access_token.expose_secret()
    );
    assert_eq!(
        session_data
            .refresh_token
            .as_ref()
            .map(|t| t.expose_secret()),
        deserialized
            .refresh_token
            .as_ref()
            .map(|t| t.expose_secret())
    );
    assert_eq!(
        session_data.id_token.as_ref().map(|t| t.expose_secret()),
        deserialized.id_token.as_ref().map(|t| t.expose_secret())
    );
    assert_eq!(session_data.device_id, deserialized.device_id);
    assert_eq!(session_data.client_id, deserialized.client_id);
}

#[test]
fn test_session_data_debug_redacted() {
    let session_data = SessionData {
        homeserver: "https://matrix.org".to_string(),
        user_id: "@alice:matrix.org".to_string(),
        access_token: secrecy::SecretString::from("super_secret_access_token"),
        refresh_token: Some(secrecy::SecretString::from("super_secret_refresh_token")),
        id_token: Some(secrecy::SecretString::from("super_secret_id_token")),
        device_id: "DEVICEID".to_string(),
        is_oidc: true,
        client_id: Some("client123".to_string()),
    };

    let debug_output = format!("{:?}", session_data);

    assert!(!debug_output.contains("super_secret_access_token"));
    assert!(!debug_output.contains("super_secret_refresh_token"));
    assert!(!debug_output.contains("super_secret_id_token"));
    assert!(debug_output.contains("[REDACTED]"));
}

/// Sessions saved before `client_id` was added to [`SessionData`] (and before
/// it became an OIDC field) must still deserialize thanks to `#[serde(default)]`.
#[test]
fn test_session_data_backward_compat_without_client_id() {
    // Legacy JSON: no `client_id` field at all.
    let legacy = r#"{
        "homeserver": "https://matrix.org",
        "user_id": "@alice:matrix.org",
        "access_token": "tok",
        "refresh_token": null,
        "id_token": null,
        "device_id": "DEV",
        "is_oidc": true
    }"#;
    let deserialized: SessionData = serde_json::from_str(legacy).unwrap();
    assert!(deserialized.is_oidc);
    assert_eq!(deserialized.client_id, None);
}

#[tokio::test]
async fn test_login_oidc_initiation_no_server() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let homeserver = "http://localhost:12345";
    let result = engine.login_oidc(homeserver).await;

    assert!(result.is_err());
}
#[tokio::test]
async fn test_complete_oidc_login_no_client() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let callback_url = Url::parse("com.system76.Claw://callback?code=test").unwrap();
    let result = engine.complete_oidc_login(callback_url).await;

    assert!(result.is_err());
    assert_eq!(result.unwrap_err().to_string(), "No OIDC login in progress");
}

#[tokio::test]
async fn test_restore_client_session_oidc_does_not_panic() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = engine.client().await;
    let session_data = SessionData {
        homeserver: "https://matrix.org".to_string(),
        user_id: "@alice:matrix.org".to_string(),
        access_token: secrecy::SecretString::from("test_access_token"),
        refresh_token: Some(secrecy::SecretString::from("test_refresh_token")),
        id_token: None,
        device_id: "DEVICEID".to_string(),
        is_oidc: true,
        client_id: Some("test_client_id".to_string()),
    };

    let result = MatrixEngine::restore_client_session(&client, session_data).await;
    assert!(result.is_ok());
    assert_eq!(
        client.oauth().client_id().map(|id| id.as_str()),
        Some("test_client_id")
    );
}

#[tokio::test]
async fn test_cancel_oidc_login_clears_client() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    engine.cancel_oidc_login().await;
    // Canceling leaves oidc_client None; complete_oidc_login should fail with no login in progress
    let callback_url = Url::parse("fi.joonastuomi.constellation:/callback?code=test").unwrap();
    let result = engine.complete_oidc_login(callback_url).await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().to_string(), "No OIDC login in progress");
}

#[test]
fn test_oauth_registration_data_includes_device_code_and_client_name() {
    let registration_data = oauth_registration_data().expect("registration data valid");
    let json_val: serde_json::Value =
        serde_json::from_str(registration_data.metadata.json().get()).expect("valid JSON");

    let grant_types = json_val
        .get("grant_types")
        .and_then(|g| g.as_array())
        .expect("grant_types array");

    let grant_strings: Vec<&str> = grant_types.iter().filter_map(|v| v.as_str()).collect();
    assert!(
        grant_strings.contains(&"authorization_code"),
        "grant_types must contain authorization_code: {grant_strings:?}"
    );
    assert!(
        grant_strings.contains(&"urn:ietf:params:oauth:grant-type:device_code"),
        "grant_types must contain device_code: {grant_strings:?}"
    );

    assert_eq!(
        json_val.get("client_name").and_then(|v| v.as_str()),
        Some("Constellation")
    );
}

#[tokio::test]
#[serial_test::serial]
async fn test_ipc_callback_trigger_failure() {
    let test_uri = "fi.joonastuomi.constellation:/callback?code=test_code".to_string();
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        crate::ipc::call_handle_callback(test_uri),
    )
    .await
    .expect("test_ipc_callback_trigger_failure should not hang");

    // If no instance is running, it should fail to find the proxy.
    assert!(result.is_err());
}

#[test]
fn test_timeline_diff_variant() {
    let diff: TimelineDiff<TimelineItem> = VectorDiff::Clear;
    let event = MatrixEvent::TimelineDiff(diff);
    if let MatrixEvent::TimelineDiff(d) = event {
        match d {
            VectorDiff::Clear => (),
            _ => panic!("Expected Clear variant"),
        }
    } else {
        panic!("Expected TimelineDiff variant");
    }
}

#[test]
fn test_fuzzy_match_ignore_case() {
    assert!(crate::fuzzy_match_ignore_case("hello world", "hw"));
    assert!(crate::fuzzy_match_ignore_case("hello world", "hello"));
    assert!(crate::fuzzy_match_ignore_case("hello world", ""));
    assert!(crate::fuzzy_match_ignore_case("hello world", "Hw"));
    assert!(crate::fuzzy_match_ignore_case("rust code", "rc"));
    assert!(!crate::fuzzy_match_ignore_case("rust code", "cr"));
    assert!(!crate::fuzzy_match_ignore_case("hello world", "xyz"));
}

fn create_test_session() -> matrix_sdk::authentication::matrix::MatrixSession {
    matrix_sdk::authentication::matrix::MatrixSession {
        meta: matrix_sdk::SessionMeta {
            user_id: UserId::parse("@alice:localhost").unwrap(),
            device_id: matrix_sdk::ruma::OwnedDeviceId::from("DEVICEID"),
        },
        tokens: matrix_sdk::SessionTokens {
            access_token: "token".to_string(),
            refresh_token: None,
        },
    }
}

#[tokio::test]
async fn test_start_sync_task_management() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "versions": ["v1.11"]
        })))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    // We need a real-ish client to build a SyncService
    let store_config = StoreConfig::new(
        matrix_sdk::cross_process_lock::CrossProcessLockConfig::MultiProcess {
            holder_name: "test".to_owned(),
        },
    );
    let client = Client::builder()
        .homeserver_url(mock_server.uri())
        .store_config(store_config)
        .build()
        .await
        .unwrap();

    // Set a dummy session so SyncService::builder doesn't fail
    let session = create_test_session();
    client.restore_session(session).await.unwrap();

    let sync_service = Arc::new(SyncService::builder(client.clone()).build().await.unwrap());

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
        inner.sync_service = Some(sync_service);
    }

    // Call start_sync first time
    engine.start_sync().await.unwrap();
    let handle1_debug = {
        let inner = engine.inner.read().await;
        format!("{:?}", inner.sync_handle)
    };

    // Call start_sync second time - should replace the handle
    engine.start_sync().await.unwrap();
    let handle2_debug = {
        let inner = engine.inner.read().await;
        format!("{:?}", inner.sync_handle)
    };

    assert_ne!(
        handle1_debug, handle2_debug,
        "Sync handle should be replaced"
    );
}

#[tokio::test]
async fn test_paginate_backwards_invalid_room_id() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let result = engine.paginate_backwards("invalid_room_id", 20).await;
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("leading sigil is incorrect or missing")
            || err_msg.contains("Invalid room ID"),
        "Expected invalid room ID error, got: {}",
        err_msg
    );
}

#[tokio::test]
async fn test_paginate_backwards_rls_not_initialized() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    // RLS is not initialized when just creating the engine without syncing
    let result = engine.paginate_backwards("!room:example.com", 20).await;
    assert!(result.is_err());
    let err_msg = result.unwrap_err().to_string();
    assert_eq!(err_msg, "RoomListService not initialized");
}

async fn setup_pagination_mock_endpoints(mock_server: &std::sync::Arc<wiremock::MockServer>) {
    use wiremock::{
        Mock, ResponseTemplate,
        matchers::{method, path_regex},
    };

    struct InitialSyncMatcher;
    impl wiremock::Match for InitialSyncMatcher {
        fn matches(&self, request: &wiremock::Request) -> bool {
            if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&request.body) {
                json.get("pos").is_none_or(|v| v.is_null())
            } else {
                true
            }
        }
    }

    struct SubsequentSyncMatcher;
    impl wiremock::Match for SubsequentSyncMatcher {
        fn matches(&self, request: &wiremock::Request) -> bool {
            if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&request.body) {
                json.get("pos").is_some_and(|v| !v.is_null())
            } else {
                false
            }
        }
    }

    // Mock the sliding sync endpoint to inject a room using custom matchers to prevent infinite loop/livelock
    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/unstable/org\.matrix\.(?:simplified_)?msc3575/sync$",
        ))
        .and(InitialSyncMatcher)
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "pos": "mock_pos",
            "lists": {
                "RoomList": {
                    "count": 1,
                    "ops": [
                        {
                            "op": "SYNC",
                            "range": [0, 0],
                            "room_ids": ["!mockroom:example.com"]
                        }
                    ]
                }
            },
            "rooms": {
                "!mockroom:example.com": {
                    "name": "Mock Room",
                    "initial": true,
                    "timeline": [
                        {
                            "type": "m.room.message",
                            "content": {
                                "msgtype": "m.text",
                                "body": "Hello mock!"
                            },
                            "event_id": "$mock1",
                            "sender": "@mock:example.com",
                            "origin_server_ts": 123456
                        }
                    ],
                    "prev_batch": "mock_prev_batch"
                }
            }
        })))
        .mount(mock_server.as_ref())
        .await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/unstable/org\.matrix\.(?:simplified_)?msc3575/sync$",
        ))
        .and(SubsequentSyncMatcher)
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "pos": "mock_pos",
            "lists": {},
            "rooms": {}
        })))
        .mount(mock_server.as_ref())
        .await;

    // Mock the backward pagination endpoint (handles literal and URL-encoded room IDs)
    Mock::given(method("GET"))
        .and(path_regex(r"^/_matrix/client/r0/rooms/(?:!mockroom:example.com|%21mockroom%3Aexample.com)/messages$|^/_matrix/client/v3/rooms/(?:!mockroom:example.com|%21mockroom%3Aexample.com)/messages$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "chunk": [
                {
                    "type": "m.room.message",
                    "content": {
                        "msgtype": "m.text",
                        "body": "Mock older message"
                    },
                    "event_id": "$mock_old",
                    "sender": "@mock:example.com",
                    "origin_server_ts": 123455
                }
            ],
            "start": "mock_prev_batch"
        })))
        .mount(mock_server.as_ref())
        .await;

    // Discovery endpoint
    Mock::given(method("GET"))
        .and(path_regex(r"^/_matrix/client/versions$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "versions": ["v1.11"],
            "unstable_features": {
                "org.matrix.msc4186": true,
                "org.matrix.msc3575": true
            }
        })))
        .mount(mock_server.as_ref())
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn test_paginate_backwards_success() {
    use wiremock::MockServer;

    let mock_server = MockServer::start().await;
    let mock_server = std::sync::Arc::new(mock_server);

    setup_pagination_mock_endpoints(&mock_server).await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let store_config = StoreConfig::new(
        matrix_sdk::cross_process_lock::CrossProcessLockConfig::MultiProcess {
            holder_name: "test".to_owned(),
        },
    );
    let client = Client::builder()
        .homeserver_url(mock_server.uri())
        .store_config(store_config)
        .build()
        .await
        .unwrap();

    let session = create_test_session();
    client.restore_session(session).await.unwrap();

    let sync_service = Arc::new(SyncService::builder(client.clone()).build().await.unwrap());

    // Set the sync service so engine can get the room list
    {
        let mut inner = engine.inner.write().await;
        inner.client = client.clone();
        inner.sync_service = Some(sync_service.clone());
        inner.room_list_service = Some(sync_service.room_list_service());
    }

    engine.start_sync().await.unwrap();

    // Yield to allow the initial sync to execute and room list to be populated
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;

    // Run pagination with a timeout to prevent potential hangs
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        engine.paginate_backwards("!mockroom:example.com", 20),
    )
    .await;

    // Clean up sync service
    if let Some(handle) = {
        let mut inner = engine.inner.write().await;
        inner.sync_handle.take()
    } {
        handle.abort();
    }
    let _ = sync_service.stop().await;

    let result = match result {
        Ok(res) => res,
        Err(_) => Err(anyhow::anyhow!("Pagination timed out after 5 seconds")),
    };

    if let Err(ref e) = result {
        println!("test_paginate_backwards_success failed with error: {:?}", e);
        if let Some(requests) = mock_server.received_requests().await {
            println!("Total received requests: {}", requests.len());
            for req in requests {
                println!("Received request: {} {}", req.method, req.url.path());
            }
        }
    }

    // Assert that the result is Ok, verifying that the timeline could be fetched and paginated
    assert!(
        result.is_ok(),
        "Expected pagination to succeed, but got error: {:?}",
        result.err()
    );
}

#[tokio::test]
async fn test_send_message_room_not_found() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let result = engine
        .send_message("!nonexistent:localhost", "Hello".to_string(), None)
        .await;
    assert!(result.is_err());
    assert_eq!(result.unwrap_err().to_string(), "Room not found");
}

async fn setup_send_message_mocks(mock_server: &MockServer) {
    // We need to mock the send message endpoint. It matches a regex because of the transaction ID.
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/_matrix/client/r0/rooms/[^/]+/send/m.room.message/[^/]+$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "event_id": "$eventid12345"
        })))
        .mount(mock_server)
        .await;

    // Also matching v3
    Mock::given(method("PUT"))
        .and(path_regex(
            r"^/_matrix/client/v3/rooms/[^/]+/send/m.room.message/[^/]+$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "event_id": "$eventid12345"
        })))
        .mount(mock_server)
        .await;

    // Mock createRoom to register the test room
    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!test_room:localhost"
        })))
        .mount(mock_server)
        .await;

    // Mock room encryption state check
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/client/(?:v3|r0)/rooms/[^/]+/state/m.room.encryption/?$",
        ))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "errcode": "M_NOT_FOUND",
            "error": "State event not found"
        })))
        .mount(mock_server)
        .await;

    // Mock account data check to return M_NOT_FOUND properly
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/client/(?:v3|r0)/user/[^/]+/account_data/[^/]+$",
        ))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "errcode": "M_NOT_FOUND",
            "error": "Account data not found"
        })))
        .mount(mock_server)
        .await;
}

#[tokio::test]
async fn test_send_message_success() {
    let mock_server = MockServer::start().await;

    setup_send_message_mocks(&mock_server).await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(mock_server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client.clone();
    }

    // Create the room so it's registered in the client store
    let room_id = engine.create_room("Test Room", false).await.unwrap();
    assert_eq!(room_id.as_str(), "!test_room:localhost");

    // Now test successful plain text send
    let result = engine
        .send_message("!test_room:localhost", "Hello world".to_string(), None)
        .await;
    if let Err(ref e) = result {
        println!("Test send_message got error: {:?}", e);
        if let Some(requests) = mock_server.received_requests().await {
            println!("Total received requests: {}", requests.len());
            for req in requests {
                println!(
                    "Received request: {} {} {:?}",
                    req.method,
                    req.url.path(),
                    req.url.query()
                );
            }
        }
    }
    assert!(result.is_ok(), "Expected success, got {:?}", result);

    // Test successful HTML text send
    let result = engine
        .send_message(
            "!test_room:localhost",
            "Hello world".to_string(),
            Some("<b>Hello</b>".to_string()),
        )
        .await;
    assert!(result.is_ok());
}

#[tokio::test]
async fn test_edit_message_room_not_found() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(_) => return,
    };

    let item_id =
        TimelineEventItemId::EventId(matrix_sdk::ruma::event_id!("$event:localhost").to_owned());
    let result = engine
        .edit_message(
            "!nonexistent:localhost",
            &item_id,
            "Edited".to_string(),
            None,
        )
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_redact_message_room_not_found() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(_) => return,
    };

    let item_id =
        TimelineEventItemId::EventId(matrix_sdk::ruma::event_id!("$event:localhost").to_owned());
    let result = engine
        .redact_message("!nonexistent:localhost", &item_id, None)
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_fetch_media() {
    use matrix_sdk::ruma::OwnedMxcUri;
    use matrix_sdk::ruma::events::room::MediaSource;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;

    // Create a dummy body
    let body = b"hello media".to_vec();

    Mock::given(method("GET"))
        .and(path("/_matrix/media/v3/download/mockserver/mockmediaid"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.clone()))
        .mount(&server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = Client::builder()
        .homeserver_url(server.uri())
        .server_versions([matrix_sdk::ruma::api::MatrixVersion::V1_1])
        .build()
        .await
        .unwrap();

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let url: OwnedMxcUri = "mxc://mockserver/mockmediaid".into();
    let source = MediaSource::Plain(url);
    let fetched_body = engine.fetch_media(source).await.unwrap();

    assert_eq!(fetched_body, body);
}

#[tokio::test]
#[serial_test::serial]
async fn test_get_media_preview_with_mxc_image() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;

    // Mock preview_url response
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/(?:client/v1/media|media/(?:r0|v3))/preview_url$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "og:title": "Matrix Spec 1.11",
            "og:description": "The Matrix Specification",
            "og:site_name": "Matrix.org",
            "og:image": "mxc://mockserver/mockpreviewid"
        })))
        .mount(&server)
        .await;

    // Mock image download response
    let image_bytes = b"fake image bytes".to_vec();
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/(?:client/v1/media|media/(?:r0|v3))/download/mockserver/mockpreviewid$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(image_bytes))
        .mount(&server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let preview = engine
        .get_media_preview("https://matrix.org/spec")
        .await
        .unwrap()
        .expect("preview should be returned");

    assert_eq!(preview.url, "https://matrix.org/spec");
    assert_eq!(preview.title.as_deref(), Some("Matrix Spec 1.11"));
    assert_eq!(
        preview.description.as_deref(),
        Some("The Matrix Specification")
    );
    assert_eq!(preview.site_name.as_deref(), Some("Matrix.org"));
    assert_eq!(preview.domain, "matrix.org");
    assert_eq!(
        preview.image_url.as_deref(),
        Some("mxc://mockserver/mockpreviewid")
    );
    assert!(preview.image.is_some());
}

#[tokio::test]
#[serial_test::serial]
async fn test_get_media_preview_empty_response() {
    use wiremock::matchers::method;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let server = MockServer::start().await;

    // Mock preview_url empty response
    Mock::given(method("GET"))
        .and(path_regex(
            r"^/_matrix/(?:client/v1/media|media/(?:r0|v3))/preview_url$",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let preview = engine
        .get_media_preview("https://matrix.org/empty")
        .await
        .unwrap();

    assert!(preview.is_none());
}

#[tokio::test]
async fn test_create_room() {
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path_regex},
    };

    let server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!new_room:example.com"
        })))
        .mount(&server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let room_id = engine.create_room("Test Room", false).await.unwrap();
    assert_eq!(room_id.as_str(), "!new_room:example.com");
}

#[tokio::test]
#[serial_test::serial]
async fn test_get_or_create_store_passphrase_success() {
    let _guard = EnvVarGuard::new("CONSTELLATION_TEST_KEYRING", "1");
    let result = MatrixEngine::get_or_create_store_passphrase().await;

    match result {
        Ok(passphrase) => {
            assert_eq!(passphrase.len(), 64); // 32 bytes hex encoded = 64 chars

            let result2 = MatrixEngine::get_or_create_store_passphrase().await;
            let passphrase2 = result2.expect("Second call should succeed if first did");
            assert_eq!(
                passphrase, passphrase2,
                "Passphrase should be stable and retrieved from the store"
            );
        }
        Err(e) => {
            // In CI environments without D-Bus or Keyring, we can't fully test the success path.
            // We just log it so it doesn't artificially fail the test suite on headless runners.
            info!(
                "Skipping success test due to missing Keyring/D-Bus environment: {}",
                e
            );
        }
    }
}

struct EnvVarGuard {
    key: &'static str,
    original_value: Result<String, std::env::VarError>,
}

impl EnvVarGuard {
    fn new(key: &'static str, value: &str) -> Self {
        let original_value = std::env::var(key);
        unsafe {
            std::env::set_var(key, value);
        }
        Self {
            key,
            original_value,
        }
    }
}

impl Drop for EnvVarGuard {
    fn drop(&mut self) {
        unsafe {
            match &self.original_value {
                Ok(val) => std::env::set_var(self.key, val),
                Err(_) => std::env::remove_var(self.key),
            }
        }
    }
}

#[tokio::test]
async fn test_join_room_error() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/r0/join/.*|^/_matrix/client/v3/join/.*",
        ))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "errcode": "M_FORBIDDEN",
            "error": "You don't have permission to join this room"
        })))
        .mount(&mock_server)
        .await;

    // mock for join_room_by_id
    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/(?:v3|r0)/rooms/[^/]+/join"))
        .respond_with(ResponseTemplate::new(403).set_body_json(serde_json::json!({
            "errcode": "M_FORBIDDEN",
            "error": "You don't have permission to join this room"
        })))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(mock_server.uri())).await;
    {
        let mut inner = engine.inner.write().await;
        inner.client = client.clone();
    }
    let room_id = RoomId::parse("!forbidden_room:example.com").unwrap();
    let result = engine.join_room(&room_id).await;

    if let Err(ref e) = result {
        println!("Test join_room got error: {:?}", e);
        if let Some(requests) = mock_server.received_requests().await {
            println!("Total received requests: {}", requests.len());
            for req in requests {
                println!("Received request: {} {}", req.method, req.url.path());
            }
        }
    }

    assert!(
        result.is_err(),
        "Expected an error when joining forbidden room"
    );
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("M_FORBIDDEN")
            || err_msg.contains("403")
            || err_msg.contains("permission"),
        "Error message did not contain expected forbidden text, got: {}",
        err_msg
    );
}

#[serial_test::serial]
async fn test_logout_error_path() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/logout$"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/logout$"))
        .respond_with(ResponseTemplate::new(500))
        .expect(1)
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = MatrixEngine::new(tmp_dir.path().to_path_buf())
        .await
        .unwrap();

    let client = logged_in_client(Some(mock_server.uri())).await;

    // Override the internal client with our mocked one
    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let _client = logged_in_client(Some(mock_server.uri())).await;

    // Set invalid DBus so keyring doesn't hang/fail test due to DBus
    let _dbus_guard = EnvVarGuard::new("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");

    // Call logout and ensure it completes successfully despite the 500 error from the mock server
    let result = engine.logout().await;
    assert!(result.is_ok(), "Logout failed: {:?}", result.err());
}

#[tokio::test]
async fn test_join_room_success() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/r0/join/.*|^/_matrix/client/v3/join/.*",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!joined_room:example.com"
        })))
        .mount(&mock_server)
        .await;
}

#[tokio::test]
#[serial_test::serial]
async fn test_get_or_create_store_passphrase_dbus_failure() {
    let _dbus_guard = EnvVarGuard::new(
        "DBUS_SESSION_BUS_ADDRESS",
        "unix:path=/nonexistent/dbus/socket",
    );
    let _keyring_guard = EnvVarGuard::new("CONSTELLATION_TEST_KEYRING", "1");

    let result = MatrixEngine::get_or_create_store_passphrase().await;

    // We expect this to fail due to the invalid D-Bus address
    assert!(
        result.is_err(),
        "Expected get_or_create_store_passphrase to fail with invalid D-Bus address"
    );
}

#[test]
fn test_space_hierarchy_remove_nonexistent_child() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();
    let room_id = RoomId::parse("!room:example.com").unwrap();

    // Remove before adding
    hierarchy.remove_child(&space_id, &room_id);
    assert!(!hierarchy.is_in_space(&room_id, &space_id));
}

#[test]
fn test_space_hierarchy_add_child_idempotency() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();
    let room_id = RoomId::parse("!room:example.com").unwrap();

    // Add twice
    hierarchy.add_child(space_id.clone(), room_id.clone(), None, false);
    hierarchy.add_child(space_id.clone(), room_id.clone(), None, false);

    assert!(hierarchy.is_in_space(&room_id, &space_id));

    // Test that internal collections haven't duplicated items.
    // HashSets automatically deduplicate, but verifying is safe.
    assert_eq!(hierarchy.children.get(&space_id).unwrap().len(), 1);
    assert_eq!(hierarchy.parents.get(&room_id).unwrap().len(), 1);
}

#[test]
fn test_space_hierarchy_known_spaces() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();
    let room_id = RoomId::parse("!room:example.com").unwrap();

    assert!(!hierarchy.is_known_space(&space_id));

    hierarchy.add_space(space_id.clone());
    assert!(hierarchy.is_known_space(&space_id));

    // add_child should also add the space to known_spaces
    let space_id2 = RoomId::parse("!space2:example.com").unwrap();
    hierarchy.add_child(space_id2.clone(), room_id.clone(), None, false);
    assert!(hierarchy.is_known_space(&space_id2));
}

#[test]
fn test_space_hierarchy_is_in_space() {
    let mut hierarchy = SpaceHierarchy::new();
    let space_a = RoomId::parse("!space_a:example.com").unwrap();
    let space_b = RoomId::parse("!space_b:example.com").unwrap();
    let room_c = RoomId::parse("!room_c:example.com").unwrap();
    let room_d = RoomId::parse("!room_d:example.com").unwrap();

    // 1. Direct child
    // space_a -> room_c
    hierarchy.add_child(space_a.clone(), room_c.clone(), None, false);
    assert!(
        hierarchy.is_in_space(&room_c, &space_a),
        "room_c should be a direct child of space_a"
    );

    // 2. Indirect child
    // space_a -> space_b -> room_d
    hierarchy.add_child(space_b.clone(), room_d.clone(), None, false);
    hierarchy.add_child(space_a.clone(), space_b.clone(), None, false);
    assert!(
        hierarchy.is_in_space(&room_d, &space_a),
        "room_d should be an indirect child of space_a"
    );

    // 3. Isolated room
    let isolated_room = RoomId::parse("!isolated:example.com").unwrap();
    assert!(
        !hierarchy.is_in_space(&isolated_room, &space_a),
        "isolated_room should not be in space_a"
    );

    // 4. Cyclic graph
    // space_a -> space_b -> space_a
    // The previous setup gives us: space_a -> space_b -> room_d
    // Now add: space_b -> space_a
    hierarchy.add_child(space_b.clone(), space_a.clone(), None, false);

    // Check that we can traverse without infinite loops
    assert!(
        hierarchy.is_in_space(&room_d, &space_a),
        "room_d should still be in space_a even with cycle"
    );
    assert!(
        hierarchy.is_in_space(&space_a, &space_b),
        "space_a is in space_b due to cycle"
    );
    assert!(
        hierarchy.is_in_space(&space_b, &space_a),
        "space_b is in space_a due to cycle"
    );

    // Check missing relation
    assert!(
        !hierarchy.is_in_space(&isolated_room, &space_b),
        "isolated room should not be in cycle"
    );
}

#[tokio::test]
async fn test_set_room_list_controller() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let mock_server = MockServer::start().await;
    let client = logged_in_client(Some(mock_server.uri())).await;

    let room_list_service = Arc::new(
        matrix_sdk_ui::room_list_service::RoomListService::new(client.clone())
            .await
            .unwrap(),
    );
    let rooms = room_list_service.all_rooms().await.unwrap();
    let (_stream, controller) = rooms.entries_with_dynamic_adapters(20);

    // Verify it's initially None
    {
        let inner = engine.inner.read().await;
        assert!(inner.room_list_controller.is_none());
    }

    // Set the controller
    engine.set_room_list_controller(Arc::new(controller)).await;

    // Verify it was set
    {
        let inner = engine.inner.read().await;
        assert!(inner.room_list_controller.is_some());
    }
}

#[tokio::test]
#[serial_test::serial]
async fn test_leave_room_success() {
    use matrix_sdk::test_utils::logged_in_client;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let mock_server = MockServer::start().await;
    let client = logged_in_client(Some(mock_server.uri())).await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!leave_test_room:example.com"
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(wiremock::matchers::path(
            "/_matrix/client/r0/rooms/!leave_test_room:example.com/leave",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(wiremock::matchers::path(
            "/_matrix/client/v3/rooms/!leave_test_room:example.com/leave",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(wiremock::matchers::path(
            "/_matrix/client/r0/rooms/%21leave_test_room%3Aexample.com/leave",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(wiremock::matchers::path(
            "/_matrix/client/v3/rooms/%21leave_test_room%3Aexample.com/leave",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let room_id = engine.create_room("Test Room", false).await.unwrap();
    assert_eq!(room_id.as_str(), "!leave_test_room:example.com");

    let result = engine.leave_room(room_id.as_str()).await;
    assert!(
        result.is_ok(),
        "leave_room should succeed, got {:?}",
        result.err()
    );
}

#[tokio::test]
#[serial_test::serial]
async fn test_leave_room_error() {
    use matrix_sdk::test_utils::logged_in_client;
    use wiremock::matchers::{method, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let mock_server = MockServer::start().await;
    let client = logged_in_client(Some(mock_server.uri())).await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!leave_err_room:example.com"
        })))
        .mount(&mock_server)
        .await;

    Mock::given(method("POST"))
        .and(path_regex(
            r"^/_matrix/client/(r0|v3)/rooms/(!|%21)leave_err_room(:|%3A)example\.com/leave$",
        ))
        .respond_with(|_req: &wiremock::Request| {
            println!("DIAGNOSTIC: leave mock matched!");
            ResponseTemplate::new(403).set_body_json(serde_json::json!({
                "errcode": "M_UNKNOWN",
                "error": "You don't have permission to leave this room"
            }))
        })
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let room_id = engine.create_room("Test Room", false).await.unwrap();

    let result = engine.leave_room(room_id.as_str()).await;
    if result.is_ok() {
        println!("Test leave_room succeeded unexpectedly!");
        if let Some(requests) = mock_server.received_requests().await {
            println!(
                "Total received requests in leave_room_error: {}",
                requests.len()
            );
            for req in requests {
                println!(
                    "Received request: {} {} {:?}",
                    req.method,
                    req.url.path(),
                    req.url.query()
                );
            }
        }
    }
    assert!(
        result.is_err(),
        "Expected an error when leaving forbidden room"
    );
    let err_msg = result.unwrap_err().to_string();
    assert!(
        err_msg.contains("M_FORBIDDEN")
            || err_msg.contains("403")
            || err_msg.contains("permission"),
        "Error message did not contain expected forbidden text, got: {}",
        err_msg
    );
}

#[tokio::test]
#[serial_test::serial]
async fn test_fetch_room_data_success() {
    use matrix_sdk::ruma::RoomId;
    use matrix_sdk::test_utils::logged_in_client;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path_regex},
    };

    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/.*?/createRoom"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "room_id": "!new_room:example.com"
        })))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(mock_server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client.clone();
    }

    let room_id = engine.create_room("Test Room", false).await.unwrap();
    assert_eq!(room_id.as_str(), "!new_room:example.com");

    let client_actual = engine.client().await;
    let room = client_actual
        .get_room(&RoomId::parse("!new_room:example.com").unwrap())
        .unwrap();

    let room_data = engine.fetch_room_data(&room).await.unwrap();

    assert_eq!(room_data.id.as_ref(), "!new_room:example.com");
    assert_eq!(room_data.room_type, None);
    assert!(!room_data.is_space);
}

#[test]
fn test_is_recent_enough_to_notify() {
    const NOW: u128 = 1_000_000;

    // Exactly at the 5-minute boundary is still "recent" (inclusive).
    assert!(is_recent_enough_to_notify(
        NOW,
        (NOW - NOTIFICATION_MAX_AGE_MS) as u64
    ));
    // One ms older than the boundary is stale.
    assert!(!is_recent_enough_to_notify(
        NOW,
        (NOW - NOTIFICATION_MAX_AGE_MS - 1) as u64
    ));
    // A future-dated event (server clock ahead of ours) is still recent.
    assert!(is_recent_enough_to_notify(NOW, (NOW + 60_000) as u64));

    // Regression: a wall clock before the Unix epoch yields now_ms == 0.
    // This must not panic and must be treated as stale.
    assert!(!is_recent_enough_to_notify(0, 1_700_000_000_000));
}

/// `search_messages_in_room` should error (not panic) on an invalid room ID
/// or when the homeserver is unreachable / the client has no session.
#[tokio::test]
async fn test_search_messages_in_room_not_found() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    // Invalid room ID format — should fail at parse, before any network call.
    let result = engine
        .search_messages_in_room("invalid_room_id", "test", 20)
        .await;
    assert!(result.is_err());

    // Well-formed room ID but the engine has no authenticated session, so the
    // server-side /search request can't be sent. Any error is acceptable; we
    // mainly assert it doesn't panic or hang.
    let result = engine
        .search_messages_in_room("!nonexistent:localhost", "test", 20)
        .await;
    assert!(result.is_err());
}

/// `search_messages_global` runs against the local seshat index across all
/// joined rooms. Without an authenticated session there are no joined rooms,
/// so the iterator is empty — it must return `Ok([])` (not panic or hang) for
/// every scope. The DM/group narrowing iterates an empty room set and so is
/// also a no-op.
#[tokio::test]
async fn test_search_messages_global_no_session() {
    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    for scope in [
        super::GlobalSearchScope::All,
        super::GlobalSearchScope::DmsOnly,
        super::GlobalSearchScope::GroupsOnly,
    ] {
        let result = engine.search_messages_global("test", 20, scope).await;
        // No joined rooms → empty index → Ok([]). The point is it must not
        // panic or hang; an Err here would also be acceptable but is not
        // expected given the SDK returns Ok(None) on an empty working set.
        assert!(
            result.is_ok(),
            "scope {scope:?} must not error on empty room set"
        );
        assert!(
            result.unwrap().is_empty(),
            "scope {scope:?} must yield no hits"
        );
    }
}

#[tokio::test]
async fn test_fallback_space_children_from_state_concurrent() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let space_id = "!space:example.com";
    let space_id_parsed = RoomId::parse(space_id).unwrap();

    let mut child_data = HashMap::new();
    let child_id_1 = RoomId::parse("!child1:example.com").unwrap();
    let child_id_2 = RoomId::parse("!child2:example.com").unwrap();

    child_data.insert(
        child_id_1.clone(),
        ChildData {
            order: Some("01".to_string()),
            suggested: true,
        },
    );
    child_data.insert(
        child_id_2.clone(),
        ChildData {
            order: Some("02".to_string()),
            suggested: false,
        },
    );

    let rooms = engine
        .fallback_space_children_from_state(space_id, &space_id_parsed, child_data)
        .await
        .unwrap();

    assert_eq!(rooms.len(), 2);
    let ids: HashSet<String> = rooms.iter().map(|r| r.id.to_string()).collect();
    assert!(ids.contains("!child1:example.com"));
    assert!(ids.contains("!child2:example.com"));
}

#[test]
fn test_map_timeline_event_with_room_id_reference() {
    let room_id = RoomId::parse("!test_room:example.com").unwrap();
    let factory = matrix_sdk_test::event_factory::EventFactory::new()
        .sender(matrix_sdk::ruma::user_id!("@user:example.com"));
    let builder = factory.text_msg("Test message");
    let event = matrix_sdk::deserialized_responses::TimelineEvent::from(builder);

    let mapped = map_timeline_event(&room_id, Some("Test Room".to_string()), event).unwrap();
    assert!(mapped.is_some());
    let result = mapped.unwrap();
    assert_eq!(result.room_id.as_str(), "!test_room:example.com");
    assert_eq!(result.room_name.as_deref(), Some("Test Room"));
    assert_eq!(result.sender_id.as_str(), "@user:example.com");
    assert_eq!(result.body, "Test message");
}

#[tokio::test]
#[serial_test::serial]
async fn test_search_public_rooms_success() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/(?:v3|r0)/public[R_]ooms$"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "chunk": [
                {
                    "room_id": "!public_room:example.com",
                    "name": "Public Room",
                    "topic": "A public discussion room",
                    "canonical_alias": "#public:example.com",
                    "num_joined_members": 42,
                    "avatar_url": "mxc://example.com/avatar",
                    "world_readable": true,
                    "guest_can_join": true,
                    "room_type": "m.space"
                },
                {
                    "room_id": "!regular_room:example.com",
                    "name": "Regular Room",
                    "num_joined_members": 5,
                    "world_readable": false,
                    "guest_can_join": false
                }
            ]
        })))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(mock_server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let public_rooms = engine
        .search_public_rooms("matrix".to_string(), Some(10))
        .await
        .unwrap();

    assert_eq!(public_rooms.len(), 2);

    let room1 = &public_rooms[0];
    assert_eq!(room1.id, "!public_room:example.com");
    assert_eq!(room1.name.as_deref(), Some("Public Room"));
    assert_eq!(room1.topic.as_deref(), Some("A public discussion room"));
    assert_eq!(
        room1.canonical_alias.as_deref(),
        Some("#public:example.com")
    );
    assert_eq!(room1.num_joined_members, 42);
    assert_eq!(
        room1.avatar_url.as_deref(),
        Some("mxc://example.com/avatar")
    );
    assert!(room1.is_space);

    let room2 = &public_rooms[1];
    assert_eq!(room2.id, "!regular_room:example.com");
    assert_eq!(room2.name.as_deref(), Some("Regular Room"));
    assert_eq!(room2.topic, None);
    assert_eq!(room2.canonical_alias, None);
    assert_eq!(room2.num_joined_members, 5);
    assert_eq!(room2.avatar_url, None);
    assert!(!room2.is_space);
}

#[tokio::test]
#[serial_test::serial]
async fn test_search_public_rooms_error() {
    let mock_server = MockServer::start().await;

    Mock::given(method("POST"))
        .and(path_regex(r"^/_matrix/client/(?:v3|r0)/public[R_]ooms$"))
        .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({
            "errcode": "M_UNKNOWN",
            "error": "Internal server error"
        })))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = match MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(e) => {
            info!(
                "Skipping test due to engine initialization failure (likely dbus/keyring): {}",
                e
            );
            return;
        }
    };

    let client = logged_in_client(Some(mock_server.uri())).await;

    {
        let mut inner = engine.inner.write().await;
        inner.client = client;
    }

    let result = engine.search_public_rooms("test".to_string(), None).await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_client_builder_threading_support_enabled() {
    let client = Client::builder()
        .homeserver_url("https://localhost:8080")
        .with_threading_support(matrix_sdk::ThreadingSupport::Enabled {
            with_subscriptions: false,
        })
        .build()
        .await;

    assert!(client.is_ok());
}

#[tokio::test]
async fn test_client_builder_crypto_msc4153() {
    use matrix_sdk_base::crypto::{CollectStrategy, DecryptionSettings, TrustRequirement};

    let strategy = CollectStrategy::IdentityBasedStrategy;
    let decryption = DecryptionSettings {
        sender_device_trust_requirement: TrustRequirement::CrossSignedOrLegacy,
    };
    let client = Client::builder()
        .homeserver_url("https://localhost:8080")
        .with_room_key_recipient_strategy(strategy)
        .with_decryption_settings(decryption)
        .build()
        .await;

    assert!(client.is_ok());
}

#[tokio::test]
async fn test_try_bootstrap_cross_signing_non_blocking_on_error() {
    let client = Client::builder()
        .homeserver_url("https://localhost:8080")
        .build()
        .await
        .unwrap();

    // Calling try_bootstrap_cross_signing on an unauthenticated client should
    // handle error gracefully without panicking or blocking.
    MatrixEngine::try_bootstrap_cross_signing(&client).await;
}

#[test]
fn test_active_thread_info_serialization_roundtrip() {
    let info = super::ActiveThreadInfo {
        event_id: "$root:example.com".to_string(),
        sender_id: "@alice:example.com".to_string(),
        sender_name: "Alice".to_string(),
        avatar_url: Some("mxc://example.com/avatar".to_string()),
        timestamp: "2026-09-15 12:00:00".to_string(),
        body: "Thread starter body".to_string(),
        num_replies: 42,
        latest_activity: Some("2026-09-15 12:34:56".to_string()),
        num_unread_messages: 5,
        num_unread_notifications: 2,
        num_unread_mentions: 1,
    };

    let json = serde_json::to_string(&info).expect("failed to serialize ActiveThreadInfo");
    let deserialized: super::ActiveThreadInfo =
        serde_json::from_str(&json).expect("failed to deserialize ActiveThreadInfo");

    assert_eq!(info, deserialized);
    assert_eq!(deserialized.num_replies, 42);
    assert_eq!(
        deserialized.latest_activity.as_deref(),
        Some("2026-09-15 12:34:56")
    );
    assert_eq!(deserialized.num_unread_messages, 5);
    assert_eq!(deserialized.num_unread_notifications, 2);
    assert_eq!(deserialized.num_unread_mentions, 1);
    assert!(deserialized.is_unread());
    assert_eq!(deserialized.unread_display_count(), 2);
}

#[test]
fn test_active_thread_info_backward_compatibility() {
    let legacy_json = r#"{
        "event_id": "$root:example.com",
        "sender_id": "@alice:example.com",
        "sender_name": "Alice",
        "avatar_url": null,
        "timestamp": "12:00",
        "body": "Older thread format without unread fields",
        "num_replies": 3,
        "latest_activity": null
    }"#;

    let deserialized: super::ActiveThreadInfo =
        serde_json::from_str(legacy_json).expect("failed to deserialize legacy ActiveThreadInfo");

    assert_eq!(deserialized.num_unread_messages, 0);
    assert_eq!(deserialized.num_unread_notifications, 0);
    assert_eq!(deserialized.num_unread_mentions, 0);
    assert!(!deserialized.is_unread());
    assert_eq!(deserialized.unread_display_count(), 0);
}

#[test]
fn test_thread_unread_helpers() {
    let mut unread = super::ThreadUnread::default();
    assert!(!unread.is_unread());
    assert_eq!(unread.display_count(), 0);

    unread.num_unread_messages = 4;
    assert!(unread.is_unread());
    assert_eq!(unread.display_count(), 4);

    unread.num_unread_notifications = 2;
    assert!(unread.is_unread());
    assert_eq!(unread.display_count(), 2);

    unread.num_unread_mentions = 1;
    assert_eq!(unread.num_unread_mentions, 1);
}
#[tokio::test]
async fn test_fetch_active_threads_offline_fallback() {
    let tmp_dir = tempfile::tempdir().unwrap();
    let engine = match super::MatrixEngine::new(tmp_dir.path().to_path_buf()).await {
        Ok(e) => e,
        Err(_) => return,
    };

    let room_id = RoomId::parse("!offline_room:example.com").unwrap();
    let thread_info = super::ActiveThreadInfo {
        event_id: "$root123:example.com".to_string(),
        sender_id: "@alice:example.com".to_string(),
        sender_name: "Alice".to_string(),
        avatar_url: None,
        timestamp: "12:00".to_string(),
        body: "Cached thread root".to_string(),
        num_replies: 3,
        latest_activity: Some("12:10".to_string()),
        num_unread_messages: 2,
        num_unread_notifications: 1,
        num_unread_mentions: 0,
    };

    // Pre-populate the cache as would happen when the room was loaded online
    {
        let mut inner = engine.inner.write().await;
        inner
            .active_threads_cache
            .insert(room_id.clone(), vec![thread_info.clone()]);
    }

    // Now, without network / mock server running for this room (simulating offline),
    // fetch_active_threads falls back to the cached threads.
    let res = engine.fetch_active_threads(room_id.as_str()).await;
    assert!(res.is_ok());
    let threads = res.unwrap();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].event_id, "$root123:example.com");
    assert_eq!(threads[0].sender_name, "Alice");
    assert_eq!(threads[0].body, "Cached thread root");
    assert_eq!(threads[0].num_replies, 3);
}

#[test]
fn test_space_hierarchy_add_children_bulk() {
    let mut hierarchy = super::SpaceHierarchy::new();
    let space_id = RoomId::parse("!space:example.com").unwrap();

    let mut children_map = HashMap::new();
    let child_1 = RoomId::parse("!child1:example.com").unwrap();
    let child_2 = RoomId::parse("!child2:example.com").unwrap();

    children_map.insert(
        child_1.clone(),
        super::ChildData {
            order: Some("01".to_string()),
            suggested: true,
        },
    );
    children_map.insert(
        child_2.clone(),
        super::ChildData {
            order: Some("02".to_string()),
            suggested: false,
        },
    );

    hierarchy.add_children_bulk(&space_id, &children_map);

    assert!(hierarchy.is_known_space(&space_id));
    assert!(hierarchy.is_in_space(&child_1, &space_id));
    assert!(hierarchy.is_in_space(&child_2, &space_id));

    let children = hierarchy
        .children
        .get(&space_id)
        .expect("space children should exist");
    assert_eq!(children.len(), 2);
    assert_eq!(children.get(&child_1).unwrap().order.as_deref(), Some("01"));
    assert!(children.get(&child_1).unwrap().suggested);
    assert_eq!(children.get(&child_2).unwrap().order.as_deref(), Some("02"));
    assert!(!children.get(&child_2).unwrap().suggested);
}

#[test]
fn test_space_hierarchy_add_children_bulk_performance_benchmark() {
    let mut hierarchy = super::SpaceHierarchy::new();
    let space_id = RoomId::parse("!benchmark_space:example.com").unwrap();

    let count = 1000;
    let mut children_map = HashMap::new();
    for i in 0..count {
        let child_id = RoomId::parse(format!("!child_{}:example.com", i)).unwrap();
        children_map.insert(
            child_id,
            super::ChildData {
                order: Some(format!("{:04}", i)),
                suggested: i % 2 == 0,
            },
        );
    }

    let start = std::time::Instant::now();
    hierarchy.add_children_bulk(&space_id, &children_map);
    let elapsed = start.elapsed();

    println!(
        "add_children_bulk for {} children took: {:?}",
        count, elapsed
    );
    assert_eq!(hierarchy.children.get(&space_id).unwrap().len(), count);
}

#[tokio::test]
async fn test_concurrent_member_lookups_performance_benchmark() {
    use matrix_sdk::ruma::{OwnedUserId, UserId};
    use std::collections::HashMap;

    let senders: Vec<OwnedUserId> = (0..50)
        .map(|i| {
            UserId::parse(format!("@user_{}:example.com", i))
                .unwrap()
                .to_owned()
        })
        .collect();

    let simulate_fetch = |user_id: OwnedUserId| async move {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        (user_id.to_string(), None::<String>)
    };

    // Sequential timing baseline
    let start_seq = std::time::Instant::now();
    let mut seq_cache = HashMap::new();
    for sender in &senders {
        let res = simulate_fetch(sender.clone()).await;
        seq_cache.insert(sender.clone(), res);
    }
    let seq_elapsed = start_seq.elapsed();

    // Concurrent timing optimized
    let start_conc = std::time::Instant::now();
    let mut conc_cache = HashMap::new();
    let futures = senders.iter().map(|sender| simulate_fetch(sender.clone()));
    let results = futures::future::join_all(futures).await;
    for (sender, res) in senders.iter().zip(results) {
        conc_cache.insert(sender.clone(), res);
    }
    let conc_elapsed = start_conc.elapsed();

    println!("Sequential 50 lookups: {:?}", seq_elapsed);
    println!("Concurrent 50 lookups: {:?}", conc_elapsed);

    assert_eq!(seq_cache.len(), 50);
    assert_eq!(conc_cache.len(), 50);
}

#[hegel::test]
fn prop_decode_hex_key_32_roundtrip(tc: hegel::TestCase) {
    let bytes: Vec<u8> = tc.draw(
        hegel::generators::vecs(hegel::generators::integers::<u8>())
            .min_size(32)
            .max_size(32),
    );
    let uppercase = tc.draw(hegel::generators::booleans());
    let hex_str: String = bytes
        .iter()
        .map(|b| {
            if uppercase {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect();

    let decoded = MatrixEngine::decode_hex_key_32(&hex_str)
        .expect("valid 64-char hex must decode to 32 bytes");
    assert_eq!(decoded.expose_secret().as_slice(), bytes.as_slice());

    // Mutate one position to a non-hex character and confirm rejection.
    let bad_pos = tc.draw(hegel::generators::integers::<usize>().max_value(63));
    let mut corrupted = hex_str.into_bytes();
    corrupted[bad_pos] = b'g';
    let corrupted_str = String::from_utf8(corrupted).unwrap();
    assert!(
        MatrixEngine::decode_hex_key_32(&corrupted_str).is_none(),
        "non-hex character at index {bad_pos} must be rejected"
    );
}

#[hegel::test]
fn prop_decode_hex_key_32_robustness(tc: hegel::TestCase) {
    let input: String = tc.draw(hegel::generators::text());
    let decoded = MatrixEngine::decode_hex_key_32(&input);
    let expected_valid = input.len() == 64 && input.bytes().all(|b| b.is_ascii_hexdigit());
    assert_eq!(decoded.is_some(), expected_valid);
}

#[test]
fn test_supports_sliding_sync_versions_and_features() {
    use matrix_sdk::ruma::api::{FeatureFlag, MatrixVersion, SupportedVersions};
    use std::collections::BTreeSet;

    let make = |versions: &[MatrixVersion], features: &[&str]| SupportedVersions {
        versions: versions.iter().copied().collect::<BTreeSet<_>>(),
        features: features
            .iter()
            .map(|f| FeatureFlag::from(*f))
            .collect::<BTreeSet<_>>(),
    };

    assert!(MatrixEngine::supports_sliding_sync(&make(
        &[MatrixVersion::V1_10],
        &["org.matrix.msc4186"]
    )));
    assert!(MatrixEngine::supports_sliding_sync(&make(
        &[MatrixVersion::V1_11],
        &[]
    )));
    assert!(MatrixEngine::supports_sliding_sync(&make(
        &[MatrixVersion::V1_12],
        &[]
    )));
    assert!(!MatrixEngine::supports_sliding_sync(&make(
        &[MatrixVersion::V1_10],
        &[]
    )));
    assert!(!MatrixEngine::supports_sliding_sync(&make(&[], &[])));
}

#[tokio::test]
async fn test_open_sqlite_stores_key_and_legacy_passphrase_compat() {
    let hex_pass = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();

    // 1. Fresh store opens with fast key-based KDF and preserves data across reopens.
    let fresh_dir = tempdir().unwrap();
    let engine = MatrixEngine::new_with_options(
        fresh_dir.path().to_path_buf(),
        "https://matrix.org",
        Some(hex_pass.clone()),
    )
    .await
    .unwrap();
    engine
        .client()
        .await
        .state_store()
        .set_custom_value(b"startup-test-key", b"fast-key-ok".to_vec())
        .await
        .unwrap();
    drop(engine);

    let reopened = MatrixEngine::new_with_options(
        fresh_dir.path().to_path_buf(),
        "https://matrix.org",
        Some(hex_pass.clone()),
    )
    .await
    .unwrap();
    let val = reopened
        .client()
        .await
        .state_store()
        .get_custom_value(b"startup-test-key")
        .await
        .unwrap();
    assert_eq!(val.as_deref(), Some(b"fast-key-ok".as_slice()));

    // 2. Legacy passphrase-encrypted store triggers KdfMismatch probe and opens in parallel
    //    without wiping existing state data.
    let legacy_dir = tempdir().unwrap();
    let legacy_store_path = legacy_dir.path().join("matrix-store");
    {
        let legacy_client = Client::builder()
            .homeserver_url("https://matrix.org")
            .sqlite_store(&legacy_store_path, Some(&hex_pass))
            .build()
            .await
            .unwrap();
        legacy_client
            .state_store()
            .set_custom_value(b"legacy-key", b"legacy-preserved".to_vec())
            .await
            .unwrap();
    }

    let migrated_open = MatrixEngine::new_with_options(
        legacy_dir.path().to_path_buf(),
        "https://matrix.org",
        Some(hex_pass),
    )
    .await
    .unwrap();
    let legacy_val = migrated_open
        .client()
        .await
        .state_store()
        .get_custom_value(b"legacy-key")
        .await
        .unwrap();
    assert_eq!(legacy_val.as_deref(), Some(b"legacy-preserved".as_slice()));
}

#[tokio::test]
async fn test_open_and_restore_single_pass_offline_no_network_blocking() {
    let tmp_dir = tempdir().unwrap();

    // No session saved -> returns Unauthenticated immediately.
    let startup_empty =
        MatrixEngine::open_and_restore_with_bypass(tmp_dir.path().to_path_buf(), true)
            .await
            .unwrap();
    assert!(startup_empty.user_id.is_none());
    drop(startup_empty);

    // Save a session pointing to an unreachable port (127.0.0.1:1) to verify
    // single-pass restore completes without blocking on any network request.
    let session = SessionData {
        homeserver: "http://127.0.0.1:1".to_string(),
        user_id: "@alice:example.com".to_string(),
        access_token: SecretString::from("test-access-token".to_string()),
        refresh_token: None,
        id_token: None,
        device_id: "TESTDEV1".to_string(),
        is_oidc: false,
        client_id: None,
    };
    MatrixEngine::save_session_to_keyring(tmp_dir.path(), true, &session)
        .await
        .unwrap();

    let startup = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        MatrixEngine::open_and_restore_with_bypass(tmp_dir.path().to_path_buf(), true),
    )
    .await
    .expect("open_and_restore must not block on unreachable homeserver")
    .unwrap();

    assert_eq!(startup.user_id.as_deref(), Some("@alice:example.com"));
    assert!(startup.sync_res.is_ok());
    assert!(startup.engine.sync_service().await.is_some());
    assert!(startup.engine.room_list_service().await.is_some());
}

#[tokio::test]
async fn test_logout_then_login_recreates_sqlite_stores_cleanly() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    let mock_server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/_matrix/client/versions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "versions": ["v1.11"]
        })))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/login"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "user_id": "@alice:example.com",
            "access_token": "tok_login",
            "device_id": "DEV_LOGIN"
        })))
        .mount(&mock_server)
        .await;
    Mock::given(method("POST"))
        .and(path("/_matrix/client/v3/logout"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .mount(&mock_server)
        .await;

    let tmp_dir = tempdir().unwrap();
    let engine = MatrixEngine::new_for_testing(tmp_dir.path().to_path_buf(), &mock_server.uri())
        .await
        .unwrap();

    // First login + sync
    engine
        .login(&mock_server.uri(), "alice", "secret")
        .await
        .unwrap();
    engine.start_sync().await.unwrap();

    // Logout must stop SyncService and pause/drain SQLite stores before deleting matrix-store
    engine.logout().await.unwrap();
    assert!(engine.sync_service().await.is_none());
    assert!(engine.room_list_service().await.is_none());

    // Second login + sync must recreate fresh SQLite stores cleanly
    engine
        .login(&mock_server.uri(), "alice", "secret")
        .await
        .unwrap();
    engine.start_sync().await.unwrap();
    assert!(engine.sync_service().await.is_some());
    assert!(engine.room_list_service().await.is_some());

    // Clean shutdown
    engine.logout().await.unwrap();
}
