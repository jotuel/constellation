use cosmic::{
    Element,
    iced::{Alignment, widget::scrollable},
    widget::{
        Column, Row,
        button::{self, icon},
        container,
        icon::Named,
        text::{self, body},
        tooltip::Position,
    },
};

use crate::{
    Constellation, Message, fl, matrix,
    utils::widget::tooltip_button_at,
    view::{REPLIES, REPLY},
};

impl Constellation {
    pub fn view_video_room<'a>(
        &'a self,
        room_data: &'a crate::matrix::RoomData,
    ) -> Element<'a, Message> {
        let room_id = room_data.id.as_ref();
        let is_in_call = self.user_id.as_ref().is_some_and(|uid| {
            self.call_participants
                .get(room_id)
                .is_some_and(|p| p.iter().any(|participant| participant.as_str() == uid))
        });

        let mut content = Column::new()
            .spacing(20)
            .align_x(Alignment::Center)
            .width(cosmic::iced::Length::Fill);

        // Icon
        content = content.push(Named::new("camera-video-symbolic").size(96));

        // Room Name
        let room_name = room_data
            .name
            .as_deref()
            .map(str::to_string)
            .unwrap_or_else(|| fl!("unnamed-video-room"));
        content = content.push(text::title1(room_name).size(24));

        // Call status
        if is_in_call {
            content = content.push(body(fl!("call-status-connected")).size(16));
            let leave_btn = button::destructive(fl!("call-leave")).on_press(Message::LeaveCall);
            content = content.push(leave_btn);
        } else {
            content = content.push(body(fl!("call-status-not-connected")).size(16));
            let join_btn = button::suggested(fl!("call-join")).on_press(Message::JoinCall);
            content = content.push(join_btn);
        }

        // Participants list
        let call_participants = self.call_participants.get(room_id);
        let participant_count = call_participants.map_or(0, |p| p.len());

        let mut participants_col = Column::new().spacing(10).align_x(Alignment::Center);
        participants_col = participants_col
            .push(text::title3(fl!("participants", count = participant_count)).size(16));

        if let Some(participants) = call_participants
            && !participants.is_empty()
        {
            for participant in participants {
                participants_col = participants_col.push(body(participant.as_str()).size(14));
            }
        } else {
            participants_col = participants_col.push(body(fl!("no-participants")).size(14));
        }

        content = content.push(
            container(participants_col)
                .style(|theme: &cosmic::Theme| {
                    use cosmic::iced::widget::container::Catalog;
                    theme.style(&cosmic::theme::Container::Card)
                })
                .padding(15)
                .width(300.0),
        );

        container(content)
            .width(cosmic::iced::Length::Fill)
            .height(cosmic::iced::Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    }

    pub fn view_members_panel(&self) -> Element<'_, Message> {
        if self.panels.is_loading_members {
            container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                .width(cosmic::iced::Length::Fill)
                .height(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into()
        } else {
            let mut member_list = Column::new().spacing(5);
            for member in &self.panels.room_members {
                let avatar = if let Some(avatar_url) = &member.avatar_url
                    && let Some(handle) = self.media_cache.get(avatar_url)
                {
                    Element::from(cosmic::widget::image(handle.clone()).width(24).height(24))
                } else {
                    container(Named::new("avatar-default-symbolic").size(16))
                        .padding(4)
                        .into()
                };

                let name_text = member.display_name.as_deref().unwrap_or(&member.user_id);
                let mut member_info_col = Column::new().spacing(2);
                member_info_col = member_info_col.push(body(name_text).size(14));
                if member.display_name.is_some() {
                    member_info_col = member_info_col.push(body(&member.user_id).size(10));
                }

                let member_row = Row::new()
                    .spacing(10)
                    .align_y(Alignment::Center)
                    .push(avatar)
                    .push(member_info_col);

                let member_container = container(member_row)
                    .padding(8)
                    .width(cosmic::iced::Length::Fill);

                member_list = member_list.push(member_container);
            }

            scrollable(member_list)
                .height(cosmic::iced::Length::Fill)
                .into()
        }
    }

    pub fn view_pinned_panel(&self) -> Element<'_, Message> {
        if self.panels.is_loading_pinned {
            container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                .width(cosmic::iced::Length::Fill)
                .height(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into()
        } else {
            let mut pinned_list = Column::new().spacing(10);
            let mut found_any = false;

            for item in &self.panels.pinned_events_details {
                found_any = true;
                pinned_list = pinned_list.push(self.view_pinned_item(item));
            }

            if !found_any {
                container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("pin-symbolic").size(48))
                        .push(body(fl!("no-pinned-messages")).size(14)),
                )
                .width(cosmic::iced::Length::Fill)
                .padding(20)
                .align_x(Alignment::Center)
                .into()
            } else {
                scrollable(pinned_list)
                    .height(cosmic::iced::Length::Fill)
                    .into()
            }
        }
    }

    fn view_pinned_item<'a>(&'a self, item: &'a matrix::PinnedEventInfo) -> Element<'a, Message> {
        let avatar = if let Some(avatar_url) = &item.avatar_url
            && let Some(handle) = self.media_cache.get(avatar_url)
        {
            Element::from(cosmic::widget::image(handle.clone()).width(20).height(20))
        } else {
            container(Named::new("avatar-default-symbolic").size(12))
                .padding(2)
                .into()
        };

        let message_row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(avatar)
            .push(
                Column::new()
                    .spacing(2)
                    .push(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(text::title3(&item.sender_name).size(12))
                            .push(body(&item.timestamp).size(10)),
                    )
                    .push(body(&item.body).size(12)),
            );

        // Card is a jump-to-message link, with a sibling unpin button
        // (siblings, not nested, to keep iced happy).
        let card_row = match matrix_sdk::ruma::EventId::parse(&item.event_id) {
            Ok(event_id) => {
                let jump_btn = button::custom(
                    container(message_row)
                        .padding(5)
                        .width(cosmic::iced::Length::Fill),
                )
                .width(cosmic::iced::Length::Fill)
                .class(cosmic::theme::Button::ListItem(
                    self.core.system_theme().cosmic().corner_radii.radius_m,
                ))
                .on_press(Message::JumpToMessageOrLoadContext(event_id.clone()));

                let unpin_btn = tooltip_button_at(
                    icon(Named::new("pin-symbolic")).on_press(Message::UnpinMessage(event_id)),
                    fl!("unpin-message"),
                    Position::Bottom,
                );

                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(jump_btn)
                    .push(unpin_btn)
            }
            Err(_) => Row::new().push(message_row),
        };

        container(card_row)
            .style(move |theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                theme.style(&cosmic::theme::Container::Card)
            })
            .width(cosmic::iced::Length::Fill)
            .into()
    }

    pub fn view_active_threads_panel(&self) -> Element<'_, Message> {
        if self.panels.is_loading_active_threads {
            container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                .width(cosmic::iced::Length::Fill)
                .height(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .into()
        } else {
            let mut threads_list = Column::new().spacing(10);
            let mut found_any = false;

            for item in &self.panels.active_threads {
                found_any = true;
                threads_list = threads_list.push(self.view_active_thread_item(item));
            }

            if !found_any {
                container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("chat-symbolic").size(48))
                        .push(body(fl!("no-active-threads")).size(14)),
                )
                .width(cosmic::iced::Length::Fill)
                .padding(20)
                .align_x(Alignment::Center)
                .into()
            } else {
                scrollable(threads_list)
                    .height(cosmic::iced::Length::Fill)
                    .into()
            }
        }
    }

    fn view_active_thread_item<'a>(
        &'a self,
        item: &'a matrix::ActiveThreadInfo,
    ) -> Element<'a, Message> {
        let avatar = if let Some(avatar_url) = &item.avatar_url
            && let Some(handle) = self.media_cache.get(avatar_url)
        {
            Element::from(cosmic::widget::image(handle.clone()).width(20).height(20))
        } else {
            container(Named::new("avatar-default-symbolic").size(12))
                .padding(2)
                .into()
        };

        let num_replies = if let Ok(event_id) = matrix_sdk::ruma::EventId::parse(&item.event_id) {
            item.num_replies
                .max(*self.thread_counts.get(&event_id).unwrap_or(&0))
        } else {
            item.num_replies
        };

        let replies_text = format!(
            "{} {}",
            num_replies,
            if num_replies == 1 {
                REPLY.as_str()
            } else {
                REPLIES.as_str()
            }
        );

        let mut meta_row = Row::new()
            .spacing(5)
            .align_y(Alignment::Center)
            .push(Named::new("chat-symbolic").size(12))
            .push(body(replies_text).size(10));

        if let Some(latest) = &item.latest_activity {
            meta_row = meta_row
                .push(body("•").size(10))
                .push(body(latest).size(10));
        }
        let unread = if let Ok(event_id) = matrix_sdk::ruma::EventId::parse(&item.event_id) {
            self.panels
                .thread_unreads
                .get(&event_id)
                .copied()
                .unwrap_or_else(|| item.unread_summary())
        } else {
            item.unread_summary()
        };

        if unread.is_unread() {
            let count = unread.display_count();
            let badge_text = if unread.num_unread_mentions > 0 {
                format!("@ {count}")
            } else {
                format!("{count}")
            };
            meta_row = meta_row.push(body("•").size(10)).push(
                container(body(badge_text).size(10)).padding([1, 6]).style(
                    move |theme: &cosmic::Theme| {
                        use cosmic::iced::widget::container::Catalog;
                        let cosmic = theme.cosmic();
                        let mut style = theme.style(&cosmic::theme::Container::Card);
                        style.background =
                            Some(cosmic::iced::Background::Color(cosmic.accent.base.into()));
                        style.text_color = Some(cosmic.accent.on.into());
                        style.border.radius = cosmic.corner_radii.radius_xs.into();
                        style
                    },
                ),
            );
        }

        let message_col = Column::new()
            .spacing(2)
            .push(
                Row::new()
                    .spacing(5)
                    .align_y(Alignment::Center)
                    .push(text::title3(&item.sender_name).size(12))
                    .push(body(&item.timestamp).size(10)),
            )
            .push(body(&item.body).size(12))
            .push(meta_row);

        let message_row = Row::new()
            .spacing(10)
            .align_y(Alignment::Start)
            .push(avatar)
            .push(message_col);

        let card_row = match matrix_sdk::ruma::EventId::parse(&item.event_id) {
            Ok(event_id) => {
                let open_thread_btn = button::custom(
                    container(message_row)
                        .padding(5)
                        .width(cosmic::iced::Length::Fill),
                )
                .width(cosmic::iced::Length::Fill)
                .class(cosmic::theme::Button::ListItem(
                    self.core.system_theme().cosmic().corner_radii.radius_m,
                ))
                .on_press(Message::OpenThread(event_id.clone()));

                let jump_btn = tooltip_button_at(
                    icon(Named::new("go-jump-symbolic"))
                        .on_press(Message::JumpToMessageOrLoadContext(event_id)),
                    fl!("jump-to-message"),
                    Position::Bottom,
                );

                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(open_thread_btn)
                    .push(jump_btn)
            }
            Err(_) => Row::new().push(message_row),
        };

        container(card_row)
            .style(move |theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                theme.style(&cosmic::theme::Container::Card)
            })
            .width(cosmic::iced::Length::Fill)
            .into()
    }
}
