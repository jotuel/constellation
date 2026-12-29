use cosmic::{
    Element,
    iced::Alignment,
    widget::{
        Column, Row,
        button::{self, icon},
        container,
        icon::Named,
        text::body,
        text_editor::text_editor,
        tooltip::Position,
    },
};

use super::{truncate_snippet, view_reply_bar};
use crate::{
    Constellation, Message, fl,
    utils::widget::{tooltip_button, tooltip_button_at},
    view::{TOOLTIP_ATTACH, TOOLTIP_EDIT, TOOLTIP_EMOJIS, TOOLTIP_FIND, TOOLTIP_LOCATION},
};

impl Constellation {
    pub fn view_composer(&self) -> Element<'_, Message> {
        let mut content = Column::new().spacing(10);

        if self.is_composer_emoji_picker_active {
            content = content.push(self.view_emoji_picker(None));
        }

        if let Some(replying_to) = &self.composer.replying_to {
            let body = replying_to.body_text();
            let snippet = truncate_snippet(body);
            let reply_bar = view_reply_bar(snippet, replying_to);
            content = content.push(container(reply_bar).padding(10));
        }

        if let Some(editing_item) = &self.composer.editing_item {
            let body = editing_item.body_text();
            content = content.push(Self::view_editing_bar(body));
        }

        let composer = self.view_composer_editor();
        let attachments_view = self.view_composer_attachments();
        let controls = self.view_composer_controls();

        let composer_card = cosmic::widget::dnd_destination(
            container(Column::new().spacing(5).push(composer).push(controls))
                .style(|theme: &cosmic::Theme| {
                    use cosmic::iced::widget::container::Catalog;
                    theme.style(&cosmic::theme::Container::Card)
                })
                .padding(10),
            vec![std::borrow::Cow::Borrowed("text/uri-list")],
        )
        .on_file_transfer(Message::DndFileTransfer)
        .on_data_received(Message::DndDataReceived);

        content.push(attachments_view).push(composer_card).into()
    }

    fn view_editing_bar(body_text: String) -> Element<'static, Message> {
        let snippet = truncate_snippet(body_text);

        let edit_bar = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(body(fl!("editing")).size(12))
            .push(body(snippet).size(12))
            .push(cosmic::widget::space().width(cosmic::iced::Length::Fill))
            .push(tooltip_button_at(
                icon(Named::new("window-close-symbolic")).on_press(Message::CancelEdit),
                fl!("cancel"),
                Position::Bottom,
            ));

        container(edit_bar).padding(10).into()
    }

    fn view_composer_editor(&self) -> Element<'_, Message> {
        if self.composer.is_preview {
            self.view_preview()
        } else {
            container(
                text_editor(&self.composer.content)
                    .placeholder(fl!("type-message"))
                    .on_action(Message::ComposerAction)
                    .key_binding(|keypress| match keypress.key.as_ref() {
                        cosmic::iced::keyboard::Key::Named(
                            cosmic::iced::keyboard::key::Named::Enter,
                        ) => {
                            if keypress.modifiers.shift() {
                                Some(cosmic::widget::text_editor::Binding::Enter)
                            } else {
                                Some(cosmic::widget::text_editor::Binding::Custom(
                                    Message::SendMessage,
                                ))
                            }
                        }
                        _ => cosmic::widget::text_editor::Binding::from_key_press(keypress),
                    })
                    .height(80),
            )
            .padding(0)
            .into()
        }
    }

    fn view_composer_attachments(&self) -> Element<'_, Message> {
        let mut attachments_view = Column::new().spacing(5);
        if !self.composer.attachments.is_empty() {
            attachments_view = attachments_view.push(body(fl!("attachments")).size(12));
            for (i, path) in self.composer.attachments.iter().enumerate() {
                let filename = path.file_name().unwrap_or_default().to_string_lossy();
                let attachment_row = Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(body(filename).size(12))
                    .push(
                        button::destructive(fl!("remove-attachment"))
                            .on_press(Message::RemoveAttachment(i)),
                    );
                attachments_view = attachments_view.push(attachment_row);
            }
        }
        attachments_view.into()
    }

    fn view_composer_controls(&self) -> Element<'_, Message> {
        let is_empty =
            self.composer.content.text().trim().is_empty() && self.composer.attachments.is_empty();

        let send_btn = icon(if self.composer.editing_item.is_some() {
            Named::new("mail-send-symbolic")
        } else if self.active_thread_root.is_some() {
            Named::new("mail-reply-all-symbolic")
        } else {
            Named::new("mail-send-symbolic")
        });

        let send_btn_widget: Element<'_, Message> = if is_empty {
            tooltip_button(send_btn, fl!("type-message-or-attach"))
        } else {
            tooltip_button_at(
                send_btn.on_press(Message::SendMessage),
                fl!("tooltip-send"),
                Position::Top,
            )
        };

        let attach = icon(Named::new("mail-attachment-symbolic")).on_press(Message::AddAttachment);
        let emoji = icon(Named::new("face-smile-symbolic")).on_press(Message::ToggleEmojiPicker);
        let location = icon(Named::new("mark-location-symbolic")).on_press(Message::ShareLocation);
        Row::new()
            .spacing(10)
            .push(tooltip_button(attach, TOOLTIP_ATTACH.as_str()))
            .push(tooltip_button(emoji, TOOLTIP_EMOJIS.as_str()))
            .push(tooltip_button(location, TOOLTIP_LOCATION.as_str()))
            .push(if self.composer.is_preview {
                let content = icon(Named::new("edit-symbolic")).on_press(Message::TogglePreview);
                tooltip_button(content, TOOLTIP_EDIT.as_str())
            } else {
                let find = icon(Named::new("edit-find-symbolic")).on_press(Message::TogglePreview);
                tooltip_button(find, TOOLTIP_FIND.as_str())
            })
            .push(cosmic::widget::space().width(cosmic::iced::Length::Fill))
            .push(send_btn_widget)
            .into()
    }
}
