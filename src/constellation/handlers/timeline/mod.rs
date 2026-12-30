mod media_fetch;
mod panels;
mod scroll;

use crate::constellation::scroll as scroll_tracker;
use crate::matrix::{self, TimelineItem};
use crate::{
    ApplyVectorDiffExt, Constellation, ConstellationItem, MediaSource, Message, TIMELINE_ID,
};
use cosmic::iced::widget::scrollable;
use cosmic::{Action, Application, Task};
use futures::FutureExt;
use futures::stream::StreamExt;
use matrix_sdk::ruma::OwnedEventId;
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk_ui::timeline::TimelineDetails;
use std::sync::Arc;

pub(super) type PinnedOutput =
    std::pin::Pin<Box<dyn Future<Output = (String, Result<Vec<u8>, String>)> + Send + 'static>>;

impl Constellation {
    pub fn recompute_timeline_metadata(&mut self) {
        self.thread_counts.clear();
        self.event_id_to_index.clear();
        self.thread_root_to_last_index.clear();

        for (index, item) in self.timeline_items.iter().enumerate() {
            if let Some(inner) = item.item.as_ref()
                && let Some(event) = inner.as_event()
            {
                if let Some(event_id) = event.event_id() {
                    self.event_id_to_index.insert(event_id.into(), index);
                }
                if let Some(root_id) = item.thread_root_id.clone() {
                    *self.thread_counts.entry(root_id.clone()).or_insert(0) += 1;
                    self.thread_root_to_last_index.insert(root_id, index);
                }
            }
        }
    }

    pub fn handle_timeline_diff(
        &mut self,
        diff: eyeball_im::VectorDiff<Arc<TimelineItem>>,
        is_thread: bool,
        root_id: Option<OwnedEventId>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let mut tasks = Vec::new();
        let mut media_fetches: Vec<PinnedOutput> = Vec::new();
        #[cfg(feature = "video-player")]
        let mut autoplay_requests: Vec<(MediaSource, String, String)> = Vec::new();
        #[cfg_attr(not(feature = "video-player"), allow(unused_mut))]
        let mut check_item = |item: &Arc<TimelineItem>, fetches: &mut Vec<_>| {
            if let Some(event) = item.as_event() {
                if let TimelineDetails::Ready(profile) = event.sender_profile()
                    && let Some(avatar_url) = &profile.avatar_url
                {
                    let url_str = avatar_url.to_string();
                    if !self.media_cache.contains_key(&url_str)
                        && let Some(matrix) = &self.matrix
                    {
                        let matrix_clone = matrix.clone();
                        let source = MediaSource::Plain(avatar_url.clone());
                        fetches.push(
                            async move {
                                let res = matrix_clone
                                    .fetch_media(source)
                                    .await
                                    .map_err(|e| e.to_string());
                                (url_str, res)
                            }
                            .boxed(),
                        );
                    }
                }

                if !self.user_settings.media_previews_display_policy {
                    return;
                }
                if let Some(sticker) = event.content().as_sticker() {
                    let content = sticker.content();
                    let source: MediaSource = content.source.clone().into();
                    let mxc_url = match &source {
                        MediaSource::Plain(uri) => uri.to_string(),
                        MediaSource::Encrypted(file) => file.url.to_string(),
                    };
                    if !self.media_cache.contains_key(&mxc_url)
                        && let Some(matrix) = &self.matrix
                    {
                        let matrix_clone = matrix.clone();
                        fetches.push(
                            async move {
                                let res = matrix_clone
                                    .fetch_media(source)
                                    .await
                                    .map_err(|e| e.to_string());
                                (mxc_url, res)
                            }
                            .boxed(),
                        );
                    }
                    return;
                }
                let Some(message) = event.content().as_message() else {
                    return;
                };
                let formatted = match message.msgtype() {
                    MessageType::Text(t) => t.formatted.as_ref(),
                    MessageType::Notice(n) => n.formatted.as_ref(),
                    MessageType::Emote(e) => e.formatted.as_ref(),
                    _ => None,
                };
                if let Some(f) = formatted
                    && f.body.contains("data-mx-emoticon")
                    && let Some(matrix) = &self.matrix
                {
                    let emoji_events = crate::preview::parse_markdown(&f.body, false);
                    for ev in emoji_events {
                        if let crate::PreviewEvent::CustomEmoji { url, .. } = ev
                            && !self.media_cache.contains_key(&url)
                            && url.starts_with("mxc://")
                        {
                            let matrix_clone = matrix.clone();
                            let mxc_uri = matrix_sdk::ruma::OwnedMxcUri::from(url.as_str());
                            let source = MediaSource::Plain(mxc_uri);
                            let url_str = url.clone();
                            fetches.push(
                                async move {
                                    let res = matrix_clone
                                        .fetch_media(source)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (url_str, res)
                                }
                                .boxed(),
                            );
                        }
                    }
                }

                match message.msgtype() {
                    MessageType::Image(image) => {
                        let mxc_url = match &image.source {
                            MediaSource::Plain(uri) => uri.to_string(),
                            MediaSource::Encrypted(file) => file.url.to_string(),
                        };
                        if !self.media_cache.contains_key(&mxc_url)
                            && let Some(matrix) = &self.matrix
                        {
                            let matrix_clone = matrix.clone();
                            let source = image.source.clone();
                            fetches.push(
                                async move {
                                    let res = matrix_clone
                                        .fetch_media(source)
                                        .await
                                        .map_err(|e| e.to_string());
                                    (mxc_url, res)
                                }
                                .boxed(),
                            );
                        }
                    }
                    MessageType::Video(video) => {
                        if let Some(info) = &video.info
                            && let Some(thumb_source) = &info.thumbnail_source
                        {
                            let thumb_url = match thumb_source {
                                MediaSource::Plain(uri) => uri.to_string(),
                                MediaSource::Encrypted(file) => file.url.to_string(),
                            };
                            if !self.media_cache.contains_key(&thumb_url)
                                && let Some(matrix) = &self.matrix
                            {
                                let matrix_clone = matrix.clone();
                                let source = thumb_source.clone();
                                fetches.push(
                                    async move {
                                        let res = matrix_clone
                                            .fetch_media(source)
                                            .await
                                            .map_err(|e| e.to_string());
                                        (thumb_url, res)
                                    }
                                    .boxed(),
                                );
                            }
                        }
                        #[cfg(feature = "video-player")]
                        if self.app_settings.autoplay_videos {
                            let mxc_url = match &video.source {
                                MediaSource::Plain(uri) => uri.to_string(),
                                MediaSource::Encrypted(file) => file.url.to_string(),
                            };
                            if !self.video_cache.contains_key(&mxc_url)
                                && !self.loading_videos.contains(&mxc_url)
                            {
                                autoplay_requests.push((
                                    video.source.clone(),
                                    mxc_url,
                                    video.body.clone(),
                                ));
                            }
                        }
                    }
                    _ => {}
                }
            }
        };

        let mut urls_to_fetch = Vec::new();
        let mut check_links = |item: &Arc<TimelineItem>, urls: &mut Vec<String>| {
            if !self.user_settings.media_previews_display_policy {
                return;
            }
            let constellation_item = ConstellationItem::new(item.clone(), self.user_id.as_deref());
            let links = constellation_item
                .markdown_links
                .iter()
                .chain(constellation_item.plain_links.iter());
            for (_label, url) in links {
                if (url.starts_with("http://") || url.starts_with("https://"))
                    && !url.contains("matrix.to/#/")
                    && !self.og_cache.contains_key(url)
                {
                    self.og_cache
                        .insert(url.clone(), crate::utils::og::OgState::Pending);
                    urls.push(url.clone());
                }
            }
        };

        match &diff {
            eyeball_im::VectorDiff::Insert { value, .. } => {
                check_item(value, &mut media_fetches);
                check_links(value, &mut urls_to_fetch);
            }
            eyeball_im::VectorDiff::Set { value, .. } => {
                check_item(value, &mut media_fetches);
                check_links(value, &mut urls_to_fetch);
            }
            eyeball_im::VectorDiff::PushBack { value } => {
                check_item(value, &mut media_fetches);
                check_links(value, &mut urls_to_fetch);
            }
            eyeball_im::VectorDiff::PushFront { value } => {
                check_item(value, &mut media_fetches);
                check_links(value, &mut urls_to_fetch);
            }
            eyeball_im::VectorDiff::Append { values } => {
                values.iter().for_each(|v| {
                    check_item(v, &mut media_fetches);
                    check_links(v, &mut urls_to_fetch);
                });
            }
            eyeball_im::VectorDiff::Reset { values } => {
                values.iter().for_each(|v| {
                    check_item(v, &mut media_fetches);
                    check_links(v, &mut urls_to_fetch);
                });
            }
            _ => {}
        }

        if !media_fetches.is_empty() {
            tasks.push(cosmic::iced::Task::perform(
                async move {
                    futures::stream::iter(media_fetches)
                        .buffer_unordered(10)
                        .collect::<Vec<_>>()
                        .await
                },
                |results| Message::MediaFetchedBatch(results).into(),
            ));
        }
        #[cfg(feature = "video-player")]
        for (source, mxc_url, filename) in autoplay_requests {
            tasks.push(cosmic::iced::Task::done(
                Message::PlayVideo {
                    source,
                    mxc_url,
                    filename,
                    autoplay: true,
                }
                .into(),
            ));
        }
        if !urls_to_fetch.is_empty() {
            let matrix = self.matrix.clone();
            let og_tasks: Vec<Task<Action<Message>>> = urls_to_fetch
                .into_iter()
                .map(|url| {
                    let matrix = matrix.clone();
                    Task::perform(
                        crate::utils::og::fetch_preview(url.clone(), matrix),
                        move |res| Action::from(Message::OgPreviewFetched(url, res)),
                    )
                })
                .collect();
            tasks.push(Task::batch(og_tasks));
        }

        let mapped_diff = match diff {
            eyeball_im::VectorDiff::Insert { index, value } => eyeball_im::VectorDiff::Insert {
                index,
                value: ConstellationItem::new(value, self.user_id.as_deref()),
            },
            eyeball_im::VectorDiff::Set { index, value } => eyeball_im::VectorDiff::Set {
                index,
                value: ConstellationItem::new(value, self.user_id.as_deref()),
            },
            eyeball_im::VectorDiff::PushBack { value } => eyeball_im::VectorDiff::PushBack {
                value: ConstellationItem::new(value, self.user_id.as_deref()),
            },
            eyeball_im::VectorDiff::PushFront { value } => eyeball_im::VectorDiff::PushFront {
                value: ConstellationItem::new(value, self.user_id.as_deref()),
            },
            eyeball_im::VectorDiff::Append { values } => eyeball_im::VectorDiff::Append {
                values: values
                    .into_iter()
                    .map(|v| ConstellationItem::new(v, self.user_id.as_deref()))
                    .collect(),
            },
            eyeball_im::VectorDiff::Reset { values } => eyeball_im::VectorDiff::Reset {
                values: values
                    .into_iter()
                    .map(|v| ConstellationItem::new(v, self.user_id.as_deref()))
                    .collect(),
            },
            eyeball_im::VectorDiff::Remove { index } => eyeball_im::VectorDiff::Remove { index },
            eyeball_im::VectorDiff::PopBack => eyeball_im::VectorDiff::PopBack,
            eyeball_im::VectorDiff::PopFront => eyeball_im::VectorDiff::PopFront,
            eyeball_im::VectorDiff::Clear => eyeball_im::VectorDiff::Clear,
            eyeball_im::VectorDiff::Truncate { length } => {
                eyeball_im::VectorDiff::Truncate { length }
            }
        };

        if is_thread {
            if let Some(root_id) = root_id
                && self.active_thread_root == Some(root_id)
            {
                let is_append = match &mapped_diff {
                    eyeball_im::VectorDiff::PushBack { .. } => true,
                    eyeball_im::VectorDiff::Append { .. } => true,
                    eyeball_im::VectorDiff::Insert { index, .. } => {
                        *index >= self.threaded_timeline_items.len()
                    }
                    _ => false,
                };

                let is_prepend = match &mapped_diff {
                    eyeball_im::VectorDiff::PushFront { .. } => true,
                    eyeball_im::VectorDiff::Insert { index, .. } => {
                        *index < self.threaded_timeline_items.len()
                    }
                    eyeball_im::VectorDiff::Reset { .. } => self.is_loading_more,
                    _ => false,
                };

                let is_reset = matches!(
                    &mapped_diff,
                    eyeball_im::VectorDiff::Reset { .. } | eyeball_im::VectorDiff::Clear
                );

                if is_prepend {
                    self.thread_scroll.needs_adjustment = true;
                }

                self.threaded_timeline_items.apply_diff(mapped_diff);
                if is_reset {
                    // Measured row geometry is meaningless after a reset.
                    scroll_tracker::tracker_mut(self, true).reset();
                }

                let id = crate::timeline_id(true);
                if is_append && self.thread_scroll.is_at_bottom {
                    tasks.push(scrollable::snap_to(
                        id,
                        scrollable::RelativeOffset::END.into(),
                    ));
                } else if is_reset {
                    if self.thread_scroll.is_at_bottom {
                        tasks.push(scrollable::snap_to(
                            id,
                            scrollable::RelativeOffset::END.into(),
                        ));
                    } else {
                        tasks.push(scrollable::scroll_to(
                            id,
                            scrollable::AbsoluteOffset {
                                x: Some(0.0),
                                y: Some(self.thread_scroll.last_offset),
                            },
                        ));
                    }
                }
            }
        } else {
            let is_append = match &mapped_diff {
                eyeball_im::VectorDiff::PushBack { .. } => true,
                eyeball_im::VectorDiff::Append { .. } => true,
                eyeball_im::VectorDiff::Insert { index, .. } => *index >= self.timeline_items.len(),
                _ => false,
            };

            let is_prepend = match &mapped_diff {
                eyeball_im::VectorDiff::PushFront { .. } => true,
                eyeball_im::VectorDiff::Insert { index, .. } => *index < self.timeline_items.len(),
                eyeball_im::VectorDiff::Reset { .. } => self.is_loading_more,
                _ => false,
            };

            let is_reset = matches!(
                &mapped_diff,
                eyeball_im::VectorDiff::Reset { .. } | eyeball_im::VectorDiff::Clear
            );

            if is_prepend {
                self.main_scroll.needs_adjustment = true;
            }

            let preserved_jump = self.main_scroll.tracker.pending_jump.clone();
            let preserved_keep = self.main_scroll.tracker.keep_jump_centered.clone();
            self.timeline_items.apply_diff(mapped_diff);
            if is_reset {
                // Measured row geometry is meaningless after a reset, but keep
                // any active jump target so we re-center on it rather than 0.0.
                scroll_tracker::tracker_mut(self, false).reset();
                self.main_scroll.tracker.pending_jump = preserved_jump;
                self.main_scroll.tracker.keep_jump_centered = preserved_keep;
            }
            self.recompute_timeline_metadata();

            let id = crate::timeline_id(false);
            if let Some(task) = self.check_and_perform_initial_scroll() {
                tasks.push(task);
            } else if (is_reset || is_prepend || self.main_scroll.tracker.pending_jump.is_some())
                && let Some(reanchor) = self.reanchor_active_jump()
            {
                tasks.push(reanchor);
            } else if is_append
                && self.main_scroll.is_at_bottom
                && self.main_scroll.tracker.keep_jump_centered.is_none()
            {
                tasks.push(scrollable::snap_to(
                    id,
                    scrollable::RelativeOffset::END.into(),
                ));
            } else if is_reset {
                if self.main_scroll.is_at_bottom {
                    tasks.push(scrollable::snap_to(
                        id,
                        scrollable::RelativeOffset::END.into(),
                    ));
                } else {
                    tasks.push(scrollable::scroll_to(
                        id,
                        scrollable::AbsoluteOffset {
                            x: Some(0.0),
                            y: Some(self.main_scroll.last_offset),
                        },
                    ));
                }
            }
        }

        if !tasks.is_empty() {
            cosmic::iced::Task::batch(tasks)
        } else {
            Task::none()
        }
    }

    pub fn handle_matrix_event(
        &mut self,
        event: matrix::MatrixEvent,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match event {
            matrix::MatrixEvent::SyncStatusChanged(status) => {
                self.sync_status = status;
                Task::none()
            }
            matrix::MatrixEvent::SyncIndicatorChanged(show) => {
                self.is_sync_indicator_active = show;
                Task::none()
            }
            matrix::MatrixEvent::RoomDiff(diff) => {
                let mut new_avatar_urls = Vec::new();
                match &*diff {
                    eyeball_im::VectorDiff::Insert { value, .. }
                    | eyeball_im::VectorDiff::PushBack { value }
                    | eyeball_im::VectorDiff::PushFront { value } => {
                        self.joined_room_ids.insert(value.id.clone());
                        if let Some(name) = &value.name {
                            self.room_name_cache.insert(value.id.clone(), name.clone());
                        }
                        if let Some(url) = &value.avatar_url {
                            new_avatar_urls.push(url.clone());
                        }
                    }
                    eyeball_im::VectorDiff::Remove { index } => {
                        if let Some(room) = self.room_list.get(*index) {
                            self.joined_room_ids.remove(&room.id);
                            self.room_name_cache.remove(&room.id);
                        }
                    }
                    eyeball_im::VectorDiff::Set { index, value } => {
                        if let Some(old_room) = self.room_list.get(*index) {
                            self.joined_room_ids.remove(&old_room.id);
                            self.room_name_cache.remove(&old_room.id);
                        }
                        self.joined_room_ids.insert(value.id.clone());
                        if let Some(name) = &value.name {
                            self.room_name_cache.insert(value.id.clone(), name.clone());
                        }
                        if let Some(url) = &value.avatar_url {
                            new_avatar_urls.push(url.clone());
                        }
                    }
                    eyeball_im::VectorDiff::PopBack => {
                        if let Some(room) = self.room_list.last() {
                            self.joined_room_ids.remove(&room.id);
                            self.room_name_cache.remove(&room.id);
                        }
                    }
                    eyeball_im::VectorDiff::PopFront => {
                        if let Some(room) = self.room_list.first() {
                            self.joined_room_ids.remove(&room.id);
                            self.room_name_cache.remove(&room.id);
                        }
                    }
                    eyeball_im::VectorDiff::Clear => {
                        self.joined_room_ids.clear();
                        self.room_name_cache.clear();
                    }
                    eyeball_im::VectorDiff::Reset { values }
                    | eyeball_im::VectorDiff::Append { values } => {
                        for r in values {
                            if !self.joined_room_ids.contains(&r.id) {
                                self.joined_room_ids.insert(r.id.clone());
                            }
                            if let Some(name) = &r.name {
                                self.room_name_cache.insert(r.id.clone(), name.clone());
                            }
                            if let Some(url) = &r.avatar_url {
                                new_avatar_urls.push(url.clone());
                            }
                        }
                    }
                    eyeball_im::VectorDiff::Truncate { length } => {
                        for room in self.room_list.iter().skip(*length) {
                            self.joined_room_ids.remove(&room.id);
                            self.room_name_cache.remove(&room.id);
                        }
                    }
                }

                self.room_list.apply_diff(*diff);
                self.rebuild_room_index();
                self.update_filtered_rooms();
                self.rebuild_space_nav_model();
                if !self.open_tabs.is_empty() {
                    self.rebuild_tab_model();
                }
                let title_task = self.update_title();
                let avatar_task = self.fetch_room_avatars_task(new_avatar_urls);
                Task::batch(vec![title_task, avatar_task])
            }
            matrix::MatrixEvent::TimelineDiff(diff) => self.handle_timeline_diff(diff, false, None),
            matrix::MatrixEvent::TimelineReset => {
                let is_background_reset = self.main_scroll.is_initialized;
                let has_event_target = self.pending_event_focus.is_some()
                    || self.active_event_focus.is_some()
                    || self.main_scroll.tracker.pending_jump.is_some()
                    || self.main_scroll.tracker.keep_jump_centered.is_some();
                self.timeline_items.clear();
                self.recompute_timeline_metadata();
                self.needs_initial_scroll = !is_background_reset && !has_event_target;
                self.main_scroll.needs_restoration = is_background_reset && !has_event_target;
                self.main_scroll.last_content_height = 0.0;
                self.main_scroll.last_viewport_width = 0.0;
                self.main_scroll.last_viewport_height = 0.0;
                self.main_scroll.needs_adjustment = false;
                // Measured geometry is gone; invalidate in-flight row
                // measurements for this room too.
                let preserved_jump = self.main_scroll.tracker.pending_jump.take();
                let preserved_keep = self.main_scroll.tracker.keep_jump_centered.take();
                self.main_scroll.tracker.reset();
                self.main_scroll.tracker.pending_jump = preserved_jump;
                self.main_scroll.tracker.keep_jump_centered = preserved_keep;
                self.scroll_generation += 1;
                if !is_background_reset {
                    self.main_scroll.is_at_bottom = !has_event_target;
                    self.thread_scroll.is_at_bottom = true;
                }
                self.main_scroll.is_initialized = false;
                Task::none()
            }
            matrix::MatrixEvent::TimelineInitFinished => {
                self.main_scroll.is_initialized = true;
                // A permalink or cross-room jump asked us to focus on a
                // specific event. Handle it first so default initial/unread
                // scrolling cannot discard or overwrite the focus task.
                if self.pending_event_focus.is_some() {
                    self.needs_initial_scroll = false;
                    self.main_scroll.needs_restoration = false;
                    self.pending_room_restore = None;
                    self.main_scroll.tracker.end_snap_scheduled = false;
                    self.main_scroll.is_at_bottom = false;
                    if self.is_loading_more && self.active_event_focus.is_none() {
                        return Task::none();
                    }
                    return self.check_pending_event_focus();
                }
                if let Some(reanchor) = self.reanchor_active_jump() {
                    return reanchor;
                }
                if self.main_scroll.needs_restoration {
                    self.main_scroll.needs_restoration = false;
                    if self.main_scroll.is_at_bottom {
                        scrollable::snap_to(
                            TIMELINE_ID.clone(),
                            scrollable::RelativeOffset::END.into(),
                        )
                    } else {
                        scrollable::scroll_to(
                            TIMELINE_ID.clone(),
                            scrollable::AbsoluteOffset {
                                x: Some(0.0),
                                y: Some(self.main_scroll.last_offset),
                            },
                        )
                    }
                } else if let Some(task) = self.check_and_perform_initial_scroll() {
                    task
                } else {
                    Task::none()
                }
            }
            matrix::MatrixEvent::ReactionAdded { .. } => {
                // For now, we don't do anything specific as reactions are handled via TimelineDiff
                Task::none()
            }
            matrix::MatrixEvent::IgnoredUsersChanged(users) => {
                self.user_settings.ignored_users = users;
                Task::none()
            }
            matrix::MatrixEvent::SpaceHierarchyChanged => {
                let mut tasks = Vec::new();
                if let Some(matrix) = &self.matrix
                    && let Some(sid) = &self.selected_space
                {
                    let matrix_clone = matrix.clone();
                    let sid_clone = sid.clone();
                    tasks.push(Task::perform(
                        async move {
                            let _ = matrix_clone.update_room_list_filter(Some(sid_clone)).await;
                        },
                        |_| Action::from(Message::SpaceFilterUpdated),
                    ));
                }
                self.update_filtered_rooms();
                if tasks.is_empty() {
                    Task::none()
                } else {
                    Task::batch(tasks)
                }
            }
            matrix::MatrixEvent::CallParticipantsChanged {
                room_id,
                participants,
            } => {
                self.call_participants.insert(room_id.into(), participants);
                Task::none()
            }
            matrix::MatrixEvent::VerificationRequested(req) => {
                let summary = crate::fl!("verification-request-received");
                let other_user = req.other_user_id().to_string();
                let body = match req.state() {
                    matrix_sdk::encryption::verification::VerificationRequestState::Requested {
                        other_device_data,
                        ..
                    } => crate::fl!(
                        "verification-request-from",
                        sender = other_user,
                        device = other_device_data.device_id().to_string()
                    ),
                    _ => crate::fl!("verification-request-from-device", device = other_user),
                };
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        let _ = crate::constellation::state::build_verification_notification(
                            &summary, &body,
                        )
                        .show_async()
                        .await;
                    });
                } else {
                    let _ = crate::constellation::state::build_verification_notification(
                        &summary, &body,
                    )
                    .show();
                }
                self.user_settings.update(
                    crate::settings::user::Message::IncomingVerificationRequest(req),
                    &self.matrix,
                )
            }
        }
    }

    pub fn handle_load_more(
        &mut self,
        is_thread: bool,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.is_loading_more {
            return Task::none();
        }

        if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
            self.is_loading_more = true;
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            let root_id = if is_thread {
                self.active_thread_root.clone()
            } else {
                None
            };
            let focus_event_id = if is_thread {
                None
            } else {
                self.active_event_focus.clone()
            };

            Task::perform(
                async move {
                    if let Some(root_id) = root_id {
                        let timeline = matrix.threaded_timeline(&room_id, &root_id).await?;
                        timeline.paginate_backwards(20).await?;
                    } else if let Some(focus_id) = focus_event_id {
                        let timeline = matrix.event_timeline(&room_id, focus_id).await?;
                        timeline.paginate_backwards(20).await?;
                    } else {
                        matrix.paginate_backwards(&room_id, 20).await?;
                    }
                    Ok(())
                },
                |res: Result<(), anyhow::Error>| {
                    Action::from(Message::LoadMoreFinished(res.map_err(|e| e.to_string())))
                },
            )
        } else {
            Task::none()
        }
    }

    pub(super) fn batch_all(tasks: Vec<Task<Action<Message>>>) -> Task<Action<Message>> {
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    pub(crate) fn handle_load_more_finished(
        &mut self,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        self.is_loading_more = false;
        if let Err(e) = res {
            self.set_error(crate::fl!("error-failed-load-more", error = e.to_string()).to_string());
        }

        if self.main_scroll.is_initialized && self.pending_event_focus.is_some() {
            self.needs_initial_scroll = false;
            self.main_scroll.needs_restoration = false;
            self.pending_room_restore = None;
            self.main_scroll.tracker.end_snap_scheduled = false;
            self.main_scroll.is_at_bottom = false;
            return self.check_pending_event_focus();
        }

        if let Some(task) = self.check_and_perform_initial_scroll() {
            task
        } else {
            Task::none()
        }
    }

    pub(crate) fn handle_dismiss_error(&mut self) -> Task<Action<Message>> {
        self.error = None;
        self.error_autoclose_deadline = None;
        if matches!(
            self.sync_status,
            matrix::SyncStatus::Error(_) | matrix::SyncStatus::MissingSlidingSyncSupport
        ) {
            self.sync_status = matrix::SyncStatus::Disconnected;
        }
        Task::none()
    }

    pub(crate) fn handle_close_image(&mut self) -> Task<Action<Message>> {
        self.fullscreen_image = None;
        self.main_scroll.needs_layout_restoration = true;
        self.thread_scroll.needs_layout_restoration = true;
        self.restore_scroll_task()
    }
}
