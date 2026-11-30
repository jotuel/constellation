use super::*;

impl MatrixEngine {
    pub async fn client(&self) -> Client {
        self.inner.read().await.client.clone()
    }

    pub async fn sync_service(&self) -> Option<Arc<SyncService>> {
        self.inner.read().await.sync_service.clone()
    }

    pub async fn room_list_service(&self) -> Option<Arc<RoomListService>> {
        self.inner.read().await.room_list_service.clone()
    }

    /// Await the sync service, blocking on `services_ready` instead of
    /// polling. Re-checks under the read lock each time it is woken.
    pub async fn wait_for_sync_service(&self) -> Arc<SyncService> {
        loop {
            let notified = self.services_ready.notified();
            if let Some(s) = self.inner.read().await.sync_service.clone() {
                return s;
            }
            notified.await;
        }
    }

    /// Await the room list service. See [`Self::wait_for_sync_service`].
    pub async fn wait_for_room_list_service(&self) -> Arc<RoomListService> {
        loop {
            let notified = self.services_ready.notified();
            if let Some(s) = self.inner.read().await.room_list_service.clone() {
                return s;
            }
            notified.await;
        }
    }

    /// Wake tasks parked in `wait_for_*`. Call after installing the
    /// sync/room-list services.
    pub fn notify_services_ready(&self) {
        self.services_ready.notify_waiters();
    }

    pub async fn set_room_list_controller(
        &self,
        controller: Arc<RoomListDynamicEntriesController>,
    ) {
        let mut inner = self.inner.write().await;
        inner.room_list_controller = Some(controller);
    }

    pub async fn update_room_list_filter(&self, selected_space: Option<OwnedRoomId>) -> Result<()> {
        let inner = self.inner.read().await;
        if let Some(controller) = &inner.room_list_controller {
            use matrix_sdk_ui::room_list_service::filters;

            let filter: Box<dyn matrix_sdk_ui::room_list_service::filters::Filter + Send + Sync> =
                if let Some(space_id) = selected_space {
                    let hierarchy = inner.space_hierarchy.clone();
                    let space_id_clone = space_id.clone();
                    // Custom filter that checks if the room is in the selected space OR is a space itself
                    // This ensures the SpaceSwitcher always has access to all spaces.
                    Box::new(filters::new_filter_any(vec![Box::new(
                        move |item: &matrix_sdk_ui::room_list_service::RoomListItem| {
                            hierarchy.is_in_space(item.room_id(), &space_id_clone)
                                || hierarchy.is_known_space(item.room_id())
                        },
                    )]))
                } else {
                    // No space selected, show all rooms
                    Box::new(filters::new_filter_all(vec![]))
                };

            controller.set_filter(filter);
        }
        Ok(())
    }

    fn strip_reply_quote(body: &str) -> &str {
        let mut actual_line = None;
        let mut in_quote = false;
        for line in body.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('>') {
                in_quote = true;
                continue;
            }
            if in_quote && trimmed.is_empty() {
                continue;
            }
            actual_line = Some(line);
            break;
        }

        if let Some(line) = actual_line {
            line.trim()
        } else {
            body.split('\n').next().unwrap_or("").trim()
        }
    }

    #[allow(clippy::collapsible_if)]
    async fn fetch_avatar_url(room: &matrix_sdk::Room) -> Option<String> {
        let mut avatar_url = room.avatar_url().map(|u| u.to_string());
        if room.joined_members_count() == 2 || room.active_members_count() == 2 {
            let client = room.client();
            if let Some(my_user_id) = client.user_id() {
                if let Ok(members) = room
                    .members_no_sync(matrix_sdk::RoomMemberships::ACTIVE)
                    .await
                {
                    let other_member = members.iter().find(|m| m.user_id() != my_user_id);
                    if let Some(other_member) = other_member {
                        if let Some(other_avatar) = other_member.avatar_url() {
                            avatar_url = Some(other_avatar.to_string());
                        }
                    }
                }
            }
        }
        avatar_url
    }

    async fn fetch_last_message(room: &matrix_sdk::Room) -> Option<String> {
        match room.latest_event().await {
            LatestEventValue::Remote {
                content: TimelineItemContent::MsgLike(m),
                ..
            }
            | LatestEventValue::Local {
                content: TimelineItemContent::MsgLike(m),
                ..
            } => {
                if let MsgLikeKind::Message(msg_content) = &m.kind {
                    let cleaned = Self::strip_reply_quote(msg_content.body());
                    let mut msg = cleaned.to_string();
                    if msg.len() > 30 {
                        msg.truncate(26);
                        msg.push_str("...");
                    }
                    Some(msg)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn read_space_hierarchy_for_room(
        hierarchy: &SpaceHierarchy,
        room_id: &RoomId,
    ) -> (Option<String>, Option<String>, bool) {
        let parent_id = hierarchy
            .parents
            .get(room_id)
            .and_then(|parents| parents.iter().next());

        let (order, suggested) = parent_id
            .and_then(|p| hierarchy.children.get(p).and_then(|c| c.get(room_id)))
            .map(|d| (d.order.clone(), d.suggested))
            .unwrap_or((None, false));

        (parent_id.map(|id| id.to_string()), order, suggested)
    }

    async fn fetch_space_hierarchy_data(
        &self,
        room: &matrix_sdk::Room,
        is_space: bool,
    ) -> (Option<String>, Option<String>, bool) {
        let room_id = room.room_id();
        if is_space {
            let mut inner = self.inner.write().await;
            inner.space_hierarchy.add_space(room_id.to_owned());
            return Self::read_space_hierarchy_for_room(&inner.space_hierarchy, room_id);
        }

        let inner = self.inner.read().await;
        Self::read_space_hierarchy_for_room(&inner.space_hierarchy, room_id)
    }

    fn extract_allowed_spaces_from_join_rule(
        join_rule: &matrix_sdk::ruma::events::room::join_rules::JoinRule,
    ) -> Vec<matrix_sdk::ruma::OwnedRoomId> {
        match join_rule {
            matrix_sdk::ruma::events::room::join_rules::JoinRule::Restricted(r) => r
                .allow
                .iter()
                .filter_map(|a| match a {
                    matrix_sdk::ruma::events::room::join_rules::AllowRule::RoomMembership(m) => {
                        Some(m.room_id.clone())
                    }
                    _ => None,
                })
                .collect(),
            matrix_sdk::ruma::events::room::join_rules::JoinRule::KnockRestricted(r) => r
                .allow
                .iter()
                .filter_map(|a| match a {
                    matrix_sdk::ruma::events::room::join_rules::AllowRule::RoomMembership(m) => {
                        Some(m.room_id.clone())
                    }
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    pub async fn fetch_room_data(&self, room: &matrix_sdk::Room) -> Result<RoomData> {
        let id: std::sync::Arc<str> = room.room_id().as_str().into();
        let name = match room.name() {
            Some(n) => Some(n.to_string()),
            None => room.cached_display_name().map(|n| n.to_string()),
        };

        // Server-side notification counts miss plain unread messages (they
        // only track notification-triggering events), so prefer the
        // client-side read-receipt count and keep the server count as a
        // floor for rooms where receipts lag.
        let unread_count =
            room.num_unread_messages()
                .max(room.unread_notification_counts().notification_count) as u32;

        let room_type = room.room_type();
        let is_space = room_type == Some(RoomType::Space);

        // Read join rule directly from in-memory `RoomInfo` (zero SQLite I/O).
        let join_rule = room.join_rule();
        let allowed_spaces = join_rule
            .as_ref()
            .map(Self::extract_allowed_spaces_from_join_rule)
            .unwrap_or_default();

        // Run all independent async lookups in a single concurrent wave.
        let (avatar_url, last_message, (parent_space_id, order, suggested)) = tokio::join!(
            Self::fetch_avatar_url(room),
            Self::fetch_last_message(room),
            self.fetch_space_hierarchy_data(room, is_space),
        );

        let unread_count_str = if unread_count > 0 {
            Some(format!("({})", unread_count))
        } else {
            None
        };

        Ok(RoomData {
            id,
            name,
            last_message,
            unread_count,
            unread_count_str,
            avatar_url,
            room_type,
            is_space,
            parent_space_id,
            join_rule,
            allowed_spaces,
            order,
            suggested,
        })
    }

    pub(crate) fn supports_sliding_sync(
        supported: &matrix_sdk::ruma::api::SupportedVersions,
    ) -> bool {
        supported
            .features
            .contains(&matrix_sdk::ruma::api::FeatureFlag::from(
                "org.matrix.msc4186",
            ))
            || supported
                .versions
                .iter()
                .any(|v| *v >= matrix_sdk::ruma::api::MatrixVersion::V1_11)
    }

    async fn spawn_sync_service(&self) {
        let mut inner = self.inner.write().await;

        if let Some(handle) = inner.sync_handle.take() {
            if let Some(sync_service) = &inner.sync_service {
                let _ = sync_service.stop().await;
            }
            handle.abort();
        }

        if let Some(sync_service) = &inner.sync_service {
            let sync_service = sync_service.clone();
            let handle = tokio::spawn(async move {
                info!("Starting Matrix sync service...");
                sync_service.start().await;

                let mut state_stream = sync_service.state();
                while let Some(state) = state_stream.next().await {
                    match state {
                        matrix_sdk_ui::sync_service::State::Terminated
                        | matrix_sdk_ui::sync_service::State::Error(_) => {
                            error!("Matrix sync service stopped or failed. State: {:?}", state);
                            break;
                        }
                        _ => {}
                    }
                }
            });
            inner.sync_handle = Some(handle);
        }
    }

    /// Start sync after a fresh login/register. Uses `client.supported_versions()`
    /// so the SDK caches the server's versions and unstable features in the local
    /// SQLite state store for instant subsequent startups.
    pub async fn start_sync(&self) -> Result<(), SyncError> {
        let _ = self.sliding_sync_unsupported.send(false);
        let client = self.client().await;
        let supported = client.supported_versions().await?;
        if !Self::supports_sliding_sync(&supported) {
            return Err(SyncError::MissingSlidingSyncSupport);
        }

        self.spawn_sync_service().await;
        Ok(())
    }

    /// Start sync during session restoration without blocking startup on a
    /// network round-trip. Checks the SDK's locally cached `SupportedVersions`
    /// in SQLite first; on a cold cache, starts sync immediately and validates/
    /// populates the cache in a background task.
    pub async fn start_sync_restored(&self) -> Result<(), SyncError> {
        let _ = self.sliding_sync_unsupported.send(false);
        let client = self.client().await;

        match client.supported_versions_cached().await {
            Ok(Some(supported)) => {
                if !Self::supports_sliding_sync(&supported) {
                    return Err(SyncError::MissingSlidingSyncSupport);
                }
                self.spawn_sync_service().await;
                Ok(())
            }
            Ok(None) | Err(_) => {
                self.spawn_sync_service().await;
                let engine = self.clone();
                tokio::spawn(async move {
                    if let Ok(supported) = client.supported_versions().await
                        && !Self::supports_sliding_sync(&supported)
                    {
                        tracing::error!(
                            "Homeserver does not advertise Sliding Sync (MSC4186 / Matrix v1.11+)"
                        );
                        if let Some(sync_service) = engine.sync_service().await {
                            let _ = sync_service.stop().await;
                        }
                        let _ = engine.sliding_sync_unsupported.send(true);
                    }
                });
                Ok(())
            }
        }
    }

    pub async fn search_public_rooms(
        &self,
        query: String,
        limit: Option<u32>,
    ) -> Result<Vec<PublicRoom>> {
        let client = {
            let inner = self.inner.read().await;
            inner.client.clone()
        };

        let mut filter = matrix_sdk::ruma::directory::Filter::new();
        if !query.is_empty() {
            filter.generic_search_term = Some(query);
        }

        let mut request =
            matrix_sdk::ruma::api::client::directory::get_public_rooms_filtered::v3::Request::new();
        request.limit = limit.map(|l| l.into());
        request.filter = filter;

        let response = client.public_rooms_filtered(request).await?;

        let rooms = response
            .chunk
            .into_iter()
            .map(|chunk| {
                let is_space = chunk
                    .room_type
                    .as_ref()
                    .map(|t| t == &matrix_sdk::ruma::room::RoomType::Space)
                    .unwrap_or(false);
                PublicRoom {
                    id: chunk.room_id.to_string(),
                    name: chunk.name,
                    topic: chunk.topic,
                    canonical_alias: chunk.canonical_alias.map(|a| a.to_string()),
                    num_joined_members: u64::from(chunk.num_joined_members) as u32,
                    avatar_url: chunk.avatar_url.map(|u| u.to_string()),
                    is_space,
                }
            })
            .collect();

        Ok(rooms)
    }
}
