use crate::constellation::Tab;
use crate::matrix;
use crate::{Constellation, Message};
use cosmic::iced::widget::scrollable;
use cosmic::{Action, Task};
use matrix_sdk::ruma::OwnedEventId;

impl Constellation {
    pub(crate) fn handle_matrix_thread_reset(
        &mut self,
        root_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        if self.active_thread_root.as_ref() == Some(&root_id) {
            let is_background_reset = !self.threaded_timeline_items.is_empty();
            self.threaded_timeline_items.clear();
            self.thread_scroll.needs_restoration = is_background_reset;
            self.thread_scroll.last_content_height = 0.0;
            self.thread_scroll.last_viewport_width = 0.0;
            self.thread_scroll.last_viewport_height = 0.0;
            self.thread_scroll.needs_adjustment = false;
            self.thread_scroll.is_initialized = false;
        }
        Task::none()
    }

    pub(crate) fn handle_matrix_thread_init_finished(
        &mut self,
        root_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        if self.active_thread_root.as_ref() == Some(&root_id) {
            self.thread_scroll.is_initialized = true;
            if self.thread_scroll.needs_restoration {
                self.thread_scroll.needs_restoration = false;
                let id = crate::timeline_id(true);
                if self.thread_scroll.is_at_bottom {
                    scrollable::snap_to(id, scrollable::RelativeOffset::END.into())
                } else {
                    scrollable::scroll_to(
                        id,
                        scrollable::AbsoluteOffset {
                            x: Some(0.0),
                            y: Some(self.thread_scroll.last_offset),
                        },
                    )
                }
            } else {
                Task::none()
            }
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_open_thread(&mut self, root_id: OwnedEventId) -> Task<Action<Message>> {
        if let Some(room_id) = self.selected_room.clone() {
            let tab = Tab::Thread {
                room_id,
                root_id: root_id.clone(),
            };
            if !self.open_tabs.contains(&tab) {
                let insert_pos = self
                    .active_tab()
                    .and_then(|at| self.open_tabs.iter().position(|t| t == &at))
                    .map(|pos| pos + 1)
                    .unwrap_or(self.open_tabs.len());
                self.open_tabs.insert(insert_pos, tab.clone());
            }
            self.rebuild_tab_model();
            self.activate_tab(tab)
        } else {
            self.active_thread_root = Some(root_id.clone());
            self.setup_thread_timeline(root_id)
        }
    }

    pub(crate) fn handle_toggle_members_panel(&mut self) -> Task<Action<Message>> {
        self.main_scroll.needs_layout_restoration = true;
        self.thread_scroll.needs_layout_restoration = true;
        self.panels.show_members = !self.panels.show_members;
        if self.panels.show_members {
            self.panels.show_pinned = false;
            self.panels.show_active_threads = false;
            self.settings_stack = vec![crate::SettingsPanel::Members];
            self.core.set_show_context(true);
            self.panels.is_loading_members = true;
            self.panels.room_members.clear();
            Task::batch(vec![self.fetch_members_task(), self.restore_scroll_task()])
        } else {
            self.settings_stack.clear();
            self.core.set_show_context(false);
            self.panels.room_members.clear();
            self.restore_scroll_task()
        }
    }

    pub(crate) fn handle_members_fetched(
        &mut self,
        res: Result<Vec<matrix::RoomMemberInfo>, String>,
    ) -> Task<Action<Message>> {
        self.panels.is_loading_members = false;
        match res {
            Ok(members) => {
                self.panels.room_members = members;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-members", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(crate) fn handle_toggle_pinned_panel(&mut self) -> Task<Action<Message>> {
        self.main_scroll.needs_layout_restoration = true;
        self.thread_scroll.needs_layout_restoration = true;
        self.panels.show_pinned = !self.panels.show_pinned;
        if self.panels.show_pinned {
            self.panels.show_members = false;
            self.panels.show_active_threads = false;
            self.settings_stack = vec![crate::SettingsPanel::Pinned];
            self.core.set_show_context(true);
            self.panels.is_loading_pinned = true;
            Task::batch(vec![
                self.fetch_pinned_events_task(),
                self.restore_scroll_task(),
            ])
        } else {
            self.settings_stack.clear();
            self.core.set_show_context(false);
            self.restore_scroll_task()
        }
    }

    pub(crate) fn handle_pinned_events_fetched(
        &mut self,
        res: Result<Vec<matrix::PinnedEventInfo>, String>,
    ) -> Task<Action<Message>> {
        self.panels.is_loading_pinned = false;
        match res {
            Ok(pinned_details) => {
                self.panels.pinned_events = pinned_details
                    .iter()
                    .filter_map(|d| matrix_sdk::ruma::EventId::parse(&d.event_id).ok())
                    .collect();
                self.panels.pinned_events_details = pinned_details;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-pinned", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(crate) fn handle_toggle_active_threads_panel(&mut self) -> Task<Action<Message>> {
        self.main_scroll.needs_layout_restoration = true;
        self.thread_scroll.needs_layout_restoration = true;
        self.panels.show_active_threads = !self.panels.show_active_threads;
        if self.panels.show_active_threads {
            self.panels.show_members = false;
            self.panels.show_pinned = false;
            self.settings_stack = vec![crate::SettingsPanel::ActiveThreads];
            self.core.set_show_context(true);
            self.panels.is_loading_active_threads = true;
            Task::batch(vec![
                self.fetch_active_threads_task(),
                self.restore_scroll_task(),
            ])
        } else {
            self.settings_stack.clear();
            self.core.set_show_context(false);
            self.restore_scroll_task()
        }
    }

    pub(crate) fn handle_active_threads_fetched(
        &mut self,
        res: Result<Vec<matrix::ActiveThreadInfo>, String>,
    ) -> Task<Action<Message>> {
        self.panels.is_loading_active_threads = false;
        match res {
            Ok(threads) => {
                for item in &threads {
                    if let Ok(event_id) = matrix_sdk::ruma::EventId::parse(&item.event_id) {
                        self.panels
                            .thread_unreads
                            .insert(event_id, item.unread_summary());
                    }
                }
                self.panels.active_threads = threads;
                self.rebuild_tab_model();
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-active-threads", error = e.to_string())
                        .to_string(),
                );
            }
        }
        Task::none()
    }
    pub(crate) fn handle_thread_info_updated(
        &mut self,
        room_id: std::sync::Arc<str>,
        root_id: matrix_sdk::ruma::OwnedEventId,
        unread: matrix::ThreadUnread,
    ) -> Task<Action<Message>> {
        let is_active_thread = self.active_thread_root.as_ref() == Some(&root_id)
            && self.selected_room.as_ref() == Some(&room_id);

        let effective_unread = if is_active_thread {
            matrix::ThreadUnread::default()
        } else {
            unread
        };

        self.panels
            .thread_unreads
            .insert(root_id.clone(), effective_unread);

        let root_id_str = root_id.as_str();
        for item in &mut self.panels.active_threads {
            if item.event_id == root_id_str {
                item.num_unread_messages = effective_unread.num_unread_messages;
                item.num_unread_notifications = effective_unread.num_unread_notifications;
                item.num_unread_mentions = effective_unread.num_unread_mentions;
            }
        }

        self.rebuild_tab_model();
        Task::none()
    }
}
