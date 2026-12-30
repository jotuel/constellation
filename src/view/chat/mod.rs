mod composer;
mod emoji_picker;
mod header;
mod items;
mod panels;
mod search;
mod timeline;

use cosmic::{
    Element, Theme,
    iced::Alignment,
    widget::{
        Column, Row,
        button::{self, icon},
        container,
        icon::Named,
        text::{self, body},
        text_input,
    },
};
#[cfg(feature = "video-player")]
use matrix_sdk::ruma::events::room::MediaSource;

use crate::constellation::scroll;
use crate::{
    Constellation, Message, fl,
    utils::widget::{disabled_or_tooltip, tooltip_button},
};

/// Wrap a timeline row in a container tagged with its stable anchor key so
/// `constellation::scroll` can measure and address it, applying a semantic
/// accent highlight when the row is the active jump/permalink target.
pub(super) fn tagged_row<'a>(
    element: Element<'a, Message>,
    item: &crate::ConstellationItem,
    prefix: &'static str,
    is_highlighted: bool,
) -> Element<'a, Message> {
    if !is_highlighted {
        return match item.scroll_key() {
            Some(key) => container(element).id(scroll::row_id(prefix, &key)).into(),
            None => element,
        };
    }

    let mut wrap = container(element)
        .width(cosmic::iced::Length::Fill)
        .padding([4, 6])
        .style(|theme: &cosmic::Theme| {
            let cosmic = theme.cosmic();
            let mut bg: cosmic::iced::Color = cosmic.accent_color().into();
            bg.a = 0.14;
            cosmic::iced::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(bg)),
                border: cosmic::iced::Border {
                    color: cosmic.accent_color().into(),
                    width: 1.0,
                    radius: cosmic.corner_radii.radius_s.into(),
                },
                ..Default::default()
            }
        });
    if let Some(key) = item.scroll_key() {
        wrap = wrap.id(scroll::row_id(prefix, &key));
    }
    wrap.into()
}

impl Constellation {
    pub(crate) fn is_search_filtering(&self) -> bool {
        self.active_tab().is_some_and(|t| t.is_search())
    }

    #[rust_analyzer::skip]
    pub fn view_main_content(&self) -> Element<'_, Message> {
        let mut content = Column::new()
            .spacing(20)
            .padding(20)
            .width(cosmic::iced::Length::Fill)
            .height(cosmic::iced::Length::Fill);

        if let Some(active_tab) = self.active_tab()
            && active_tab.is_search()
        {
            content = content.push(self.view_tabbed_header_opt(self.selected_room.as_ref()));
            let mut search_area = Column::new()
                .spacing(10)
                .width(cosmic::iced::Length::Fill)
                .height(cosmic::iced::Length::Fill);
            search_area = search_area.push(self.view_search_results());
            content = content.push(search_area);
            return content.into();
        }

        if let Some(room_id) = &self.selected_room {
            let selected_room_data = self
                .selected_room
                .as_ref()
                .and_then(|id| self.room_by_id(id));

            let is_video_room = selected_room_data
                .map(|r| {
                    r.room_type
                        .as_ref()
                        .is_some_and(|t| t.as_str() == "org.matrix.msc3401.call.room")
                })
                .unwrap_or(false);

            content = content.push(self.view_tabbed_header(room_id));
            if self.inviting_to_room {
                content = content.push(self.view_invite_ui());
            }

            let mut chat_area = Column::new()
                .spacing(10)
                .width(cosmic::iced::Length::Fill)
                .height(cosmic::iced::Length::Fill);
            // When viewing an event-focused (permalink context) timeline,
            // show a persistent banner offering to return to live.
            if self.active_event_focus.is_some() {
                chat_area = chat_area.push(self.view_older_messages_banner());
            }
            if self.active_thread_root.is_some() {
                chat_area = chat_area.push(self.view_threaded_timeline());
            } else {
                chat_area = chat_area.push(self.view_timeline());
            }
            if !is_video_room {
                chat_area = chat_area.push(self.view_composer());
            }
            content = content.push(chat_area);
        } else {
            content = content.push(self.view_empty_state());
        }

        content.into()
    }

    fn view_empty_state(&self) -> Element<'_, Message> {
        let column = Column::new()
            .spacing(10)
            .align_x(Alignment::Center)
            .push(Named::new("chat-bubble-symbolic").size(64))
            .push(text::title1(fl!("no-room-selected")))
            .push(body(fl!("select-room-to-start")));

        container(column)
            .width(cosmic::iced::Length::Fill)
            .height(cosmic::iced::Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }

    fn view_invite_ui(&self) -> Element<'_, Message> {
        let mut invite_input = text_input("@user:example.com", &self.invite_to_room_id)
            .on_input(Message::InviteToRoomIdChanged);
        let is_empty = self.invite_to_room_id.trim().is_empty();
        if !is_empty {
            invite_input = invite_input.on_submit(|_| Message::InviteToRoom);
        }
        let invite_btn_widget: Element<'_, Message> = disabled_or_tooltip(
            button::text(fl!("invite")),
            !is_empty,
            Message::InviteToRoom,
            fl!("enter-user-id-to-invite"),
        );
        let invite_ui = Column::new().spacing(5).push(invite_input).push(
            Row::new()
                .spacing(5)
                .push(invite_btn_widget)
                .push(button::text(fl!("cancel")).on_press(Message::ToggleInviteToRoom)),
        );
        container(invite_ui).padding(5).into()
    }
}

#[rust_analyzer::skip]
pub(super) fn view_reply_bar<'a>(
    snippet: impl Into<std::borrow::Cow<'a, str>> + 'a,
    replying_to: &'a crate::ConstellationItem,
) -> Row<'a, Message, Theme> {
    Row::new()
        .spacing(10)
        .align_y(Alignment::Center)
        .push(body(fl!("replying-to", user = replying_to.sender_name.as_str())).size(12))
        .push(body(snippet).size(12))
        .push(cosmic::widget::space().width(cosmic::iced::Length::Fill))
        .push(tooltip_button(
            icon(Named::new("window-close-symbolic")).on_press(Message::CancelReply),
            fl!("cancel"),
        ))
}

pub(super) fn truncate_snippet(body: String) -> std::borrow::Cow<'static, str> {
    let mut char_indices = body.char_indices();
    if let Some((idx_97, _)) = char_indices.nth(97) {
        if char_indices.nth(2).is_some() {
            let mut s = String::with_capacity(100);
            s.push_str(&body[..idx_97]);
            s.push_str("...");
            std::borrow::Cow::Owned(s)
        } else {
            std::borrow::Cow::Owned(body)
        }
    } else {
        std::borrow::Cow::Owned(body)
    }
}

/// Extract the mxc URL from a media source, used for cache lookups.
#[cfg(feature = "video-player")]
pub(super) fn source_to_mxc(source: &MediaSource) -> Option<String> {
    match source {
        MediaSource::Plain(uri) => Some(uri.to_string()),
        MediaSource::Encrypted(file) => Some(file.url.to_string()),
    }
}
