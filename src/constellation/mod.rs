use crate::matrix;
use crate::settings;
use crate::utils::item::ConstellationItem;
use crate::utils::preview::PreviewEvent;

use anyhow::Result;
use cosmic::Core;
use cosmic::iced::widget::image;
use cosmic::widget::menu::action::MenuAction;
use eyeball_im::Vector;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::ruma::events::room::MediaSource;
use std::collections::HashMap;
use url::Url;

pub mod app;
pub use app::app;
mod handlers;
pub mod keybind;
pub(crate) mod scroll;
pub mod session_state;
mod state;
mod subscriptions;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EmojiPickerTab {
    #[default]
    Emojis,
    Stickers,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Tab {
    Room(std::sync::Arc<str>),
    Thread {
        room_id: std::sync::Arc<str>,
        root_id: matrix_sdk::ruma::OwnedEventId,
    },
    Search {
        room_id: Option<std::sync::Arc<str>>,
        query: String,
    },
}

impl Tab {
    pub fn room_id(&self) -> Option<&std::sync::Arc<str>> {
        match self {
            Tab::Room(room_id) => Some(room_id),
            Tab::Thread { room_id, .. } => Some(room_id),
            Tab::Search { room_id, .. } => room_id.as_ref(),
        }
    }

    pub fn is_thread(&self) -> bool {
        matches!(self, Tab::Thread { .. })
    }

    pub fn is_search(&self) -> bool {
        matches!(self, Tab::Search { .. })
    }

    pub fn thread_root(&self) -> Option<&matrix_sdk::ruma::OwnedEventId> {
        match self {
            Tab::Room(_) | Tab::Search { .. } => None,
            Tab::Thread { root_id, .. } => Some(root_id),
        }
    }

    pub fn search_query(&self) -> Option<&str> {
        match self {
            Tab::Search { query, .. } => Some(query),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SearchTabState {
    pub public_search_results: Vec<matrix::PublicRoom>,
    pub is_searching_public: bool,
    pub message_search_results: Vec<matrix::MessageSearchResult>,
    pub is_searching_messages: bool,
    pub search_has_more: bool,
    pub is_searching_more_messages: bool,
    pub global_message_search_results: Vec<matrix::MessageSearchResult>,
    pub is_searching_global_messages: bool,
    pub global_search_scope: matrix::GlobalSearchScope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchSuggestion {
    pub display_text: String,
    pub secondary_text: Option<String>,
    pub replacement: String,
    pub is_room: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrLoginStep {
    NotStarted,
    Initiating,
    ShowingQr,
    /// The other device scanned the QR; the UI must collect the two-digit
    /// check code from the user and submit it.
    AwaitingCheckCode,
    Authenticating,
    /// Transferring end-to-end encryption secrets from the existing device.
    SyncingSecrets,
    Success,
    Error,
}

/// Which login flow (if any) is currently in progress.
///
/// Replaces three booleans (`is_logging_in`, `is_oidc_logging_in`,
/// `is_qr_logging_in` + `qr_login_step`) that had to be kept mutually exclusive
/// by hand. With this enum, two flows being active at once is unrepresentable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthFlow {
    Idle,
    Password,
    Oidc,
    Qr { step: QrLoginStep },
}

/// What `RoomAliasResolved` should do with the resolved room ID.
///
/// Carried across the async alias-resolution hop so a single resolve path can
/// serve open-room, join-room, and open-event permalink targets.
#[derive(Debug, Clone)]
pub(crate) enum PendingAliasOp {
    /// Select the resolved room.
    OpenRoom,
    /// Join the resolved room (the link carried `action=join`).
    JoinRoom,
    /// Open the resolved room and scroll to this event (already-loaded only;
    /// Phase 3 adds the not-yet-loaded fetch path).
    OpenEvent(matrix_sdk::ruma::OwnedEventId),
}

/// A loaded video player plus the temp file backing it. Dropping the entry
/// stops the GStreamer pipeline and deletes the file.
#[cfg(feature = "video-player")]
#[derive(Debug)]
pub struct CachedVideo {
    pub(crate) video: iced_video_player::Video,
    _file: tempfile::NamedTempFile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainPane {
    Sidebar,
    Content,
}

pub const DEFAULT_SIDEBAR_RATIO: f32 = 0.25;

pub fn create_main_panes(ratio: f32) -> cosmic::widget::pane_grid::State<MainPane> {
    let sanitized_ratio = if ratio.is_finite() && (0.10..=0.85).contains(&ratio) {
        ratio
    } else {
        DEFAULT_SIDEBAR_RATIO
    };
    let pane_config = cosmic::widget::pane_grid::Configuration::Split {
        axis: cosmic::widget::pane_grid::Axis::Vertical,
        ratio: sanitized_ratio,
        a: Box::new(cosmic::widget::pane_grid::Configuration::Pane(
            MainPane::Sidebar,
        )),
        b: Box::new(cosmic::widget::pane_grid::Configuration::Pane(
            MainPane::Content,
        )),
    };
    cosmic::widget::pane_grid::State::with_configuration(pane_config)
}

/// Message composer, markdown preview, attachment, reply, and edit state.
pub(crate) struct ComposerState {
    pub(crate) content: cosmic::widget::text_editor::Content,
    pub(crate) preview_events: Vec<PreviewEvent>,
    pub(crate) preview_markdown: Vec<cosmic::widget::markdown::Item>,
    pub(crate) preview_links: Vec<(String, String)>,
    pub(crate) is_preview: bool,
    pub(crate) attachments: Vec<std::path::PathBuf>,
    pub(crate) replying_to: Option<ConstellationItem>,
    pub(crate) editing_item: Option<ConstellationItem>,
}

impl Default for ComposerState {
    fn default() -> Self {
        Self {
            content: cosmic::widget::text_editor::Content::new(),
            preview_events: Vec::new(),
            preview_markdown: Vec::new(),
            preview_links: Vec::new(),
            is_preview: false,
            attachments: Vec::new(),
            replying_to: None,
            editing_item: None,
        }
    }
}

/// Room side-panel visibility, loading flags, and fetched data (pinned messages,
/// room members, and active threads).
#[derive(Default)]
pub(crate) struct SidePanelsState {
    pub(crate) show_pinned: bool,
    pub(crate) is_loading_pinned: bool,
    pub(crate) pinned_events: std::collections::HashSet<matrix_sdk::ruma::OwnedEventId>,
    pub(crate) pinned_events_details: Vec<matrix::PinnedEventInfo>,
    pub(crate) show_members: bool,
    pub(crate) room_members: Vec<matrix::RoomMemberInfo>,
    pub(crate) is_loading_members: bool,
    pub(crate) show_active_threads: bool,
    pub(crate) is_loading_active_threads: bool,
    pub(crate) active_threads: Vec<matrix::ActiveThreadInfo>,
    pub(crate) thread_unreads:
        std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, matrix::ThreadUnread>,
}

/// Login, registration, and QR-login flow state.
pub(crate) struct LoginState {
    pub(crate) homeserver: String,
    pub(crate) username: String,
    pub(crate) password: String,
    pub(crate) auth_flow: AuthFlow,
    /// Raw MSC4108 QR payload bytes to render during `QrLoginStep::ShowingQr`.
    pub(crate) qr_code_bytes: Option<Vec<u8>>,
    /// Held while `QrLoginStep::AwaitingCheckCode`: the user submits the
    /// two-digit code via this sender.
    pub(crate) qr_check_code_sender:
        Option<matrix_sdk::authentication::oauth::qrcode::CheckCodeSender>,
    /// The user code to display during `WaitingForToken`, if any.
    pub(crate) qr_user_code: Option<String>,
    /// Buffer for the check-code text input.
    pub(crate) qr_check_code_input: String,
    pub(crate) is_registering_mode: bool,
    pub(crate) is_registering: bool,
}

impl Default for LoginState {
    fn default() -> Self {
        Self {
            homeserver: String::new(),
            username: String::new(),
            password: String::new(),
            auth_flow: AuthFlow::Idle,
            qr_code_bytes: None,
            qr_check_code_sender: None,
            qr_user_code: None,
            qr_check_code_input: String::new(),
            is_registering_mode: false,
            is_registering: false,
        }
    }
}

impl LoginState {
    pub(crate) fn with_default_homeserver() -> Self {
        Self {
            homeserver: "https://matrix.org".to_string(),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionVerificationPrompt {
    pub(crate) target_device_id: Option<std::sync::Arc<str>>,
}

pub struct Constellation {
    pub(crate) core: Core,
    pub(crate) matrix: Option<matrix::MatrixEngine>,
    pub(crate) sync_status: matrix::SyncStatus,
    pub(crate) room_list: Vec<matrix::RoomData>,
    /// Index of `room_list` by room id, rebuilt whenever `room_list` changes.
    /// Turns the per-frame `room_list.iter().find(|r| r.id == id)` scans into
    /// O(1) lookups.
    pub(crate) room_index: std::collections::HashMap<std::sync::Arc<str>, usize>,
    pub(crate) filtered_room_list: Vec<usize>,
    pub(crate) other_rooms: Vec<matrix::RoomData>,
    pub(crate) filtered_other_rooms: Vec<usize>,
    pub(crate) selected_room: Option<std::sync::Arc<str>>,
    pub(crate) open_tabs: Vec<Tab>,
    pub(crate) active_search: Option<Tab>,
    pub(crate) search_results: HashMap<Tab, SearchTabState>,
    pub(crate) tab_model: cosmic::widget::segmented_button::SingleSelectModel,
    /// A Matrix permalink that arrived before login; replayed once the session
    /// is restored. Set by `OpenMatrixLink` when `matrix` is `None`.
    pub(crate) pending_link: Option<String>,
    /// OIDC callback URL buffered when the app is cold-started before `matrix`
    /// engine is initialized. Replayed in `handle_engine_ready`.
    pub(crate) pending_oidc_callback: Option<Url>,
    /// An event a permalink asked us to scroll to, stashed while we wait for
    /// the target room's timeline to finish initialising. Consumed in the
    /// `TimelineInitFinished` handler: if the event is already in the loaded
    /// window we just scroll to it, otherwise we build an event-focused
    /// timeline around it.
    pub(crate) pending_event_focus: Option<matrix_sdk::ruma::OwnedEventId>,
    /// When set, the room is being viewed through an event-focused (permalink
    /// context) timeline instead of the live one. Drives the "viewing older
    /// messages" banner and selects the event-focused subscription. Cleared by
    /// `ReturnToLive` or a room switch.
    pub(crate) active_event_focus: Option<matrix_sdk::ruma::OwnedEventId>,
    /// Event currently highlighted in the main timeline after a permalink or
    /// in-room message jump. Cleared on room switch, `ReturnToLive`, or logout.
    pub(crate) highlighted_event: Option<matrix_sdk::ruma::OwnedEventId>,
    /// In-app "Open link…" dialog state. `Some(text)` shows the paste-link
    /// context drawer with that input value; `None` hides it.
    pub(crate) open_link_dialog: Option<String>,
    /// What to do once an in-flight room-alias resolution completes. Set just
    /// before kicking off `resolve_room_alias` so `RoomAliasResolved` knows
    /// whether to open the room, join it, or open an event in it.
    pub(crate) pending_alias_op: Option<PendingAliasOp>,
    pub(crate) timeline_items: Vector<ConstellationItem>,
    pub(crate) composer: ComposerState,
    pub(crate) user_id: Option<String>,
    pub(crate) media_cache: crate::utils::cache::BoundedCache<String, image::Handle>,
    pub(crate) og_cache: crate::utils::cache::BoundedCache<String, crate::utils::og::OgState>,
    /// Loaded in-app video players, keyed by mxc URL. Only populated when the
    /// `video-player` feature is enabled.
    #[cfg(feature = "video-player")]
    pub(crate) video_cache: HashMap<String, CachedVideo>,
    /// Mxc URLs of videos whose load is in flight, guarding against duplicate
    /// autoplay dispatches while a fetch is running.
    #[cfg(feature = "video-player")]
    pub(crate) loading_videos: std::collections::HashSet<String>,
    pub(crate) creating_room: bool,
    pub(crate) creating_space: bool,
    pub(crate) new_room_name: String,
    pub(crate) inviting_to_space: bool,
    pub(crate) invite_to_space_id: String,
    pub(crate) inviting_to_room: bool,
    pub(crate) invite_to_room_id: String,
    pub(crate) error: Option<String>,
    pub(crate) error_autoclose_deadline: Option<std::time::Instant>,
    pub(crate) login: LoginState,
    pub(crate) is_initializing: bool,
    /// Monotonically incremented across login/logout transitions so iced tears
    /// down and recreates `sync_subscription` against the new `Client` /
    /// `SyncService` / `RoomListService`.
    pub(crate) session_generation: u64,
    pub(crate) is_sync_indicator_active: bool,
    pub(crate) is_loading_more: bool,
    pub(crate) search_query: String,
    pub(crate) is_search_active: bool,
    pub(crate) search_suggestions: Vec<SearchSuggestion>,
    pub(crate) show_search_suggestions: bool,
    pub(crate) public_search_results: Vec<matrix::PublicRoom>,
    pub(crate) is_searching_public: bool,
    /// Server-side message search results (full room history, not just the
    /// loaded timeline window). Populated by `MessageSearchResults`.
    pub(crate) message_search_results: Vec<matrix::MessageSearchResult>,
    /// True while a server-side message search is in flight.
    pub(crate) is_searching_messages: bool,
    pub(crate) search_has_more: bool,
    pub(crate) is_searching_more_messages: bool,
    /// Monotonic counter used to discard stale in-flight message searches.
    /// Each launched search increments it; the async task captures the value
    /// at spawn time and the result is dropped if it no longer matches.
    /// Shared by the in-room and global message searches.
    pub(crate) search_generation: u64,
    /// Cross-room message search results. Populated by
    /// `GlobalMessageSearchResults` when no room is selected and a query is
    /// entered. Each hit carries its originating `room_id`/`room_name`.
    pub(crate) global_message_search_results: Vec<matrix::MessageSearchResult>,
    /// True while a cross-room message search is in flight.
    pub(crate) is_searching_global_messages: bool,
    /// Scope (All / DMs / Groups) for the cross-room message search.
    pub(crate) global_search_scope: matrix::GlobalSearchScope,
    pub(crate) new_room_is_video: bool,
    pub(crate) active_reaction_picker: Option<matrix::TimelineEventItemId>,
    pub(crate) active_thread_root: Option<matrix_sdk::ruma::OwnedEventId>,
    pub(crate) threaded_timeline_items: Vector<ConstellationItem>,
    pub(crate) joined_room_ids: std::collections::HashSet<std::sync::Arc<str>>,
    pub(crate) visited_room_ids: std::collections::HashSet<std::sync::Arc<str>>,
    pub(crate) is_first_time_joining: bool,
    pub(crate) needs_initial_scroll: bool,
    /// Complete per-timeline scroll, viewport, and anchored-reflow state.
    pub(crate) main_scroll: scroll::TimelineScrollState,
    pub(crate) thread_scroll: scroll::TimelineScrollState,
    /// Last scroll anchor per room (`Arc<str>` room id), captured when
    /// leaving a non-bottom room so returning to it restores the position.
    pub(crate) room_scroll_memory: HashMap<std::sync::Arc<str>, scroll::Anchor>,
    /// Anchor to restore once the selected room's timeline has been measured;
    /// armed by room selection when memory exists for the room.
    pub(crate) pending_room_restore: Option<scroll::Anchor>,
    /// Path where opened rooms and scroll anchors are persisted (`None` in unit
    /// tests unless explicitly set to a tempdir).
    pub(crate) session_state_path: Option<std::path::PathBuf>,
    /// Base directory for the on-disk space/room avatar cache (`None` in unit
    /// tests unless explicitly set to a tempdir).
    pub(crate) avatar_cache_dir: Option<std::path::PathBuf>,
    /// Debounce deadline for flushing scroll-position updates to disk.
    pub(crate) session_state_save_deadline: Option<std::time::Instant>,
    /// Bumped on room switches and timeline resets so in-flight row
    /// measurements can be recognized as stale.
    pub(crate) scroll_generation: u64,
    pub(crate) is_room_list_open: bool,
    pub(crate) selected_space: Option<OwnedRoomId>,
    /// libcosmic nav bar model listing "All rooms" plus every joined space.
    /// Rebuilt whenever `room_list` changes; the active item mirrors
    /// `selected_space` (`None` = "All rooms" entry at position 0).
    pub(crate) space_nav_model: cosmic::widget::nav_bar::Model,
    /// Hash of (id, name, avatar_url) over the current joined spaces; gates
    /// `rebuild_space_nav_model` so the model keeps stable entity ids unless
    /// the space list actually changes. `None` until the first build.
    pub(crate) space_nav_fingerprint: Option<u64>,
    pub(crate) space_nav_dirty: bool,
    pub(crate) settings_stack: Vec<SettingsPanel>,
    pub(crate) user_settings: settings::user::State,
    pub(crate) room_settings: settings::room::State,
    pub(crate) space_settings: settings::space::State,
    pub(crate) app_settings: settings::app::State,
    pub(crate) call_participants: HashMap<std::sync::Arc<str>, Vec<matrix_sdk::ruma::OwnedUserId>>,
    pub(crate) fullscreen_image: Option<image::Handle>,
    pub(crate) emoji_search_query: String,
    pub(crate) selected_emoji_group: Option<emojis::Group>,
    pub(crate) is_composer_emoji_picker_active: bool,
    pub(crate) emoji_picker_tab: EmojiPickerTab,
    pub(crate) room_image_packs: HashMap<matrix_sdk::ruma::OwnedRoomId, Vec<matrix::ImagePack>>,
    pub(crate) user_image_packs: Vec<matrix::ImagePack>,
    pub(crate) global_pack_rooms: std::collections::BTreeMap<
        matrix_sdk::ruma::OwnedRoomId,
        std::collections::BTreeMap<
            String,
            matrix_sdk::ruma::events::image_pack::rooms::RoomImagePackMeta,
        >,
    >,
    pub(crate) active_custom_emojis: Vec<matrix::ImagePackItem>,
    pub(crate) active_stickers: Vec<matrix::ImagePackItem>,
    pub(crate) room_name_cache: std::collections::HashMap<std::sync::Arc<str>, String>,
    pub(crate) thread_counts: std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
    pub(crate) event_id_to_index: std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
    pub(crate) thread_root_to_last_index:
        std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
    pub(crate) panels: SidePanelsState,
    pub(crate) panes: cosmic::widget::pane_grid::State<MainPane>,
    pub(crate) sidebar_ratio: f32,
    /// Active keyboard bindings (defaults + user overrides).
    pub(crate) keybinds: keybind::Bindings,
    /// Shortcuts settings page state.
    pub(crate) shortcuts: settings::shortcuts::State,
    /// Active keyboard list-selection, if any.
    pub(crate) list_selection: Option<ListSelection>,
    /// Prompt banner state if the current session is not cross-signed but other
    /// verified devices exist.
    pub(crate) session_verification_prompt: Option<SessionVerificationPrompt>,
    /// Active identity verification violations detected for contacts.
    pub(crate) identity_violations: Vec<matrix_sdk::ruma::OwnedUserId>,
}

#[derive(Debug, Clone)]
pub enum Message {
    PaneResized(cosmic::widget::pane_grid::ResizeEvent),
    Matrix(matrix::MatrixEvent),
    RoomSelected(std::sync::Arc<str>),
    TabActivated(cosmic::widget::segmented_button::Entity),
    TabClosed(cosmic::widget::segmented_button::Entity),
    CloseTab(Tab),
    CloseRoom(std::sync::Arc<str>),
    CopyActiveRoomLink,
    CloseActiveRoom,
    EngineReady(Result<matrix::MatrixEngine, matrix::SyncError>),
    StartupReady(Result<matrix::StartupResult, matrix::SyncError>),
    ComposerChanged(String),
    ComposerAction(cosmic::widget::text_editor::Action),
    TogglePreview,
    SendMessage,
    ShareLocation,
    LocationRetrieved(Result<(f64, f64), String>),
    MessageSent(Result<(), String>),
    MessageEdited(Result<(), String>),
    MessageRedacted(Result<(), String>),
    AddAttachment,
    AttachmentsSelected(Vec<std::path::PathBuf>),
    DndFileTransfer(String),
    DndFileTransferFinished(Result<Vec<String>, String>),
    DndDataReceived(String, Vec<u8>),
    RemoveAttachment(usize),
    AttachmentSent(std::path::PathBuf, Result<(), String>),
    ToggleReaction(matrix::TimelineEventItemId, String),
    ReactionToggled(Result<(), String>),
    OpenReactionPicker(Option<matrix::TimelineEventItemId>),
    EmojiSearchQueryChanged(String),
    SelectEmojiGroup(Option<emojis::Group>),
    ToggleEmojiPicker,
    InsertEmoji(String),
    EmojiPickerSelected(&'static str),
    SelectEmojiPickerTab(EmojiPickerTab),
    SendSticker {
        body: String,
        url: String,
        width: Option<u32>,
        height: Option<u32>,
    },
    StickerSent(Result<(), String>),
    LoadRoomImagePacks(matrix_sdk::ruma::OwnedRoomId),
    RoomImagePacksLoaded(
        matrix_sdk::ruma::OwnedRoomId,
        Result<Vec<matrix::ImagePack>, String>,
    ),
    LoadAccountImagePacks,
    AccountImagePacksLoaded(Result<matrix::AccountImagePacksData, String>),

    LoadMoreFinished(Result<(), String>),
    /// Row geometry of a timeline measured from the live widget tree (see
    /// `constellation::scroll`). Consumed to apply anchor-based restores.
    /// `generation` discards measurements for a room that was already left.
    TimelineMeasured {
        is_thread: bool,
        generation: u64,
        viewport_width: f32,
        viewport_height: f32,
        content_height: f32,
        rows: Vec<(String, f32)>,
    },
    /// Drives deferred scroll restores (measurement / END re-snap) whose
    /// deadlines passed. Ticks continuously so restores fire without any
    /// user input.
    RestoreTick,
    TimelineScrolled(cosmic::iced::widget::scrollable::Viewport, bool),
    UserReady(Option<String>, Result<(), matrix::SyncError>),
    FetchMedia(MediaSource),
    MediaFetched(String, Result<Vec<u8>, String>),
    MediaFetchedBatch(Vec<(String, Result<Vec<u8>, String>)>),
    FetchOgPreview(String),
    OgPreviewFetched(String, Option<crate::utils::og::OgPreview>),
    /// Save a received media attachment (file/video/audio) to disk. Carries the
    /// media source (plain or encrypted) plus a suggested filename.
    SaveMedia {
        source: MediaSource,
        filename: String,
    },
    /// Result of a save-to-disk operation. `Ok(None)` = user cancelled the file
    /// chooser; `Ok(Some(path))` = saved successfully.
    MediaSaved(Result<Option<std::path::PathBuf>, String>),
    /// Fetch a received video and start in-app playback.
    #[cfg(feature = "video-player")]
    PlayVideo {
        source: MediaSource,
        mxc_url: String,
        filename: String,
        /// Autoplayed videos loop and start muted (GIF-style); manual plays
        /// keep audio and play once.
        autoplay: bool,
    },
    /// A video finished loading into a player. The slot carries the freshly
    /// built player exactly once; the handler `take()`s it on delivery.
    #[cfg(feature = "video-player")]
    VideoReady(
        String,
        Result<std::sync::Arc<std::sync::Mutex<Option<CachedVideo>>>, String>,
    ),
    /// Toggle pause/play on a loaded video player. Carries the mxc URL key.
    #[cfg(feature = "video-player")]
    ToggleVideoPause(String),
    /// GStreamer reported a playback error for a video; carries the error text.
    #[cfg(feature = "video-player")]
    VideoPlaybackError(String),
    CreateRoom(String),
    RoomCreated(Result<String, String>),
    CreateSpace(String),
    SpaceCreated(Result<String, String>),
    NewRoomNameChanged(String),
    ToggleCreateRoom,
    ToggleCreateSpace,
    ToggleInviteToSpace,
    InviteToSpaceIdChanged(String),
    InviteToSpace,
    SpaceUserInvited(Result<(), String>),
    ToggleInviteToRoom,
    InviteToRoomIdChanged(String),
    InviteToRoom,
    RoomUserInvited(Result<(), String>),
    DismissError,
    LoginHomeserverChanged(String),
    LoginUsernameChanged(String),
    LoginPasswordChanged(String),
    SubmitLogin,
    LoginFinished(Result<String, matrix::SyncError>),
    ToggleLoginMode,
    SubmitRegister,
    RegisterFinished(Result<String, matrix::SyncError>),
    SelectSpace(Option<std::sync::Arc<str>>),
    CloseSpaceSwitcher,
    SpaceChildrenFetched(OwnedRoomId, Result<Vec<matrix::RoomData>, String>),
    OpenThread(matrix_sdk::ruma::OwnedEventId),
    CloseThread,
    StartReply(matrix::TimelineEventItemId),
    CancelReply,
    StartEdit(matrix::TimelineEventItemId),
    CancelEdit,
    RedactMessage(matrix::TimelineEventItemId),
    CopyMessageLink(matrix::TimelineEventItemId),
    CopyRoomLink(std::sync::Arc<str>),
    CopyToClipboard(Result<String, String>),
    DmRoomResolved(Result<matrix_sdk::ruma::OwnedRoomId, String>),
    MatrixThreadDiff(
        matrix_sdk::ruma::OwnedEventId,
        eyeball_im::VectorDiff<std::sync::Arc<matrix::TimelineItem>>,
    ),
    MatrixThreadReset(matrix_sdk::ruma::OwnedEventId),
    MatrixThreadInitFinished(matrix_sdk::ruma::OwnedEventId),
    SpaceFilterUpdated,
    NoOp,
    SubmitOidcLogin,
    CancelOidcLogin,
    OidcLoginStarted(Result<Url, String>),
    OidcCallback(Url),
    OpenMatrixLink(String),
    /// Toggle the in-app "Open link…" paste dialog open/closed.
    ToggleOpenLink,
    /// The paste-link dialog input changed.
    OpenLinkTextChanged(String),
    /// Submit the paste-link dialog; carries the raw link text.
    SubmitOpenLink(String),
    RoomAliasResolved(Box<Result<OwnedRoomId, String>>),
    StartQrLogin,
    CancelQrLogin,
    /// A progress event from the MSC4108 QR-login background task.
    QrLoginProgress(matrix::QrLoginProgress),
    /// The check-code text input changed during `AwaitingCheckCode`.
    QrCheckCodeChanged(String),
    /// Submit the entered check code back to the QR-login task.
    SubmitQrCheckCode,
    JoinRoom(std::sync::Arc<str>),
    RoomJoined(Result<OwnedRoomId, String>),
    Logout,
    LogoutFinished,
    OpenSettings(SettingsPanel),
    CloseSettings,
    SettingsBack,
    UserSettings(settings::user::Message),
    RoomSettings(settings::room::Message),
    SpaceSettings(settings::space::Message),
    AppSettings(settings::app::Message),
    AppSettingChanged,
    ToggleMembersPanel,
    MembersFetched(Result<Vec<matrix::RoomMemberInfo>, String>),
    TogglePinnedPanel,
    PinnedEventsFetched(Result<Vec<matrix::PinnedEventInfo>, String>),
    ToggleActiveThreadsPanel,
    ActiveThreadsFetched(Result<Vec<matrix::ActiveThreadInfo>, String>),
    ThreadInfoUpdated {
        room_id: std::sync::Arc<str>,
        root_id: matrix_sdk::ruma::OwnedEventId,
        unread: matrix::ThreadUnread,
    },
    UnpinMessage(matrix_sdk::ruma::OwnedEventId),
    ToggleSearch,
    SearchQueryChanged(String),
    SubmitSearch,
    /// Public rooms / spaces directory search results. Carries the generation
    /// captured at task spawn so stale results can be discarded (debounce).
    PublicSearchResults(u64, Result<Vec<matrix::PublicRoom>, String>),
    /// Server-side message search results for the in-room search. Carries the
    /// generation captured at task spawn so stale results can be discarded.
    MessageSearchResults(
        u64,
        Result<(Vec<matrix::MessageSearchResult>, bool), String>,
    ),
    LoadMoreMessageSearch,
    MessageSearchMoreResults(Result<(Vec<matrix::MessageSearchResult>, bool), String>),
    /// Cross-room (global) message search results. Same generation guard as
    /// `MessageSearchResults` (both share `search_generation`).
    GlobalMessageSearchResults(u64, Result<Vec<matrix::MessageSearchResult>, String>),
    /// Change the scope (All / DMs / Groups) of the cross-room message search.
    /// Re-fires the current query under the new scope.
    SetGlobalSearchScope(matrix::GlobalSearchScope),
    SearchApplySuggestion(String),
    SearchDismissSuggestions,
    NewRoomIsVideoChanged(bool),
    JumpToMessage(matrix_sdk::ruma::OwnedEventId),
    /// Jump to a message from a search hit, choosing the right path depending
    /// on whether it is already in the live timeline window: scroll if loaded,
    /// otherwise build an event-focused timeline via `LoadEventContext`.
    JumpToMessageOrLoadContext(matrix_sdk::ruma::OwnedEventId),
    /// Open a (possibly different) room and jump to one of its events, e.g.
    /// from a cross-room message search hit. Dispatched by `OpenRoomEvent` as
    /// a follow-up to `RoomSelected` so the focus lands *after* `RoomSelected`
    /// clears it (see `Message::OpenRoomEvent`).
    SetPendingEventFocus(matrix_sdk::ruma::OwnedEventId),
    /// Open a room and jump to one of its events. Used by cross-room message
    /// search result cards and event permalinks.
    OpenRoomEvent {
        room_id: std::sync::Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
    },
    /// Result of checking whether a permalink's target room is joined.
    PermalinkEventRoomChecked {
        room_id: std::sync::Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
        is_joined: bool,
    },
    /// Build an event-focused (permalink context) timeline around an event not
    /// present in the live window, then scroll to it.
    LoadEventContext(matrix_sdk::ruma::OwnedEventId),
    /// Result of building an event-focused timeline for `(room_id, event_id)`.
    EventContextLoaded(
        std::sync::Arc<str>,
        matrix_sdk::ruma::OwnedEventId,
        Result<(), String>,
    ),
    /// Leave the event-focused (permalink context) timeline and restore the
    /// live one at the bottom. Emitted by the "Jump to newest" banner button.
    ReturnToLive,
    JoinCall,
    LeaveCall,
    CallJoined(Result<(), String>),
    CallLeft(Result<(), String>),
    OpenUrl(String),
    OpenImage(image::Handle),
    CloseImage,

    /// A global keyboard shortcut was triggered (see [`keybind`]).
    ShortcutTriggered(keybind::ShortcutAction),
    /// Move the active list selection by a relative amount (arrows/Home/End).
    SelectionMove(i32),
    /// Activate the currently keyboard-selected list entry.
    SelectionCommit,
    /// Leave list-selection mode without activating anything.
    SelectionCancel,
    /// Forwarded to the shortcuts settings page.
    Shortcuts(settings::shortcuts::Message),
    /// Commit the shortcuts page draft into config + live bindings.
    ShortcutsSaved,
    /// Triggered when the current session is not cross-signed but other verified
    /// devices exist on the account to verify against.
    SessionVerificationNeeded(Option<std::sync::Arc<str>>),
    /// Dismiss the session verification prompt banner.
    DismissSessionVerificationPrompt,
    /// An identity verification violation was detected for a user.
    IdentityViolationDetected(matrix_sdk::ruma::OwnedUserId),
    /// Dismiss the identity violation alert banner for a user.
    DismissIdentityViolation(matrix_sdk::ruma::OwnedUserId),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SettingsPanel {
    App,
    AppAppearance,
    AppNotifications,
    AppMaintenance,
    About,
    User,
    UserProfile,
    UserNotifications,
    UserPrivacy,
    UserSessions,
    UserVerification,
    UserAccount,
    UserPacks,
    Room,
    RoomProfile,
    RoomNotifications,
    RoomSecurity,
    RoomPacks,
    Permissions,
    Space,
    SpaceProfile,
    SpaceAccess,
    Members,
    Pinned,
    ActiveThreads,
    ManageRoomMembers,
    ManageSpaceRooms,
    Shortcuts,
}

impl SettingsPanel {
    pub fn title(&self) -> String {
        match self {
            SettingsPanel::App => crate::fl!("app-settings"),
            SettingsPanel::AppAppearance => crate::fl!("app-appearance-display"),
            SettingsPanel::AppNotifications => crate::fl!("app-notifications-diagnostics"),
            SettingsPanel::AppMaintenance => crate::fl!("app-maintenance-shortcuts"),
            SettingsPanel::About => crate::fl!("about"),
            SettingsPanel::User => crate::fl!("user-settings"),
            SettingsPanel::UserProfile => crate::fl!("user-profile-identity"),
            SettingsPanel::UserNotifications => crate::fl!("user-notifications"),
            SettingsPanel::UserPrivacy => crate::fl!("user-privacy"),
            SettingsPanel::UserSessions => crate::fl!("sessions-and-encryption"),
            SettingsPanel::UserVerification => crate::fl!("verification"),
            SettingsPanel::UserAccount => crate::fl!("account-and-security"),
            SettingsPanel::UserPacks => crate::fl!("stickers-and-emojis"),
            SettingsPanel::Room => crate::fl!("room-settings"),
            SettingsPanel::RoomProfile => crate::fl!("room-profile-title"),
            SettingsPanel::RoomNotifications => crate::fl!("room-notifications-title"),
            SettingsPanel::RoomSecurity => crate::fl!("room-security-title"),
            SettingsPanel::RoomPacks => crate::fl!("room-packs-title"),
            SettingsPanel::Permissions => crate::fl!("permissions"),
            SettingsPanel::Space => crate::fl!("space-settings"),
            SettingsPanel::SpaceProfile => crate::fl!("space-profile-title"),
            SettingsPanel::SpaceAccess => crate::fl!("space-access-title"),
            SettingsPanel::Members => crate::fl!("room-members"),
            SettingsPanel::Pinned => crate::fl!("pinned-messages"),
            SettingsPanel::ActiveThreads => crate::fl!("active-threads"),
            SettingsPanel::ManageRoomMembers => crate::fl!("manage-members"),
            SettingsPanel::ManageSpaceRooms => crate::fl!("manage-spaces-users"),
            SettingsPanel::Shortcuts => crate::fl!("shortcuts-title"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum MenuAct {
    AppSettings,
    UserSettings,
    About,
    Logout,
    OpenLink,
    CreateRoom,
    CreateSpace,
    SpaceSettings,
    SpaceInvite,
    RoomSettings,
    RoomInvite,
    ManageRoomMembers,
    ManageSpaceRooms,
    JoinCall,
    LeaveCall,
    TogglePinnedPanel,
    ToggleMembersPanel,
    ToggleActiveThreadsPanel,
    CopyRoomLink,
    CloseRoom,
    CloseSpaceSwitcher,
}

/// Keyboard selection state for the "Selection to Rooms" / "Selection to
/// Space Switcher" shortcuts.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ListSelection {
    /// Keyboard-selection over the sidebar's room list; `ids` snapshots the
    /// selectable rooms in display order at selection time.
    Rooms {
        ids: Vec<std::sync::Arc<str>>,
        index: usize,
    },
    /// Keyboard-selection over the space nav bar by display position.
    Spaces { position: u16 },
}

impl MenuAction for MenuAct {
    type Message = Message;
    fn message(&self) -> Self::Message {
        match self {
            MenuAct::AppSettings => Message::OpenSettings(SettingsPanel::App),
            MenuAct::UserSettings => Message::OpenSettings(SettingsPanel::User),
            MenuAct::About => Message::OpenSettings(SettingsPanel::About),
            MenuAct::Logout => Message::Logout,
            MenuAct::OpenLink => Message::ToggleOpenLink,
            MenuAct::CreateRoom => Message::ToggleCreateRoom,
            MenuAct::CreateSpace => Message::ToggleCreateSpace,
            MenuAct::SpaceSettings => Message::OpenSettings(SettingsPanel::Space),
            MenuAct::SpaceInvite => Message::ToggleInviteToSpace,
            MenuAct::RoomSettings => Message::OpenSettings(SettingsPanel::Room),
            MenuAct::RoomInvite => Message::ToggleInviteToRoom,
            MenuAct::ManageRoomMembers => Message::OpenSettings(SettingsPanel::ManageRoomMembers),
            MenuAct::ManageSpaceRooms => Message::OpenSettings(SettingsPanel::ManageSpaceRooms),
            MenuAct::JoinCall => Message::JoinCall,
            MenuAct::LeaveCall => Message::LeaveCall,
            MenuAct::TogglePinnedPanel => Message::TogglePinnedPanel,
            MenuAct::ToggleMembersPanel => Message::ToggleMembersPanel,
            MenuAct::ToggleActiveThreadsPanel => Message::ToggleActiveThreadsPanel,
            MenuAct::CopyRoomLink => Message::CopyActiveRoomLink,
            MenuAct::CloseRoom => Message::CloseActiveRoom,
            MenuAct::CloseSpaceSwitcher => Message::CloseSpaceSwitcher,
        }
    }
}

impl Constellation {
    pub fn active_tab(&self) -> Option<Tab> {
        if let Some(tab) = self.active_search.clone() {
            Some(tab)
        } else if let Some(room_id) = self.selected_room.clone() {
            if let Some(root_id) = self.active_thread_root.clone() {
                Some(Tab::Thread { room_id, root_id })
            } else {
                Some(Tab::Room(room_id))
            }
        } else {
            None
        }
    }
    pub fn build_config(&self) -> crate::settings::config::Config {
        crate::settings::config::Config {
            show_sync_indicator: self.app_settings.show_sync_indicator,
            send_typing_notifications: self.app_settings.send_typing_notifications,
            render_markdown: self.app_settings.render_markdown,
            compact_mode: self.app_settings.compact_mode,
            hide_threaded_messages: self.app_settings.hide_threaded_messages,
            autoplay_videos: self.app_settings.autoplay_videos,
            media_previews_display_policy: self.user_settings.media_previews_display_policy,
            invite_avatars_display_policy: self.user_settings.invite_avatars_display_policy,
            sidebar_ratio: self.sidebar_ratio,
            key_bindings: self.shortcuts.overrides.clone(),
        }
    }

    pub fn current_sidebar_ratio(&self) -> f32 {
        fn extract(node: &cosmic::widget::pane_grid::Node) -> Option<f32> {
            match node {
                cosmic::widget::pane_grid::Node::Split { ratio, .. } => Some(*ratio),
                _ => None,
            }
        }
        extract(self.panes.layout()).unwrap_or(self.sidebar_ratio)
    }

    #[cfg(test)]
    pub(crate) fn current_settings_panel(&self) -> Option<&SettingsPanel> {
        self.settings_stack.last()
    }

    pub(crate) fn is_user_settings_open(&self) -> bool {
        matches!(
            self.settings_stack.last(),
            Some(
                SettingsPanel::User
                    | SettingsPanel::UserProfile
                    | SettingsPanel::UserNotifications
                    | SettingsPanel::UserPrivacy
                    | SettingsPanel::UserSessions
                    | SettingsPanel::UserVerification
                    | SettingsPanel::UserAccount
                    | SettingsPanel::UserPacks
            )
        )
    }

    #[cfg(test)]
    pub(crate) fn is_room_settings_open(&self) -> bool {
        matches!(
            self.settings_stack.last(),
            Some(
                SettingsPanel::Room
                    | SettingsPanel::RoomProfile
                    | SettingsPanel::RoomNotifications
                    | SettingsPanel::RoomSecurity
                    | SettingsPanel::RoomPacks
                    | SettingsPanel::Permissions
                    | SettingsPanel::ManageRoomMembers
            )
        )
    }

    #[cfg(test)]
    pub(crate) fn is_space_settings_open(&self) -> bool {
        matches!(
            self.settings_stack.last(),
            Some(
                SettingsPanel::Space
                    | SettingsPanel::SpaceProfile
                    | SettingsPanel::SpaceAccess
                    | SettingsPanel::ManageSpaceRooms
            )
        )
    }

    #[cfg(test)]
    pub(crate) fn is_app_settings_open(&self) -> bool {
        matches!(
            self.settings_stack.last(),
            Some(
                SettingsPanel::App
                    | SettingsPanel::AppAppearance
                    | SettingsPanel::AppNotifications
                    | SettingsPanel::AppMaintenance
                    | SettingsPanel::About
            )
        )
    }
}

#[cfg(test)]
impl Constellation {
    pub fn mock() -> Self {
        let config = crate::settings::config::Config::default();
        crate::constellation::app::app(cosmic::Core::default(), config)
    }
}
