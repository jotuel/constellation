use crate::matrix;
use crate::preview::parse_markdown;
use crate::{Constellation, Message};
use cosmic::{Action, Application, Task};
use futures::FutureExt;
use futures::stream::StreamExt;

impl Constellation {
    pub fn handle_send_message(&mut self) -> Task<Action<<Constellation as Application>::Message>> {
        if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
            let body = self.composer.content.text();

            if let Some(editing_item) = self.composer.editing_item.clone() {
                if body.is_empty() {
                    return Task::none();
                }

                return self.handle_edit_message(matrix, room_id, editing_item, body);
            }

            let attachments = std::mem::take(&mut self.composer.attachments);

            if body.is_empty() && attachments.is_empty() {
                return Task::none();
            }

            let mut tasks = Vec::new();

            if self.active_thread_root.is_some() {
                self.thread_scroll.is_at_bottom = true;
            } else {
                self.main_scroll.is_at_bottom = true;
            }

            if !body.is_empty() {
                tasks.push(self.send_text_message(matrix, room_id, body));
            } else {
                // If only sending attachments, we clear the composer text state manually
                // because MessageSent clears it but might not run for empty body
                self.composer.content = cosmic::widget::text_editor::Content::new();
                self.composer.preview_events.clear();
                self.composer.preview_markdown.clear();
                self.composer.preview_links.clear();
                self.composer.is_preview = false;
                self.composer.replying_to = None;
                self.composer.editing_item = None;
            }

            tasks.extend(self.send_attachment_tasks(matrix, room_id, attachments));

            Task::batch(tasks)
        } else {
            Task::none()
        }
    }

    fn handle_edit_message(
        &self,
        matrix: &crate::matrix::MatrixEngine,
        room_id: &str,
        editing_item: crate::ConstellationItem,
        body: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let initial_html = if self.app_settings.render_markdown {
            Some(matrix::markdown_to_html(&body))
        } else {
            None
        };
        let html_body = self.format_body_with_emojis(&body, initial_html);
        let matrix_clone = matrix.clone();
        let room_id_clone = room_id.to_string();

        Task::perform(
            async move {
                let event = editing_item
                    .item
                    .as_ref()
                    .and_then(|i| i.as_event())
                    .ok_or("Not an event")?;
                let item_id = event.identifier();
                matrix_clone
                    .edit_message(&room_id_clone, &item_id, body, html_body)
                    .await
                    .map_err(|e| e.to_string())
            },
            |res| Action::from(Message::MessageEdited(res)),
        )
    }

    fn send_text_message(
        &self,
        matrix: &crate::matrix::MatrixEngine,
        room_id: &str,
        body: String,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        let initial_html = if self.app_settings.render_markdown {
            Some(matrix::markdown_to_html(&body))
        } else {
            None
        };
        let html_body = self.format_body_with_emojis(&body, initial_html);
        let matrix_clone = matrix.clone();
        let room_id_clone = room_id.to_string();

        if let Some(replying_to) = self.composer.replying_to.clone() {
            Task::perform(
                async move {
                    let event = replying_to
                        .item
                        .as_ref()
                        .and_then(|i| i.as_event())
                        .ok_or("Not an event")?;
                    let event_id = event.event_id().ok_or("No event ID")?;
                    let sender = event.sender();

                    matrix_clone
                        .send_reply(&room_id_clone, event_id, sender, body, html_body)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::MessageSent(res)),
            )
        } else if let Some(root_id) = self.active_thread_root.clone() {
            let user_id = self.user_id.clone();
            Task::perform(
                async move {
                    matrix_clone
                        .send_threaded_message(
                            &room_id_clone,
                            &root_id,
                            user_id.as_ref(),
                            body,
                            html_body,
                        )
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::MessageSent(res)),
            )
        } else {
            Task::perform(
                async move {
                    matrix_clone
                        .send_message(&room_id_clone, body, html_body)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::MessageSent(res)),
            )
        }
    }

    fn send_attachment_tasks(
        &self,
        matrix: &crate::matrix::MatrixEngine,
        room_id: &str,
        attachments: Vec<std::path::PathBuf>,
    ) -> Vec<Task<Action<<Constellation as Application>::Message>>> {
        let mut tasks = Vec::new();
        for path in attachments {
            let matrix_clone = matrix.clone();
            let room_id_clone = room_id.to_string();

            tasks.push(Task::perform(
                async move {
                    let res = matrix_clone
                        .send_attachment(&room_id_clone, &path)
                        .await
                        .map_err(|e| e.to_string());
                    (path, res)
                },
                move |(path, res)| Action::from(Message::AttachmentSent(path, res)),
            ));
        }
        tasks
    }

    pub fn handle_redact_message(
        &mut self,
        item_id: matrix::TimelineEventItemId,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            Task::perform(
                async move {
                    matrix
                        .redact_message(&room_id, &item_id, None)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::MessageRedacted(res)),
            )
        } else {
            Task::none()
        }
    }

    pub fn handle_add_attachment(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        Task::perform(
            async move {
                match cosmic::dialog::file_chooser::open::Dialog::new()
                    .title("Select files to attach")
                    .open_files()
                    .await
                {
                    Ok(response) => response
                        .urls()
                        .iter()
                        .filter_map(|url| url.to_file_path().ok())
                        .collect(),
                    Err(cosmic::dialog::file_chooser::Error::Cancelled) => Vec::new(),
                    Err(e) => {
                        tracing::warn!("Failed to open attachment file chooser: {e}");
                        Vec::new()
                    }
                }
            },
            |paths| Action::from(Message::AttachmentsSelected(paths)),
        )
    }

    pub fn handle_share_location(
        &mut self,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        Task::perform(
            async move {
                let proxy = ashpd::desktop::location::LocationProxy::new()
                    .await
                    .map_err(|e| e.to_string())?;

                let session = proxy
                    .create_session(ashpd::desktop::location::CreateSessionOptions::default())
                    .await
                    .map_err(|e| e.to_string())?;

                let mut stream = proxy
                    .receive_location_updated()
                    .await
                    .map_err(|e| e.to_string())?;

                let (_, location_res) = futures::join!(
                    proxy
                        .start(
                            &session,
                            None,
                            ashpd::desktop::location::StartOptions::default()
                        )
                        .map(|e| e.map_err(|err| err.to_string())),
                    stream
                        .next()
                        .map(|opt| opt.ok_or_else(|| "Stream is exhausted".to_string()))
                );

                let _ = session.close().await;

                let location = location_res?;
                Ok((location.latitude(), location.longitude()))
            },
            |res| Action::from(Message::LocationRetrieved(res)),
        )
    }

    pub fn handle_location_retrieved(
        &mut self,
        res: Result<(f64, f64), String>,
    ) -> Task<Action<<Constellation as Application>::Message>> {
        match res {
            Ok((lat, lon)) => {
                if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
                    let matrix_clone = matrix.clone();
                    let room_id_clone = room_id.clone();
                    let body = crate::fl!(
                        "location-message-body",
                        lat = lat.to_string(),
                        lon = lon.to_string()
                    )
                    .to_string();
                    let geo_uri = format!("geo:{lat},{lon}");
                    Task::perform(
                        async move {
                            matrix_clone
                                .send_location(&room_id_clone, body, geo_uri)
                                .await
                                .map_err(|e| e.to_string())
                        },
                        |res| Action::from(Message::MessageSent(res)),
                    )
                } else {
                    Task::none()
                }
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-get-location", error = e.to_string()).to_string(),
                );
                Task::none()
            }
        }
    }

    pub(super) fn handle_composer_changed(&mut self, text: String) -> Task<Action<Message>> {
        self.composer.preview_events = parse_markdown(&text, false);
        self.composer.preview_markdown = cosmic::widget::markdown::parse(&text).collect();
        self.composer.preview_links = crate::preview::extract_links(&self.composer.preview_events);
        self.composer.content = cosmic::widget::text_editor::Content::with_text(&text);

        if self.app_settings.send_typing_notifications
            && let Some(matrix) = &self.matrix
            && let Some(room_id) = &self.selected_room
        {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            let typing = !self.composer.content.is_empty();
            return Task::perform(
                async move {
                    let _ = matrix.typing_notice(&room_id, typing).await;
                },
                |_| Action::from(Message::NoOp),
            );
        }

        Task::none()
    }

    pub(super) fn handle_composer_action(
        &mut self,
        action: cosmic::widget::text_editor::Action,
    ) -> Task<Action<Message>> {
        self.composer.content.perform(action);
        let text = self.composer.content.text();
        self.composer.preview_events = parse_markdown(&text, false);
        self.composer.preview_markdown = cosmic::widget::markdown::parse(&text).collect();
        self.composer.preview_links = crate::preview::extract_links(&self.composer.preview_events);

        if self.app_settings.send_typing_notifications
            && let Some(matrix) = &self.matrix
            && let Some(room_id) = &self.selected_room
        {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            let typing = !self.composer.content.is_empty();
            return Task::perform(
                async move {
                    let _ = matrix.typing_notice(&room_id, typing).await;
                },
                |_| Action::from(Message::NoOp),
            );
        }

        Task::none()
    }

    pub(super) fn handle_start_reply(
        &mut self,
        item_id: matrix::TimelineEventItemId,
    ) -> Task<Action<Message>> {
        self.composer.replying_to = self
            .timeline_items
            .iter()
            .chain(self.threaded_timeline_items.iter())
            .find(|item| {
                item.item_id.as_ref() == Some(&item_id)
                    || item
                        .item
                        .as_ref()
                        .and_then(|i| i.as_event())
                        .is_some_and(|e| e.identifier() == item_id)
            })
            .cloned();
        Task::none()
    }

    pub(super) fn handle_start_edit(
        &mut self,
        item_id: matrix::TimelineEventItemId,
    ) -> Task<Action<Message>> {
        let found_item = self
            .timeline_items
            .iter()
            .chain(self.threaded_timeline_items.iter())
            .find(|item| {
                item.item_id.as_ref() == Some(&item_id)
                    || item
                        .item
                        .as_ref()
                        .and_then(|i| i.as_event())
                        .is_some_and(|e| e.identifier() == item_id)
            })
            .cloned();
        if let Some(item) = found_item {
            let msg_body = item
                .item
                .as_ref()
                .and_then(|i| i.as_event())
                .and_then(|e| e.content().as_message())
                .map(|msg| msg.body().to_string());

            if let Some(body) = msg_body {
                self.composer.content = cosmic::widget::text_editor::Content::with_text(&body);
                self.composer.preview_events = parse_markdown(&self.composer.content.text(), false);
                self.composer.preview_markdown =
                    cosmic::widget::markdown::parse(&self.composer.content.text()).collect();
                self.composer.preview_links =
                    crate::preview::extract_links(&self.composer.preview_events);
                self.composer.editing_item = Some(item);
                self.composer.replying_to = None;
            }
        }
        Task::none()
    }

    pub(super) fn handle_cancel_reply(&mut self) -> Task<Action<Message>> {
        self.composer.replying_to = None;
        Task::none()
    }

    pub(super) fn handle_cancel_edit(&mut self) -> Task<Action<Message>> {
        self.composer.editing_item = None;
        self.composer.content = cosmic::widget::text_editor::Content::new();
        self.composer.preview_events.clear();
        self.composer.preview_markdown.clear();
        self.composer.preview_links.clear();
        Task::none()
    }

    pub(super) fn handle_message_sent(&mut self, res: Result<(), String>) -> Task<Action<Message>> {
        match res {
            Ok(_) => {
                self.composer.content = cosmic::widget::text_editor::Content::new();
                self.composer.preview_events.clear();
                self.composer.preview_markdown.clear();
                self.composer.preview_links.clear();
                self.composer.is_preview = false;
                self.composer.replying_to = None;
                self.composer.editing_item = None;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-send-message", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(super) fn handle_message_edited(
        &mut self,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        match res {
            Ok(_) => {
                self.composer.content = cosmic::widget::text_editor::Content::new();
                self.composer.preview_events.clear();
                self.composer.preview_markdown.clear();
                self.composer.preview_links.clear();
                self.composer.is_preview = false;
                self.composer.editing_item = None;
            }
            Err(e) => {
                self.set_error(
                    crate::fl!("error-failed-edit-message", error = e.to_string()).to_string(),
                );
            }
        }
        Task::none()
    }

    pub(super) fn handle_message_redacted(
        &mut self,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        if let Err(e) = res {
            self.set_error(
                crate::fl!("error-failed-redact-message", error = e.to_string()).to_string(),
            );
        }
        Task::none()
    }

    pub(super) fn handle_attachments_selected(
        &mut self,
        paths: Vec<std::path::PathBuf>,
    ) -> Task<Action<Message>> {
        for path in paths {
            if !self.composer.attachments.contains(&path) {
                self.composer.attachments.push(path);
            }
        }
        Task::none()
    }

    pub(super) fn handle_dnd_file_transfer(&mut self, key: String) -> Task<Action<Message>> {
        cosmic::command::file_transfer_receive(key).map(|res| {
            Action::from(Message::DndFileTransferFinished(
                res.map_err(|e| e.to_string()),
            ))
        })
    }

    pub(super) fn handle_dnd_file_transfer_finished(
        &mut self,
        res: Result<Vec<String>, String>,
    ) -> Task<Action<Message>> {
        match res {
            Ok(paths) => {
                let path_bufs: Vec<std::path::PathBuf> = paths
                    .into_iter()
                    .map(std::path::PathBuf::from)
                    .filter(|p| p.exists())
                    .collect();
                if !path_bufs.is_empty() {
                    self.handle_update(Message::AttachmentsSelected(path_bufs))
                } else {
                    Task::none()
                }
            }
            Err(e) => {
                self.set_error(crate::fl!("error-failed-retrieve-dragged-files", error = e));
                Task::none()
            }
        }
    }

    pub(super) fn handle_remove_attachment(&mut self, index: usize) -> Task<Action<Message>> {
        if index < self.composer.attachments.len() {
            self.composer.attachments.remove(index);
        }
        Task::none()
    }

    pub(super) fn handle_attachment_sent(
        &mut self,
        path: std::path::PathBuf,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        match res {
            Ok(_) => {}
            Err(e) => {
                self.set_error(
                    crate::fl!(
                        "error-failed-send-attachment",
                        path = path.display().to_string(),
                        error = e.to_string()
                    )
                    .to_string(),
                );
            }
        }
        Task::none()
    }

    pub(super) fn handle_open_reaction_picker(
        &mut self,
        item_id: Option<matrix::TimelineEventItemId>,
    ) -> Task<Action<Message>> {
        self.active_reaction_picker = item_id;
        if self.active_reaction_picker.is_some() {
            self.is_composer_emoji_picker_active = false;
        }
        self.emoji_search_query.clear();
        self.selected_emoji_group = Some(emojis::Group::SmileysAndEmotion);
        Task::none()
    }

    pub(super) fn handle_emoji_search_query_changed(
        &mut self,
        query: String,
    ) -> Task<Action<Message>> {
        self.emoji_search_query = query;
        Task::none()
    }

    pub(super) fn handle_select_emoji_group(
        &mut self,
        group: Option<emojis::Group>,
    ) -> Task<Action<Message>> {
        self.selected_emoji_group = group;
        Task::none()
    }

    pub(super) fn handle_toggle_emoji_picker(&mut self) -> Task<Action<Message>> {
        self.is_composer_emoji_picker_active = !self.is_composer_emoji_picker_active;
        if self.is_composer_emoji_picker_active {
            self.emoji_search_query.clear();
            self.emoji_picker_tab = crate::constellation::EmojiPickerTab::Emojis;
            self.selected_emoji_group = Some(emojis::Group::SmileysAndEmotion);
            self.active_reaction_picker = None;
        }
        Task::none()
    }

    pub(super) fn handle_emoji_picker_selected(
        &mut self,
        emoji: &'static str,
    ) -> Task<Action<Message>> {
        if let Some(item_id) = self.active_reaction_picker.clone() {
            self.handle_update(Message::ToggleReaction(item_id, emoji.to_string()))
        } else {
            self.handle_update(Message::InsertEmoji(emoji.to_string()))
        }
    }

    pub(super) fn handle_insert_emoji(&mut self, emoji: String) -> Task<Action<Message>> {
        let mut text = self.composer.content.text();
        text.push_str(&emoji);
        self.composer.content = cosmic::widget::text_editor::Content::with_text(&text);
        self.composer.preview_events = parse_markdown(&text, false);
        self.composer.preview_markdown = cosmic::widget::markdown::parse(&text).collect();
        self.composer.preview_links = crate::preview::extract_links(&self.composer.preview_events);

        if self.app_settings.send_typing_notifications
            && let Some(matrix) = &self.matrix
            && let Some(room_id) = &self.selected_room
        {
            let matrix = matrix.clone();
            let room_id = room_id.clone();
            let typing = !self.composer.content.is_empty();
            return Task::perform(
                async move {
                    let _ = matrix.typing_notice(&room_id, typing).await;
                },
                |_| Action::from(Message::NoOp),
            );
        }

        Task::none()
    }

    pub(super) fn handle_toggle_reaction(
        &mut self,
        item_id: matrix::TimelineEventItemId,
        key: String,
    ) -> Task<Action<Message>> {
        self.active_reaction_picker = None;
        if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
            let matrix_clone = matrix.clone();
            let room_id_clone = room_id.clone();
            return Task::perform(
                async move {
                    matrix_clone
                        .toggle_reaction(&room_id_clone, &item_id, &key)
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Message::ReactionToggled(res).into(),
            );
        }
        Task::none()
    }

    pub(super) fn handle_reaction_toggled(
        &mut self,
        res: Result<(), String>,
    ) -> Task<Action<Message>> {
        if let Err(e) = res {
            self.set_error(
                crate::fl!("error-failed-toggle-reaction", error = e.to_string()).to_string(),
            );
        }
        Task::none()
    }

    pub(super) fn handle_send_sticker(
        &mut self,
        body: String,
        url: String,
        width: Option<u32>,
        height: Option<u32>,
    ) -> Task<Action<Message>> {
        self.is_composer_emoji_picker_active = false;
        if let (Some(matrix), Some(room_id)) = (&self.matrix, &self.selected_room) {
            let matrix_clone = matrix.clone();
            let room_id_clone = room_id.to_string();
            let thread_root = self.active_thread_root.clone();

            let mxc_uri = matrix_sdk::ruma::OwnedMxcUri::from(url.as_str());
            let mut info = matrix_sdk::ruma::events::room::ImageInfo::new();
            if let Some(w) = width {
                info.width = matrix_sdk::ruma::UInt::new(w as u64);
            }
            if let Some(h) = height {
                info.height = matrix_sdk::ruma::UInt::new(h as u64);
            }

            Task::perform(
                async move {
                    matrix_clone
                        .send_sticker(&room_id_clone, body, info, mxc_uri, thread_root.as_deref())
                        .await
                        .map_err(|e| e.to_string())
                },
                |res| Action::from(Message::StickerSent(res)),
            )
        } else {
            Task::none()
        }
    }

    pub(super) fn format_body_with_emojis(
        &self,
        body: &str,
        html_body: Option<String>,
    ) -> Option<String> {
        if self.active_custom_emojis.is_empty() {
            return html_body;
        }

        let has_shortcode = self.active_custom_emojis.iter().any(|e| {
            let pattern = format!(":{}:", e.shortcode);
            body.contains(&pattern)
        });

        if !has_shortcode {
            return html_body;
        }

        let mut html = html_body.unwrap_or_else(|| {
            body.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\n', "<br />")
        });

        for emoji in &self.active_custom_emojis {
            let pattern = format!(":{}:", emoji.shortcode);
            if html.contains(&pattern) {
                let img_tag = format!(
                    r#"<img data-mx-emoticon src="{}" alt=":{}:" title=":{}:" />"#,
                    emoji.url, emoji.shortcode, emoji.shortcode
                );
                html = html.replace(&pattern, &img_tag);
            }
        }

        Some(html)
    }
}
