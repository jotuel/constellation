//! Handlers for global keyboard shortcuts and keyboard list-selection.
use crate::constellation::ListSelection;
use crate::constellation::keybind::{Bindings, ShortcutAction};
use crate::constellation::scroll;
use crate::{Constellation, Message};
use cosmic::iced::widget::scrollable;
use cosmic::widget::text_input;
use cosmic::{Action, Task};
use std::collections::HashSet;
use std::sync::Arc;

impl Constellation {
    /// Dispatch a triggered global shortcut.
    pub(super) fn handle_shortcut_triggered(
        &mut self,
        action: ShortcutAction,
    ) -> Task<Action<Message>> {
        // Shortcuts are inert on the login screen except quitting.
        if self.user_id.is_none() && action != ShortcutAction::Quit {
            return Task::none();
        }

        match action {
            ShortcutAction::ToggleAppSettings => {
                self.handle_toggle_settings_panel(crate::SettingsPanel::App)
            }
            ShortcutAction::ToggleUserSettings => {
                self.handle_toggle_settings_panel(crate::SettingsPanel::User)
            }
            ShortcutAction::ToggleRoomSettings => {
                self.handle_toggle_settings_panel(crate::SettingsPanel::Room)
            }
            ShortcutAction::ToggleSpaceSettings => {
                self.handle_toggle_settings_panel(crate::SettingsPanel::Space)
            }
            ShortcutAction::ToggleSpaceSwitcher => {
                // The space switcher is the libcosmic navigation bar listing
                // joined spaces. Toggling it REMOUNTS the chat pane: the
                // scrollable's state is destroyed (offset resets to 0) and
                // `on_scroll` never fires for pure relayouts, so restoration
                // must be proactive: decode the anchor now, then measure once
                // the rebuilt layout has settled and scroll back.
                self.core.nav_bar_toggle();
                self.main_scroll.needs_layout_restoration = true;
                self.thread_scroll.needs_layout_restoration = true;
                let tasks = vec![self.restore_scroll_task()];
                if !self.main_scroll.is_at_bottom && self.active_event_focus.is_none() {
                    let plan = scroll::plan_reflow(
                        self.main_scroll.last_offset,
                        &self.main_scroll.tracker.children,
                        self.main_scroll.tracker.children_content_height,
                        self.main_scroll.tracker.children_content_height.max(1.0),
                    );
                    if let Some(plan) = plan {
                        tracing::debug!("space switcher toggle: arming anchored restore");
                        let tracker = &mut self.main_scroll.tracker;
                        tracker.pending_reflow = Some(plan);
                        tracker.expect_relayout = true;
                        tracker.reflow_attempts = 0;
                        tracker.delayed_scheduled = true;
                        tracker.measure_deadline =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(90));
                    }
                } else if self.main_scroll.is_at_bottom {
                    // At the bottom of the loaded window: after the remount,
                    // re-snap to the end. No measurement needed at all.
                    tracing::debug!("space switcher toggle: arming end resnap");
                    self.main_scroll.tracker.end_snap_scheduled = true;
                    self.main_scroll.tracker.end_snap_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
                }
                Task::batch(tasks)
            }
            ShortcutAction::CloseSpaceSwitcher => {
                if self.is_room_list_open {
                    self.handle_close_space_switcher()
                } else {
                    Task::none()
                }
            }
            ShortcutAction::CloseThread => {
                if self.settings_stack.len() > 1 {
                    self.handle_settings_back()
                } else if !self.settings_stack.is_empty() {
                    self.handle_close_settings()
                } else if self.active_thread_root.is_some() {
                    self.handle_close_thread()
                } else if self.active_search.is_some() {
                    self.handle_close_active_tab()
                } else {
                    Task::none()
                }
            }
            ShortcutAction::CloseTab => self.handle_close_active_tab(),
            ShortcutAction::Quit => {
                self.persist_session_state_sync();
                cosmic::iced::exit()
            }
            ShortcutAction::Search => self.handle_search_shortcut(),
            // Copy is performed natively by the focused text widget; the
            // subscription's Ignored gate guarantees we only get here when no
            // text area holds the key, i.e. there is nothing to copy.
            ShortcutAction::CopyText => Task::none(),
            ShortcutAction::SelectRoomList => self.enter_room_selection(),
            ShortcutAction::SelectSpaceSwitcher => self.enter_space_selection(),
            ShortcutAction::ScrollUp => self.handle_scroll_shortcut(true),
            ShortcutAction::ScrollDown => self.handle_scroll_shortcut(false),
        }
    }

    pub(super) fn handle_toggle_settings_panel(
        &mut self,
        panel: crate::SettingsPanel,
    ) -> Task<Action<Message>> {
        if self.settings_stack.last() == Some(&panel) {
            self.handle_close_settings()
        } else {
            self.handle_open_settings(panel)
        }
    }

    /// Close the context drawer; shared by `Message::CloseSettings` and the
    /// "Toggle … Settings" shortcuts.
    pub(super) fn handle_close_settings(&mut self) -> Task<Action<Message>> {
        self.main_scroll.needs_layout_restoration = true;
        self.thread_scroll.needs_layout_restoration = true;
        self.settings_stack.clear();
        self.core.set_show_context(false);
        self.panels.show_members = false;
        self.panels.show_pinned = false;
        self.panels.show_active_threads = false;
        self.panels.room_members.clear();
        self.panels.pinned_events_details.clear();
        self.panels.active_threads.clear();
        Task::batch(vec![self.update_title(), self.restore_scroll_task()])
    }

    /// Ctrl+F / Search: open the header search bar when closed, then move
    /// input focus to its field.
    fn handle_search_shortcut(&mut self) -> Task<Action<Message>> {
        if !self.is_search_active {
            // Flip the bar open through the normal path (clears stale query
            // state) so only the focus task remains for the runtime.
            let _ = self.handle_toggle_search();
        }
        text_input::focus(crate::SEARCH_INPUT_ID.clone())
    }

    /// PageUp/PageDown: page the visible timeline by ~90% of its viewport.
    fn handle_scroll_shortcut(&mut self, up: bool) -> Task<Action<Message>> {
        let is_thread = self.active_thread_root.is_some();
        if !is_thread {
            self.main_scroll.tracker.keep_jump_centered = None;
            self.main_scroll.tracker.pending_jump = None;
        }
        let id = crate::timeline_id(is_thread);
        let (offset, viewport_height) = if is_thread {
            (
                self.thread_scroll.last_offset,
                self.thread_scroll.last_viewport_height,
            )
        } else {
            (
                self.main_scroll.last_offset,
                self.main_scroll.last_viewport_height,
            )
        };

        let page = if viewport_height > 1.0 {
            viewport_height * 0.9
        } else {
            400.0
        };
        let y = if up {
            (offset - page).max(0.0)
        } else {
            offset + page
        };
        scrollable::scroll_to(
            id,
            scrollable::AbsoluteOffset {
                x: Some(0.0),
                y: Some(y),
            },
        )
    }

    /// "Selection to Rooms": start keyboard-selection over the sidebar's room
    /// list, starting from the currently selected room.
    fn enter_room_selection(&mut self) -> Task<Action<Message>> {
        if matches!(self.list_selection, Some(ListSelection::Rooms { .. })) {
            return Task::none();
        }
        let ids = self.selectable_sidebar_rooms();
        if ids.is_empty() {
            return Task::none();
        }
        let index = self
            .selected_room
            .as_ref()
            .and_then(|selected| ids.iter().position(|id| id == selected))
            .unwrap_or(0);
        self.list_selection = Some(ListSelection::Rooms { ids, index });
        Task::none()
    }

    /// "Selection to Space Switcher": start keyboard-selection over the space
    /// nav bar, starting from the active entry.
    fn enter_space_selection(&mut self) -> Task<Action<Message>> {
        if matches!(self.list_selection, Some(ListSelection::Spaces { .. })) {
            return Task::none();
        }
        let count = self.space_nav_model.len();
        if count == 0 {
            return Task::none();
        }
        let position = self
            .space_nav_model
            .active_data::<Arc<str>>()
            .and_then(|id| {
                self.space_nav_model
                    .iter()
                    .position(|entity| self.space_nav_model.data::<Arc<str>>(entity) == Some(id))
            });
        let position = position.map(|p| p as u16).unwrap_or(0);
        self.list_selection = Some(ListSelection::Spaces { position });
        // Visual feedback: highlight the entry without switching spaces.
        self.space_nav_model.activate_position(position);
        Task::none()
    }

    /// Arrow/Home/End navigation within an active list selection.
    pub(super) fn handle_selection_move(&mut self, delta: i32) -> Task<Action<Message>> {
        match &mut self.list_selection {
            Some(ListSelection::Rooms { ids, index }) => {
                let len = ids.len();
                let new_index = if delta == i32::MIN {
                    0
                } else if delta == i32::MAX {
                    len - 1
                } else {
                    (*index as i64 + delta as i64).clamp(0, len as i64 - 1) as usize
                };
                *index = new_index;
                Task::none()
            }
            Some(ListSelection::Spaces { position }) => {
                let max = self.space_nav_model.len().saturating_sub(1) as u16;
                let new_position = if delta == i32::MIN {
                    0
                } else if delta == i32::MAX {
                    max
                } else {
                    (*position as i64 + delta as i64).clamp(0, max as i64) as u16
                };
                *position = new_position;
                self.space_nav_model.activate_position(new_position);
                Task::none()
            }
            None => Task::none(),
        }
    }

    /// Enter: activate the keyboard-selected entry.
    pub(super) fn handle_selection_commit(&mut self) -> Task<Action<Message>> {
        match self.list_selection.take() {
            Some(ListSelection::Rooms { ids, index }) => match ids.get(index).cloned() {
                Some(id) => self.handle_room_selected(id),
                None => Task::none(),
            },
            Some(ListSelection::Spaces { position }) => {
                let space_id = self
                    .space_nav_model
                    .entity_at(position)
                    .and_then(|entity| self.space_nav_model.data::<Arc<str>>(entity).cloned());
                self.sync_space_nav_activation();
                self.handle_select_space(space_id)
            }
            None => Task::none(),
        }
    }

    /// Escape: leave selection mode and restore the real active nav entry.
    pub(super) fn handle_selection_cancel(&mut self) -> Task<Action<Message>> {
        if self.list_selection.take().is_some() {
            self.sync_space_nav_activation();
        }
        Task::none()
    }

    /// Commit the shortcuts page draft: persist overrides into config and
    /// rebuild the live bindings so rebinds apply without a restart.
    pub(super) fn handle_shortcuts_saved(&mut self) -> Task<Action<Message>> {
        let overrides = self.shortcuts.compute_overrides();
        self.shortcuts.overrides = overrides.clone();
        self.keybinds = Bindings::with_overrides(&overrides);
        self.shortcuts.dirty = false;

        let config = self.build_config();
        Task::perform(async move { config.save() }, |_| {
            Action::from(Message::NoOp)
        })
    }

    /// Room ids displayed as subspaces under the selected space, in sidebar
    /// display order. Shared by the sidebar view and room-list selection.
    pub(crate) fn sidebar_subspaces(&self) -> Vec<Arc<str>> {
        let mut out = Vec::new();
        if let Some(selected_space) = &self.selected_space
            && let Some(matrix) = &self.matrix
            && let Ok(selected_space_id) = matrix_sdk::ruma::RoomId::parse(selected_space.as_str())
        {
            for room in &self.room_list {
                if room.is_space
                    && room.id.as_ref() != selected_space.as_str()
                    && let Ok(room_id) = matrix_sdk::ruma::RoomId::parse(room.id.as_ref())
                    && matrix.is_in_space_sync(&room_id, &selected_space_id)
                {
                    out.push(room.id.clone());
                }
            }
        }
        out
    }

    /// Every selectable sidebar room id in visual order: subspaces first (when
    /// a space is selected), then filtered rooms, then suggested others, then
    /// remaining others.
    pub(crate) fn selectable_sidebar_rooms(&self) -> Vec<Arc<str>> {
        let subspace_ids: HashSet<Arc<str>> = self.sidebar_subspaces().into_iter().collect();

        let mut ids: Vec<Arc<str>> = Vec::new();
        if self.selected_space.is_none() {
            for &idx in &self.filtered_room_list {
                let room = &self.room_list[idx];
                if room.unread_count > 0 && !subspace_ids.contains(&room.id) {
                    ids.push(room.id.clone());
                }
            }
            for &idx in &self.filtered_room_list {
                let room = &self.room_list[idx];
                if room.unread_count == 0 && !subspace_ids.contains(&room.id) {
                    ids.push(room.id.clone());
                }
            }
        } else {
            ids.extend(
                self.filtered_room_list
                    .iter()
                    .map(|&idx| self.room_list[idx].id.clone())
                    .filter(|id| !subspace_ids.contains(id)),
            );
        }

        for &idx in &self.filtered_other_rooms {
            if self.other_rooms[idx].suggested {
                ids.push(self.other_rooms[idx].id.clone());
            }
        }
        for &idx in &self.filtered_other_rooms {
            if !self.other_rooms[idx].suggested {
                ids.push(self.other_rooms[idx].id.clone());
            }
        }
        ids
    }

    /// The room id currently under keyboard selection, if any. The sidebar
    /// highlights it like a normal selection.
    pub(crate) fn keyboard_selected_room(&self) -> Option<&Arc<str>> {
        match &self.list_selection {
            Some(ListSelection::Rooms { ids, index }) => ids.get(*index),
            _ => None,
        }
    }

    pub(super) fn handle_pane_resized(
        &mut self,
        event: cosmic::widget::pane_grid::ResizeEvent,
    ) -> Task<Action<Message>> {
        self.panes.resize(event.split, event.ratio);
        self.sidebar_ratio = event.ratio;
        let config = self.build_config();
        Task::perform(async move { config.save() }, |_| {
            Action::from(Message::NoOp)
        })
    }

    pub(super) fn handle_app_setting_changed(&mut self) -> Task<Action<Message>> {
        let config = self.build_config();
        let save_task = Task::perform(async move { config.save() }, |_| {
            Action::from(Message::NoOp)
        });
        let fetch_task = self.fetch_missing_media();
        Task::batch(vec![save_task, fetch_task])
    }
}
