use crate::constellation::{Tab, scroll};
use crate::matrix::{self, TimelineItem};
use crate::{
    ApplyVectorDiffExt, Constellation, ConstellationItem, MediaSource, Message, TIMELINE_ID,
};
use cosmic::iced::widget::scrollable;
use cosmic::{Action, Application, Task};
use futures::FutureExt;
use futures::stream::StreamExt;
use matrix_sdk::ruma::OwnedEventId;
use matrix_sdk::ruma::events::room::message::{
    ImageMessageEventContent, MessageType, VideoMessageEventContent,
};
use matrix_sdk_ui::timeline::TimelineDetails;
use std::sync::Arc;

type PinnedOutput =
    std::pin::Pin<Box<dyn Future<Output = (String, Result<Vec<u8>, String>)> + Send + 'static>>;

impl Constellation {
    pub fn restore_scroll_task(&self) -> Task<Action<Message>> {
        let is_thread = self.active_thread_root.is_some();
        let is_at_bottom = if is_thread {
            self.is_threaded_timeline_at_bottom
        } else {
            self.is_timeline_at_bottom
        };
        let offset = if is_thread {
            self.last_threaded_timeline_offset
        } else {
            self.last_timeline_offset
        };
        let timeline_id = crate::timeline_id(is_thread);

        if is_at_bottom {
            scrollable::snap_to(timeline_id, scrollable::RelativeOffset::END.into())
        } else {
            scrollable::scroll_to(
                timeline_id,
                scrollable::AbsoluteOffset {
                    x: Some(0.0),
                    y: Some(offset),
                },
            )
        }
    }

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

    fn check_avatar_media(
        &self,
        event: &matrix_sdk_ui::timeline::EventTimelineItem,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
    ) {
        if let TimelineDetails::Ready(profile) = event.sender_profile()
            && let Some(avatar_url) = &profile.avatar_url
        {
            let url_str = avatar_url.to_string();
            if !self.media_cache.contains_key(&url_str) {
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
    }

    fn check_sticker_media(
        &self,
        event: &matrix_sdk_ui::timeline::EventTimelineItem,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
    ) -> bool {
        if let Some(sticker) = event.content().as_sticker() {
            let content = sticker.content();
            let source: MediaSource = content.source.clone().into();
            let mxc_url = match &source {
                MediaSource::Plain(uri) => uri.to_string(),
                MediaSource::Encrypted(file) => file.url.to_string(),
            };
            if !self.media_cache.contains_key(&mxc_url) {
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
            true
        } else {
            false
        }
    }

    fn check_emoticon_media(
        &self,
        message: &matrix_sdk_ui::timeline::Message,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
    ) {
        let formatted = match message.msgtype() {
            MessageType::Text(t) => t.formatted.as_ref(),
            MessageType::Notice(n) => n.formatted.as_ref(),
            MessageType::Emote(e) => e.formatted.as_ref(),
            _ => None,
        };
        if let Some(f) = formatted
            && f.body.contains("data-mx-emoticon")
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
    }

    fn check_image_media(
        &self,
        image: &ImageMessageEventContent,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
    ) {
        let mxc_url = match &image.source {
            MediaSource::Plain(uri) => uri.to_string(),
            MediaSource::Encrypted(file) => file.url.to_string(),
        };
        if !self.media_cache.contains_key(&mxc_url) {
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

    fn check_video_media(
        &self,
        video: &VideoMessageEventContent,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
        #[cfg(feature = "video-player")] autoplay_requests: &mut Vec<(MediaSource, String, String)>,
    ) {
        // Fetch the video thumbnail so the play button has a preview.
        if let Some(info) = &video.info
            && let Some(thumb_source) = &info.thumbnail_source
        {
            let thumb_url = match thumb_source {
                MediaSource::Plain(uri) => uri.to_string(),
                MediaSource::Encrypted(file) => file.url.to_string(),
            };
            if !self.media_cache.contains_key(&thumb_url) {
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
        // Queue autoplay if enabled.
        #[cfg(feature = "video-player")]
        if self.app_settings.autoplay_videos {
            let mxc_url = match &video.source {
                MediaSource::Plain(uri) => uri.to_string(),
                MediaSource::Encrypted(file) => file.url.to_string(),
            };
            if !self.video_cache.contains_key(&mxc_url) && !self.loading_videos.contains(&mxc_url) {
                autoplay_requests.push((video.source.clone(), mxc_url, video.body.clone()));
            }
        }
    }

    fn check_item_media(
        &self,
        item: &Arc<TimelineItem>,
        matrix: &crate::matrix::MatrixEngine,
        fetches: &mut Vec<PinnedOutput>,
        #[cfg(feature = "video-player")] autoplay_requests: &mut Vec<(MediaSource, String, String)>,
    ) {
        let Some(event) = item.as_event() else {
            return;
        };

        self.check_avatar_media(event, matrix, fetches);

        if !self.user_settings.media_previews_display_policy {
            return;
        }

        if self.check_sticker_media(event, matrix, fetches) {
            return;
        }

        let Some(message) = event.content().as_message() else {
            return;
        };

        self.check_emoticon_media(message, matrix, fetches);

        match message.msgtype() {
            MessageType::Image(image) => {
                self.check_image_media(image, matrix, fetches);
            }
            MessageType::Video(video) => {
                self.check_video_media(
                    video,
                    matrix,
                    fetches,
                    #[cfg(feature = "video-player")]
                    autoplay_requests,
                );
            }
            _ => {}
        }
    }

    pub fn fetch_missing_media(&mut self) -> Task<Action<Message>> {
        let mut media_fetches: Vec<PinnedOutput> = Vec::new();
        #[cfg(feature = "video-player")]
        let mut autoplay_requests: Vec<(MediaSource, String, String)> = Vec::new();

        let matrix = match &self.matrix {
            Some(m) => m.clone(),
            None => return Task::none(),
        };

        for item in self
            .timeline_items
            .iter()
            .chain(self.threaded_timeline_items.iter())
        {
            if let Some(t_item) = &item.item {
                self.check_item_media(
                    t_item,
                    &matrix,
                    &mut media_fetches,
                    #[cfg(feature = "video-player")]
                    &mut autoplay_requests,
                );
            }
        }

        let mut tasks: Vec<Task<Action<Message>>> = Vec::new();
        if !media_fetches.is_empty() {
            tasks.push(Task::perform(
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
            tasks.push(Task::done(
                Message::PlayVideo {
                    source,
                    mxc_url,
                    filename,
                    autoplay: true,
                }
                .into(),
            ));
        }

        if let Some(og_task) = self.fetch_missing_og_previews() {
            tasks.push(og_task);
        }
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }
    pub fn fetch_missing_og_previews(&mut self) -> Option<Task<Action<Message>>> {
        if !self.user_settings.media_previews_display_policy {
            return None;
        }
        let mut urls_to_fetch = Vec::new();

        let mut check_links = |links: &[(String, String)]| {
            for (_label, url) in links {
                if (url.starts_with("http://") || url.starts_with("https://"))
                    && !url.contains("matrix.to/#/")
                    && !self.og_cache.contains_key(url)
                {
                    self.og_cache
                        .insert(url.clone(), crate::utils::og::OgState::Pending);
                    urls_to_fetch.push(url.clone());
                }
            }
        };

        for item in self
            .timeline_items
            .iter()
            .chain(self.threaded_timeline_items.iter())
        {
            check_links(&item.markdown_links);
            check_links(&item.plain_links);
        }

        if self.composer_is_preview {
            check_links(&self.composer_preview_links);
        }

        if urls_to_fetch.is_empty() {
            None
        } else {
            let matrix = self.matrix.clone();
            let tasks: Vec<Task<Action<Message>>> = urls_to_fetch
                .into_iter()
                .map(|url| {
                    let matrix = matrix.clone();
                    Task::perform(
                        crate::utils::og::fetch_preview(url.clone(), matrix),
                        move |res| Action::from(Message::OgPreviewFetched(url, res)),
                    )
                })
                .collect();
            Some(Task::batch(tasks))
        }
    }

    pub(super) fn check_and_perform_initial_scroll(
        &mut self,
    ) -> Option<Task<Action<<Constellation as Application>::Message>>> {
        if self.needs_initial_scroll && !self.is_loading_more && self.is_timeline_initialized {
            self.needs_initial_scroll = false;
            if self.timeline_items.is_empty() {
                return None;
            }
            // Returning to a room we memorized a scroll anchor for overrides
            // default placement; the anchor is resolved once the freshly
            // built timeline has been measured.
            if self.active_event_focus.is_none() && self.pending_room_restore.is_some() {
                self.scroll_main.measure_pending = true;
                return Some(scroll::measure_timeline_task(false, self.scroll_generation));
            }
            return self.default_initial_scroll_task();
        }
        None
    }

    /// Default open placement: bottom for fresh joins / fully-read rooms,
    /// otherwise aligned near the first unread item.
    fn default_initial_scroll_task(
        &self,
    ) -> Option<Task<Action<<Constellation as Application>::Message>>> {
        let room_id = self.selected_room.as_ref()?;
        let unread_count = self.room_by_id(room_id).map_or(0, |room| room.unread_count);

        let offset = if self.is_first_time_joining || unread_count == 0 {
            scrollable::RelativeOffset::END
        } else {
            let total_items = self.timeline_items.len();
            let unread = unread_count as usize;
            if total_items == 0 {
                scrollable::RelativeOffset::END
            } else if unread >= total_items {
                scrollable::RelativeOffset::START
            } else {
                let ratio = (total_items - unread) as f32 / total_items as f32;
                scrollable::RelativeOffset { x: 0.0, y: ratio }
            }
        };

        Some(scrollable::snap_to(TIMELINE_ID.clone(), offset.into()))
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
                    self.needs_threaded_scroll_adjustment = true;
                }

                self.threaded_timeline_items.apply_diff(mapped_diff);
                if is_reset {
                    // Measured row geometry is meaningless after a reset.
                    scroll::tracker_mut(self, true).reset();
                }

                let id = crate::timeline_id(true);
                if is_append && self.is_threaded_timeline_at_bottom {
                    tasks.push(scrollable::snap_to(
                        id,
                        scrollable::RelativeOffset::END.into(),
                    ));
                } else if is_reset {
                    if self.is_threaded_timeline_at_bottom {
                        tasks.push(scrollable::snap_to(
                            id,
                            scrollable::RelativeOffset::END.into(),
                        ));
                    } else {
                        tasks.push(scrollable::scroll_to(
                            id,
                            scrollable::AbsoluteOffset {
                                x: Some(0.0),
                                y: Some(self.last_threaded_timeline_offset),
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
                self.needs_scroll_adjustment = true;
            }

            let preserved_jump = self.scroll_main.pending_jump.clone();
            let preserved_keep = self.scroll_main.keep_jump_centered.clone();
            self.timeline_items.apply_diff(mapped_diff);
            if is_reset {
                // Measured row geometry is meaningless after a reset, but keep
                // any active jump target so we re-center on it rather than 0.0.
                scroll::tracker_mut(self, false).reset();
                self.scroll_main.pending_jump = preserved_jump;
                self.scroll_main.keep_jump_centered = preserved_keep;
            }
            self.recompute_timeline_metadata();

            let id = crate::timeline_id(false);
            if let Some(task) = self.check_and_perform_initial_scroll() {
                tasks.push(task);
            } else if (is_reset || is_prepend || self.scroll_main.pending_jump.is_some())
                && let Some(reanchor) = self.reanchor_active_jump()
            {
                tasks.push(reanchor);
            } else if is_append
                && self.is_timeline_at_bottom
                && self.scroll_main.keep_jump_centered.is_none()
            {
                tasks.push(scrollable::snap_to(
                    id,
                    scrollable::RelativeOffset::END.into(),
                ));
            } else if is_reset {
                if self.is_timeline_at_bottom {
                    tasks.push(scrollable::snap_to(
                        id,
                        scrollable::RelativeOffset::END.into(),
                    ));
                } else {
                    tasks.push(scrollable::scroll_to(
                        id,
                        scrollable::AbsoluteOffset {
                            x: Some(0.0),
                            y: Some(self.last_timeline_offset),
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
                match &*diff {
                    eyeball_im::VectorDiff::Insert { value, .. }
                    | eyeball_im::VectorDiff::PushBack { value }
                    | eyeball_im::VectorDiff::PushFront { value } => {
                        self.joined_room_ids.insert(value.id.clone());
                        if let Some(name) = &value.name {
                            self.room_name_cache.insert(value.id.clone(), name.clone());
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
                self.update_title()
            }
            matrix::MatrixEvent::TimelineDiff(diff) => self.handle_timeline_diff(diff, false, None),
            matrix::MatrixEvent::TimelineReset => {
                let is_background_reset = self.is_timeline_initialized;
                let has_event_target = self.pending_event_focus.is_some()
                    || self.active_event_focus.is_some()
                    || self.scroll_main.pending_jump.is_some()
                    || self.scroll_main.keep_jump_centered.is_some();
                self.timeline_items.clear();
                self.recompute_timeline_metadata();
                self.needs_initial_scroll = !is_background_reset && !has_event_target;
                self.needs_scroll_restoration = is_background_reset && !has_event_target;
                self.last_content_height = 0.0;
                self.last_viewport_width = 0.0;
                self.last_viewport_height = 0.0;
                self.needs_scroll_adjustment = false;
                // Measured geometry is gone; invalidate in-flight row
                // measurements for this room too.
                let preserved_jump = self.scroll_main.pending_jump.take();
                let preserved_keep = self.scroll_main.keep_jump_centered.take();
                self.scroll_main.reset();
                self.scroll_main.pending_jump = preserved_jump;
                self.scroll_main.keep_jump_centered = preserved_keep;
                self.scroll_generation += 1;
                if !is_background_reset {
                    self.is_timeline_at_bottom = !has_event_target;
                    self.is_threaded_timeline_at_bottom = true;
                }
                self.is_timeline_initialized = false;
                Task::none()
            }
            matrix::MatrixEvent::TimelineInitFinished => {
                self.is_timeline_initialized = true;
                // A permalink or cross-room jump asked us to focus on a
                // specific event. Handle it first so default initial/unread
                // scrolling cannot discard or overwrite the focus task.
                if self.pending_event_focus.is_some() {
                    self.needs_initial_scroll = false;
                    self.needs_scroll_restoration = false;
                    self.pending_room_restore = None;
                    self.scroll_main.end_snap_scheduled = false;
                    self.is_timeline_at_bottom = false;
                    if self.is_loading_more && self.active_event_focus.is_none() {
                        return Task::none();
                    }
                    return self.check_pending_event_focus();
                }
                if let Some(reanchor) = self.reanchor_active_jump() {
                    return reanchor;
                }
                if self.needs_scroll_restoration {
                    self.needs_scroll_restoration = false;
                    if self.is_timeline_at_bottom {
                        scrollable::snap_to(
                            TIMELINE_ID.clone(),
                            scrollable::RelativeOffset::END.into(),
                        )
                    } else {
                        scrollable::scroll_to(
                            TIMELINE_ID.clone(),
                            scrollable::AbsoluteOffset {
                                x: Some(0.0),
                                y: Some(self.last_timeline_offset),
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

    pub(super) fn handle_timeline_scrolled(
        &mut self,
        viewport: cosmic::iced::widget::scrollable::Viewport,
        is_thread: bool,
    ) -> Task<Action<Message>> {
        let current_offset = viewport.absolute_offset().y;
        let current_height = viewport.content_bounds().height;

        let is_initialized = if is_thread {
            self.is_threaded_timeline_initialized
        } else {
            self.is_timeline_initialized
        };
        if !is_initialized {
            return Task::none();
        }

        // Track observed geometry so in-flight measurements can be judged
        // fresh or stale.
        scroll::tracker_mut(self, is_thread).note_observed(viewport.bounds().width, current_height);

        // While an explicit message jump is waiting for row measurement, record
        // observed dimensions and trigger measurement without arming bottom-snap
        // or back-pagination.
        if !is_thread && self.scroll_main.pending_jump.is_some() {
            self.last_content_height = current_height;
            self.last_viewport_width = viewport.bounds().width;
            self.last_viewport_height = viewport.bounds().height;
            self.is_timeline_at_bottom = false;
            if !self.scroll_main.measure_pending {
                self.scroll_main.measure_pending = true;
                return scroll::measure_timeline_task(false, self.scroll_generation);
            }
            return Task::none();
        }

        let prefix = if is_thread {
            "TimelineScrolled (thread)"
        } else {
            "TimelineScrolled"
        };
        let last_content_height = if is_thread {
            self.last_threaded_content_height
        } else {
            self.last_content_height
        };
        let last_viewport_width = if is_thread {
            self.last_threaded_viewport_width
        } else {
            self.last_viewport_width
        };
        let last_viewport_height = if is_thread {
            self.last_threaded_viewport_height
        } else {
            self.last_viewport_height
        };
        let needs_layout_scroll_restoration = if is_thread {
            self.needs_threaded_layout_scroll_restoration
        } else {
            self.needs_layout_scroll_restoration
        };
        let needs_scroll_adjustment = if is_thread {
            self.needs_threaded_scroll_adjustment
        } else {
            self.needs_scroll_adjustment
        };

        tracing::info!(
            "{}: offset={}, content_height={}, viewport_w={}, viewport_h={}, last_h={}, last_w={}, last_vh={}",
            prefix,
            current_offset,
            current_height,
            viewport.bounds().width,
            viewport.bounds().height,
            last_content_height,
            last_viewport_width,
            last_viewport_height
        );

        let mut is_layout_resize = false;
        if (needs_layout_scroll_restoration
            || (last_content_height > 0.0 && current_height != last_content_height)
            || (last_viewport_width > 0.0 && viewport.bounds().width != last_viewport_width)
            || (last_viewport_height > 0.0 && viewport.bounds().height != last_viewport_height))
            && !needs_scroll_adjustment
        {
            is_layout_resize = true;
        }

        if is_thread {
            self.needs_threaded_layout_scroll_restoration = false;
        } else {
            self.needs_layout_scroll_restoration = false;
        }
        let mut measure_tasks: Vec<Task<Action<Message>>> = Vec::new();

        let mut task = Task::none();
        let mut actual_offset = current_offset;

        let needs_adjustment = if is_thread {
            self.needs_threaded_scroll_adjustment
        } else {
            self.needs_scroll_adjustment
        };

        if !is_thread && self.scroll_main.keep_jump_centered.is_some() {
            if !is_layout_resize
                && !needs_adjustment
                && (current_offset - self.last_timeline_offset).abs() > 2.0
            {
                // User scrolled manually: release jump lock so scrolling behaves normally.
                self.scroll_main.keep_jump_centered = None;
            } else if is_layout_resize && let Some(reanchor) = self.reanchor_active_jump() {
                self.last_content_height = current_height;
                self.last_viewport_width = viewport.bounds().width;
                self.last_viewport_height = viewport.bounds().height;
                return reanchor;
            }
        }

        if needs_adjustment && last_content_height > 0.0 && current_height > last_content_height {
            if is_thread {
                self.needs_threaded_scroll_adjustment = false;
            } else {
                self.needs_scroll_adjustment = false;
            }
            let diff_height = current_height - last_content_height;
            // Rows prepended above shifted every cached anchor down by the
            // same delta; existing row heights are unchanged.
            scroll::tracker_mut(self, is_thread).shift(diff_height);
            actual_offset = current_offset + diff_height;
            let timeline_id = crate::timeline_id(is_thread);
            task = scrollable::scroll_to(
                timeline_id,
                scrollable::AbsoluteOffset {
                    x: Some(0.0),
                    y: Some(actual_offset),
                },
            );
        } else if is_layout_resize {
            let is_at_bottom = if is_thread {
                self.is_threaded_timeline_at_bottom
            } else {
                self.is_timeline_at_bottom
            };
            if is_at_bottom {
                // Remounts destroy the scrollable's state, and any scroll
                // task issued now would run against the pre-rebuild tree and
                // be lost. Defer a plain END re-snap until the rebuilt
                // layout settles; no row geometry is needed for this.
                let tracker = scroll::tracker_mut(self, is_thread);
                if !tracker.end_snap_scheduled {
                    tracker.end_snap_scheduled = true;
                    tracker.end_snap_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
                }
                let last_offset = if is_thread {
                    self.last_threaded_timeline_offset
                } else {
                    self.last_timeline_offset
                };
                // Pixels are meaningless after a width change; decode an
                // anchor from the last measured geometry and resolve it once
                // the reflowed layout has been re-measured.
                let mut expect_initial = false;
                {
                    let tracker = scroll::tracker_mut(self, is_thread);
                    let plan = scroll::plan_reflow(
                        last_offset,
                        &tracker.children,
                        tracker.children_content_height,
                        current_height,
                    )
                    .or_else(|| {
                        // No usable snapshot (e.g. the pane was just
                        // re-selected and its bookkeeping reset). Fall back
                        // to a proportional restore against the last known
                        // total height.
                        if last_content_height > 0.0 && current_height > 0.0 && last_offset > 0.0 {
                            Some(scroll::PendingReflow::Ratio(
                                last_offset / last_content_height,
                            ))
                        } else {
                            None
                        }
                    });
                    if let Some(plan) = plan {
                        tracing::debug!(
                            "{} resize armed reflow restore",
                            if is_thread { "thread" } else { "main" }
                        );
                        tracker.reflow_attempts = 0;
                        tracker.pending_reflow = Some(plan);
                        if !tracker.delayed_scheduled {
                            tracker.delayed_scheduled = true;
                            tracker.measure_deadline = Some(
                                std::time::Instant::now() + std::time::Duration::from_millis(90),
                            );
                        }
                    } else if !is_thread && last_offset <= 0.0 && !self.timeline_items.is_empty() {
                        // Bookkeeping was freshly reset (room just opened) so
                        // there is nothing to preserve; after the remount,
                        // apply the default initial placement instead of
                        // staying parked at the top.
                        expect_initial = true;
                    }
                }
                if expect_initial {
                    self.needs_initial_scroll = true;
                    self.scroll_main.expect_relayout = true;
                    if !self.scroll_main.delayed_scheduled {
                        self.scroll_main.delayed_scheduled = true;
                        self.scroll_main.measure_deadline =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(90));
                    }
                }
            }
        }

        if is_layout_resize {
            tracing::info!("{} layout resize: target_offset={}", prefix, actual_offset);
        }

        let last_offset = if is_thread {
            self.last_threaded_timeline_offset
        } else {
            self.last_timeline_offset
        };
        let should_load = !is_layout_resize && actual_offset < 100.0 && actual_offset < last_offset;
        let is_at_bottom = actual_offset + viewport.bounds().height >= current_height - 20.0;

        if !is_layout_resize {
            if is_thread {
                self.last_threaded_timeline_offset = actual_offset;
                self.last_threaded_content_height = current_height;
                self.last_threaded_viewport_width = viewport.bounds().width;
                self.last_threaded_viewport_height = viewport.bounds().height;
                self.is_threaded_timeline_at_bottom = is_at_bottom;
            } else {
                self.last_timeline_offset = actual_offset;
                self.last_content_height = current_height;
                self.last_viewport_width = viewport.bounds().width;
                self.last_viewport_height = viewport.bounds().height;
                self.is_timeline_at_bottom = is_at_bottom;
                if self.selected_room.is_some() {
                    self.schedule_session_state_save();
                }
            }
            // Keep the measured row snapshot warm so anchors can be decoded
            // whenever a reflow hits.
            let mut request_measure = false;
            let tracker = scroll::tracker_mut(self, is_thread);
            if tracker.is_stale() && !tracker.measure_pending {
                tracker.measure_pending = true;
                request_measure = true;
            }
            if request_measure {
                measure_tasks.push(scroll::measure_timeline_task(
                    is_thread,
                    self.scroll_generation,
                ));
            }
        } else {
            if is_thread {
                self.last_threaded_content_height = current_height;
                self.last_threaded_viewport_width = viewport.bounds().width;
                self.last_threaded_viewport_height = viewport.bounds().height;
            } else {
                self.last_content_height = current_height;
                self.last_viewport_width = viewport.bounds().width;
                self.last_viewport_height = viewport.bounds().height;
            }
        }

        if should_load {
            measure_tasks.push(self.handle_load_more(is_thread));
        }

        measure_tasks.push(task);
        if measure_tasks.len() == 1 {
            Task::none()
        } else {
            Task::batch(measure_tasks)
        }
    }

    /// Apply a measured row snapshot from the live widget tree: resolve a
    /// pending reflow restore or a room-switch restore against it, or just
    /// refresh the cache used for future anchor decoding.
    pub(super) fn handle_timeline_measured(
        &mut self,
        is_thread: bool,
        generation: u64,
        viewport_width: f32,
        measured_viewport_height: f32,
        content_height: f32,
        rows: Vec<(String, f32)>,
    ) -> Task<Action<Message>> {
        // A measurement requested for a room we have already left is worthless.
        if generation != self.scroll_generation {
            tracing::debug!(
                "{} measurement dropped: gen {} != {}",
                if is_thread { "thread" } else { "main" },
                generation,
                self.scroll_generation
            );
            return Task::none();
        }

        let viewport_height = if measured_viewport_height > 0.0 {
            measured_viewport_height
        } else if is_thread {
            self.last_threaded_viewport_height
        } else {
            self.last_viewport_height
        };

        // The measurement completed: release the in-flight slot. Without
        // this, the first measurement wedges the flag `true` forever and all
        // later restores are silently skipped.
        scroll::tracker_mut(self, is_thread).measure_pending = false;

        // Resolve an explicit jump-to-event target before any reflow or room
        // restore so message deep-links center reliably even when initial
        // layout had not yet reported scroll bounds.
        if !is_thread && let Some(event_id) = self.scroll_main.pending_jump.clone() {
            let row_key = format!("{}e:{event_id}", scroll::MAIN_ROW_PREFIX);
            let found_y = rows.iter().find(|(k, _)| *k == row_key).map(|(_, y)| *y);

            if let Some(row_y) = found_y
                && content_height > 0.0
            {
                self.scroll_main.pending_jump = None;
                self.scroll_main.jump_attempts = 0;
                self.scroll_main.store(rows, content_height, viewport_width);
                self.scroll_main
                    .note_observed(viewport_width, content_height);
                self.scroll_main.expect_relayout = false;
                self.needs_layout_scroll_restoration = false;
                self.last_content_height = content_height;
                if viewport_width > 0.0 {
                    self.last_viewport_width = viewport_width;
                }
                if viewport_height > 0.0 {
                    self.last_viewport_height = viewport_height;
                }
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = (row_y - (viewport_height / 2.0)).clamp(0.0, max_offset);
                self.last_timeline_offset = target;
                self.is_timeline_at_bottom = self.scroll_main.keep_jump_centered.is_none()
                    && target + viewport_height >= content_height - 20.0;
                return scrollable::scroll_to(
                    TIMELINE_ID.clone(),
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                );
            }

            let still_in_timeline = self.timeline_items.iter().any(|item| {
                item.item_id.as_ref().is_some_and(
                    |id| matches!(id, matrix::TimelineEventItemId::EventId(eid) if eid == &event_id),
                )
            });
            if still_in_timeline && self.scroll_main.jump_attempts < scroll::MAX_JUMP_ATTEMPTS {
                self.scroll_main.jump_attempts += 1;
                if !self.scroll_main.delayed_scheduled {
                    self.scroll_main.delayed_scheduled = true;
                    self.scroll_main.measure_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(50));
                }
                return Task::none();
            }

            self.scroll_main.pending_jump = None;
            self.scroll_main.jump_attempts = 0;
        }

        let mut tasks: Vec<Task<Action<Message>>> = Vec::new();

        let (fresh, expect_relayout) = {
            let tracker = scroll::tracker_mut(self, is_thread);
            (
                scroll::measurement_is_fresh(tracker, viewport_width, content_height)
                    || tracker.expect_relayout,
                tracker.expect_relayout,
            )
        };
        tracing::debug!(
            "{} measured: w={} ch={} rows={} fresh={} expect_relayout={} pending={}",
            if is_thread { "thread" } else { "main" },
            viewport_width,
            content_height,
            rows.len(),
            fresh,
            expect_relayout,
            scroll::tracker_mut(self, is_thread)
                .pending_reflow
                .is_some(),
        );

        // A reflow is waiting to be resolved against fresh geometry.
        if let Some(pending) = scroll::tracker_mut(self, is_thread).pending_reflow.take() {
            let attempts = scroll::tracker_mut(self, is_thread).reflow_attempts;
            if !fresh && attempts < scroll::MAX_REFLOW_ATTEMPTS {
                // Measured mid-resize; ask again until the layout settles.
                let tracker = scroll::tracker_mut(self, is_thread);
                tracker.reflow_attempts += 1;
                tracker.pending_reflow = Some(pending);
                tracker.measure_pending = true;
                tracing::debug!(
                    "{} measurement stale, retry {}/{}",
                    if is_thread { "thread" } else { "main" },
                    tracker.reflow_attempts,
                    scroll::MAX_REFLOW_ATTEMPTS
                );
                return scroll::measure_timeline_task(is_thread, generation);
            }

            let resolved = {
                let tracker = scroll::tracker_mut(self, is_thread);
                tracker.store(rows, content_height, viewport_width);
                tracker.expect_relayout = false;
                let r = scroll::resolve_reflow(&pending, tracker);
                tracing::debug!(
                    "{} reflow resolve: {:?}",
                    if is_thread { "thread" } else { "main" },
                    r
                );
                r
            };
            if let Some(target) = resolved {
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = target.clamp(0.0, max_offset);
                let at_bottom = target + viewport_height >= content_height - 20.0;
                let id = crate::timeline_id(is_thread);
                if is_thread {
                    self.last_threaded_timeline_offset = target;
                    self.is_threaded_timeline_at_bottom = at_bottom;
                } else {
                    self.last_timeline_offset = target;
                    self.is_timeline_at_bottom = at_bottom;
                }
                tasks.push(scrollable::scroll_to(
                    id,
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                ));
            }
            return Self::batch_all(tasks);
        }

        // A room switch asked us to resume a memorized position once the
        // rebuilt timeline has been laid out and measured.
        if !is_thread && let Some((key, intra_y)) = self.pending_room_restore.take() {
            let found = rows
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, y)| y + intra_y);
            let tracker = scroll::tracker_mut(self, false);
            tracker.store(rows, content_height, viewport_width);
            tracker.expect_relayout = false;
            if let Some(target) = found {
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = target.clamp(0.0, max_offset);
                self.last_timeline_offset = target;
                self.is_timeline_at_bottom = target + viewport_height >= content_height - 20.0;
                tasks.push(scrollable::scroll_to(
                    TIMELINE_ID.clone(),
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                ));
            } else if let Some(task) = self.default_initial_scroll_task() {
                // The memorized row is no longer loaded (history reset while
                // away); fall back to default placement.
                tasks.push(task);
            }
            return Self::batch_all(tasks);
        }

        // A remount with freshly reset bookkeeping asked for default
        // placement once the rebuilt layout has been measured.
        let expect_initial =
            !is_thread && self.needs_initial_scroll && self.scroll_main.expect_relayout;
        let was_at_bottom = if is_thread {
            self.is_threaded_timeline_at_bottom
        } else {
            self.is_timeline_at_bottom
        };
        let expect_end_snap = self.scroll_main.expect_relayout && was_at_bottom && !is_thread;
        let tracker = scroll::tracker_mut(self, is_thread);
        tracker.store(rows, content_height, viewport_width);
        tracker.expect_relayout = false;
        if expect_initial {
            self.needs_initial_scroll = false;
            if let Some(task) = self.default_initial_scroll_task() {
                tasks.push(task);
            }
        } else if expect_end_snap {
            // The pane was at the bottom when a remounting toggle fired; the
            // rebuilt scrollable starts at 0, so snap back to the end.
            tasks.push(scrollable::snap_to(
                crate::timeline_id(is_thread),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        Self::batch_all(tasks)
    }

    /// Run the row-measurement operation now (deduplicated). Emitted by the
    /// deferred task after a layout-affecting toggle has rebuilt the pane.
    /// Fire any deferred scroll restore whose deadline has passed. Driven by
    /// the continuous `RestoreTick` subscription so restores happen without
    /// any user input.
    pub(super) fn handle_restore_tick(&mut self) -> Task<Action<Message>> {
        let now = std::time::Instant::now();

        if self.error.is_some() && self.error_autoclose_deadline.is_some_and(|d| now >= d) {
            self.error = None;
            self.error_autoclose_deadline = None;
        }
        let mut tasks: Vec<Task<Action<Message>>> = Vec::new();

        if self.scroll_main.end_snap_scheduled
            && self.scroll_main.end_snap_deadline.is_some_and(|d| now >= d)
        {
            self.scroll_main.end_snap_scheduled = false;
            tasks.push(scrollable::snap_to(
                crate::timeline_id(false),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        if self.scroll_thread.end_snap_scheduled
            && self
                .scroll_thread
                .end_snap_deadline
                .is_some_and(|d| now >= d)
        {
            self.scroll_thread.end_snap_scheduled = false;
            tasks.push(scrollable::snap_to(
                crate::timeline_id(true),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        if self.scroll_main.delayed_scheduled
            && self.scroll_main.measure_deadline.is_some_and(|d| now >= d)
        {
            self.scroll_main.delayed_scheduled = false;
            self.scroll_main.measure_pending = true;
            tracing::debug!("restore tick: firing main measure");
            tasks.push(scroll::measure_timeline_task(false, self.scroll_generation));
        }
        if self.scroll_thread.delayed_scheduled
            && self
                .scroll_thread
                .measure_deadline
                .is_some_and(|d| now >= d)
        {
            self.scroll_thread.delayed_scheduled = false;
            self.scroll_thread.measure_pending = true;
            tracing::debug!("restore tick: firing thread measure");
            tasks.push(scroll::measure_timeline_task(true, self.scroll_generation));
        }
        if self.session_state_save_deadline.is_some_and(|d| now >= d) {
            tasks.push(self.persist_session_state_async());
        }
        Self::batch_all(tasks)
    }

    fn batch_all(tasks: Vec<Task<Action<Message>>>) -> Task<Action<Message>> {
        if tasks.is_empty() {
            Task::none()
        } else {
            Task::batch(tasks)
        }
    }

    pub(super) fn handle_jump_to_message(
        &mut self,
        event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Task<Action<Message>> {
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &event_id),
            )
        });
        if !exists {
            return Task::none();
        }

        self.highlighted_event = Some(event_id.clone());
        self.needs_initial_scroll = false;
        self.needs_scroll_restoration = false;
        self.needs_layout_scroll_restoration = false;
        self.pending_room_restore = None;
        self.scroll_main.pending_reflow = None;
        self.scroll_main.end_snap_scheduled = false;
        self.is_timeline_at_bottom = false;
        self.scroll_main.keep_jump_centered = Some(event_id.clone());
        self.scroll_main.pending_jump = Some(event_id);
        self.scroll_main.jump_attempts = 0;
        if !self.scroll_main.measure_pending {
            self.scroll_main.measure_pending = true;
            return scroll::measure_timeline_task(false, self.scroll_generation);
        }
        Task::none()
    }

    /// Re-measure and re-center an active jump target immediately after a
    /// timeline reset, back-pagination prepend, or viewport resize.
    pub(super) fn reanchor_active_jump(&mut self) -> Option<Task<Action<Message>>> {
        let target = self
            .scroll_main
            .pending_jump
            .clone()
            .or_else(|| self.scroll_main.keep_jump_centered.clone())?;
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &target),
            )
        });
        if !exists {
            return None;
        }
        self.needs_scroll_adjustment = false;
        self.needs_initial_scroll = false;
        self.needs_scroll_restoration = false;
        self.needs_layout_scroll_restoration = false;
        self.scroll_main.end_snap_scheduled = false;
        self.is_timeline_at_bottom = false;
        self.scroll_generation += 1;
        self.scroll_main.pending_jump = Some(target);
        self.scroll_main.jump_attempts = 0;
        self.scroll_main.measure_pending = true;
        Some(scroll::measure_timeline_task(false, self.scroll_generation))
    }

    /// Coalesce async media/OG height changes into a deferred re-measurement
    /// while a jumped-to message is still anchored.
    pub(super) fn schedule_reanchor_active_jump(&mut self) {
        let Some(target) = self
            .scroll_main
            .pending_jump
            .clone()
            .or_else(|| self.scroll_main.keep_jump_centered.clone())
        else {
            return;
        };
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &target),
            )
        });
        if !exists {
            return;
        }
        self.scroll_main.pending_jump = Some(target);
        self.scroll_main.jump_attempts = 0;
        if !self.scroll_main.delayed_scheduled {
            self.scroll_main.delayed_scheduled = true;
            self.scroll_main.measure_deadline =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(60));
        }
    }

    pub(super) fn handle_matrix_thread_reset(
        &mut self,
        root_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        if self.active_thread_root.as_ref() == Some(&root_id) {
            let is_background_reset = !self.threaded_timeline_items.is_empty();
            self.threaded_timeline_items.clear();
            self.needs_threaded_scroll_restoration = is_background_reset;
            self.last_threaded_content_height = 0.0;
            self.last_threaded_viewport_width = 0.0;
            self.last_threaded_viewport_height = 0.0;
            self.needs_threaded_scroll_adjustment = false;
            self.is_threaded_timeline_initialized = false;
        }
        Task::none()
    }

    pub(super) fn handle_matrix_thread_init_finished(
        &mut self,
        root_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        if self.active_thread_root.as_ref() == Some(&root_id) {
            self.is_threaded_timeline_initialized = true;
            if self.needs_threaded_scroll_restoration {
                self.needs_threaded_scroll_restoration = false;
                let id = crate::timeline_id(true);
                if self.is_threaded_timeline_at_bottom {
                    scrollable::snap_to(id, scrollable::RelativeOffset::END.into())
                } else {
                    scrollable::scroll_to(
                        id,
                        scrollable::AbsoluteOffset {
                            x: Some(0.0),
                            y: Some(self.last_threaded_timeline_offset),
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

    pub(super) fn handle_open_thread(&mut self, root_id: OwnedEventId) -> Task<Action<Message>> {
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

    pub(super) fn handle_load_more_finished(
        &mut self,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        self.is_loading_more = false;
        if let Err(e) = res {
            self.set_error(crate::fl!("error-failed-load-more", error = e.to_string()).to_string());
        }

        if self.is_timeline_initialized && self.pending_event_focus.is_some() {
            self.needs_initial_scroll = false;
            self.needs_scroll_restoration = false;
            self.pending_room_restore = None;
            self.scroll_main.end_snap_scheduled = false;
            self.is_timeline_at_bottom = false;
            return self.check_pending_event_focus();
        }

        if let Some(task) = self.check_and_perform_initial_scroll() {
            task
        } else {
            Task::none()
        }
    }

    pub(super) fn handle_dismiss_error(&mut self) -> Task<Action<Message>> {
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

    pub(super) fn handle_jump_to_message_or_load_context(
        &mut self,
        event_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        let activate_task = if self.active_search.is_some() || self.active_thread_root.is_some() {
            if let Some(room_id) = self.selected_room.clone() {
                let tab = crate::constellation::Tab::Room(room_id);
                if !self.open_tabs.contains(&tab) {
                    self.open_tabs.push(tab.clone());
                }
                let _ = self.activate_tab(tab);
                self.needs_layout_scroll_restoration = false;
                self.update_title()
            } else {
                Task::none()
            }
        } else {
            Task::none()
        };

        let loaded = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(|id| {
                matches!(
                    id,
                    matrix::TimelineEventItemId::EventId(eid) if eid == &event_id
                )
            })
        });
        let jump_task = if loaded {
            self.handle_jump_to_message(event_id)
        } else {
            self.handle_load_event_context(event_id)
        };
        Task::batch(vec![activate_task, jump_task])
    }

    pub(super) fn handle_close_image(&mut self) -> Task<Action<Message>> {
        self.fullscreen_image = None;
        self.needs_layout_scroll_restoration = true;
        self.needs_threaded_layout_scroll_restoration = true;
        self.restore_scroll_task()
    }

    pub(super) fn handle_toggle_members_panel(&mut self) -> Task<Action<Message>> {
        self.needs_layout_scroll_restoration = true;
        self.needs_threaded_layout_scroll_restoration = true;
        self.show_members_panel = !self.show_members_panel;
        if self.show_members_panel {
            self.show_pinned_panel = false;
            self.show_active_threads_panel = false;
            self.settings_stack = vec![crate::SettingsPanel::Members];
            self.core.set_show_context(true);
            self.is_loading_members = true;
            self.room_members.clear();
            Task::batch(vec![self.fetch_members_task(), self.restore_scroll_task()])
        } else {
            self.settings_stack.clear();
            self.core.set_show_context(false);
            self.room_members.clear();
            self.restore_scroll_task()
        }
    }

    pub(super) fn handle_members_fetched(
        &mut self,
        res: Result<Vec<matrix::RoomMemberInfo>, String>,
    ) -> Task<Action<Message>> {
        self.is_loading_members = false;
        match res {
            Ok(members) => {
                self.room_members = members;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-members", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(super) fn handle_toggle_pinned_panel(&mut self) -> Task<Action<Message>> {
        self.needs_layout_scroll_restoration = true;
        self.needs_threaded_layout_scroll_restoration = true;
        self.show_pinned_panel = !self.show_pinned_panel;
        if self.show_pinned_panel {
            self.show_members_panel = false;
            self.show_active_threads_panel = false;
            self.settings_stack = vec![crate::SettingsPanel::Pinned];
            self.core.set_show_context(true);
            self.is_loading_pinned = true;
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

    pub(super) fn handle_pinned_events_fetched(
        &mut self,
        res: Result<Vec<matrix::PinnedEventInfo>, String>,
    ) -> Task<Action<Message>> {
        self.is_loading_pinned = false;
        match res {
            Ok(pinned_details) => {
                self.pinned_events = pinned_details
                    .iter()
                    .filter_map(|d| matrix_sdk::ruma::EventId::parse(&d.event_id).ok())
                    .collect();
                self.pinned_events_details = pinned_details;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-pinned", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(super) fn handle_toggle_active_threads_panel(&mut self) -> Task<Action<Message>> {
        self.needs_layout_scroll_restoration = true;
        self.needs_threaded_layout_scroll_restoration = true;
        self.show_active_threads_panel = !self.show_active_threads_panel;
        if self.show_active_threads_panel {
            self.show_members_panel = false;
            self.show_pinned_panel = false;
            self.settings_stack = vec![crate::SettingsPanel::ActiveThreads];
            self.core.set_show_context(true);
            self.is_loading_active_threads = true;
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

    pub(super) fn handle_active_threads_fetched(
        &mut self,
        res: Result<Vec<matrix::ActiveThreadInfo>, String>,
    ) -> Task<Action<Message>> {
        self.is_loading_active_threads = false;
        match res {
            Ok(threads) => {
                for item in &threads {
                    if let Ok(event_id) = matrix_sdk::ruma::EventId::parse(&item.event_id) {
                        self.thread_unreads.insert(event_id, item.unread_summary());
                    }
                }
                self.active_threads = threads;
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
    pub(super) fn handle_thread_info_updated(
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

        self.thread_unreads
            .insert(root_id.clone(), effective_unread);

        let root_id_str = root_id.as_str();
        for item in &mut self.active_threads {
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
