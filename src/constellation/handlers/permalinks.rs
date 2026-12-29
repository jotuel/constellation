use crate::constellation::PendingAliasOp;
use crate::matrix;
use crate::{Constellation, Message};
use cosmic::{Action, Application, Task};
use std::sync::Arc;

impl Constellation {
    pub fn open_matrix_link(
        &mut self,
        raw: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        // Not signed in yet: hold the link and replay once login completes.
        // During cold-start initialization, defer the sign-in toast until
        // `handle_user_ready` confirms no saved session exists.
        if self.matrix.is_none() || self.user_id.is_none() {
            self.pending_link = Some(raw);
            if !self.is_initializing {
                self.set_error(crate::fl!("sign-in-to-open-link").to_string());
            }
            return Task::none();
        }

        match crate::utils::permalink::parse(&raw) {
            Ok(target) => self.route_permalink_target(target),
            Err(_) => {
                // Not a Matrix permalink. If it parses as an HTTP(S) URL, open it
                // externally; otherwise log and drop.
                if let Ok(url) = url::Url::parse(&raw) {
                    if matches!(url.scheme(), "http" | "https") {
                        Task::done(Action::from(Message::OpenUrl(raw)))
                    } else {
                        tracing::warn!("Ignoring non-HTTP(S) link: {}", url.scheme());
                        Task::none()
                    }
                } else {
                    tracing::warn!("Ignoring unparseable link: {raw}");
                    Task::none()
                }
            }
        }
    }

    /// Toggle the in-app "Open link…" paste dialog. Requires an active session;
    /// when the user is signed out, links can't be opened anyway, so we surface
    /// the same sign-in message instead of an inert dialog.
    pub(super) fn handle_toggle_open_link(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.matrix.is_none() {
            self.set_error(crate::fl!("sign-in-to-open-link").to_string());
            return Task::none();
        }
        // Mirror the create-room/space drawer: close any other context drawer
        // so only one is visible at a time.
        let now_open = self.open_link_dialog.is_none();
        self.open_link_dialog = now_open.then(String::new);
        self.creating_room = false;
        self.creating_space = false;
        self.settings_stack.clear();
        self.core.set_show_context(now_open);
        Task::none()
    }

    pub(super) fn handle_open_link_text_changed(
        &mut self,
        text: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.open_link_dialog.is_some() {
            self.open_link_dialog = Some(text);
        }
        Task::none()
    }

    /// Submit the paste-link dialog: close it and route the link through the
    /// shared `open_matrix_link` path. Empty input just closes the dialog.
    pub(super) fn handle_submit_open_link(
        &mut self,
        text: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.open_link_dialog = None;
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() {
            return Task::none();
        }
        self.open_matrix_link(trimmed)
    }

    /// Map a parsed `PermalinkTarget` onto existing room/jump/join messages.
    pub(super) fn route_permalink_target(
        &mut self,
        target: crate::utils::permalink::PermalinkTarget,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        use crate::utils::permalink::PermalinkTarget;

        match target {
            PermalinkTarget::Room { room, .. } => {
                Task::done(Action::from(Message::RoomSelected(room.as_str().into())))
            }
            PermalinkTarget::RoomAlias { alias, .. } => {
                self.pending_alias_op = Some(PendingAliasOp::OpenRoom);
                self.kick_off_alias_resolution(alias)
            }
            PermalinkTarget::User(user_id) => {
                if let Some(matrix) = self.matrix.as_ref() {
                    let matrix = matrix.clone();
                    Task::perform(
                        async move {
                            matrix
                                .get_or_create_dm(&user_id)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        |res| Action::from(Message::DmRoomResolved(res)),
                    )
                } else {
                    Task::none()
                }
            }
            PermalinkTarget::Event { room, event, .. } => {
                // If the room half is an alias, resolve it first and remember
                // the event to focus on afterwards.
                if room.is_room_alias_id()
                    && let Ok(alias) = matrix_sdk::ruma::RoomAliasId::parse(room.as_str())
                {
                    self.pending_alias_op = Some(PendingAliasOp::OpenEvent(event));
                    return self.kick_off_alias_resolution(alias);
                }
                // Room half is already an ID: validate membership, select the
                // room, and focus the target event.
                let room_id: Arc<str> = room.as_str().into();
                self.open_permalink_room_event(room_id, event)
            }
            PermalinkTarget::Join { room, .. } => {
                if room.is_room_alias_id()
                    && let Ok(alias) = matrix_sdk::ruma::RoomAliasId::parse(room.as_str())
                {
                    self.pending_alias_op = Some(PendingAliasOp::JoinRoom);
                    return self.kick_off_alias_resolution(alias);
                }
                Task::done(Action::from(Message::JoinRoom(room.as_str().into())))
            }
        }
    }

    /// Consume a pending event-focus request once the room's timeline has
    /// finished initialising.
    ///
    /// If the target event is already in the loaded window, scroll to and
    /// highlight it (reusing the active timeline). Otherwise build an
    /// event-focused timeline around it.
    pub(super) fn check_pending_event_focus(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let Some(event_id) = self.pending_event_focus.take() else {
            return Task::none();
        };

        // Already in the loaded window? Jump and highlight directly.
        let already_loaded = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, matrix::TimelineEventItemId::EventId(eid) if eid == &event_id),
            )
        });
        if already_loaded {
            return self.handle_jump_to_message(event_id);
        }

        // Guard against an infinite loop if an event-focused timeline already
        // initialised for `event_id` without yielding a visible row for it.
        if self.active_event_focus.as_ref() == Some(&event_id) {
            self.set_error(crate::fl!("message-not-found").to_string());
            if self.timeline_items.is_empty() {
                return self.handle_return_to_live();
            }
            return Task::none();
        }

        // Not loaded in the live window: build an event-focused timeline.
        self.handle_load_event_context(event_id)
    }

    /// Build and cache an event-focused (permalink context) timeline around
    /// `event_id`, then swap the displayed timeline once ready so failed
    /// fetches leave the live timeline undisturbed.
    pub(super) fn handle_load_event_context(
        &mut self,
        event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let (matrix, room_id) = match (&self.matrix, &self.selected_room) {
            (Some(m), Some(r)) => (m.clone(), r.clone()),
            _ => {
                tracing::warn!("LoadEventContext without an active room");
                self.set_error(crate::fl!("message-not-found").to_string());
                return Task::none();
            }
        };

        let room_for_task = room_id.clone();
        let event_id_for_task = event_id.clone();
        Task::perform(
            async move {
                matrix
                    .event_timeline(&room_for_task, event_id_for_task)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            },
            move |res| Action::from(Message::EventContextLoaded(room_id, event_id, res)),
        )
    }

    pub(super) fn set_pending_event_focus(&mut self, event_id: matrix_sdk::ruma::OwnedEventId) {
        self.pending_event_focus = Some(event_id);
        self.needs_initial_scroll = false;
        self.pending_room_restore = None;
        self.main_scroll.tracker.end_snap_scheduled = false;
    }

    /// Validate that the user is a joined member of `room_id` before opening an
    /// event permalink; if unjoined, keep the current view and show an error.
    pub(super) fn open_permalink_room_event(
        &mut self,
        room_id: Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.joined_room_ids.contains(&room_id) {
            return self.handle_open_room_event(room_id, event_id);
        }
        if let Some(matrix) = self.matrix.clone() {
            let room_for_check = room_id.clone();
            return Task::perform(
                async move { matrix.is_room_joined(&room_for_check).await },
                move |is_joined| {
                    Action::from(Message::PermalinkEventRoomChecked {
                        room_id,
                        event_id,
                        is_joined,
                    })
                },
            );
        }
        self.set_error(crate::fl!("not-in-linked-room").to_string());
        Task::none()
    }

    pub(super) fn handle_permalink_event_room_checked(
        &mut self,
        room_id: Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
        is_joined: bool,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if is_joined {
            self.joined_room_ids.insert(room_id.clone());
            self.handle_open_room_event(room_id, event_id)
        } else {
            self.set_error(crate::fl!("not-in-linked-room").to_string());
            Task::none()
        }
    }

    /// Open a (possibly different) room and jump to one of its events, e.g.
    /// from a cross-room message search result or a Matrix event permalink.
    pub(super) fn handle_open_room_event(
        &mut self,
        room_id: std::sync::Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.selected_room.as_deref() == Some(room_id.as_ref()) {
            let mut tasks = Vec::new();
            if self.active_search.is_some() || self.active_thread_root.is_some() {
                let tab = crate::constellation::Tab::Room(room_id.clone());
                if !self.open_tabs.contains(&tab) {
                    self.open_tabs.push(tab.clone());
                }
                tasks.push(self.activate_tab(tab));
                self.main_scroll.needs_layout_restoration = false;
            }
            if !self.main_scroll.is_initialized
                && (self.needs_initial_scroll || self.pending_event_focus.is_some())
            {
                self.set_pending_event_focus(event_id);
            } else {
                tasks.push(self.handle_jump_to_message_or_load_context(event_id));
            }
            return if tasks.is_empty() {
                Task::none()
            } else {
                Task::batch(tasks)
            };
        }

        let select_task = self.handle_room_selected(room_id);
        self.set_pending_event_focus(event_id);
        select_task
    }

    /// Handle the result of building an event-focused timeline. On success,
    /// switch the room subscription to the cached event-focused timeline and
    /// arm `pending_event_focus` so `TimelineInitFinished` centres and
    /// highlights the target event once its items arrive.
    pub(super) fn handle_event_context_loaded(
        &mut self,
        room_id: Arc<str>,
        event_id: matrix_sdk::ruma::OwnedEventId,
        res: Result<(), String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.selected_room.as_deref() != Some(room_id.as_ref()) {
            return Task::none();
        }
        match res {
            Ok(()) => {
                self.active_event_focus = Some(event_id.clone());
                self.highlighted_event = Some(event_id.clone());
                self.pending_event_focus = Some(event_id);
                self.is_loading_more = false;
                self.main_scroll.is_initialized = false;
                self.main_scroll.is_at_bottom = false;
                self.needs_initial_scroll = false;
                self.main_scroll.needs_restoration = false;
                self.pending_room_restore = None;
                self.timeline_items.clear();
                self.recompute_timeline_metadata();
                self.main_scroll.tracker.reset();
                self.scroll_generation += 1;
                self.main_scroll.last_offset = 0.0;
                self.main_scroll.last_content_height = 0.0;
                self.main_scroll.last_viewport_height = 0.0;
                Task::none()
            }
            Err(e) => {
                tracing::warn!("Failed to load event context for {event_id}: {e}");
                self.active_event_focus = None;
                self.set_error(crate::fl!("message-not-found").to_string());
                Task::none()
            }
        }
    }

    /// Leave the event-focused timeline and restore the live one at the bottom.
    /// Triggered by the "Jump to newest" button in the viewing-older-messages
    /// banner.
    pub(super) fn handle_return_to_live(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        // If we were viewing an event-focused timeline, optionally drop the
        // cached entry so a later re-open rebuilds it fresh.
        if let (Some(matrix), Some(room_id), Some(event_id)) =
            (&self.matrix, &self.selected_room, &self.active_event_focus)
        {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            let event_id = event_id.clone();
            // Best-effort cache drop; ignore errors.
            tokio::spawn(async move {
                let _ = matrix.drop_event_timeline(&room_id, &event_id).await;
            });
        }

        self.pending_event_focus = None;
        self.active_event_focus = None;
        self.highlighted_event = None;
        // Clearing items + the init flag lets the live subscription (now
        // re-selected because active_event_focus is None) repopulate the
        // timeline, and the existing initial-scroll path snaps to the end.
        self.timeline_items.clear();
        self.recompute_timeline_metadata();
        self.main_scroll.tracker.reset();
        self.scroll_generation += 1;
        self.main_scroll.is_initialized = false;
        self.main_scroll.is_at_bottom = true;
        self.needs_initial_scroll = true;
        self.main_scroll.last_offset = 0.0;
        self.main_scroll.last_content_height = 0.0;
        self.main_scroll.last_viewport_height = 0.0;
        Task::none()
    }

    /// Spawn the async `resolve_room_alias` call. Caller must set
    /// `pending_alias_op` first so the result handler knows what to do.
    fn kick_off_alias_resolution(
        &self,
        alias: matrix_sdk::ruma::OwnedRoomAliasId,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let Some(matrix) = &self.matrix else {
            return Task::none();
        };
        let matrix = matrix.clone();
        Task::perform(
            async move {
                matrix
                    .resolve_room_alias(&alias)
                    .await
                    .map_err(|e| e.to_string())
            },
            |res| Action::from(Message::RoomAliasResolved(Box::new(res))),
        )
    }

    /// Handle a completed alias resolution: carry out the operation stashed in
    /// `pending_alias_op` against the resolved room ID.
    pub(super) fn handle_room_alias_resolved(
        &mut self,
        res: Box<Result<matrix_sdk::ruma::OwnedRoomId, String>>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let op = self.pending_alias_op.take();
        match res.as_ref() {
            Ok(room_id) => {
                let room_arc: Arc<str> = room_id.as_str().into();
                match op {
                    Some(PendingAliasOp::OpenRoom) => {
                        Task::done(Action::from(Message::RoomSelected(room_arc)))
                    }
                    Some(PendingAliasOp::JoinRoom) => {
                        Task::done(Action::from(Message::JoinRoom(room_arc)))
                    }
                    Some(PendingAliasOp::OpenEvent(event)) => {
                        self.open_permalink_room_event(room_arc, event)
                    }
                    // No op stashed (e.g. link superseded): just log.
                    None => {
                        tracing::warn!(
                            "Alias resolved to {room_id} but no pending operation was set"
                        );
                        Task::none()
                    }
                }
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-join-room", error = e.to_string()).to_string(),
                );
                Task::none()
            }
        }
    }

    pub(super) fn handle_copy_room_link(
        &mut self,
        room_id: std::sync::Arc<str>,
    ) -> Task<Action<Message>> {
        if let Some(matrix) = &self.matrix {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            return Task::perform(
                async move {
                    matrix
                        .get_room_permalink(&room_id)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::CopyToClipboard(res)),
            );
        }
        Task::none()
    }

    pub(super) fn handle_copy_message_link(
        &mut self,
        item_id: matrix::TimelineEventItemId,
    ) -> Task<Action<Message>> {
        if let Some(room_id) = &self.selected_room
            && let Some(matrix) = &self.matrix
            && let matrix::TimelineEventItemId::EventId(event_id) = item_id
        {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            return Task::perform(
                async move {
                    matrix
                        .get_room_event_permalink(&room_id, &event_id)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::CopyToClipboard(res)),
            );
        }
        Task::none()
    }

    pub(super) fn handle_copy_to_clipboard(
        &mut self,
        res: Result<String, String>,
    ) -> Task<Action<Message>> {
        match res {
            Ok(text) => cosmic::iced::clipboard::write(text),
            Err(e) => {
                self.set_error(e);
                Task::none()
            }
        }
    }
}
