use crate::constellation::scroll;
use crate::matrix;
use crate::{Constellation, Message, TIMELINE_ID};
use cosmic::iced::widget::scrollable;
use cosmic::{Action, Application, Task};
use matrix_sdk::ruma::OwnedEventId;

impl Constellation {
    pub fn restore_scroll_task(&self) -> Task<Action<Message>> {
        let is_thread = self.active_thread_root.is_some();
        let is_at_bottom = if is_thread {
            self.thread_scroll.is_at_bottom
        } else {
            self.main_scroll.is_at_bottom
        };
        let offset = if is_thread {
            self.thread_scroll.last_offset
        } else {
            self.main_scroll.last_offset
        };
        let timeline_id = crate::timeline_id(is_thread);

        if is_at_bottom {
            scrollable::snap_to(timeline_id, scrollable::RelativeOffset::END.into())
        } else {
            scrollable::scroll_to(
                timeline_id,
                scrollable::AbsoluteOffset {
                    x: Some(0.0),
                    y: Some(offset),
                },
            )
        }
    }

    pub(crate) fn check_and_perform_initial_scroll(
        &mut self,
    ) -> Option<Task<Action<<Constellation as Application>::Message>>> {
        if self.needs_initial_scroll && !self.is_loading_more && self.main_scroll.is_initialized {
            self.needs_initial_scroll = false;
            if self.timeline_items.is_empty() {
                return None;
            }
            // Returning to a room we memorized a scroll anchor for overrides
            // default placement; the anchor is resolved once the freshly
            // built timeline has been measured.
            if self.active_event_focus.is_none() && self.pending_room_restore.is_some() {
                self.main_scroll.tracker.measure_pending = true;
                return Some(scroll::measure_timeline_task(false, self.scroll_generation));
            }
            return self.default_initial_scroll_task();
        }
        None
    }

    /// Default open placement: bottom for fresh joins / fully-read rooms,
    /// otherwise aligned near the first unread item.
    fn default_initial_scroll_task(
        &self,
    ) -> Option<Task<Action<<Constellation as Application>::Message>>> {
        let room_id = self.selected_room.as_ref()?;
        let unread_count = self.room_by_id(room_id).map_or(0, |room| room.unread_count);

        let offset = if self.is_first_time_joining || unread_count == 0 {
            scrollable::RelativeOffset::END
        } else {
            let total_items = self.timeline_items.len();
            let unread = unread_count as usize;
            if total_items == 0 {
                scrollable::RelativeOffset::END
            } else if unread >= total_items {
                scrollable::RelativeOffset::START
            } else {
                let ratio = (total_items - unread) as f32 / total_items as f32;
                scrollable::RelativeOffset { x: 0.0, y: ratio }
            }
        };

        Some(scrollable::snap_to(TIMELINE_ID.clone(), offset.into()))
    }

    pub(crate) fn handle_timeline_scrolled(
        &mut self,
        viewport: cosmic::iced::widget::scrollable::Viewport,
        is_thread: bool,
    ) -> Task<Action<Message>> {
        let current_offset = viewport.absolute_offset().y;
        let current_height = viewport.content_bounds().height;

        let is_initialized = if is_thread {
            self.thread_scroll.is_initialized
        } else {
            self.main_scroll.is_initialized
        };
        if !is_initialized {
            return Task::none();
        }

        // Track observed geometry so in-flight measurements can be judged
        // fresh or stale.
        scroll::tracker_mut(self, is_thread).note_observed(viewport.bounds().width, current_height);

        // While an explicit message jump is waiting for row measurement, record
        // observed dimensions and trigger measurement without arming bottom-snap
        // or back-pagination.
        if !is_thread && self.main_scroll.tracker.pending_jump.is_some() {
            self.main_scroll.last_content_height = current_height;
            self.main_scroll.last_viewport_width = viewport.bounds().width;
            self.main_scroll.last_viewport_height = viewport.bounds().height;
            self.main_scroll.is_at_bottom = false;
            if !self.main_scroll.tracker.measure_pending {
                self.main_scroll.tracker.measure_pending = true;
                return scroll::measure_timeline_task(false, self.scroll_generation);
            }
            return Task::none();
        }

        let prefix = if is_thread {
            "TimelineScrolled (thread)"
        } else {
            "TimelineScrolled"
        };
        let last_content_height = if is_thread {
            self.thread_scroll.last_content_height
        } else {
            self.main_scroll.last_content_height
        };
        let last_viewport_width = if is_thread {
            self.thread_scroll.last_viewport_width
        } else {
            self.main_scroll.last_viewport_width
        };
        let last_viewport_height = if is_thread {
            self.thread_scroll.last_viewport_height
        } else {
            self.main_scroll.last_viewport_height
        };
        let needs_layout_scroll_restoration = if is_thread {
            self.thread_scroll.needs_layout_restoration
        } else {
            self.main_scroll.needs_layout_restoration
        };
        let needs_scroll_adjustment = if is_thread {
            self.thread_scroll.needs_adjustment
        } else {
            self.main_scroll.needs_adjustment
        };

        tracing::info!(
            "{}: offset={}, content_height={}, viewport_w={}, viewport_h={}, last_h={}, last_w={}, last_vh={}",
            prefix,
            current_offset,
            current_height,
            viewport.bounds().width,
            viewport.bounds().height,
            last_content_height,
            last_viewport_width,
            last_viewport_height
        );

        let mut is_layout_resize = false;
        if (needs_layout_scroll_restoration
            || (last_content_height > 0.0 && current_height != last_content_height)
            || (last_viewport_width > 0.0 && viewport.bounds().width != last_viewport_width)
            || (last_viewport_height > 0.0 && viewport.bounds().height != last_viewport_height))
            && !needs_scroll_adjustment
        {
            is_layout_resize = true;
        }

        if is_thread {
            self.thread_scroll.needs_layout_restoration = false;
        } else {
            self.main_scroll.needs_layout_restoration = false;
        }
        let mut measure_tasks: Vec<Task<Action<Message>>> = Vec::new();

        let mut task = Task::none();
        let mut actual_offset = current_offset;

        let needs_adjustment = if is_thread {
            self.thread_scroll.needs_adjustment
        } else {
            self.main_scroll.needs_adjustment
        };

        if !is_thread && self.main_scroll.tracker.keep_jump_centered.is_some() {
            if !is_layout_resize
                && !needs_adjustment
                && (current_offset - self.main_scroll.last_offset).abs() > 2.0
            {
                // User scrolled manually: release jump lock so scrolling behaves normally.
                self.main_scroll.tracker.keep_jump_centered = None;
            } else if is_layout_resize && let Some(reanchor) = self.reanchor_active_jump() {
                self.main_scroll.last_content_height = current_height;
                self.main_scroll.last_viewport_width = viewport.bounds().width;
                self.main_scroll.last_viewport_height = viewport.bounds().height;
                return reanchor;
            }
        }

        if needs_adjustment && last_content_height > 0.0 && current_height > last_content_height {
            if is_thread {
                self.thread_scroll.needs_adjustment = false;
            } else {
                self.main_scroll.needs_adjustment = false;
            }
            let diff_height = current_height - last_content_height;
            // Rows prepended above shifted every cached anchor down by the
            // same delta; existing row heights are unchanged.
            scroll::tracker_mut(self, is_thread).shift(diff_height);
            actual_offset = current_offset + diff_height;
            let timeline_id = crate::timeline_id(is_thread);
            task = scrollable::scroll_to(
                timeline_id,
                scrollable::AbsoluteOffset {
                    x: Some(0.0),
                    y: Some(actual_offset),
                },
            );
        } else if is_layout_resize {
            let is_at_bottom = if is_thread {
                self.thread_scroll.is_at_bottom
            } else {
                self.main_scroll.is_at_bottom
            };
            if is_at_bottom {
                // Remounts destroy the scrollable's state, and any scroll
                // task issued now would run against the pre-rebuild tree and
                // be lost. Defer a plain END re-snap until the rebuilt
                // layout settles; no row geometry is needed for this.
                let tracker = scroll::tracker_mut(self, is_thread);
                if !tracker.end_snap_scheduled {
                    tracker.end_snap_scheduled = true;
                    tracker.end_snap_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(120));
                }
                let last_offset = if is_thread {
                    self.thread_scroll.last_offset
                } else {
                    self.main_scroll.last_offset
                };
                // Pixels are meaningless after a width change; decode an
                // anchor from the last measured geometry and resolve it once
                // the reflowed layout has been re-measured.
                let mut expect_initial = false;
                {
                    let tracker = scroll::tracker_mut(self, is_thread);
                    let plan = scroll::plan_reflow(
                        last_offset,
                        &tracker.children,
                        tracker.children_content_height,
                        current_height,
                    )
                    .or_else(|| {
                        // No usable snapshot (e.g. the pane was just
                        // re-selected and its bookkeeping reset). Fall back
                        // to a proportional restore against the last known
                        // total height.
                        if last_content_height > 0.0 && current_height > 0.0 && last_offset > 0.0 {
                            Some(scroll::PendingReflow::Ratio(
                                last_offset / last_content_height,
                            ))
                        } else {
                            None
                        }
                    });
                    if let Some(plan) = plan {
                        tracing::debug!(
                            "{} resize armed reflow restore",
                            if is_thread { "thread" } else { "main" }
                        );
                        tracker.reflow_attempts = 0;
                        tracker.pending_reflow = Some(plan);
                        if !tracker.delayed_scheduled {
                            tracker.delayed_scheduled = true;
                            tracker.measure_deadline = Some(
                                std::time::Instant::now() + std::time::Duration::from_millis(90),
                            );
                        }
                    } else if !is_thread && last_offset <= 0.0 && !self.timeline_items.is_empty() {
                        // Bookkeeping was freshly reset (room just opened) so
                        // there is nothing to preserve; after the remount,
                        // apply the default initial placement instead of
                        // staying parked at the top.
                        expect_initial = true;
                    }
                }
                if expect_initial {
                    self.needs_initial_scroll = true;
                    self.main_scroll.tracker.expect_relayout = true;
                    if !self.main_scroll.tracker.delayed_scheduled {
                        self.main_scroll.tracker.delayed_scheduled = true;
                        self.main_scroll.tracker.measure_deadline =
                            Some(std::time::Instant::now() + std::time::Duration::from_millis(90));
                    }
                }
            }
        }

        if is_layout_resize {
            tracing::info!("{} layout resize: target_offset={}", prefix, actual_offset);
        }

        let last_offset = if is_thread {
            self.thread_scroll.last_offset
        } else {
            self.main_scroll.last_offset
        };
        let should_load = !is_layout_resize && actual_offset < 100.0 && actual_offset < last_offset;
        let is_at_bottom = actual_offset + viewport.bounds().height >= current_height - 20.0;

        if !is_layout_resize {
            if is_thread {
                self.thread_scroll.last_offset = actual_offset;
                self.thread_scroll.last_content_height = current_height;
                self.thread_scroll.last_viewport_width = viewport.bounds().width;
                self.thread_scroll.last_viewport_height = viewport.bounds().height;
                self.thread_scroll.is_at_bottom = is_at_bottom;
            } else {
                self.main_scroll.last_offset = actual_offset;
                self.main_scroll.last_content_height = current_height;
                self.main_scroll.last_viewport_width = viewport.bounds().width;
                self.main_scroll.last_viewport_height = viewport.bounds().height;
                self.main_scroll.is_at_bottom = is_at_bottom;
                if self.selected_room.is_some() {
                    self.schedule_session_state_save();
                }
            }
            // Keep the measured row snapshot warm so anchors can be decoded
            // whenever a reflow hits.
            let mut request_measure = false;
            let tracker = scroll::tracker_mut(self, is_thread);
            if tracker.is_stale() && !tracker.measure_pending {
                tracker.measure_pending = true;
                request_measure = true;
            }
            if request_measure {
                measure_tasks.push(scroll::measure_timeline_task(
                    is_thread,
                    self.scroll_generation,
                ));
            }
        } else {
            if is_thread {
                self.thread_scroll.last_content_height = current_height;
                self.thread_scroll.last_viewport_width = viewport.bounds().width;
                self.thread_scroll.last_viewport_height = viewport.bounds().height;
            } else {
                self.main_scroll.last_content_height = current_height;
                self.main_scroll.last_viewport_width = viewport.bounds().width;
                self.main_scroll.last_viewport_height = viewport.bounds().height;
            }
        }

        if should_load {
            measure_tasks.push(self.handle_load_more(is_thread));
        }

        measure_tasks.push(task);
        if measure_tasks.len() == 1 {
            Task::none()
        } else {
            Task::batch(measure_tasks)
        }
    }

    /// Apply a measured row snapshot from the live widget tree: resolve a
    /// pending reflow restore or a room-switch restore against it, or just
    /// refresh the cache used for future anchor decoding.
    pub(crate) fn handle_timeline_measured(
        &mut self,
        is_thread: bool,
        generation: u64,
        viewport_width: f32,
        measured_viewport_height: f32,
        content_height: f32,
        rows: Vec<(String, f32)>,
    ) -> Task<Action<Message>> {
        // A measurement requested for a room we have already left is worthless.
        if generation != self.scroll_generation {
            tracing::debug!(
                "{} measurement dropped: gen {} != {}",
                if is_thread { "thread" } else { "main" },
                generation,
                self.scroll_generation
            );
            return Task::none();
        }

        let viewport_height = if measured_viewport_height > 0.0 {
            measured_viewport_height
        } else if is_thread {
            self.thread_scroll.last_viewport_height
        } else {
            self.main_scroll.last_viewport_height
        };

        // The measurement completed: release the in-flight slot. Without
        // this, the first measurement wedges the flag `true` forever and all
        // later restores are silently skipped.
        scroll::tracker_mut(self, is_thread).measure_pending = false;

        // Resolve an explicit jump-to-event target before any reflow or room
        // restore so message deep-links center reliably even when initial
        // layout had not yet reported scroll bounds.
        if !is_thread && let Some(event_id) = self.main_scroll.tracker.pending_jump.clone() {
            let row_key = format!("{}e:{event_id}", scroll::MAIN_ROW_PREFIX);
            let found_y = rows.iter().find(|(k, _)| *k == row_key).map(|(_, y)| *y);

            if let Some(row_y) = found_y
                && content_height > 0.0
            {
                self.main_scroll.tracker.pending_jump = None;
                self.main_scroll.tracker.jump_attempts = 0;
                self.main_scroll
                    .tracker
                    .store(rows, content_height, viewport_width);
                self.main_scroll
                    .tracker
                    .note_observed(viewport_width, content_height);
                self.main_scroll.tracker.expect_relayout = false;
                self.main_scroll.needs_layout_restoration = false;
                self.main_scroll.last_content_height = content_height;
                if viewport_width > 0.0 {
                    self.main_scroll.last_viewport_width = viewport_width;
                }
                if viewport_height > 0.0 {
                    self.main_scroll.last_viewport_height = viewport_height;
                }
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = (row_y - (viewport_height / 2.0)).clamp(0.0, max_offset);
                self.main_scroll.last_offset = target;
                self.main_scroll.is_at_bottom =
                    self.main_scroll.tracker.keep_jump_centered.is_none()
                        && target + viewport_height >= content_height - 20.0;
                return scrollable::scroll_to(
                    TIMELINE_ID.clone(),
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                );
            }

            let still_in_timeline = self.timeline_items.iter().any(|item| {
                item.item_id.as_ref().is_some_and(
                    |id| matches!(id, matrix::TimelineEventItemId::EventId(eid) if eid == &event_id),
                )
            });
            if still_in_timeline
                && self.main_scroll.tracker.jump_attempts < scroll::MAX_JUMP_ATTEMPTS
            {
                self.main_scroll.tracker.jump_attempts += 1;
                if !self.main_scroll.tracker.delayed_scheduled {
                    self.main_scroll.tracker.delayed_scheduled = true;
                    self.main_scroll.tracker.measure_deadline =
                        Some(std::time::Instant::now() + std::time::Duration::from_millis(50));
                }
                return Task::none();
            }

            self.main_scroll.tracker.pending_jump = None;
            self.main_scroll.tracker.jump_attempts = 0;
        }

        let mut tasks: Vec<Task<Action<Message>>> = Vec::new();

        let (fresh, expect_relayout) = {
            let tracker = scroll::tracker_mut(self, is_thread);
            (
                scroll::measurement_is_fresh(tracker, viewport_width, content_height)
                    || tracker.expect_relayout,
                tracker.expect_relayout,
            )
        };
        tracing::debug!(
            "{} measured: w={} ch={} rows={} fresh={} expect_relayout={} pending={}",
            if is_thread { "thread" } else { "main" },
            viewport_width,
            content_height,
            rows.len(),
            fresh,
            expect_relayout,
            scroll::tracker_mut(self, is_thread)
                .pending_reflow
                .is_some(),
        );

        // A reflow is waiting to be resolved against fresh geometry.
        if let Some(pending) = scroll::tracker_mut(self, is_thread).pending_reflow.take() {
            let attempts = scroll::tracker_mut(self, is_thread).reflow_attempts;
            if !fresh && attempts < scroll::MAX_REFLOW_ATTEMPTS {
                // Measured mid-resize; ask again until the layout settles.
                let tracker = scroll::tracker_mut(self, is_thread);
                tracker.reflow_attempts += 1;
                tracker.pending_reflow = Some(pending);
                tracker.measure_pending = true;
                tracing::debug!(
                    "{} measurement stale, retry {}/{}",
                    if is_thread { "thread" } else { "main" },
                    tracker.reflow_attempts,
                    scroll::MAX_REFLOW_ATTEMPTS
                );
                return scroll::measure_timeline_task(is_thread, generation);
            }

            let resolved = {
                let tracker = scroll::tracker_mut(self, is_thread);
                tracker.store(rows, content_height, viewport_width);
                tracker.expect_relayout = false;
                let r = scroll::resolve_reflow(&pending, tracker);
                tracing::debug!(
                    "{} reflow resolve: {:?}",
                    if is_thread { "thread" } else { "main" },
                    r
                );
                r
            };
            if let Some(target) = resolved {
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = target.clamp(0.0, max_offset);
                let at_bottom = target + viewport_height >= content_height - 20.0;
                let id = crate::timeline_id(is_thread);
                if is_thread {
                    self.thread_scroll.last_offset = target;
                    self.thread_scroll.is_at_bottom = at_bottom;
                } else {
                    self.main_scroll.last_offset = target;
                    self.main_scroll.is_at_bottom = at_bottom;
                }
                tasks.push(scrollable::scroll_to(
                    id,
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                ));
            }
            return Self::batch_all(tasks);
        }

        // A room switch asked us to resume a memorized position once the
        // rebuilt timeline has been laid out and measured.
        if !is_thread && let Some((key, intra_y)) = self.pending_room_restore.take() {
            let found = rows
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, y)| y + intra_y);
            let tracker = scroll::tracker_mut(self, false);
            tracker.store(rows, content_height, viewport_width);
            tracker.expect_relayout = false;
            if let Some(target) = found {
                let max_offset = (content_height - viewport_height).max(0.0);
                let target = target.clamp(0.0, max_offset);
                self.main_scroll.last_offset = target;
                self.main_scroll.is_at_bottom = target + viewport_height >= content_height - 20.0;
                tasks.push(scrollable::scroll_to(
                    TIMELINE_ID.clone(),
                    scrollable::AbsoluteOffset {
                        x: Some(0.0),
                        y: Some(target),
                    },
                ));
            } else if let Some(task) = self.default_initial_scroll_task() {
                // The memorized row is no longer loaded (history reset while
                // away); fall back to default placement.
                tasks.push(task);
            }
            return Self::batch_all(tasks);
        }

        // A remount with freshly reset bookkeeping asked for default
        // placement once the rebuilt layout has been measured.
        let expect_initial =
            !is_thread && self.needs_initial_scroll && self.main_scroll.tracker.expect_relayout;
        let was_at_bottom = if is_thread {
            self.thread_scroll.is_at_bottom
        } else {
            self.main_scroll.is_at_bottom
        };
        let expect_end_snap =
            self.main_scroll.tracker.expect_relayout && was_at_bottom && !is_thread;
        let tracker = scroll::tracker_mut(self, is_thread);
        tracker.store(rows, content_height, viewport_width);
        tracker.expect_relayout = false;
        if expect_initial {
            self.needs_initial_scroll = false;
            if let Some(task) = self.default_initial_scroll_task() {
                tasks.push(task);
            }
        } else if expect_end_snap {
            // The pane was at the bottom when a remounting toggle fired; the
            // rebuilt scrollable starts at 0, so snap back to the end.
            tasks.push(scrollable::snap_to(
                crate::timeline_id(is_thread),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        Self::batch_all(tasks)
    }

    /// Run the row-measurement operation now (deduplicated). Emitted by the
    /// deferred task after a layout-affecting toggle has rebuilt the pane.
    /// Fire any deferred scroll restore whose deadline has passed. Driven by
    /// the continuous `RestoreTick` subscription so restores happen without
    /// any user input.
    pub(crate) fn handle_restore_tick(&mut self) -> Task<Action<Message>> {
        let now = std::time::Instant::now();

        if self.error.is_some() && self.error_autoclose_deadline.is_some_and(|d| now >= d) {
            self.error = None;
            self.error_autoclose_deadline = None;
        }
        let mut tasks: Vec<Task<Action<Message>>> = Vec::new();

        if self.main_scroll.tracker.end_snap_scheduled
            && self
                .main_scroll
                .tracker
                .end_snap_deadline
                .is_some_and(|d| now >= d)
        {
            self.main_scroll.tracker.end_snap_scheduled = false;
            tasks.push(scrollable::snap_to(
                crate::timeline_id(false),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        if self.thread_scroll.tracker.end_snap_scheduled
            && self
                .thread_scroll
                .tracker
                .end_snap_deadline
                .is_some_and(|d| now >= d)
        {
            self.thread_scroll.tracker.end_snap_scheduled = false;
            tasks.push(scrollable::snap_to(
                crate::timeline_id(true),
                scrollable::RelativeOffset::END.into(),
            ));
        }
        if self.main_scroll.tracker.delayed_scheduled
            && self
                .main_scroll
                .tracker
                .measure_deadline
                .is_some_and(|d| now >= d)
        {
            self.main_scroll.tracker.delayed_scheduled = false;
            self.main_scroll.tracker.measure_pending = true;
            tracing::debug!("restore tick: firing main measure");
            tasks.push(scroll::measure_timeline_task(false, self.scroll_generation));
        }
        if self.thread_scroll.tracker.delayed_scheduled
            && self
                .thread_scroll
                .tracker
                .measure_deadline
                .is_some_and(|d| now >= d)
        {
            self.thread_scroll.tracker.delayed_scheduled = false;
            self.thread_scroll.tracker.measure_pending = true;
            tracing::debug!("restore tick: firing thread measure");
            tasks.push(scroll::measure_timeline_task(true, self.scroll_generation));
        }
        if self.session_state_save_deadline.is_some_and(|d| now >= d) {
            tasks.push(self.persist_session_state_async());
        }
        Self::batch_all(tasks)
    }

    pub(crate) fn handle_jump_to_message(
        &mut self,
        event_id: matrix_sdk::ruma::OwnedEventId,
    ) -> Task<Action<Message>> {
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &event_id),
            )
        });
        if !exists {
            return Task::none();
        }

        self.highlighted_event = Some(event_id.clone());
        self.needs_initial_scroll = false;
        self.main_scroll.needs_restoration = false;
        self.main_scroll.needs_layout_restoration = false;
        self.pending_room_restore = None;
        self.main_scroll.tracker.pending_reflow = None;
        self.main_scroll.tracker.end_snap_scheduled = false;
        self.main_scroll.is_at_bottom = false;
        self.main_scroll.tracker.keep_jump_centered = Some(event_id.clone());
        self.main_scroll.tracker.pending_jump = Some(event_id);
        self.main_scroll.tracker.jump_attempts = 0;
        if !self.main_scroll.tracker.measure_pending {
            self.main_scroll.tracker.measure_pending = true;
            return scroll::measure_timeline_task(false, self.scroll_generation);
        }
        Task::none()
    }

    /// Re-measure and re-center an active jump target immediately after a
    /// timeline reset, back-pagination prepend, or viewport resize.
    pub(crate) fn reanchor_active_jump(&mut self) -> Option<Task<Action<Message>>> {
        let target = self
            .main_scroll
            .tracker
            .pending_jump
            .clone()
            .or_else(|| self.main_scroll.tracker.keep_jump_centered.clone())?;
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &target),
            )
        });
        if !exists {
            return None;
        }
        self.main_scroll.needs_adjustment = false;
        self.needs_initial_scroll = false;
        self.main_scroll.needs_restoration = false;
        self.main_scroll.needs_layout_restoration = false;
        self.main_scroll.tracker.end_snap_scheduled = false;
        self.main_scroll.is_at_bottom = false;
        self.scroll_generation += 1;
        self.main_scroll.tracker.pending_jump = Some(target);
        self.main_scroll.tracker.jump_attempts = 0;
        self.main_scroll.tracker.measure_pending = true;
        Some(scroll::measure_timeline_task(false, self.scroll_generation))
    }

    /// Coalesce async media/OG height changes into a deferred re-measurement
    /// while a jumped-to message is still anchored.
    pub(crate) fn schedule_reanchor_active_jump(&mut self) {
        let Some(target) = self
            .main_scroll
            .tracker
            .pending_jump
            .clone()
            .or_else(|| self.main_scroll.tracker.keep_jump_centered.clone())
        else {
            return;
        };
        let exists = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(
                |id| matches!(id, crate::matrix::TimelineEventItemId::EventId(eid) if eid == &target),
            )
        });
        if !exists {
            return;
        }
        self.main_scroll.tracker.pending_jump = Some(target);
        self.main_scroll.tracker.jump_attempts = 0;
        if !self.main_scroll.tracker.delayed_scheduled {
            self.main_scroll.tracker.delayed_scheduled = true;
            self.main_scroll.tracker.measure_deadline =
                Some(std::time::Instant::now() + std::time::Duration::from_millis(60));
        }
    }

    pub(crate) fn handle_jump_to_message_or_load_context(
        &mut self,
        event_id: OwnedEventId,
    ) -> Task<Action<Message>> {
        let activate_task = if self.active_search.is_some() || self.active_thread_root.is_some() {
            if let Some(room_id) = self.selected_room.clone() {
                let tab = crate::constellation::Tab::Room(room_id);
                if !self.open_tabs.contains(&tab) {
                    self.open_tabs.push(tab.clone());
                }
                let _ = self.activate_tab(tab);
                self.main_scroll.needs_layout_restoration = false;
                self.update_title()
            } else {
                Task::none()
            }
        } else {
            Task::none()
        };

        let loaded = self.timeline_items.iter().any(|item| {
            item.item_id.as_ref().is_some_and(|id| {
                matches!(
                    id,
                    matrix::TimelineEventItemId::EventId(eid) if eid == &event_id
                )
            })
        });
        let jump_task = if loaded {
            self.handle_jump_to_message(event_id)
        } else {
            self.handle_load_event_context(event_id)
        };
        Task::batch(vec![activate_task, jump_task])
    }
}
