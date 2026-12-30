use cosmic::{
    Element,
    iced::{Alignment, widget::scrollable},
    widget::{
        Column, Row, button, container, divider,
        icon::Named,
        text::{self, body},
    },
};

use crate::{Constellation, Message, fl};

impl Constellation {
    pub fn view_search_results<'a>(&'a self) -> Element<'a, Message> {
        let mut results_col = Column::new().spacing(15).width(cosmic::iced::Length::Fill);

        if self.selected_room.is_none() {
            results_col = results_col.push(self.view_search_global_section());
        }

        if self.selected_room.is_some() {
            results_col = results_col.push(self.view_search_messages_section());
        }
        results_col = results_col.push(divider::horizontal::default());
        results_col = results_col.push(self.view_search_public_rooms_section());

        scrollable(results_col)
            .id(crate::SEARCH_RESULTS_ID.clone())
            .height(cosmic::iced::Length::Fill)
            .into()
    }

    fn view_search_global_section<'a>(&'a self) -> Element<'a, Message> {
        use crate::matrix::GlobalSearchScope;

        let mut section = Column::new().spacing(15).width(cosmic::iced::Length::Fill);
        section = section.push(text::title3(fl!("search-messages-global")).size(14));

        // 3-way scope toggle: All / DMs / Groups. The active option uses
        // `suggested` (the codebase's existing toggle idiom — see the join-rule
        // control in space settings); inactive ones switch the scope (which
        // re-fires the query).
        let make_scope_btn = |label: String, this_scope: GlobalSearchScope| {
            if self.global_search_scope == this_scope {
                button::suggested(label)
            } else {
                button::text(label).on_press(Message::SetGlobalSearchScope(this_scope))
            }
        };
        section = section.push(
            Row::new()
                .spacing(6)
                .push(make_scope_btn(
                    fl!("search-scope-all"),
                    GlobalSearchScope::All,
                ))
                .push(make_scope_btn(
                    fl!("search-scope-dms"),
                    GlobalSearchScope::DmsOnly,
                ))
                .push(make_scope_btn(
                    fl!("search-scope-groups"),
                    GlobalSearchScope::GroupsOnly,
                )),
        );

        if self.is_searching_global_messages {
            section = section.push(
                container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                    .width(cosmic::iced::Length::Fill)
                    .align_x(Alignment::Center)
                    .padding(20),
            );
        } else if !self.global_message_search_results.is_empty() {
            let mut message_list = Column::new().spacing(10).width(cosmic::iced::Length::Fill);
            for result in &self.global_message_search_results {
                message_list =
                    message_list.push(self.view_message_search_result_card(result, true));
            }
            section = section.push(message_list);
        } else {
            section = section.push(
                container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("edit-find-symbolic").size(32))
                        .push(body(fl!("search-no-global-matches")).size(14)),
                )
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20),
            );
        }
        section.into()
    }

    fn view_message_search_result_card<'a>(
        &'a self,
        result: &'a crate::matrix::MessageSearchResult,
        is_global: bool,
    ) -> Element<'a, Message> {
        let room_id_arc: std::sync::Arc<str> = std::sync::Arc::from(result.room_id.as_str());
        let event_id = result.event_id.clone();

        let mut card_content = Column::new().spacing(5);

        if is_global {
            // Room of origin — the headline difference from the in-room
            // card. Fall back to the raw room id if no display name.
            card_content = card_content.push(
                body(
                    result
                        .room_name
                        .as_deref()
                        .unwrap_or(result.room_id.as_str()),
                )
                .font(cosmic::iced::Font {
                    weight: cosmic::iced::font::Weight::Bold,
                    ..Default::default()
                })
                .size(11),
            );
        }

        card_content = card_content.push(
            Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(
                    body(result.sender_id.as_str())
                        .font(cosmic::iced::Font {
                            weight: cosmic::iced::font::Weight::Bold,
                            ..Default::default()
                        })
                        .size(13),
                )
                .push(body(result.timestamp.as_str()).size(10)),
        );
        card_content = card_content.push(self.view_message_text(&result.plain_text, &result.links));

        let event_id_for_jump = event_id.clone();

        let jump_action = if is_global {
            let room_id_for_jump = room_id_arc.clone();
            Message::OpenRoomEvent {
                room_id: room_id_for_jump,
                event_id: event_id_for_jump,
            }
        } else {
            Message::JumpToMessageOrLoadContext(event_id_for_jump)
        };

        card_content = card_content.push(
            Row::new()
                .push(cosmic::widget::space().width(cosmic::iced::Length::Fill))
                .push(button::text(fl!("jump-to-message")).on_press(jump_action)),
        );

        container(card_content)
            .style(|theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                let cosmic = theme.cosmic();
                let mut style = theme.style(&cosmic::theme::Container::Card);
                style.border.color = cosmic.accent.base.into();
                style.border.width = 1.0;
                style
            })
            .padding(10)
            .width(cosmic::iced::Length::Fill)
            .into()
    }

    fn view_search_messages_section<'a>(&'a self) -> Element<'a, Message> {
        let mut section = Column::new().spacing(15).width(cosmic::iced::Length::Fill);
        section = section.push(text::title3(fl!("search-messages-in-room")).size(14));

        if self.is_searching_messages {
            section = section.push(
                container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                    .width(cosmic::iced::Length::Fill)
                    .align_x(Alignment::Center)
                    .padding(20),
            );
        } else if !self.message_search_results.is_empty() {
            let mut message_list = Column::new().spacing(10).width(cosmic::iced::Length::Fill);
            for result in &self.message_search_results {
                message_list =
                    message_list.push(self.view_message_search_result_card(result, false));
            }
            if self.search_has_more {
                let load_more_widget = if self.is_searching_more_messages {
                    container(cosmic::widget::progress_bar::indeterminate_circular().size(20.0))
                        .width(cosmic::iced::Length::Fill)
                        .align_x(Alignment::Center)
                        .padding(10)
                } else {
                    container(
                        button::text(fl!("load-more")).on_press(Message::LoadMoreMessageSearch),
                    )
                    .width(cosmic::iced::Length::Fill)
                    .align_x(Alignment::Center)
                    .padding(10)
                };
                message_list = message_list.push(load_more_widget);
            }
            section = section.push(message_list);
        } else {
            section = section.push(
                container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("edit-find-symbolic").size(32))
                        .push(body(fl!("search-no-room-matches")).size(14)),
                )
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20),
            );
        }
        section.into()
    }

    fn view_search_public_rooms_section<'a>(&'a self) -> Element<'a, Message> {
        let mut section = Column::new().spacing(15).width(cosmic::iced::Length::Fill);
        section = section.push(text::title3(fl!("public-rooms-spaces")).size(14));

        section = section.push(if self.is_searching_public {
            container(cosmic::widget::progress_bar::indeterminate_circular().size(24.0))
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20)
        } else if self.public_search_results.is_empty() {
            container(body(fl!("no-public-rooms")).size(14))
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20)
        } else {
            let mut public_list = Column::new().spacing(10).width(cosmic::iced::Length::Fill);
            for room in &self.public_search_results {
                let name = room
                    .name
                    .as_deref()
                    .or(room.canonical_alias.as_deref())
                    .map(str::to_string)
                    .unwrap_or_else(|| fl!("unnamed-room"));
                let is_joined = self.joined_room_ids.contains(room.id.as_str());

                // Avatar
                let default_avatar = || {
                    let initials: String = name.chars().next().unwrap_or('R').to_string();
                    container(body(initials).size(14))
                        .width(40)
                        .height(40)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .style(|theme: &cosmic::Theme| {
                            use cosmic::iced::widget::container::Catalog;
                            let cosmic = theme.cosmic();
                            let mut style = theme.style(&cosmic::theme::Container::Card);
                            style.border.radius = cosmic.corner_radii.radius_xs.into();
                            style
                        })
                };
                let avatar_widget: Element<'_, Message> = if let Some(url) = &room.avatar_url {
                    if let Some(handle) = self.media_cache.get(url) {
                        cosmic::widget::image(handle.clone())
                            .width(40)
                            .height(40)
                            .border_radius(4.0)
                            .into()
                    } else {
                        default_avatar().into()
                    }
                } else {
                    default_avatar().into()
                };

                let mut details_col = Column::new().spacing(4).push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(body(name.to_string()).font(cosmic::iced::Font {
                            weight: cosmic::iced::font::Weight::Bold,
                            ..Default::default()
                        }))
                        .push(
                            body(fl!("room-member-count", count = room.num_joined_members))
                                .size(10),
                        ),
                );
                if let Some(topic) = &room.topic {
                    details_col = details_col.push(body(topic.to_string()).size(11));
                }
                details_col = details_col.push(body(room.id.to_string()).size(9));

                let action_btn = if is_joined {
                    button::text(fl!("joined-button"))
                } else {
                    let id_arc = std::sync::Arc::from(room.id.as_str());
                    button::suggested(fl!("join")).on_press(Message::JoinRoom(id_arc))
                };

                let card_row = Row::new()
                    .spacing(15)
                    .align_y(Alignment::Center)
                    .push(avatar_widget)
                    .push(details_col.width(cosmic::iced::Length::Fill))
                    .push(action_btn);

                public_list = public_list.push(
                    container(card_row)
                        .style(|theme: &cosmic::Theme| {
                            use cosmic::iced::widget::container::Catalog;
                            theme.style(&cosmic::theme::Container::Card)
                        })
                        .padding(10)
                        .width(cosmic::iced::Length::Fill),
                );
            }
            container(public_list)
        });
        section.into()
    }
}
