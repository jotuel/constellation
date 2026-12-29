//! Persistence of opened room tabs and per-room scroll anchors across app restarts.
//!
//! Stored as a single JSON file in the application data directory
//! (`fi.joonastuomi.Constellation/session_state.json`) rather than COSMIC Config,
//! since this is transient per-account UI session state that is cleared on logout.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Schema version for `session_state.json`.
pub const SESSION_STATE_VERSION: u32 = 1;

/// Persisted per-user UI session state (opened room tabs, active room,
/// and per-room anchor scroll positions).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionState {
    pub version: u32,
    /// Matrix user ID this snapshot belongs to; ignored on load if a
    /// different account signs in.
    pub user_id: String,
    /// Ordered list of opened room IDs (`Tab::Room`).
    pub open_rooms: Vec<String>,
    /// Currently selected room ID, if any.
    pub active_room: Option<String>,
    /// Cached display names for opened rooms so tabs render readable labels
    /// immediately before the initial `RoomDiff` arrives.
    #[serde(default)]
    pub room_names: HashMap<String, String>,
    /// Non-bottom scroll anchor `(row_key, intra_y)` per room ID.
    #[serde(default)]
    pub scroll_anchors: HashMap<String, (String, f32)>,
}

/// Default on-disk path for `session_state.json` under the XDG data directory.
pub fn default_path() -> Option<PathBuf> {
    dirs::data_dir().map(|d| {
        d.join("fi.joonastuomi.Constellation")
            .join("session_state.json")
    })
}

impl SessionState {
    /// Load and validate a persisted session state from `path`.
    /// Returns `None` if the file does not exist, cannot be parsed, or has an
    /// incompatible schema version.
    pub fn load_from(path: &Path) -> Option<Self> {
        let raw = match std::fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) => {
                tracing::warn!("Failed to read session state from {}: {e}", path.display());
                return None;
            }
        };

        let mut state: Self = match serde_json::from_str(&raw) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!("Failed to parse session state from {}: {e}", path.display());
                return None;
            }
        };

        if state.version != SESSION_STATE_VERSION {
            tracing::info!(
                "Ignoring session state with unsupported version {} (expected {})",
                state.version,
                SESSION_STATE_VERSION
            );
            return None;
        }

        // Sanitize scroll anchors: drop any non-finite or negative intra-row offsets.
        state
            .scroll_anchors
            .retain(|_, (key, intra_y)| !key.is_empty() && intra_y.is_finite() && *intra_y >= 0.0);

        Some(state)
    }

    /// Atomically write this session state to `path` (temp file + rename).
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("create_dir_all: {e}"))?;
        }

        let json = serde_json::to_string_pretty(self).map_err(|e| format!("serialize: {e}"))?;
        let tmp_path = path.with_extension("json.tmp");

        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp_path)
                .map_err(|e| format!("open temp file: {e}"))?;
            file.write_all(json.as_bytes())
                .map_err(|e| format!("write temp file: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("sync temp file: {e}"))?;
        }
        #[cfg(not(unix))]
        {
            std::fs::write(&tmp_path, json.as_bytes())
                .map_err(|e| format!("write temp file: {e}"))?;
        }

        std::fs::rename(&tmp_path, path).map_err(|e| format!("rename temp file: {e}"))?;
        Ok(())
    }
}

/// Remove the persisted session state file if it exists.
pub fn clear_at(path: &Path) {
    if let Err(e) = std::fs::remove_file(path)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(
            "Failed to remove session state file {}: {e}",
            path.display()
        );
    }
}

/// Debounce window before flushing scroll-position changes to disk.
const SCROLL_SAVE_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(2);

impl crate::Constellation {
    /// Build a serializable snapshot of the currently opened room tabs and
    /// their non-bottom scroll anchors. Returns `None` when logged out.
    pub(crate) fn snapshot_session_state(&self) -> Option<SessionState> {
        let user_id = self.user_id.as_ref()?.clone();

        let mut open_rooms = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for tab in &self.open_tabs {
            if let crate::constellation::Tab::Room(room_id) = tab
                && seen.insert(room_id.clone())
            {
                open_rooms.push(room_id.to_string());
            }
        }

        let active_room = self
            .selected_room
            .as_ref()
            .filter(|id| seen.contains(*id))
            .map(|id| id.to_string());

        let mut room_names = HashMap::new();
        let mut scroll_anchors = HashMap::new();
        for room_id in &seen {
            if let Some(name) = self.get_room_name(room_id) {
                room_names.insert(room_id.to_string(), name.to_string());
            }
            if let Some(anchor) = self.room_scroll_memory.get(room_id) {
                scroll_anchors.insert(room_id.to_string(), anchor.clone());
            }
        }

        // Reflect the active room's live scroll position without mutating state.
        if let Some(cur_room) = &self.selected_room
            && seen.contains(cur_room)
        {
            if self.main_scroll.is_at_bottom {
                scroll_anchors.remove(cur_room.as_ref());
            } else if self.active_event_focus.is_none()
                && let Some(anchor) = crate::constellation::scroll::decode_anchor(
                    self.main_scroll.last_offset,
                    &self.main_scroll.tracker.children,
                )
            {
                scroll_anchors.insert(cur_room.to_string(), anchor);
            }
        }

        Some(SessionState {
            version: SESSION_STATE_VERSION,
            user_id,
            open_rooms,
            active_room,
            room_names,
            scroll_anchors,
        })
    }

    /// Persist the current session state off the UI thread.
    pub(crate) fn persist_session_state_async(
        &mut self,
    ) -> cosmic::Task<cosmic::Action<crate::Message>> {
        self.session_state_save_deadline = None;
        let (Some(path), Some(state)) = (
            self.session_state_path.clone(),
            self.snapshot_session_state(),
        ) else {
            return cosmic::Task::none();
        };

        cosmic::Task::perform(
            async move {
                let res = tokio::task::spawn_blocking(move || state.save_to(&path)).await;
                match res {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::warn!("Failed to persist session state: {e}"),
                    Err(e) => tracing::warn!("Session state save task failed: {e}"),
                }
            },
            |_| cosmic::Action::None,
        )
    }

    /// Synchronously persist the current session state (used during app exit
    /// when async tasks will not run to completion).
    pub(crate) fn persist_session_state_sync(&mut self) {
        self.session_state_save_deadline = None;
        if let (Some(path), Some(state)) = (
            self.session_state_path.as_ref(),
            self.snapshot_session_state(),
        ) && let Err(e) = state.save_to(path)
        {
            tracing::warn!("Failed to persist session state on exit: {e}");
        }
    }

    /// Arm or push forward the debounced save deadline after a scroll update.
    pub(crate) fn schedule_session_state_save(&mut self) {
        if self.user_id.is_some() && self.session_state_path.is_some() {
            self.session_state_save_deadline =
                Some(std::time::Instant::now() + SCROLL_SAVE_DEBOUNCE);
        }
    }

    /// Restore previously opened room tabs and per-room scroll anchors for the
    /// currently signed-in user. No-op if tabs are already open, no saved state
    /// exists, or the saved state belongs to a different Matrix account.
    pub(crate) fn restore_session_state(&mut self) -> cosmic::Task<cosmic::Action<crate::Message>> {
        if !self.open_tabs.is_empty() || self.selected_room.is_some() {
            return cosmic::Task::none();
        }
        let (Some(path), Some(current_user)) =
            (self.session_state_path.as_ref(), self.user_id.as_deref())
        else {
            return cosmic::Task::none();
        };

        let Some(state) = SessionState::load_from(path) else {
            return cosmic::Task::none();
        };

        if state.user_id != current_user || state.open_rooms.is_empty() {
            return cosmic::Task::none();
        }

        let mut seen = std::collections::HashSet::new();
        for room_id in state.open_rooms {
            let room_arc: std::sync::Arc<str> = std::sync::Arc::from(room_id);
            if seen.insert(room_arc.clone()) {
                self.open_tabs
                    .push(crate::constellation::Tab::Room(room_arc));
            }
        }

        for (room_id, name) in state.room_names {
            let room_arc: std::sync::Arc<str> = std::sync::Arc::from(room_id);
            self.room_name_cache.entry(room_arc).or_insert(name);
        }

        for (room_id, anchor) in state.scroll_anchors {
            let room_arc: std::sync::Arc<str> = std::sync::Arc::from(room_id);
            if seen.contains(&room_arc) {
                self.room_scroll_memory.insert(room_arc, anchor);
            }
        }

        // If a cold-start permalink is about to open, keep the restored tabs
        // and scroll memory ready without fighting the permalink for active room.
        if self.pending_link.is_some() {
            self.rebuild_tab_model();
            return cosmic::Task::none();
        }

        let active_room = state
            .active_room
            .map(std::sync::Arc::<str>::from)
            .filter(|id| seen.contains(id))
            .or_else(|| {
                self.open_tabs.first().and_then(|t| match t {
                    crate::constellation::Tab::Room(id) => Some(id.clone()),
                    _ => None,
                })
            });

        if let Some(room_id) = active_room {
            self.selected_room = Some(room_id.clone());
            self.rebuild_tab_model();
            self.load_room_data(room_id)
        } else {
            self.rebuild_tab_model();
            cosmic::Task::none()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_session_state_round_trip() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session_state.json");

        let mut room_names = HashMap::new();
        room_names.insert("!a:example.org".to_string(), "General".to_string());
        let mut scroll_anchors = HashMap::new();
        scroll_anchors.insert(
            "!a:example.org".to_string(),
            ("$evt123".to_string(), 42.5_f32),
        );

        let state = SessionState {
            version: SESSION_STATE_VERSION,
            user_id: "@alice:example.org".to_string(),
            open_rooms: vec!["!a:example.org".to_string(), "!b:example.org".to_string()],
            active_room: Some("!a:example.org".to_string()),
            room_names,
            scroll_anchors,
        };

        state.save_to(&path).expect("save_to should succeed");
        let loaded = SessionState::load_from(&path).expect("load_from should succeed");
        assert_eq!(loaded, state);

        clear_at(&path);
        assert!(SessionState::load_from(&path).is_none());
    }

    #[test]
    fn test_session_state_ignores_bad_version_and_corrupt_json() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session_state.json");

        std::fs::write(&path, "{not valid json").unwrap();
        assert!(SessionState::load_from(&path).is_none());

        let wrong_version = SessionState {
            version: 999,
            user_id: "@alice:example.org".to_string(),
            open_rooms: vec![],
            active_room: None,
            room_names: HashMap::new(),
            scroll_anchors: HashMap::new(),
        };
        wrong_version.save_to(&path).unwrap();
        assert!(SessionState::load_from(&path).is_none());
    }

    #[test]
    fn test_session_state_sanitizes_invalid_anchors() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("session_state.json");

        let raw = r#"{
            "version": 1,
            "user_id": "@alice:example.org",
            "open_rooms": ["!a:example.org"],
            "active_room": "!a:example.org",
            "scroll_anchors": {
                "!a:example.org": ["$valid", 12.0],
                "!b:example.org": ["", 5.0],
                "!c:example.org": ["$neg", -3.0]
            }
        }"#;
        std::fs::write(&path, raw).unwrap();
        let loaded = SessionState::load_from(&path).unwrap();
        assert_eq!(loaded.scroll_anchors.len(), 1);
        assert_eq!(
            loaded.scroll_anchors.get("!a:example.org"),
            Some(&("$valid".to_string(), 12.0))
        );
    }
}
