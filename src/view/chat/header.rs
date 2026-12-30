use cosmic::{
    Element,
    iced::Alignment,
    widget::{
        RcElementWrapper, Row, button, container, icon::Named, menu, tab_bar, text::body,
        tooltip::Position,
    },
};

use crate::constellation::Tab;
use crate::{
    Constellation, MenuAct, Message, fl, utils::widget::tooltip_button_at,
    view::TOOLTIP_COPY_ROOM_LINK,
};

impl Constellation {
    pub fn view_tabbed_header<'a>(&'a self, room_id: &std::sync::Arc<str>) -> Element<'a, Message> {
        self.view_tabbed_header_opt(Some(room_id))
    }

    pub fn view_tabbed_header_opt<'a>(
        &'a self,
        room_id: Option<&std::sync::Arc<str>>,
    ) -> Element<'a, Message> {
        let context_menus = self.view_tab_context_menus(&self.tab_model);

        let tabs = tab_bar::horizontal(&self.tab_model)
            .show_close_icon_on_hover(true)
            .on_activate(Message::TabActivated)
            .on_close(Message::TabClosed)
            .context_menu(context_menus)
            .width(cosmic::iced::Length::Shrink);

        let scrollable_tabs =
            cosmic::widget::scrollable::horizontal(tabs).width(cosmic::iced::Length::Fill);

        let mut header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(scrollable_tabs);

        if let Some(room_id) = room_id {
            let is_in_call = self.user_id.as_ref().is_some_and(|uid| {
                self.call_participants
                    .get(room_id)
                    .is_some_and(|p| p.iter().any(|participant| participant.as_str() == uid))
            });

            let call_participants = self.call_participants.get(room_id);
            let participant_count = call_participants.map_or(0, |p| p.len());

            if participant_count > 0 {
                header = header.push(
                    container(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(Named::new("camera-video-symbolic").size(16))
                            .push(body(format!("{participant_count}")).size(12)),
                    )
                    .padding([2, 5]),
                );
            }

            if is_in_call {
                header = header.push(tooltip_button_at(
                    button::custom(Named::new("call-stop"))
                        .class(cosmic::theme::Button::Destructive)
                        .on_press(Message::LeaveCall),
                    fl!("call-leave"),
                    Position::Bottom,
                ));
            }

            header = header.push(self.view_room_actions_menu(room_id));
        }

        header.into()
    }

    pub fn view_room_header<'a>(&'a self, room_id: &std::sync::Arc<str>) -> Element<'a, Message> {
        self.view_tabbed_header(room_id)
    }

    fn view_tab_context_menus(
        &self,
        model: &cosmic::widget::segmented_button::SingleSelectModel,
    ) -> Option<Vec<menu::Tree<Message>>> {
        let key_binds = std::collections::HashMap::new();
        let mut children = Vec::new();

        for entity in model.iter() {
            let entity_tab = model.data::<Tab>(entity).cloned();

            match entity_tab {
                Some(Tab::Room(rid)) => {
                    children.push(self.room_menu_items(&rid));
                }
                Some(Tab::Thread { .. }) | Some(Tab::Search { .. }) => {
                    let mut items = Vec::new();
                    items.push(menu::Item::Button(
                        fl!("close-tab"),
                        Some(cosmic::widget::icon::Handle::from(Named::new(
                            "window-close-symbolic",
                        ))),
                        MenuAct::CloseRoom,
                    ));
                    children.push(items);
                }
                None => {
                    children.push(Vec::new());
                }
            }
        }

        Some(menu::nav_context(&key_binds, children))
    }

    fn call_menu_item(&self, room_id: &std::sync::Arc<str>) -> menu::Item<MenuAct, String> {
        let is_in_call = self.user_id.as_ref().is_some_and(|uid| {
            self.call_participants
                .get(room_id)
                .is_some_and(|p| p.iter().any(|participant| participant.as_str() == uid))
        });

        if is_in_call {
            menu::Item::Button(
                fl!("call-leave"),
                Some(cosmic::widget::icon::Handle::from(Named::new("call-stop"))),
                MenuAct::LeaveCall,
            )
        } else {
            menu::Item::Button(
                fl!("call-join"),
                Some(cosmic::widget::icon::Handle::from(Named::new("camera-web"))),
                MenuAct::JoinCall,
            )
        }
    }

    fn panel_toggle_menu_items(
        &self,
        room_id: &std::sync::Arc<str>,
    ) -> Vec<menu::Item<MenuAct, String>> {
        let pinned_count = self.panels.pinned_events.len();
        let pinned_label = if pinned_count > 0 && self.selected_room.as_ref() == Some(room_id) {
            format!("{} ({pinned_count})", fl!("pinned-messages"))
        } else {
            fl!("pinned-messages")
        };

        let active_threads_count = self.panels.active_threads.len();
        let active_threads_label =
            if active_threads_count > 0 && self.selected_room.as_ref() == Some(room_id) {
                format!("{} ({active_threads_count})", fl!("active-threads"))
            } else {
                fl!("active-threads")
            };

        vec![
            menu::Item::Button(
                pinned_label,
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "pin-symbolic",
                ))),
                MenuAct::TogglePinnedPanel,
            ),
            menu::Item::Button(
                active_threads_label,
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "chat-symbolic",
                ))),
                MenuAct::ToggleActiveThreadsPanel,
            ),
            menu::Item::Button(
                fl!("room-members"),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "system-users-symbolic",
                ))),
                MenuAct::ToggleMembersPanel,
            ),
        ]
    }

    fn room_action_menu_items() -> Vec<menu::Item<MenuAct, String>> {
        vec![
            menu::Item::Button(
                TOOLTIP_COPY_ROOM_LINK.as_str().to_string(),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "link-symbolic",
                ))),
                MenuAct::CopyRoomLink,
            ),
            menu::Item::Button(
                fl!("room-settings"),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "emblem-system",
                ))),
                MenuAct::RoomSettings,
            ),
            menu::Item::Button(
                fl!("manage-members"),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "avatar-default-symbolic",
                ))),
                MenuAct::ManageRoomMembers,
            ),
            menu::Item::Button(
                fl!("invite"),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "contact-new-symbolic",
                ))),
                MenuAct::RoomInvite,
            ),
            menu::Item::Button(
                fl!("close-tab"),
                Some(cosmic::widget::icon::Handle::from(Named::new(
                    "window-close-symbolic",
                ))),
                MenuAct::CloseRoom,
            ),
        ]
    }

    fn room_menu_items(&self, room_id: &std::sync::Arc<str>) -> Vec<menu::Item<MenuAct, String>> {
        let mut items = Vec::new();
        items.push(self.call_menu_item(room_id));
        items.extend(self.panel_toggle_menu_items(room_id));
        items.extend(Self::room_action_menu_items());
        items
    }

    fn view_room_actions_menu(&self, room_id: &std::sync::Arc<str>) -> Element<'_, Message> {
        let key_binds = std::collections::HashMap::new();
        let menu_btn = button::icon(Named::new("view-more-symbolic"));
        let menu_tooltip = tooltip_button_at(menu_btn, fl!("room-actions"), Position::Bottom);
        let items = self.room_menu_items(room_id);
        let menu_tree = menu::Tree::with_children(
            RcElementWrapper::new(menu_tooltip),
            menu::items(&key_binds, items),
        );
        menu::bar(vec![menu_tree])
            .item_height(menu::ItemHeight::Dynamic(40))
            .item_width(menu::ItemWidth::Uniform(200))
            .spacing(4.0)
            .into()
    }
}
