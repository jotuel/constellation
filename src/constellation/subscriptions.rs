use super::{Constellation, Message};
use crate::matrix;
use crate::utils::ipc;

use cosmic::iced::Subscription;
use matrix_sdk_ui::sync_service::State as SyncServiceState;
use std::sync::Arc;
use url::Url;

#[derive(Clone, Debug)]
pub(in crate::constellation) struct MatrixEngineWrapper(matrix::MatrixEngine);

impl std::hash::Hash for MatrixEngineWrapper {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        "matrix-sync".hash(state);
    }
}

impl PartialEq for MatrixEngineWrapper {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl Eq for MatrixEngineWrapper {}

impl Constellation {
    pub(in crate::constellation) fn ipc_subscription(&self) -> Subscription<Message> {
        Subscription::run_with((), |_| {
            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            tokio::spawn(async move {
                match ipc::start_server(tx).await {
                    Ok(_conn) => {
                        tracing::info!("IPC server started and waiting");
                    }
                    Err(e) => {
                        tracing::error!("Failed to start IPC server: {}", e);
                        return;
                    }
                }
                std::future::pending::<()>().await;
            });
            cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                // Each received URI is classified at the consumer side: OIDC
                // login callbacks keep their existing path; everything else
                // (Matrix permalinks, app-wrapped links) routes through the
                // open-link flow.
                rx.recv().await.map(|uri| {
                    let msg = classify_ipc_uri(&uri);
                    (msg, rx)
                })
            })
        })
    }

    pub(in crate::constellation) fn sync_subscription(
        &self,
        matrix: &matrix::MatrixEngine,
        session_generation: u64,
    ) -> Subscription<Message> {
        Subscription::run_with(
            (MatrixEngineWrapper(matrix.clone()), session_generation),
            |(wrapper, _session_generation)| {
                let engine = wrapper.0.clone();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

                let tx_status = tx.clone();
                let engine_status = engine.clone();
                tokio::spawn(async move {
                    let mut unsupported_rx = engine_status.subscribe_sliding_sync_unsupported();
                    let sync_service = tokio::select! {
                        _ = tx_status.closed() => return,
                        s = engine_status.wait_for_sync_service() => s,
                    };

                    if *unsupported_rx.borrow_and_update() {
                        let _ = tx_status.send(Message::Matrix(
                            matrix::MatrixEvent::SyncStatusChanged(
                                matrix::SyncStatus::MissingSlidingSyncSupport,
                            ),
                        ));
                    }

                    let mut status_stream = sync_service.state();
                    loop {
                        tokio::select! {
                            _ = tx_status.closed() => break,
                            status = status_stream.next() => {
                                let Some(status) = status else { break; };
                                if *unsupported_rx.borrow() {
                                    continue;
                                }
                                let sync_status = match status {
                                    SyncServiceState::Idle => matrix::SyncStatus::Connected,
                                    SyncServiceState::Running => matrix::SyncStatus::Syncing,
                                    SyncServiceState::Terminated => matrix::SyncStatus::Disconnected,
                                    SyncServiceState::Offline => matrix::SyncStatus::Disconnected,
                                    SyncServiceState::Error(_) => {
                                        matrix::SyncStatus::Error("Sync error encountered. This may be due to missing server support for Sliding Sync (MSC4186) or network issues.".to_string())
                                    }
                                };
                                if tx_status.send(Message::Matrix(
                                    matrix::MatrixEvent::SyncStatusChanged(sync_status),
                                )).is_err() {
                                    break;
                                }
                            }
                            changed = unsupported_rx.changed() => {
                                match changed {
                                    Ok(()) => {
                                        if *unsupported_rx.borrow_and_update()
                                            && tx_status.send(Message::Matrix(
                                                matrix::MatrixEvent::SyncStatusChanged(
                                                    matrix::SyncStatus::MissingSlidingSyncSupport,
                                                ),
                                            )).is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Err(_) => break,
                                }
                            }
                        }
                    }
                });

                let tx_indicator = tx.clone();
                let engine_indicator = engine.clone();
                tokio::spawn(async move {
                    let room_list_service = tokio::select! {
                        _ = tx_indicator.closed() => return,
                        r = engine_indicator.wait_for_room_list_service() => r,
                    };

                    let mut indicator_stream = Box::pin(room_list_service.sync_indicator(
                        std::time::Duration::from_millis(500),
                        std::time::Duration::from_millis(500),
                    ));
                    use cosmic::iced::futures::StreamExt;
                    loop {
                        tokio::select! {
                            _ = tx_indicator.closed() => break,
                            indicator = indicator_stream.next() => {
                                let Some(indicator) = indicator else { break; };
                                let show = indicator == matrix_sdk_ui::room_list_service::SyncIndicator::Show;
                                if tx_indicator.send(Message::Matrix(
                                    matrix::MatrixEvent::SyncIndicatorChanged(show),
                                )).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });

                let tx_ignored = tx.clone();
                let engine_ignored = engine.clone();
                tokio::spawn(async move {
                    let client = engine_ignored.client().await;
                    client.add_event_handler(
                    move |ev: matrix_sdk::ruma::events::ignored_user_list::IgnoredUserListEvent| {
                        let tx = tx_ignored.clone();
                        async move {
                            let users = ev.content.ignored_users.keys().cloned().collect();
                            let _ = tx.send(Message::Matrix(
                                matrix::MatrixEvent::IgnoredUsersChanged(users),
                            ));
                        }
                    },
                );
                });

                let tx_calls = tx.clone();
                let engine_calls = engine.clone();
                tokio::spawn(async move {
                    let client = engine_calls.client().await;
                    client.add_event_handler(
                        move |_ev: matrix_sdk::ruma::events::SyncStateEvent<
                            matrix_sdk::ruma::events::call::member::CallMemberEventContent,
                        >,
                              room: matrix_sdk::Room| {
                            let tx = tx_calls.clone();
                            let engine = engine_calls.clone();
                            async move {
                                let room_id = room.room_id().to_string();
                                let participants = engine.get_call_participants(&room_id).await;
                                let _ = tx.send(Message::Matrix(
                                    matrix::MatrixEvent::CallParticipantsChanged {
                                        room_id,
                                        participants,
                                    },
                                ));
                            }
                        },
                    );
                });
                let tx_verification = tx.clone();
                let engine_verification = engine.clone();
                tokio::spawn(async move {
                    let client = engine_verification.client().await;
                    let tx_to_device = tx_verification.clone();
                    client.add_event_handler(
                    move |ev: matrix_sdk::ruma::events::key::verification::request::ToDeviceKeyVerificationRequestEvent,
                          client: matrix_sdk::Client| {
                        let tx = tx_to_device.clone();
                        async move {
                            let sender = ev.sender.clone();
                            let flow_id = ev.content.transaction_id.to_string();
                            let mut req = client
                                .encryption()
                                .get_verification_request(&sender, &flow_id)
                                .await;
                            if req.is_none() {
                                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                                req = client
                                    .encryption()
                                    .get_verification_request(&sender, &flow_id)
                                    .await;
                            }
                            if let Some(req) = req {
                                let _ = tx.send(Message::Matrix(
                                    matrix::MatrixEvent::VerificationRequested(req),
                                ));
                            }
                        }
                    },
                );

                    let tx_room = tx_verification.clone();
                    client.add_event_handler(
                    move |ev: matrix_sdk::ruma::events::room::message::SyncRoomMessageEvent,
                          room: matrix_sdk::Room| {
                        let tx = tx_room.clone();
                        async move {
                            if let matrix_sdk::ruma::events::room::message::SyncRoomMessageEvent::Original(msg) = ev
                                && let matrix_sdk::ruma::events::room::message::MessageType::VerificationRequest(_) = &msg.content.msgtype
                            {
                                let sender = msg.sender.clone();
                                let flow_id = msg.event_id.to_string();
                                let client = room.client();
                                let mut req = client
                                    .encryption()
                                    .get_verification_request(&sender, &flow_id)
                                    .await;
                                if req.is_none() {
                                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                                    req = client
                                        .encryption()
                                        .get_verification_request(&sender, &flow_id)
                                        .await;
                                }
                                if let Some(req) = req {
                                    let _ = tx.send(Message::Matrix(
                                        matrix::MatrixEvent::VerificationRequested(req),
                                    ));
                                }
                            }
                        }
                    },
                );
                });
                let tx_verify_session = tx.clone();
                let engine_verify_session = engine.clone();
                tokio::spawn(async move {
                    let client = engine_verify_session.client().await;
                    for attempt in 0..4 {
                        tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt + 1)))
                            .await;
                        if let Ok(Some(own_device)) = client.encryption().get_own_device().await {
                            if own_device.is_cross_signed_by_owner() {
                                break;
                            }
                            if let Ok(true) =
                                client.encryption().has_devices_to_verify_against().await
                            {
                                let mut target_device_id = None;
                                if let Some(user_id) = client.user_id()
                                    && let Ok(user_devices) =
                                        client.encryption().get_user_devices(user_id).await
                                {
                                    for dev in user_devices.devices() {
                                        if dev.device_id() != own_device.device_id()
                                            && dev.is_verified()
                                        {
                                            target_device_id = Some(std::sync::Arc::from(
                                                dev.device_id().as_str(),
                                            ));
                                            break;
                                        }
                                    }
                                }
                                let _ = tx_verify_session
                                    .send(Message::SessionVerificationNeeded(target_device_id));
                                break;
                            }
                        }
                    }
                });

                let tx_identities = tx.clone();
                let engine_identities = engine.clone();
                tokio::spawn(async move {
                    let client = engine_identities.client().await;
                    if let Ok(mut stream) = client.encryption().user_identities_stream().await {
                        use cosmic::iced::futures::StreamExt;
                        loop {
                            tokio::select! {
                                _ = tx_identities.closed() => break,
                                updates = stream.next() => {
                                    let Some(updates) = updates else { break; };
                                    for (user_id, identity) in updates.changed.into_iter().chain(updates.new) {
                                        if identity.has_verification_violation() {
                                            tracing::warn!(
                                                "Identity verification violation detected for user: {user_id}"
                                            );
                                            if tx_identities.send(Message::IdentityViolationDetected(user_id)).is_err() {
                                                return;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                });

                let tx_hierarchy = tx.clone();
                let engine_hierarchy = engine.clone();
                tokio::spawn(async move {
                    let client = engine_hierarchy.client().await;
                    let tx_child = tx_hierarchy.clone();
                    client.add_event_handler(
                        move |_ev: matrix_sdk::ruma::events::SyncStateEvent<
                            matrix_sdk::ruma::events::space::child::SpaceChildEventContent,
                        >,
                              _room: matrix_sdk::Room| {
                            let tx = tx_child.clone();
                            async move {
                                let _ = tx.send(Message::Matrix(
                                    matrix::MatrixEvent::SpaceHierarchyChanged,
                                ));
                            }
                        },
                    );
                    let tx_parent = tx_hierarchy.clone();
                    client.add_event_handler(
                        move |_ev: matrix_sdk::ruma::events::SyncStateEvent<
                            matrix_sdk::ruma::events::space::parent::SpaceParentEventContent,
                        >,
                              _room: matrix_sdk::Room| {
                            let tx = tx_parent.clone();
                            async move {
                                let _ = tx.send(Message::Matrix(
                                    matrix::MatrixEvent::SpaceHierarchyChanged,
                                ));
                            }
                        },
                    );
                });

                let tx_rooms = tx.clone();
                let engine_rooms = engine.clone();
                tokio::spawn(async move {
                    let room_list_service = tokio::select! {
                        _ = tx_rooms.closed() => return,
                        r = engine_rooms.wait_for_room_list_service() => r,
                    };
                    let rooms = match room_list_service.all_rooms().await {
                        Ok(rooms) => rooms,
                        Err(_) => return,
                    };
                    let (stream, controller) = rooms.entries_with_dynamic_adapters(20);
                    let controller = Arc::new(controller);
                    engine_rooms
                        .set_room_list_controller(controller.clone())
                        .await;

                    use matrix_sdk_ui::room_list_service::filters;
                    controller.set_filter(Box::new(filters::new_filter_all(vec![])));

                    use cosmic::iced::futures::StreamExt;
                    let mut stream = Box::pin(stream);
                    loop {
                        let diffs = tokio::select! {
                            _ = tx_rooms.closed() => break,
                            next = stream.next() => match next {
                                Some(d) => d,
                                None => break,
                            },
                        };
                        for diff in diffs {
                            let room_diff = match diff {
                                eyeball_im::VectorDiff::Insert { index, value } => {
                                    engine_rooms.fetch_room_data(&value).await.ok().map(|data| {
                                        eyeball_im::VectorDiff::Insert { index, value: data }
                                    })
                                }
                                eyeball_im::VectorDiff::Remove { index } => {
                                    Some(eyeball_im::VectorDiff::Remove { index })
                                }
                                eyeball_im::VectorDiff::Set { index, value } => {
                                    engine_rooms.fetch_room_data(&value).await.ok().map(|data| {
                                        eyeball_im::VectorDiff::Set { index, value: data }
                                    })
                                }
                                eyeball_im::VectorDiff::Reset { values } => {
                                    use cosmic::iced::futures::StreamExt;
                                    let futures = values.into_iter().map(|item| {
                                        let engine = engine_rooms.clone();
                                        let room = item.into_inner();
                                        async move { engine.fetch_room_data(&room).await.ok() }
                                    });
                                    let new_values: Vec<_> =
                                        cosmic::iced::futures::stream::iter(futures)
                                            .buffered(20)
                                            .collect::<Vec<_>>()
                                            .await
                                            .into_iter()
                                            .flatten()
                                            .collect();
                                    Some(eyeball_im::VectorDiff::Reset {
                                        values: new_values.into(),
                                    })
                                }
                                eyeball_im::VectorDiff::Append { values } => {
                                    use cosmic::iced::futures::StreamExt;
                                    let futures = values.into_iter().map(|item| {
                                        let engine = engine_rooms.clone();
                                        let room = item.into_inner();
                                        async move { engine.fetch_room_data(&room).await.ok() }
                                    });
                                    let new_values: Vec<_> =
                                        cosmic::iced::futures::stream::iter(futures)
                                            .buffered(20)
                                            .collect::<Vec<_>>()
                                            .await
                                            .into_iter()
                                            .flatten()
                                            .collect();
                                    Some(eyeball_im::VectorDiff::Append {
                                        values: new_values.into(),
                                    })
                                }
                                eyeball_im::VectorDiff::Truncate { length } => {
                                    Some(eyeball_im::VectorDiff::Truncate { length })
                                }
                                eyeball_im::VectorDiff::PushBack { value } => {
                                    engine_rooms.fetch_room_data(&value).await.ok().map(|data| {
                                        eyeball_im::VectorDiff::PushBack { value: data }
                                    })
                                }
                                eyeball_im::VectorDiff::PushFront { value } => {
                                    engine_rooms.fetch_room_data(&value).await.ok().map(|data| {
                                        eyeball_im::VectorDiff::PushFront { value: data }
                                    })
                                }
                                eyeball_im::VectorDiff::PopBack => {
                                    Some(eyeball_im::VectorDiff::PopBack)
                                }
                                eyeball_im::VectorDiff::PopFront => {
                                    Some(eyeball_im::VectorDiff::PopFront)
                                }
                                eyeball_im::VectorDiff::Clear => {
                                    Some(eyeball_im::VectorDiff::Clear)
                                }
                            };

                            if let Some(diff) = room_diff
                                && tx_rooms
                                    .send(Message::Matrix(matrix::MatrixEvent::RoomDiff(Box::new(
                                        diff,
                                    ))))
                                    .is_err()
                            {
                                return;
                            }
                        }
                    }
                });

                cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
        )
    }

    pub(in crate::constellation) fn timeline_subscription(
        &self,
        matrix: &matrix::MatrixEngine,
        room_id: Arc<str>,
    ) -> Subscription<Message> {
        Subscription::run_with(
            (MatrixEngineWrapper(matrix.clone()), room_id.clone()),
            |(wrapper, room_id)| {
                let engine = wrapper.0.clone();
                let room_id = room_id.clone();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

                tokio::spawn(async move {
                    let timeline = match engine.timeline(&room_id).await {
                        Ok(t) => t,
                        Err(_) => return,
                    };

                    let (items, mut stream) = timeline.subscribe().await;
                    let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineReset));

                    for (index, item) in items.into_iter().enumerate() {
                        let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineDiff(
                            eyeball_im::VectorDiff::Insert { index, value: item },
                        )));
                    }
                    let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineInitFinished));

                    use cosmic::iced::futures::StreamExt;
                    while let Some(diff) = stream.next().await {
                        for d in diff {
                            let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineDiff(d)));
                        }
                    }
                });

                cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
        )
    }

    pub(in crate::constellation) fn threaded_timeline_subscription(
        &self,
        matrix: &matrix::MatrixEngine,
        room_id: Arc<str>,
        root_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Subscription<Message> {
        Subscription::run_with(
            (
                MatrixEngineWrapper(matrix.clone()),
                room_id.clone(),
                root_id.clone(),
            ),
            |(wrapper, room_id, root_id)| {
                let engine = wrapper.0.clone();
                let room_id = room_id.clone();
                let root_id = root_id.clone();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

                tokio::spawn(async move {
                    let timeline = match engine.threaded_timeline(&room_id, &root_id).await {
                        Ok(t) => t,
                        Err(_) => return,
                    };

                    let (items, mut stream) = timeline.subscribe().await;
                    let _ = tx.send(Message::MatrixThreadReset(root_id.clone()));

                    for (index, item) in items.into_iter().enumerate() {
                        let _ = tx.send(Message::MatrixThreadDiff(
                            root_id.clone(),
                            eyeball_im::VectorDiff::Insert { index, value: item },
                        ));
                    }
                    let _ = tx.send(Message::MatrixThreadInitFinished(root_id.clone()));

                    use cosmic::iced::futures::StreamExt;
                    while let Some(diff) = stream.next().await {
                        for d in diff {
                            let _ = tx.send(Message::MatrixThreadDiff(root_id.clone(), d));
                        }
                    }
                });

                cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
        )
    }
    pub(in crate::constellation) fn thread_info_subscription(
        &self,
        matrix: &matrix::MatrixEngine,
        room_id: Arc<str>,
        root_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Subscription<Message> {
        Subscription::run_with(
            (
                MatrixEngineWrapper(matrix.clone()),
                room_id.clone(),
                root_id.clone(),
                "thread_info",
            ),
            |(wrapper, room_id, root_id, _tag)| {
                let engine = wrapper.0.clone();
                let room_id = room_id.clone();
                let root_id = root_id.clone();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

                tokio::spawn(async move {
                    // Send initial unread state immediately
                    if let Ok(unread) = engine.thread_unread_counts(&room_id, &root_id).await {
                        let _ = tx.send(Message::ThreadInfoUpdated {
                            room_id: room_id.clone(),
                            root_id: root_id.clone(),
                            unread,
                        });
                    }

                    let mut subscriber = match engine
                        .subscribe_to_thread_info(&room_id, &root_id)
                        .await
                    {
                        Ok(s) => s,
                        Err(e) => {
                            tracing::warn!("Failed to subscribe to thread info for {root_id}: {e}");
                            return;
                        }
                    };

                    while let Some(info) = subscriber.next().await {
                        let unread = matrix::ThreadUnread {
                            num_unread_messages: info.read_receipts.num_unread,
                            num_unread_notifications: info.read_receipts.num_notifications,
                            num_unread_mentions: info.read_receipts.num_mentions,
                        };
                        if tx
                            .send(Message::ThreadInfoUpdated {
                                room_id: room_id.clone(),
                                root_id: root_id.clone(),
                                unread,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                });

                cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
        )
    }

    /// Subscription for an event-focused (permalink context) timeline.
    ///
    /// This feeds the same `MatrixEvent::TimelineReset` / `TimelineDiff` /
    /// `TimelineInitFinished` stream the live timeline uses, so the existing
    /// render and scroll path works unchanged while the room is being viewed
    /// through the event-focused timeline. Keyed on `(room, target event)` so
    /// iced recreates the subscription when the focus changes.
    pub(in crate::constellation) fn event_timeline_subscription(
        &self,
        matrix: &matrix::MatrixEngine,
        room_id: Arc<str>,
        target_event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Subscription<Message> {
        Subscription::run_with(
            (
                MatrixEngineWrapper(matrix.clone()),
                room_id.clone(),
                target_event_id.clone(),
            ),
            |(wrapper, room_id, target_event_id)| {
                let engine = wrapper.0.clone();
                let room_id = room_id.clone();
                let target_event_id = target_event_id.clone();
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();

                tokio::spawn(async move {
                    let timeline = match engine.event_timeline(&room_id, target_event_id).await {
                        Ok(t) => t,
                        Err(_) => return,
                    };

                    let (items, mut stream) = timeline.subscribe().await;
                    let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineReset));

                    for (index, item) in items.into_iter().enumerate() {
                        let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineDiff(
                            eyeball_im::VectorDiff::Insert { index, value: item },
                        )));
                    }
                    let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineInitFinished));

                    use cosmic::iced::futures::StreamExt;
                    while let Some(diff) = stream.next().await {
                        for d in diff {
                            let _ = tx.send(Message::Matrix(matrix::MatrixEvent::TimelineDiff(d)));
                        }
                    }
                });

                cosmic::iced::futures::stream::unfold(rx, |mut rx| async move {
                    rx.recv().await.map(|msg| (msg, rx))
                })
            },
        )
    }
}

#[cfg(test)]
pub(in crate::constellation) async fn get_room_data(
    engine: &matrix::MatrixEngine,
    room_id: &matrix_sdk::ruma::RoomId,
) -> Option<matrix::RoomData> {
    let client = engine.client().await;
    let room = client.get_room(room_id)?;

    engine.fetch_room_data(&room).await.ok()
}

/// Classify an IPC URI into the right `Message`.
///
/// OIDC login completions (`fi.joonastuomi.constellation:/callback…`) keep
/// their existing `OidcCallback` path; everything else routes through the
/// open-link flow as a raw string for `permalink::parse` to handle.
///
/// MAS uses the single-slash `:/callback` form (see `OIDC_CALLBACK_URL`), but
/// we also accept the legacy `://callback` form so old browser tabs / bookmarks
/// still complete a login.
pub(in crate::constellation) fn classify_ipc_uri(uri: &str) -> Message {
    const OIDC_CALLBACK_PREFIX: &str = "fi.joonastuomi.constellation:/callback";
    const OIDC_CALLBACK_PREFIX_LEGACY: &str = "fi.joonastuomi.constellation://callback";
    if (uri.starts_with(OIDC_CALLBACK_PREFIX) || uri.starts_with(OIDC_CALLBACK_PREFIX_LEGACY))
        && let Ok(url) = Url::parse(uri)
    {
        Message::OidcCallback(url)
    } else {
        Message::OpenMatrixLink(uri.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::classify_ipc_uri;
    use crate::Message;

    #[test]
    fn classify_oidc_callback() {
        let uri = "fi.joonastuomi.constellation:/callback?code=abc&state=def";
        assert!(matches!(classify_ipc_uri(uri), Message::OidcCallback(_)));
    }

    #[test]
    fn classify_oidc_callback_legacy_double_slash() {
        // The legacy `://callback` form (used before MAS required single-slash)
        // must still be recognized so old browser tabs complete a login.
        let uri = "fi.joonastuomi.constellation://callback?code=abc&state=def";
        assert!(matches!(classify_ipc_uri(uri), Message::OidcCallback(_)));
    }

    #[test]
    fn classify_matrix_to_permalink() {
        let uri = "https://matrix.to/#/!room:example.org/$event:example.org";
        assert!(matches!(
            classify_ipc_uri(uri),
            Message::OpenMatrixLink(s) if s == uri
        ));
    }

    #[test]
    fn classify_app_scheme_non_callback() {
        // Our own scheme but NOT a callback (e.g. app-wrapped permalink) must
        // route through OpenMatrixLink, not OidcCallback.
        let uri = "fi.joonastuomi.constellation://open?url=https%3A%2F%2Fmatrix.to";
        assert!(matches!(
            classify_ipc_uri(uri),
            Message::OpenMatrixLink(s) if s == uri
        ));
    }

    #[test]
    fn classify_malformed_oidc_prefix() {
        // Starts with the callback prefix but isn't a valid URL — fall back to
        // OpenMatrixLink rather than dropping it. The legacy `://` form is used
        // here because the single-slash `:/` form is extremely lenient (spaces
        // in the path are percent-encoded); with `://` the space is an invalid
        // host character, so `Url::parse` rejects it.
        let uri = "fi.joonastuomi.constellation://callback [not a url]";
        assert!(matches!(classify_ipc_uri(uri), Message::OpenMatrixLink(_)));
    }

    // --- Property-based tests ---

    #[hegel::test]
    fn prop_classify_ipc_uri_partitioning(tc: hegel::TestCase) {
        let uri: String = tc.draw(hegel::generators::text());
        let result = classify_ipc_uri(&uri);
        match result {
            Message::OidcCallback(url) => {
                let s = url.as_str();
                assert!(
                    s.starts_with("fi.joonastuomi.constellation:/callback")
                        || s.starts_with("fi.joonastuomi.constellation://callback"),
                    "OidcCallback URL must start with callback prefix: {s}"
                );
            }
            Message::OpenMatrixLink(s) => {
                assert_eq!(s, uri, "OpenMatrixLink must preserve input verbatim");
            }
            other => panic!("unexpected message variant from classify_ipc_uri: {other:?}"),
        }
    }
}
