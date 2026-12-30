use cosmic::{
    Element,
    iced::{Alignment, widget::scrollable},
    widget::{
        Column, Row,
        button::{self, icon},
        container,
        icon::Named,
        text::body,
        text_input,
        tooltip::Position,
    },
};

use crate::{Constellation, Message, fl, matrix, utils::widget::tooltip_button_at};

impl Constellation {
    pub(super) fn view_emoji_picker<'emoji>(
        &'emoji self,
        item_id: Option<matrix::TimelineEventItemId>,
    ) -> Element<'emoji, Message> {
        let search_placeholder = if item_id.is_none()
            && self.emoji_picker_tab == crate::constellation::EmojiPickerTab::Stickers
        {
            fl!("search-stickers")
        } else {
            fl!("search-emojis")
        };

        let search_input = text_input(search_placeholder, &self.emoji_search_query)
            .on_input(Message::EmojiSearchQueryChanged)
            .width(cosmic::iced::Length::Fill);

        let close_btn = icon(Named::new("window-close-symbolic")).on_press(if item_id.is_some() {
            Message::OpenReactionPicker(None)
        } else {
            Message::ToggleEmojiPicker
        });

        let close_btn_tooltip = tooltip_button_at(close_btn, fl!("close-picker"), Position::Bottom);

        let top_row = Row::new()
            .spacing(5)
            .align_y(Alignment::Center)
            .push(search_input)
            .push(close_btn_tooltip);

        let mut picker_col = Column::new().spacing(8);
        picker_col = picker_col.push(top_row);

        // Tabs for composer picker (Emojis vs Stickers)
        if item_id.is_none() {
            let is_emojis = self.emoji_picker_tab == crate::constellation::EmojiPickerTab::Emojis;
            let emojis_btn = if is_emojis {
                button::suggested(fl!("emojis"))
            } else {
                button::text(fl!("emojis")).on_press(Message::SelectEmojiPickerTab(
                    crate::constellation::EmojiPickerTab::Emojis,
                ))
            };
            let stickers_btn = if !is_emojis {
                button::suggested(fl!("stickers"))
            } else {
                button::text(fl!("stickers")).on_press(Message::SelectEmojiPickerTab(
                    crate::constellation::EmojiPickerTab::Stickers,
                ))
            };
            let tabs_row = Row::new().spacing(8).push(emojis_btn).push(stickers_btn);
            picker_col = picker_col.push(tabs_row);
        }

        if item_id.is_none()
            && self.emoji_picker_tab == crate::constellation::EmojiPickerTab::Stickers
        {
            // --- STICKERS TAB ---
            let mut sticker_grid = Row::new().spacing(6);
            let mut has_stickers = false;
            let mut count = 0;

            let filter_is_ascii = self.emoji_search_query.is_ascii();
            let filter_lower_fallback =
                (!filter_is_ascii).then(|| self.emoji_search_query.to_lowercase());

            for sticker in &self.active_stickers {
                if self.emoji_search_query.is_empty()
                    || crate::contains_ignore_ascii_case(
                        &sticker.shortcode,
                        &self.emoji_search_query,
                        filter_lower_fallback.as_deref(),
                    )
                    || crate::contains_ignore_ascii_case(
                        &sticker.body,
                        &self.emoji_search_query,
                        filter_lower_fallback.as_deref(),
                    )
                {
                    let content: Element<'emoji, Message> =
                        if let Some(handle) = self.media_cache.get(&sticker.url) {
                            cosmic::widget::image(handle.clone())
                                .width(cosmic::iced::Length::Fixed(60.0))
                                .height(cosmic::iced::Length::Fixed(60.0))
                                .into()
                        } else {
                            container(
                                Column::new()
                                    .spacing(2)
                                    .align_x(Alignment::Center)
                                    .push(Named::new("image-x-generic-symbolic").size(24))
                                    .push(body(&sticker.shortcode).size(10)),
                            )
                            .width(60)
                            .height(60)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .class(cosmic::theme::Container::Card)
                            .into()
                        };

                    let btn = button::custom(content)
                        .padding(2)
                        .class(cosmic::theme::Button::Text)
                        .on_press(Message::SendSticker {
                            body: sticker.body.clone(),
                            url: sticker.url.clone(),
                            width: sticker.width,
                            height: sticker.height,
                        });
                    let btn_tooltip = tooltip_button_at(btn, &sticker.body, Position::Top);
                    sticker_grid = sticker_grid.push(btn_tooltip);
                    has_stickers = true;
                    count += 1;
                    if count >= 80 {
                        break;
                    }
                }
            }

            let scroll_grid = if !has_stickers {
                let no_found = container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("image-x-generic-symbolic").size(48))
                        .push(body(fl!("no-stickers-found")).size(14)),
                )
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20);

                scrollable(no_found)
                    .height(200)
                    .width(cosmic::iced::Length::Fill)
            } else {
                scrollable(sticker_grid.wrap())
                    .height(200)
                    .width(cosmic::iced::Length::Fill)
            };

            picker_col = picker_col.push(scroll_grid);
        } else {
            // --- EMOJIS TAB ---
            if self.emoji_search_query.is_empty() {
                let categories = [
                    (emojis::Group::SmileysAndEmotion, "😄"),
                    (emojis::Group::PeopleAndBody, "👋"),
                    (emojis::Group::AnimalsAndNature, "🌲"),
                    (emojis::Group::FoodAndDrink, "🍔"),
                    (emojis::Group::TravelAndPlaces, "✈️"),
                    (emojis::Group::Activities, "⚽"),
                    (emojis::Group::Objects, "💡"),
                    (emojis::Group::Symbols, "🔣"),
                    (emojis::Group::Flags, "🏁"),
                ];

                let mut cat_row = Row::new().spacing(4).align_y(Alignment::Center);

                if !self.active_custom_emojis.is_empty() {
                    let is_custom_selected = self.selected_emoji_group.is_none();
                    if is_custom_selected {
                        let custom_btn =
                            button::suggested("✨").on_press(Message::SelectEmojiGroup(None));
                        cat_row = cat_row.push(tooltip_button_at(
                            custom_btn,
                            fl!("custom-emojis"),
                            Position::Bottom,
                        ));
                    } else {
                        let btn_content = container(body("✨").size(16))
                            .padding([2, 4])
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center);
                        let custom_btn =
                            button::custom(btn_content).on_press(Message::SelectEmojiGroup(None));
                        cat_row = cat_row.push(tooltip_button_at(
                            custom_btn,
                            fl!("custom-emojis"),
                            Position::Bottom,
                        ));
                    }
                }

                for (group, symbol) in categories {
                    let is_selected = self.selected_emoji_group == Some(group);

                    if is_selected {
                        let btn = button::suggested(symbol)
                            .on_press(Message::SelectEmojiGroup(Some(group)));
                        cat_row = cat_row.push(btn);
                    } else {
                        let btn_content = container(body(symbol).size(16))
                            .padding([2, 4])
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center);
                        let btn = button::custom(btn_content)
                            .on_press(Message::SelectEmojiGroup(Some(group)));
                        cat_row = cat_row.push(btn);
                    }
                }
                picker_col = picker_col.push(cat_row);
            }

            let mut emoji_grid = Row::new().spacing(4);
            let mut has_elements = false;
            let mut no_results = false;

            if self.emoji_search_query.is_empty() {
                if let Some(group) = self.selected_emoji_group {
                    for emoji in group.emojis() {
                        let emoji_str = emoji.as_str();
                        let btn = button::custom(
                            container(body(emoji.as_str()).size(18))
                                .padding(4)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .on_press(Message::EmojiPickerSelected(emoji_str));
                        emoji_grid = emoji_grid.push(btn);
                        has_elements = true;
                    }
                } else if !self.active_custom_emojis.is_empty() {
                    // Custom emojis category view
                    for custom in &self.active_custom_emojis {
                        let on_press_msg = if let Some(ref id) = item_id {
                            Message::ToggleReaction(id.clone(), format!(":{}:", custom.shortcode))
                        } else {
                            Message::InsertEmoji(format!(":{}:", custom.shortcode))
                        };

                        let content: Element<'emoji, Message> =
                            if let Some(handle) = self.media_cache.get(&custom.url) {
                                cosmic::widget::image(handle.clone())
                                    .width(cosmic::iced::Length::Fixed(22.0))
                                    .height(cosmic::iced::Length::Fixed(22.0))
                                    .into()
                            } else {
                                body(format!(":{}", custom.shortcode)).size(12).into()
                            };

                        let btn = button::custom(
                            container(content)
                                .padding(2)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .on_press(on_press_msg);
                        let btn_tooltip = tooltip_button_at(btn, &custom.shortcode, Position::Top);
                        emoji_grid = emoji_grid.push(btn_tooltip);
                        has_elements = true;
                    }
                }
            } else {
                let filter_is_ascii = self.emoji_search_query.is_ascii();
                let filter_lower_fallback =
                    (!filter_is_ascii).then(|| self.emoji_search_query.to_lowercase());
                let mut count = 0;

                // Search custom emojis first
                for custom in &self.active_custom_emojis {
                    if crate::contains_ignore_ascii_case(
                        &custom.shortcode,
                        &self.emoji_search_query,
                        filter_lower_fallback.as_deref(),
                    ) || crate::contains_ignore_ascii_case(
                        &custom.body,
                        &self.emoji_search_query,
                        filter_lower_fallback.as_deref(),
                    ) {
                        let on_press_msg = if let Some(ref id) = item_id {
                            Message::ToggleReaction(id.clone(), format!(":{}:", custom.shortcode))
                        } else {
                            Message::InsertEmoji(format!(":{}:", custom.shortcode))
                        };

                        let content: Element<'emoji, Message> =
                            if let Some(handle) = self.media_cache.get(&custom.url) {
                                cosmic::widget::image(handle.clone())
                                    .width(cosmic::iced::Length::Fixed(22.0))
                                    .height(cosmic::iced::Length::Fixed(22.0))
                                    .into()
                            } else {
                                body(format!(":{}", custom.shortcode)).size(12).into()
                            };

                        let btn = button::custom(
                            container(content)
                                .padding(2)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .on_press(on_press_msg);
                        let btn_tooltip = tooltip_button_at(btn, &custom.shortcode, Position::Top);
                        emoji_grid = emoji_grid.push(btn_tooltip);
                        has_elements = true;
                        count += 1;
                    }
                }

                // Search standard Unicode emojis
                for emoji in emojis::iter() {
                    if crate::contains_ignore_ascii_case(
                        emoji.name(),
                        &self.emoji_search_query,
                        filter_lower_fallback.as_deref(),
                    ) || emoji.shortcodes().any(|s| {
                        crate::contains_ignore_ascii_case(
                            s,
                            &self.emoji_search_query,
                            filter_lower_fallback.as_deref(),
                        )
                    }) {
                        let emoji_str = emoji.as_str();
                        let btn = button::custom(
                            container(body(emoji.as_str()).size(18))
                                .padding(4)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .on_press(Message::EmojiPickerSelected(emoji_str));
                        emoji_grid = emoji_grid.push(btn);
                        count += 1;
                        has_elements = true;
                        if count >= 100 {
                            break;
                        }
                    }
                }
                if count == 0 {
                    no_results = true;
                }
            }

            let scroll_grid = if no_results {
                let no_found = container(
                    Column::new()
                        .spacing(10)
                        .align_x(Alignment::Center)
                        .push(Named::new("edit-find-symbolic").size(64))
                        .push(body(fl!("no-results-found")).size(16)),
                )
                .width(cosmic::iced::Length::Fill)
                .align_x(Alignment::Center)
                .padding(20);

                scrollable(no_found)
                    .height(200)
                    .width(cosmic::iced::Length::Fill)
            } else if has_elements {
                scrollable(emoji_grid.wrap())
                    .height(200)
                    .width(cosmic::iced::Length::Fill)
            } else {
                scrollable(cosmic::widget::space().height(0))
                    .height(200)
                    .width(cosmic::iced::Length::Fill)
            };

            picker_col = picker_col.push(scroll_grid);
        }

        container(picker_col)
            .padding(10)
            .width(cosmic::iced::Length::Fill)
            .max_width(340)
            .into()
    }
}
