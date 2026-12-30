use cosmic::{
    Element,
    iced::Alignment,
    widget::{
        Column, Row,
        button::{self, icon},
        container,
        icon::Named,
        text::body,
        tooltip::Position,
    },
};
use matrix_sdk::ruma::events::room::message::MessageType;
use matrix_sdk_ui::timeline::{TimelineDetails, TimelineEventItemId};

use crate::{
    Constellation, Message, fl,
    utils::widget::{tooltip_button, tooltip_button_at},
    view::{
        ADD_REACTION, DOWNLOAD_AUDIO, DOWNLOAD_FILE, DOWNLOAD_IMAGE, DOWNLOAD_VIDEO, IGNORE,
        REPLIES, REPLY, TOOLTIP_COPY_LINK, TOOLTIP_DELETE, TOOLTIP_EDIT, TOOLTIP_REPLY,
        TOOLTIP_THREAD, UNIGNORE_USER,
    },
};

impl<'chat> Constellation {
    pub(super) fn view_item<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> Element<'item, Message> {
        if let Some(timeline_item) = &item.item
            && let Some(event) = timeline_item.as_event()
            && let Some(message) = event.content().as_message()
        {
            self.view_message_item(
                item,
                event,
                message,
                thread_counts,
                event_id_to_index,
                thread_root_to_last_index,
            )
        } else if let Some(timeline_item) = &item.item
            && let Some(event) = timeline_item.as_event()
            && let Some(sticker) = &item.sticker
        {
            self.view_sticker_item(
                item,
                event,
                sticker,
                thread_counts,
                event_id_to_index,
                thread_root_to_last_index,
            )
        } else {
            self.view_state_item(item)
        }
    }

    fn view_message_reply_preview<'item>(
        &'item self,
        event: &'item matrix_sdk_ui::timeline::EventTimelineItem,
        is_me: bool,
    ) -> Option<Element<'item, Message>> {
        let in_reply_to = event.content().in_reply_to()?;
        let mut reply_sender = "";
        let mut reply_body = "";

        if let TimelineDetails::Ready(replied_ev) = &in_reply_to.event {
            reply_sender = replied_ev.sender.as_str();
            if let Some(msg) = replied_ev.content.as_message() {
                reply_body = msg.body();
            }
        }

        let mut reply_snippet = String::with_capacity(64);
        if !reply_sender.is_empty() {
            reply_snippet.push_str(reply_sender);
            reply_snippet.push_str(": ");
        }

        if reply_body.len() <= 50 {
            if !reply_body.is_empty() {
                reply_snippet.push_str(reply_body);
            } else {
                reply_snippet.push_str(&fl!("replying"));
            }
        } else {
            let mut char_indices = reply_body.char_indices();
            if let Some((idx_47, _)) = char_indices.nth(47) {
                if char_indices.nth(2).is_some() {
                    // 50th char
                    reply_snippet.push_str(&reply_body[..idx_47]);
                    reply_snippet.push_str("...");
                } else {
                    reply_snippet.push_str(reply_body);
                }
            } else {
                reply_snippet.push_str(reply_body);
            }
        }

        let reply_event_id = in_reply_to.event_id.clone();
        let reply_indicator = Row::new()
            .spacing(5)
            .push(body("⤴").size(10))
            .push(body(reply_snippet).size(10));

        let reply_btn = button::custom(reply_indicator)
            .on_press(Message::JumpToMessageOrLoadContext(reply_event_id))
            .class(cosmic::theme::Button::ListItem(
                self.core.system_theme().cosmic().corner_radii.radius_m,
            ));

        let reply_indicator_wrap = container(reply_btn)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            })
            .padding([0, 0, 5, 10]);

        Some(reply_indicator_wrap.into())
    }

    #[allow(clippy::too_many_arguments)]
    fn view_message_action_row<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
        event: &'item matrix_sdk_ui::timeline::EventTimelineItem,
        message: &'item matrix_sdk_ui::timeline::Message,
        item_id: &TimelineEventItemId,
        is_ignored: bool,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> Element<'item, Message> {
        let is_me = item.is_me;
        let mut action_row = Row::new().spacing(5).align_y(Alignment::Center);

        // "Add reaction" button
        let is_picker_open = self.active_reaction_picker.as_ref() == Some(item_id);
        let btn = icon(Named::new("face-smile-symbolic")).on_press(if is_picker_open {
            Message::OpenReactionPicker(None)
        } else {
            Message::OpenReactionPicker(Some(item_id.clone()))
        });
        let btn_tooltip = tooltip_button_at(btn, ADD_REACTION.as_str(), Position::Bottom);
        action_row = action_row.push(btn_tooltip);

        // Reply button
        let reply_btn = icon(Named::new("mail-replied-symbolic"))
            .on_press(Message::StartReply(item_id.clone()));
        let reply_tooltip = tooltip_button_at(reply_btn, TOOLTIP_REPLY.as_str(), Position::Bottom);
        action_row = action_row.push(reply_tooltip);

        // Download button for media attachments
        let download_msg = match message.msgtype() {
            MessageType::Image(image) => Some((
                DOWNLOAD_IMAGE.as_str(),
                Message::SaveMedia {
                    source: image.source.clone(),
                    filename: image.body.clone(),
                },
            )),
            MessageType::File(file) => Some((
                DOWNLOAD_FILE.as_str(),
                Message::SaveMedia {
                    source: file.source.clone(),
                    filename: file.body.clone(),
                },
            )),
            MessageType::Video(video) => Some((
                DOWNLOAD_VIDEO.as_str(),
                Message::SaveMedia {
                    source: video.source.clone(),
                    filename: video.body.clone(),
                },
            )),
            MessageType::Audio(audio) => Some((
                DOWNLOAD_AUDIO.as_str(),
                Message::SaveMedia {
                    source: audio.source.clone(),
                    filename: audio.body.clone(),
                },
            )),
            _ => None,
        };
        if let Some((tooltip, msg)) = download_msg {
            let download_btn = icon(Named::new("document-save-symbolic")).on_press(msg);
            let download_tooltip = tooltip_button_at(download_btn, tooltip, Position::Bottom);
            action_row = action_row.push(download_tooltip);
        }

        // Thread button (either summary or start thread button)
        let has_thread_root = item.thread_root_id.is_some();
        let mut num_replies = event
            .content()
            .thread_summary()
            .map(|s| s.num_replies)
            .unwrap_or_default();

        if let Some(event_id) = event.event_id() {
            let manual_count = thread_counts.get(event_id).copied().unwrap_or(0);
            if manual_count > num_replies {
                num_replies = manual_count;
            }
        }

        let has_thread_summary =
            num_replies > 0 && !has_thread_root && self.active_thread_root.is_none();

        if has_thread_summary {
            action_row = action_row.push(self.view_thread_summary(
                item,
                event,
                thread_counts,
                event_id_to_index,
                thread_root_to_last_index,
            ));
        } else if self.active_thread_root.is_none() && !has_thread_root {
            let root_id = item_id.clone();
            let start_thread_btn = icon(Named::new("view-list-symbolic")).on_press(match root_id {
                TimelineEventItemId::EventId(id) => Message::OpenThread(id.to_owned()),
                _ => Message::NoOp,
            });
            let action_tooltip =
                tooltip_button_at(start_thread_btn, TOOLTIP_THREAD.as_str(), Position::Bottom);
            action_row = action_row.push(action_tooltip);
        }

        if matches!(item_id, TimelineEventItemId::EventId(_)) {
            let copy_btn = icon(Named::new("edit-copy-symbolic"))
                .on_press(Message::CopyMessageLink(item_id.clone()));
            let copy_tooltip =
                tooltip_button_at(copy_btn, TOOLTIP_COPY_LINK.as_str(), Position::Bottom);
            action_row = action_row.push(copy_tooltip);
        }

        if is_me {
            let edit_btn =
                icon(Named::new("edit-symbolic")).on_press(Message::StartEdit(item_id.clone()));
            let edit_tooltip = tooltip_button_at(edit_btn, TOOLTIP_EDIT.as_str(), Position::Bottom);
            action_row = action_row.push(edit_tooltip);

            let delete_btn = button::custom(Named::new("user-trash-symbolic"))
                .class(cosmic::theme::Button::Destructive)
                .on_press(Message::RedactMessage(item_id.clone()));
            let delete_tooltip =
                tooltip_button_at(delete_btn, TOOLTIP_DELETE.as_str(), Position::Bottom);
            action_row = action_row.push(delete_tooltip);
        } else {
            if is_ignored {
                let ignore_btn = tooltip_button(
                    icon(Named::new("dialog-error-symbolic")).on_press(Message::UserSettings(
                        crate::settings::user::Message::UnignoreUserById(item.sender_id.to_owned()),
                    )),
                    UNIGNORE_USER.as_str(),
                );
                action_row = action_row.push(ignore_btn);
            } else {
                let ignore_btn = tooltip_button(
                    icon(Named::new("dialog-error-symbolic")).on_press(Message::UserSettings(
                        crate::settings::user::Message::IgnoreUserById(item.sender_id.to_owned()),
                    )),
                    IGNORE.as_str(),
                );
                action_row = action_row.push(ignore_btn);
            }
        }

        action_row.into()
    }

    fn view_message_item<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
        event: &'item matrix_sdk_ui::timeline::EventTimelineItem,
        message: &'item matrix_sdk_ui::timeline::Message,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> Element<'item, Message> {
        let is_me = item.is_me;

        let fallback_id;
        let item_id = if let Some(id) = item.item_id.as_ref() {
            id
        } else {
            fallback_id = event.identifier();
            &fallback_id
        };
        let reaction_row = self.view_reactions(event, item_id);
        let is_ignored = self.user_settings.ignored_users.contains(&item.sender_id);
        let is_pinned = if let Some(TimelineEventItemId::EventId(id)) = &item.item_id {
            self.panels.pinned_events.contains(id)
        } else {
            false
        };
        let sender_info = self.view_sender_info(
            item.avatar_url.as_deref(),
            item.sender_name.as_str(),
            item.timestamp.as_str(),
            is_pinned,
        );

        let sender_info_wrap = container(sender_info)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        let mut bubble_col = Column::new()
            .spacing(if self.app_settings.compact_mode { 0 } else { 2 })
            .push(sender_info_wrap);

        if let Some(reply_wrap) = self.view_message_reply_preview(event, is_me) {
            bubble_col = bubble_col.push(reply_wrap);
        }

        match message.msgtype() {
            MessageType::Image(image) => {
                bubble_col = bubble_col.push(self.view_message_image(image));
            }
            MessageType::File(file) => {
                bubble_col = bubble_col.push(self.view_message_file(file));
            }
            MessageType::Video(video) => {
                bubble_col = bubble_col.push(self.view_message_video(video));
            }
            MessageType::Audio(audio) => {
                bubble_col = bubble_col.push(self.view_message_audio(audio));
            }
            _ => {
                bubble_col = bubble_col.push(self.view_message_body(item));
            }
        }

        let action_row = self.view_message_action_row(
            item,
            event,
            message,
            item_id,
            is_ignored,
            thread_counts,
            event_id_to_index,
            thread_root_to_last_index,
        );

        let reaction_row_wrap = container(reaction_row)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });
        bubble_col = bubble_col.push(reaction_row_wrap);

        if self.active_reaction_picker.as_ref() == Some(item_id) {
            bubble_col = bubble_col.push(self.view_emoji_picker(Some(item_id.clone())));
        }

        let action_row_wrap = container(action_row)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });
        bubble_col = bubble_col.push(action_row_wrap);

        let bubble = container(bubble_col)
            .style(move |theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                let cosmic = theme.cosmic();
                let mut style = theme.style(&cosmic::theme::Container::Card);
                if is_me {
                    style.border.color = cosmic.accent.base.into();
                    style.border.width = 1.0;
                }
                style
            })
            .padding(if self.app_settings.compact_mode {
                5
            } else {
                10
            })
            .max_width(1200);

        let bubble_wrap = container(bubble)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        bubble_wrap.into()
    }

    #[allow(clippy::too_many_arguments)]
    fn view_sticker_action_row<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
        event: &'item matrix_sdk_ui::timeline::EventTimelineItem,
        sticker: &'item crate::utils::item::StickerItem,
        item_id: &TimelineEventItemId,
        is_ignored: bool,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> Element<'item, Message> {
        let is_me = item.is_me;
        let mut action_row = Row::new().spacing(5).align_y(Alignment::Center);

        // "Add reaction" button
        let is_picker_open = self.active_reaction_picker.as_ref() == Some(item_id);
        let btn = icon(Named::new("face-smile-symbolic")).on_press(if is_picker_open {
            Message::OpenReactionPicker(None)
        } else {
            Message::OpenReactionPicker(Some(item_id.clone()))
        });
        let btn_tooltip = tooltip_button_at(btn, ADD_REACTION.as_str(), Position::Bottom);
        action_row = action_row.push(btn_tooltip);

        // Reply button
        let reply_btn = icon(Named::new("mail-replied-symbolic"))
            .on_press(Message::StartReply(item_id.clone()));
        let reply_tooltip = tooltip_button_at(reply_btn, TOOLTIP_REPLY.as_str(), Position::Bottom);
        action_row = action_row.push(reply_tooltip);

        // Download button
        let download_filename = if sticker.body.ends_with(".png")
            || sticker.body.ends_with(".webp")
            || sticker.body.ends_with(".gif")
        {
            sticker.body.clone()
        } else {
            format!("{}.png", sticker.body)
        };
        let download_btn =
            icon(Named::new("document-save-symbolic")).on_press(Message::SaveMedia {
                source: sticker.source.clone(),
                filename: download_filename,
            });
        let download_tooltip =
            tooltip_button_at(download_btn, DOWNLOAD_IMAGE.as_str(), Position::Bottom);
        action_row = action_row.push(download_tooltip);

        // Thread button
        let has_thread_root = item.thread_root_id.is_some();
        let mut num_replies = event
            .content()
            .thread_summary()
            .map(|s| s.num_replies)
            .unwrap_or_default();

        if let Some(event_id) = event.event_id() {
            let manual_count = thread_counts.get(event_id).copied().unwrap_or(0);
            if manual_count > num_replies {
                num_replies = manual_count;
            }
        }

        let has_thread_summary =
            num_replies > 0 && !has_thread_root && self.active_thread_root.is_none();

        if has_thread_summary {
            action_row = action_row.push(self.view_thread_summary(
                item,
                event,
                thread_counts,
                event_id_to_index,
                thread_root_to_last_index,
            ));
        } else if self.active_thread_root.is_none() && !has_thread_root {
            let root_id = item_id.clone();
            let start_thread_btn = icon(Named::new("view-list-symbolic")).on_press(match root_id {
                TimelineEventItemId::EventId(id) => Message::OpenThread(id.to_owned()),
                _ => Message::NoOp,
            });
            let action_tooltip =
                tooltip_button_at(start_thread_btn, TOOLTIP_THREAD.as_str(), Position::Bottom);
            action_row = action_row.push(action_tooltip);
        }

        if matches!(item_id, TimelineEventItemId::EventId(_)) {
            let copy_btn = icon(Named::new("edit-copy-symbolic"))
                .on_press(Message::CopyMessageLink(item_id.clone()));
            let copy_tooltip =
                tooltip_button_at(copy_btn, TOOLTIP_COPY_LINK.as_str(), Position::Bottom);
            action_row = action_row.push(copy_tooltip);
        }

        if is_me {
            let delete_btn = button::custom(Named::new("user-trash-symbolic"))
                .class(cosmic::theme::Button::Destructive)
                .on_press(Message::RedactMessage(item_id.clone()));
            let delete_tooltip =
                tooltip_button_at(delete_btn, TOOLTIP_DELETE.as_str(), Position::Bottom);
            action_row = action_row.push(delete_tooltip);
        } else {
            if is_ignored {
                let ignore_btn = tooltip_button(
                    icon(Named::new("dialog-error-symbolic")).on_press(Message::UserSettings(
                        crate::settings::user::Message::UnignoreUserById(item.sender_id.to_owned()),
                    )),
                    UNIGNORE_USER.as_str(),
                );
                action_row = action_row.push(ignore_btn);
            } else {
                let ignore_btn = tooltip_button(
                    icon(Named::new("dialog-error-symbolic")).on_press(Message::UserSettings(
                        crate::settings::user::Message::IgnoreUserById(item.sender_id.to_owned()),
                    )),
                    IGNORE.as_str(),
                );
                action_row = action_row.push(ignore_btn);
            }
        }

        action_row.into()
    }

    #[allow(clippy::too_many_arguments)]
    fn view_sticker_item<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
        event: &'item matrix_sdk_ui::timeline::EventTimelineItem,
        sticker: &'item crate::utils::item::StickerItem,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> Element<'item, Message> {
        let is_me = item.is_me;

        let fallback_id;
        let item_id = if let Some(id) = item.item_id.as_ref() {
            id
        } else {
            fallback_id = event.identifier();
            &fallback_id
        };
        let reaction_row = self.view_reactions(event, item_id);
        let is_ignored = self.user_settings.ignored_users.contains(&item.sender_id);
        let is_pinned = if let Some(TimelineEventItemId::EventId(id)) = &item.item_id {
            self.panels.pinned_events.contains(id)
        } else {
            false
        };
        let sender_info = self.view_sender_info(
            item.avatar_url.as_deref(),
            item.sender_name.as_str(),
            item.timestamp.as_str(),
            is_pinned,
        );

        let sender_info_wrap = container(sender_info)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        let mut sticker_col = Column::new()
            .spacing(if self.app_settings.compact_mode { 0 } else { 2 })
            .push(sender_info_wrap);

        if let Some(reply_wrap) = self.view_message_reply_preview(event, is_me) {
            sticker_col = sticker_col.push(reply_wrap);
        }

        // Sticker image presentation: max 200x200px, borderless, with tooltip
        if self.user_settings.media_previews_display_policy {
            let sticker_element: Element<'item, Message> =
                if let Some(handle) = self.media_cache.get(&sticker.url) {
                    let (display_w, display_h) = match (sticker.width, sticker.height) {
                        (Some(w), Some(h)) if w > 0 && h > 0 => {
                            let max_dim = 200.0f32;
                            let wf = w as f32;
                            let hf = h as f32;
                            let scale = (max_dim / wf).min(max_dim / hf).min(1.0);
                            ((wf * scale) as u16, (hf * scale) as u16)
                        }
                        _ => (200, 200),
                    };
                    let img_widget = cosmic::widget::image(handle.clone())
                        .width(display_w)
                        .height(display_h);
                    let img_btn = button::custom(img_widget)
                        .padding(0)
                        .class(cosmic::theme::Button::Text)
                        .on_press(Message::OpenImage(handle.clone()));
                    tooltip_button_at(img_btn, &sticker.body, Position::Top)
                } else {
                    let placeholder = container(
                        Column::new()
                            .spacing(4)
                            .align_x(Alignment::Center)
                            .push(Named::new("image-x-generic-symbolic").size(32))
                            .push(body(&sticker.body).size(12)),
                    )
                    .width(120)
                    .height(120)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .class(cosmic::theme::Container::Card);
                    placeholder.into()
                };

            let sticker_align = container(sticker_element)
                .width(cosmic::iced::Length::Fill)
                .align_x(if is_me {
                    Alignment::End
                } else {
                    Alignment::Start
                });
            sticker_col = sticker_col.push(sticker_align);
        }

        let reaction_row_wrap = container(reaction_row)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });
        sticker_col = sticker_col.push(reaction_row_wrap);

        if self.active_reaction_picker.as_ref() == Some(item_id) {
            sticker_col = sticker_col.push(self.view_emoji_picker(Some(item_id.clone())));
        }

        let action_row = self.view_sticker_action_row(
            item,
            event,
            sticker,
            item_id,
            is_ignored,
            thread_counts,
            event_id_to_index,
            thread_root_to_last_index,
        );

        let action_row_wrap = container(action_row)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });
        sticker_col = sticker_col.push(action_row_wrap);

        // Borderless presentation (no Card background or border)
        let bubble = container(sticker_col)
            .padding(if self.app_settings.compact_mode { 4 } else { 8 })
            .max_width(1200);

        let bubble_wrap = container(bubble)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        bubble_wrap.into()
    }

    fn view_state_item<'item>(
        &'item self,
        item: &'item crate::ConstellationItem,
    ) -> Element<'item, Message> {
        let is_me = item.is_me;
        let is_pinned = if let Some(TimelineEventItemId::EventId(id)) = &item.item_id {
            self.panels.pinned_events.contains(id)
        } else {
            false
        };

        let sender_info = self.view_sender_info(
            item.avatar_url.as_deref(),
            item.sender_name.as_str(),
            item.timestamp.as_str(),
            is_pinned,
        );

        let sender_info_wrap = container(sender_info)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        let mut bubble_col = Column::new()
            .spacing(if self.app_settings.compact_mode { 0 } else { 2 })
            .push(sender_info_wrap);

        bubble_col = bubble_col.push(self.view_message_body(item));

        let bubble = container(bubble_col)
            .style(move |theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                let cosmic = theme.cosmic();
                let mut style = theme.style(&cosmic::theme::Container::Card);
                if is_me {
                    style.border.color = cosmic.accent.base.into();
                    style.border.width = 1.0;
                }
                style
            })
            .padding(if self.app_settings.compact_mode {
                5
            } else {
                10
            })
            .max_width(1200);

        let bubble_wrap = container(bubble)
            .width(cosmic::iced::Length::Fill)
            .align_x(if is_me {
                Alignment::End
            } else {
                Alignment::Start
            });

        bubble_wrap.into()
    }

    fn resolve_thread_latest_sender_and_body(
        &self,
        event: &matrix_sdk_ui::timeline::EventTimelineItem,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> (Option<String>, Option<String>) {
        let mut latest_sender = None;
        let mut latest_body = None;

        if let Some(summary) = event.content().thread_summary()
            && let TimelineDetails::Ready(latest_ev) = &summary.latest_event
        {
            let mut found_item = None;
            if let TimelineEventItemId::EventId(eid) = &latest_ev.identifier
                && let Some(&idx) = event_id_to_index.get(eid)
            {
                found_item = self.timeline_items.get(idx);
            }

            if let Some(item) = found_item {
                latest_sender = Some(item.sender_name.clone());
                if let Some(timeline_item) = &item.item
                    && let Some(ev) = timeline_item.as_event()
                    && let Some(msg) = ev.content().as_message()
                {
                    latest_body = Some(msg.body().to_owned());
                }
            } else {
                latest_sender = Some(latest_ev.sender.to_string());
                if let Some(msg) = latest_ev.content.as_message() {
                    latest_body = Some(msg.body().to_owned());
                }
            }
        }

        if latest_body.is_none()
            && let Some(event_id) = event.event_id()
            && let Some(&idx) = thread_root_to_last_index.get(event_id)
            && let Some(item) = self.timeline_items.get(idx)
        {
            latest_sender = Some(item.sender_name.clone());
            if let Some(timeline_item) = &item.item
                && let Some(ev) = timeline_item.as_event()
                && let Some(msg) = ev.content().as_message()
            {
                latest_body = Some(msg.body().to_owned());
            }
        }

        (latest_sender, latest_body)
    }

    fn view_thread_summary(
        &'chat self,
        item: &crate::ConstellationItem,
        event: &matrix_sdk_ui::timeline::EventTimelineItem,
        thread_counts: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, u32>,
        event_id_to_index: &std::collections::HashMap<matrix_sdk::ruma::OwnedEventId, usize>,
        thread_root_to_last_index: &std::collections::HashMap<
            matrix_sdk::ruma::OwnedEventId,
            usize,
        >,
    ) -> cosmic::widget::Container<'chat, Message, cosmic::Theme> {
        let has_thread_root = item.thread_root_id.is_some();

        let mut num_replies = event
            .content()
            .thread_summary()
            .map(|s| s.num_replies)
            .unwrap_or_default();

        // Manual count if summary is missing or incomplete (due to view-side filtering)
        if let Some(event_id) = event.event_id() {
            let manual_count = thread_counts.get(event_id).copied().unwrap_or(0);
            if manual_count > num_replies {
                num_replies = manual_count;
            }
        }

        if num_replies > 0 && !has_thread_root && self.active_thread_root.is_none() {
            let (latest_sender, latest_body) = self.resolve_thread_latest_sender_and_body(
                event,
                event_id_to_index,
                thread_root_to_last_index,
            );

            let mut summary_row = Row::new()
                .spacing(5)
                .align_y(Alignment::Center)
                .push(
                    body(format!(
                        "{} {}",
                        num_replies,
                        if num_replies == 1 {
                            REPLY.as_str()
                        } else {
                            REPLIES.as_str()
                        }
                    ))
                    .size(12),
                )
                .push(Named::new("chat-bubble-symbolic").size(14));

            if let Some(final_body) = &latest_body
                && !final_body.is_empty()
            {
                let unknown_sender = fl!("unknown-sender");
                let sender = latest_sender.as_deref().unwrap_or(unknown_sender.as_str());
                let mut text_str = String::with_capacity(64);
                text_str.push_str(sender);
                text_str.push_str(": ");

                if final_body.len() <= 30 {
                    text_str.push_str(final_body);
                } else {
                    let mut char_indices = final_body.char_indices();
                    if let Some((idx_27, _)) = char_indices.nth(27) {
                        if char_indices.nth(2).is_some() {
                            // 30th char
                            text_str.push_str(&final_body[..idx_27]);
                            text_str.push_str("...");
                        } else {
                            text_str.push_str(final_body);
                        }
                    } else {
                        text_str.push_str(final_body);
                    }
                }
                summary_row = summary_row.push(body(text_str).size(12));
            }

            let summary_btn = button::custom(container(summary_row).padding([0, 5])).on_press({
                let fallback_id;
                let id_to_use = if let Some(id) = item.item_id.as_ref() {
                    id
                } else {
                    fallback_id = event.identifier();
                    &fallback_id
                };
                match id_to_use {
                    TimelineEventItemId::EventId(id) => Message::OpenThread(id.to_owned()),
                    _ => Message::NoOp,
                }
            });

            container(summary_btn).padding([5, 0])
        } else {
            container(body(""))
        }
    }
}
