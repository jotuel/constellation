use chrono::{DateTime, DurationRound, TimeDelta};
use cosmic::{
    Element, Theme,
    iced::{Alignment, widget::scrollable},
    widget::{
        Column, Row, button, container, divider,
        icon::Named,
        text::{self, body},
        tooltip::Position,
    },
};
use matrix_sdk::ruma::events::room::MediaSource;

#[cfg(feature = "video-player")]
use super::source_to_mxc;
use super::tagged_row;
use crate::constellation::scroll;
#[cfg(feature = "video-player")]
use crate::view::PLAY_VIDEO;
use crate::{Constellation, Message, PreviewEvent, fl, matrix, utils::widget::tooltip_button_at};

impl Constellation {
    pub fn view_timeline(&self) -> Element<'_, Message> {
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

        if is_video_room && let Some(room) = selected_room_data {
            return self.view_video_room(room);
        }

        let timeline =
            self.render_timeline_column(&self.timeline_items, scroll::MAIN_ROW_PREFIX, true);

        scrollable(timeline)
            .id(crate::TIMELINE_ID.clone())
            .height(cosmic::iced::Length::Fill)
            .on_scroll(|viewport| Message::TimelineScrolled(viewport, false))
            .into()
    }

    /// Persistent banner shown while the room is viewed through an
    /// event-focused (permalink context) timeline. Explains that the user is
    /// not at the newest messages and offers a one-click return to live.
    pub(super) fn view_older_messages_banner(&self) -> Element<'_, Message> {
        let label = body(fl!("viewing-older-messages"));
        let jump_btn = button::text(fl!("jump-to-newest")).on_press(Message::ReturnToLive);
        // Wrap in a container so the banner reads as a distinct, themed strip
        // (uses the default theme surface rather than a hardcoded color).
        container(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .push(label)
                .push(jump_btn),
        )
        .padding([6, 10])
        .width(cosmic::iced::Length::Fill)
        .into()
    }

    pub(super) fn view_reactions<'reaction>(
        &'reaction self,
        event: &'reaction matrix_sdk_ui::timeline::EventTimelineItem,
        item_id: &matrix::TimelineEventItemId,
    ) -> Row<'reaction, Message, cosmic::Theme> {
        let mut reaction_row = Row::new().spacing(5).align_y(Alignment::Center);

        for (key, senders) in event.reactions().iter() {
            let count = senders.len();

            let is_me_reacted = if let Some(me) = &self.user_id {
                senders.keys().any(|user_id| user_id.as_str() == me)
            } else {
                false
            };

            let btn_content =
                container(body(format!("{} {}", key, count)).size(10)).padding([2, 4]);

            // We can differentiate style if reacted, but for now we just wrap in button.
            let btn = button::custom(btn_content)
                .on_press(Message::ToggleReaction(item_id.to_owned(), key.clone()));

            // If `is_me_reacted` is true, we could style it differently
            if is_me_reacted {
                // Use standard button to give it some background highlight, or specific style
                // But custom button with standard background works nicely if we could pass theme
            }

            reaction_row = reaction_row.push(btn);
        }

        reaction_row
    }

    pub(super) fn view_sender_info<'sender>(
        &'sender self,
        avatar_url: Option<&'sender str>,
        sender_name: &'sender str,
        timestamp: &'sender str,
        is_pinned: bool,
    ) -> Row<'sender, Message, cosmic::Theme> {
        let mut sender_info = Row::new().spacing(5).align_y(Alignment::Center);

        if let Some(mxc_url) = avatar_url {
            if let Some(handle) = self.media_cache.get(mxc_url) {
                sender_info =
                    sender_info.push(cosmic::widget::image(handle.clone()).width(20).height(20));
            } else {
                sender_info = sender_info
                    .push(container(Named::new("avatar-default-symbolic").size(12)).padding(2));
            }
        } else {
            sender_info = sender_info
                .push(container(Named::new("avatar-default-symbolic").size(12)).padding(2));
        }

        sender_info = sender_info.push(body(sender_name).size(10));

        sender_info = sender_info.push(body(timestamp).size(10));

        if is_pinned {
            sender_info = sender_info.push(Named::new("pin-symbolic").size(12));
        }

        sender_info
    }

    pub(super) fn view_message_image<'image>(
        &'image self,
        image: &'image matrix_sdk::ruma::events::room::message::ImageMessageEventContent,
    ) -> Column<'image, Message, cosmic::Theme> {
        let mut bubble_col = Column::new();
        if self.user_settings.media_previews_display_policy {
            let mxc_url = match &image.source {
                MediaSource::Plain(uri) => uri.as_str(),
                MediaSource::Encrypted(file) => file.url.as_str(),
            };
            if let Some(handle) = self.media_cache.get(mxc_url) {
                bubble_col = bubble_col.push(
                    button::custom(cosmic::widget::image(handle.clone()).width(
                        if self.app_settings.compact_mode {
                            150
                        } else {
                            300
                        },
                    ))
                    .padding(0)
                    .on_press(Message::OpenImage(handle.clone())),
                );
            }
        }
        bubble_col
    }

    pub(super) fn view_message_file<'a>(
        &'a self,
        file: &'a matrix_sdk::ruma::events::room::message::FileMessageEventContent,
    ) -> Column<'a, Message, cosmic::Theme> {
        let mut bubble_col = Column::new();
        bubble_col = bubble_col.push(body(fl!("file-message", name = file.body.clone())));
        bubble_col
    }

    #[cfg_attr(not(feature = "video-player"), allow(unused_mut, unused_variables))]
    pub(super) fn view_message_video<'a>(
        &'a self,
        video: &'a matrix_sdk::ruma::events::room::message::VideoMessageEventContent,
    ) -> Column<'a, Message, cosmic::Theme> {
        let mut bubble_col = Column::new();

        #[cfg(feature = "video-player")]
        if self.user_settings.media_previews_display_policy {
            let mxc_url = match &video.source {
                MediaSource::Plain(uri) => uri.to_string(),
                MediaSource::Encrypted(file) => file.url.to_string(),
            };
            if let Some(entry) = self.video_cache.get(&mxc_url) {
                let width = if self.app_settings.compact_mode {
                    150
                } else {
                    300
                };
                let player = iced_video_player::VideoPlayer::new(&entry.video)
                    .width(cosmic::iced::Length::Fixed(width as f32))
                    .on_error(|e| Message::VideoPlaybackError(e.to_string()));
                let pause_icon = if entry.video.paused() {
                    "media-playback-start-symbolic"
                } else {
                    "media-playback-pause-symbolic"
                };
                bubble_col = bubble_col.push(player);
                bubble_col = bubble_col.push(
                    button::custom(Named::new(pause_icon))
                        .padding(4)
                        .class(cosmic::theme::Button::Icon)
                        .on_press(Message::ToggleVideoPause(mxc_url.clone())),
                );
            } else {
                let play_msg = Message::PlayVideo {
                    source: video.source.clone(),
                    mxc_url,
                    filename: video.body.clone(),
                    autoplay: false,
                };
                let thumbnail_source = video
                    .info
                    .as_ref()
                    .and_then(|info| info.thumbnail_source.clone());
                if let Some(thumb_src) = thumbnail_source
                    && let Some(thumb_url) = source_to_mxc(&thumb_src)
                    && let Some(handle) = self.media_cache.get(&thumb_url)
                {
                    let width = if self.app_settings.compact_mode {
                        150
                    } else {
                        300
                    };
                    let thumb = cosmic::widget::image(handle.clone()).width(width);
                    let play_icon = container(Named::new("media-playback-start-symbolic").size(32))
                        .width(cosmic::iced::Length::Fill)
                        .height(cosmic::iced::Length::Fill)
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center);
                    bubble_col = bubble_col.push(
                        button::custom(cosmic::iced::widget::stack![thumb, play_icon])
                            .padding(0)
                            .on_press(play_msg),
                    );
                } else {
                    bubble_col =
                        bubble_col.push(button::text(PLAY_VIDEO.as_str()).on_press(play_msg));
                }
            }
        }
        bubble_col
    }

    pub(super) fn view_message_audio<'a>(
        &'a self,
        audio: &'a matrix_sdk::ruma::events::room::message::AudioMessageEventContent,
    ) -> Column<'a, Message, cosmic::Theme> {
        let mut bubble_col = Column::new();
        bubble_col = bubble_col.push(body(fl!("audio-message", name = audio.body.clone())));
        bubble_col
    }

    fn view_og_preview<'a>(&'a self, og: &'a crate::utils::og::OgPreview) -> Element<'a, Message> {
        let site_label = og.site_name.as_deref().unwrap_or(&og.domain);
        let header_text = text::caption(site_label);

        let mut text_col = Column::new().spacing(2).width(cosmic::iced::Length::Fill);

        if let Some(title) = &og.title {
            text_col = text_col.push(text::body(title).font(cosmic::iced::Font {
                weight: cosmic::iced::font::Weight::Bold,
                ..Default::default()
            }));
        }

        if let Some(desc) = &og.description {
            let desc_trimmed = if desc.chars().count() > 180 {
                let truncated: String = desc.chars().take(180).collect();
                format!("{truncated}…")
            } else {
                desc.clone()
            };
            text_col = text_col.push(text::caption(desc_trimmed));
        }

        let main_content: Element<'a, Message> = if let Some(image_handle) = &og.image {
            let img = cosmic::widget::image(image_handle.clone())
                .width(80)
                .height(80)
                .content_fit(cosmic::iced::ContentFit::Cover);

            Row::new()
                .spacing(12)
                .align_y(Alignment::Center)
                .width(cosmic::iced::Length::Fill)
                .push(img)
                .push(text_col)
                .into()
        } else {
            text_col.into()
        };

        let card_col = Column::new()
            .spacing(6)
            .width(cosmic::iced::Length::Fill)
            .push(header_text)
            .push(main_content);

        let card_container = container(card_col)
            .padding(10)
            .width(cosmic::iced::Length::Fill)
            .style(|theme: &cosmic::Theme| {
                use cosmic::iced::widget::container::Catalog;
                let cosmic = theme.cosmic();
                let mut style = theme.style(&cosmic::theme::Container::Card);
                style.border.radius = cosmic.corner_radii.radius_xs.into();
                style
            });

        button::custom(card_container)
            .on_press(Message::OpenMatrixLink(og.url.clone()))
            .padding(0)
            .width(cosmic::iced::Length::Fill)
            .class(cosmic::theme::Button::ListItem(
                self.core.system_theme().cosmic().corner_radii.radius_m,
            ))
            .into()
    }

    pub(super) fn view_message_text<'message>(
        &'message self,
        events: &'message [PreviewEvent],
        links: &'message [(String, String)],
    ) -> Column<'message, Message, Theme> {
        let mut bubble_col: Column<'message, Message, Theme> =
            Column::new().spacing(6).width(cosmic::iced::Length::Fill);

        let has_custom_emoji = events
            .iter()
            .any(|e| matches!(e, PreviewEvent::CustomEmoji { .. }));

        if !has_custom_emoji {
            let text = crate::rich_text::events_to_string(events);
            bubble_col = bubble_col.push(cosmic::widget::selectable_text::body(text));
        } else {
            let is_emoji_only = events.iter().all(|e| match e {
                PreviewEvent::CustomEmoji { .. }
                | PreviewEvent::Break
                | PreviewEvent::EndBlock
                | PreviewEvent::StartHeading => true,
                PreviewEvent::Text(t) => t.trim().is_empty(),
                _ => false,
            }) && events
                .iter()
                .any(|e| matches!(e, PreviewEvent::CustomEmoji { .. }));

            let emoji_size = if is_emoji_only { 40.0 } else { 20.0 };

            let mut wrap_row = Row::new().spacing(4).align_y(Alignment::Center);

            for event in events {
                match event {
                    PreviewEvent::CustomEmoji { url, alt } => {
                        if let Some(handle) = self.media_cache.get(url) {
                            let img = cosmic::widget::image(handle.clone())
                                .width(cosmic::iced::Length::Fixed(emoji_size))
                                .height(cosmic::iced::Length::Fixed(emoji_size));
                            let btn = button::custom(img)
                                .padding(0)
                                .class(cosmic::theme::Button::Text)
                                .on_press(Message::OpenImage(handle.clone()));
                            wrap_row = wrap_row.push(tooltip_button_at(btn, alt, Position::Top));
                        } else {
                            wrap_row =
                                wrap_row.push(body(alt).size(if is_emoji_only { 28 } else { 14 }));
                        }
                    }
                    PreviewEvent::Text(s) | PreviewEvent::Code(s) => {
                        wrap_row = wrap_row.push(body(s.clone()).size(if is_emoji_only {
                            28
                        } else {
                            14
                        }));
                    }
                    _ => {}
                }
            }

            bubble_col = bubble_col.push(wrap_row.wrap());
        }
        if !links.is_empty() {
            let mut seen_urls = std::collections::HashSet::new();
            let mut link_buttons = Row::new().spacing(8);
            let mut has_fallback_links = false;

            for (label, url) in links {
                if seen_urls.insert(url.as_str()) {
                    if self.user_settings.media_previews_display_policy
                        && let Some(crate::utils::og::OgState::Loaded(og)) = self.og_cache.get(url)
                    {
                        bubble_col = bubble_col.push(self.view_og_preview(og));
                    } else {
                        link_buttons = link_buttons.push(
                            cosmic::widget::button::link(label.clone())
                                .on_press(Message::OpenMatrixLink(url.clone())),
                        );
                        has_fallback_links = true;
                    }
                }
            }
            if has_fallback_links {
                bubble_col = bubble_col.push(link_buttons);
            }
        }

        bubble_col
    }

    fn render_timeline_column<'a, I>(
        &'a self,
        items: I,
        row_prefix: &'static str,
        filter_threaded: bool,
    ) -> Column<'a, Message, cosmic::Theme>
    where
        I: IntoIterator<Item = &'a crate::ConstellationItem>,
    {
        let mut timeline_col = Column::new().spacing(10).width(cosmic::iced::Length::Fill);
        let mut pending_date_divider: Option<matrix_sdk::ruma::MilliSecondsSinceUnixEpoch> = None;

        for item in items {
            let is_highlighted = row_prefix == scroll::MAIN_ROW_PREFIX
                && self.highlighted_event.as_ref().is_some_and(|target| {
                    matches!(
                        item.item_id.as_ref(),
                        Some(matrix::TimelineEventItemId::EventId(eid)) if eid == target
                    )
                });

            if item.item.is_none() {
                // Render simulated/mock items!
                let element = self.view_item(
                    item,
                    &self.thread_counts,
                    &self.event_id_to_index,
                    &self.thread_root_to_last_index,
                );
                timeline_col =
                    timeline_col.push(tagged_row(element, item, row_prefix, is_highlighted));
                continue;
            }

            if let Some(timeline_item) = &item.item
                && let Some(event) = timeline_item.as_event()
                && event.content().as_message().is_some()
            {
                // View-side thread filtering (never hide an explicitly targeted
                // permalink/jump row or event-focused context view).
                if filter_threaded
                    && self.app_settings.hide_threaded_messages
                    && item.thread_root_id.is_some()
                    && !is_highlighted
                    && self.active_event_focus.is_none()
                {
                    continue;
                }

                if let Some(date) = pending_date_divider.take() {
                    timeline_col = timeline_col.push(
                        container(
                            Row::new()
                                .push(divider::horizontal::default())
                                .push(body(
                                    DateTime::from_timestamp_secs(date.as_secs().into())
                                        .unwrap_or_default()
                                        .duration_trunc(TimeDelta::try_days(1).unwrap_or_default())
                                        .unwrap_or_default()
                                        .to_rfc2822()
                                        .trim_end_matches(" 00:00:00 +0000")
                                        .to_owned(),
                                ))
                                .push(divider::horizontal::default())
                                .align_y(Alignment::Center),
                        )
                        .id(scroll::row_id(row_prefix, &format!("d:{}", date.as_secs()))),
                    );
                }

                let element = self.view_item(
                    item,
                    &self.thread_counts,
                    &self.event_id_to_index,
                    &self.thread_root_to_last_index,
                );
                timeline_col =
                    timeline_col.push(tagged_row(element, item, row_prefix, is_highlighted));
            } else if let Some(timeline_item) = &item.item
                && let Some(matrix::VirtualTimelineItem::DateDivider(date)) =
                    timeline_item.as_virtual()
            {
                pending_date_divider = Some(*date);
            }
        }

        timeline_col
    }

    pub fn view_threaded_timeline(&self) -> Element<'_, Message> {
        let timeline_col = self.render_timeline_column(
            &self.threaded_timeline_items,
            scroll::THREAD_ROW_PREFIX,
            false,
        );

        let scrollable_timeline = scrollable(timeline_col)
            .id(crate::THREADED_TIMELINE_ID.clone())
            .height(cosmic::iced::Length::Fill)
            .on_scroll(|viewport| Message::TimelineScrolled(viewport, true));

        scrollable_timeline.into()
    }

    fn markdown_settings(&self) -> cosmic::widget::markdown::Settings {
        let cosmic_palette = self.core.system_theme().cosmic();
        let style = cosmic::widget::markdown::Style {
            font: Default::default(),
            inline_code_padding: cosmic::iced::padding::left(2).right(2),
            inline_code_highlight: cosmic::widget::markdown::Highlight {
                background: cosmic_palette.background(false).component.base.into(),
                border: cosmic::iced::border::rounded(4),
            },
            inline_code_color: cosmic_palette.on_bg_color().into(),
            inline_code_font: cosmic::iced::Font::MONOSPACE,
            code_block_font: cosmic::iced::Font::MONOSPACE,
            link_color: cosmic_palette.accent.base.into(),
        };
        cosmic::widget::markdown::Settings::with_style(style)
    }

    pub fn view_preview(&self) -> Element<'_, Message> {
        let content: Element<'_, Message> = if !self.composer.preview_markdown.is_empty() {
            cosmic::widget::markdown::view(
                &self.composer.preview_markdown,
                self.markdown_settings(),
            )
            .map(Message::OpenMatrixLink)
        } else {
            self.view_message_text(&self.composer.preview_events, &self.composer.preview_links)
                .into()
        };

        container(scrollable(content).height(100)).padding(0).into()
    }

    pub(super) fn view_message_body<'message>(
        &'message self,
        item: &'message crate::ConstellationItem,
    ) -> Column<'message, Message, Theme> {
        let has_custom_emoji = item
            .markdown
            .iter()
            .any(|e| matches!(e, PreviewEvent::CustomEmoji { .. }));

        if self.app_settings.render_markdown && !has_custom_emoji && !item.markdown_items.is_empty()
        {
            let mut bubble_col: Column<'message, Message, Theme> =
                Column::new().spacing(6).width(cosmic::iced::Length::Fill);

            bubble_col = bubble_col.push(
                cosmic::widget::markdown::view(&item.markdown_items, self.markdown_settings())
                    .map(Message::OpenMatrixLink),
            );

            if !item.markdown_links.is_empty() {
                let mut seen_urls = std::collections::HashSet::new();
                let mut link_buttons = Row::new().spacing(8);
                let mut has_fallback_links = false;

                for (label, url) in &item.markdown_links {
                    if seen_urls.insert(url.as_str()) {
                        if self.user_settings.media_previews_display_policy
                            && let Some(crate::utils::og::OgState::Loaded(og)) =
                                self.og_cache.get(url)
                        {
                            bubble_col = bubble_col.push(self.view_og_preview(og));
                        } else {
                            link_buttons = link_buttons.push(
                                cosmic::widget::button::link(label.clone())
                                    .on_press(Message::OpenMatrixLink(url.clone())),
                            );
                            has_fallback_links = true;
                        }
                    }
                }
                if has_fallback_links {
                    bubble_col = bubble_col.push(link_buttons);
                }
            }

            bubble_col
        } else {
            let (events, links) = if self.app_settings.render_markdown {
                (&item.markdown, &item.markdown_links)
            } else {
                (&item.plain_text, &item.plain_links)
            };
            self.view_message_text(events, links)
        }
    }
}
