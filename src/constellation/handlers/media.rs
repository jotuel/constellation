use crate::{Constellation, MediaSource, Message};
use cosmic::{Action, Application, Task};

impl Constellation {
    /// Returns the per-account on-disk avatar cache handle when both a cache
    /// base directory and signed-in `user_id` are available.
    pub(crate) fn avatar_disk_cache(&self) -> Option<crate::utils::avatar_cache::AvatarDiskCache> {
        let base = self.avatar_cache_dir.as_ref()?;
        let user_id = self.user_id.as_deref()?;
        Some(crate::utils::avatar_cache::AvatarDiskCache::for_user(
            base, user_id,
        ))
    }

    /// Load space and room avatars for `avatar_urls`, checking the on-disk
    /// avatar cache asynchronously before fetching misses from the Matrix
    /// homeserver and persisting newly fetched bytes back to disk.
    ///
    /// Disk hits are delivered in an immediate `MediaFetchedBatch` so cached
    /// avatars render right away; network misses follow in a second batch.
    pub(crate) fn fetch_room_avatars_task<I>(&self, avatar_urls: I) -> Task<Action<Message>>
    where
        I: IntoIterator<Item = String>,
    {
        let mut seen = std::collections::HashSet::new();
        let urls: Vec<String> = avatar_urls
            .into_iter()
            .filter(|url| {
                !url.is_empty() && !self.media_cache.contains_key(url) && seen.insert(url.clone())
            })
            .collect();

        if urls.is_empty() {
            return Task::none();
        }

        let matrix = self.matrix.clone();
        let disk_cache = self.avatar_disk_cache();
        if matrix.is_none() && disk_cache.is_none() {
            return Task::none();
        }

        Task::stream(iced_futures::stream::channel(
            4,
            move |mut output: futures::channel::mpsc::Sender<Action<Message>>| async move {
                use futures::{SinkExt, StreamExt};

                let mut hits = Vec::new();
                let mut misses = Vec::new();

                if let Some(cache) = &disk_cache {
                    let disk_results = futures::stream::iter(urls)
                        .map(|url| {
                            let cache = cache.clone();
                            async move {
                                let cached = cache.get(&url).await;
                                (url, cached)
                            }
                        })
                        .buffer_unordered(16)
                        .collect::<Vec<_>>()
                        .await;

                    for (url, cached) in disk_results {
                        if let Some(bytes) = cached {
                            hits.push((url, Ok(bytes)));
                        } else {
                            misses.push(url);
                        }
                    }
                } else {
                    misses = urls;
                }

                if !hits.is_empty() {
                    let _ = output
                        .send(Action::from(Message::MediaFetchedBatch(hits)))
                        .await;
                }

                if misses.is_empty() {
                    return;
                }

                let Some(matrix) = matrix else {
                    return;
                };

                let fetched = futures::stream::iter(misses)
                    .map(|url| {
                        let matrix = matrix.clone();
                        let cache = disk_cache.clone();
                        async move {
                            let uri = matrix_sdk::ruma::OwnedMxcUri::from(url.as_str());
                            let source = MediaSource::Plain(uri);
                            let res = matrix.fetch_media(source).await.map_err(|e| e.to_string());
                            if let (Ok(bytes), Some(cache)) = (&res, &cache)
                                && let Err(e) = cache.put(&url, bytes).await
                            {
                                tracing::warn!("Failed to cache avatar {url} on disk: {e}");
                            }
                            (url, res)
                        }
                    })
                    .buffer_unordered(10)
                    .collect::<Vec<_>>()
                    .await;

                if !fetched.is_empty() {
                    let _ = output
                        .send(Action::from(Message::MediaFetchedBatch(fetched)))
                        .await;
                }
            },
        ))
    }

    pub fn handle_fetch_media(
        &mut self,
        source: MediaSource,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(matrix) = &self.matrix {
            let matrix = matrix.clone();
            let mxc_url = match &source {
                MediaSource::Plain(uri) => uri.to_string(),
                MediaSource::Encrypted(file) => file.url.to_string(),
            };
            Task::perform(
                async move { matrix.fetch_media(source).await.map_err(|e| e.to_string()) },
                move |res| Action::from(Message::MediaFetched(mxc_url, res)),
            )
        } else {
            Task::none()
        }
    }

    pub fn handle_media_fetched(
        &mut self,
        mxc_url: String,
        res: Result<Vec<u8>, String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok(data) => {
                let is_space_avatar = self.is_space_avatar_url(&mxc_url);
                self.media_cache.insert(
                    mxc_url,
                    cosmic::iced::widget::image::Handle::from_bytes(data),
                );
                if is_space_avatar {
                    self.space_nav_dirty = true;
                }
                self.schedule_reanchor_active_jump();
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-fetch-media", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub fn handle_media_fetched_batch(
        &mut self,
        batch: Vec<(String, Result<Vec<u8>, String>)>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let mut space_avatar_loaded = false;
        let mut any_loaded = false;
        for (mxc_url, res) in batch {
            match res {
                Ok(data) => {
                    any_loaded = true;
                    space_avatar_loaded |= self.is_space_avatar_url(&mxc_url);
                    self.media_cache.insert(
                        mxc_url,
                        cosmic::iced::widget::image::Handle::from_bytes(data),
                    );
                }
                Err(e) => {
                    self.set_error(
                        crate::fl!("error-failed-fetch-media", error = e.to_string()).to_string(),
                    );
                }
            }
        }
        if space_avatar_loaded {
            self.space_nav_dirty = true;
        }
        if any_loaded {
            self.schedule_reanchor_active_jump();
        }
        Task::none()
    }

    /// Save a received media attachment (file/video/audio) to a user-chosen path.
    /// Runs the file chooser and the fetch+write off the main update path so the
    /// UI stays responsive; reports the outcome via [`Message::MediaSaved`].
    pub fn handle_save_media(
        &mut self,
        source: MediaSource,
        filename: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let Some(matrix) = self.matrix.clone() else {
            return Task::none();
        };
        Task::perform(
            async move {
                let response = match cosmic::dialog::file_chooser::save::Dialog::new()
                    .file_name(filename)
                    .save_file()
                    .await
                {
                    Ok(response) => response,
                    Err(
                        cosmic::dialog::file_chooser::Error::Cancelled
                        | cosmic::dialog::file_chooser::Error::Save(ashpd::Error::Response(
                            ashpd::desktop::ResponseError::Cancelled,
                        )),
                    ) => {
                        // User cancelled the chooser — not an error.
                        return Ok(None);
                    }
                    Err(e) => return Err(e.to_string()),
                };
                let Some(url) = response.url() else {
                    return Ok(None);
                };
                let path = url
                    .to_file_path()
                    .map_err(|()| "Selected save location is not a local file path".to_string())?;
                let data = matrix
                    .fetch_media(source)
                    .await
                    .map_err(|e| e.to_string())?;
                let mut options = tokio::fs::OpenOptions::new();
                options.write(true).create(true).truncate(true);
                #[cfg(unix)]
                options.mode(0o600);
                let mut file = options.open(&path).await.map_err(|e| e.to_string())?;
                use tokio::io::AsyncWriteExt;
                file.write_all(&data).await.map_err(|e| e.to_string())?;
                Ok(Some(path))
            },
            |res| Action::from(Message::MediaSaved(res)),
        )
    }

    pub fn handle_media_saved(
        &mut self,
        res: Result<Option<std::path::PathBuf>, String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok(Some(path)) => {
                let body = crate::fl!("media-saved", path = path.display().to_string());
                let _ = notify_rust::Notification::new()
                    .appname("Constellation")
                    .summary("Constellation")
                    .body(&body)
                    .icon("document-save")
                    .show();
            }
            Ok(None) => {}
            Err(e) => {
                self.set_error(crate::fl!("error-failed-save-media", error = e).to_string());
            }
        }
        Task::none()
    }

    /// Fetch a received video, write it to a temp file, and build a GStreamer
    /// player from it. `Video::new` blocks on pipeline startup, so the file
    /// write and pipeline construction run on the blocking threadpool.
    ///
    /// Duplicate loads are suppressed via `loading_videos`; already-loaded
    /// videos short-circuit. Autoplayed videos loop and start muted
    /// (GIF-style).
    #[cfg(feature = "video-player")]
    pub fn handle_play_video(
        &mut self,
        source: MediaSource,
        mxc_url: String,
        filename: String,
        autoplay: bool,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if self.video_cache.contains_key(&mxc_url) || !self.loading_videos.insert(mxc_url.clone()) {
            return Task::none();
        }
        let Some(matrix) = self.matrix.clone() else {
            self.loading_videos.remove(&mxc_url);
            return Task::none();
        };
        Task::perform(
            async move {
                let data = matrix
                    .fetch_media(source)
                    .await
                    .map_err(|e| e.to_string())?;
                let filename_clone = filename.clone();
                let file = tokio::task::spawn_blocking(move || {
                    let extension = std::path::Path::new(&filename_clone)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| format!(".{e}"))
                        .unwrap_or_default();
                    let mut builder = tempfile::Builder::new();
                    builder.prefix("constellation-video-").suffix(&extension);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        builder.permissions(std::fs::Permissions::from_mode(0o600));
                    }
                    builder.tempfile().map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())??;
                tokio::fs::write(file.path(), &data)
                    .await
                    .map_err(|e| e.to_string())?;
                let uri = url::Url::from_file_path(file.path())
                    .map_err(|_| format!("Invalid temp file path: {}", file.path().display()))?;
                let entry =
                    tokio::task::spawn_blocking(move || -> Result<crate::CachedVideo, String> {
                        let mut video =
                            iced_video_player::Video::new(&uri).map_err(|e| e.to_string())?;
                        if autoplay {
                            video.set_looping(true);
                            video.set_muted(true);
                        }
                        Ok(crate::CachedVideo { video, _file: file })
                    })
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(std::sync::Arc::new(std::sync::Mutex::new(Some(entry))))
            },
            move |res| Action::from(Message::VideoReady(mxc_url.clone(), res)),
        )
    }

    #[cfg(feature = "video-player")]
    pub fn handle_video_ready(
        &mut self,
        mxc_url: String,
        res: Result<std::sync::Arc<std::sync::Mutex<Option<crate::CachedVideo>>>, String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        self.loading_videos.remove(&mxc_url);
        match res {
            Ok(slot) => {
                let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.take() {
                    self.video_cache.insert(mxc_url, entry);
                }
            }
            Err(e) => {
                self.set_error(crate::fl!("error-failed-play-video", error = e).to_string());
            }
        }
        Task::none()
    }

    pub(super) fn handle_dnd_data_received(
        &mut self,
        mime: String,
        data: Vec<u8>,
    ) -> Task<Action<Message>> {
        if mime == "text/uri-list"
            && let Ok(text) = String::from_utf8(data)
        {
            let mut paths = Vec::new();
            for line in text.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Ok(url) = url::Url::parse(line) {
                    if let Ok(path) = url.to_file_path() {
                        paths.push(path);
                    }
                } else {
                    let path = std::path::PathBuf::from(line);
                    if path.exists() {
                        paths.push(path);
                    }
                }
            }
            if !paths.is_empty() {
                return self.handle_update(Message::AttachmentsSelected(paths));
            }
        }
        Task::none()
    }
    pub fn handle_fetch_og_preview(
        &mut self,
        url: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if !self.user_settings.media_previews_display_policy {
            return Task::none();
        }
        if self.og_cache.contains_key(&url) {
            return Task::none();
        }
        self.og_cache
            .insert(url.clone(), crate::utils::og::OgState::Pending);
        let matrix = self.matrix.clone();
        Task::perform(
            crate::utils::og::fetch_preview(url.clone(), matrix),
            move |res| Action::from(Message::OgPreviewFetched(url, res)),
        )
    }

    pub fn handle_og_preview_fetched(
        &mut self,
        url: String,
        res: Option<crate::utils::og::OgPreview>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let Some(preview) = res {
            self.og_cache.insert(
                url,
                crate::utils::og::OgState::Loaded(std::sync::Arc::new(preview)),
            );
            self.schedule_reanchor_active_jump();
        } else {
            self.og_cache.insert(url, crate::utils::og::OgState::Failed);
        }
        Task::none()
    }
}
