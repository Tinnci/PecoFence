//! Fence creation, deletion, maximization, docking, monitor swapping, and placement.

use super::super::App;
use super::SpmPanel;
use pecofence_core::geometry::WorkArea;
use pecofence_core::{ContainerId, ContentId};
use pecofence_platform::{HWND, RECT, shell};

impl App {
    pub fn toggle_all_fences(&mut self) {
        self.end_peek_now();
        if let Some(a) = self.anchor.borrow_mut().as_mut() {
            a.toggle_fences_hidden();
        }
    }

    /// Human label for a monitor: "显示器 1 (2560×1440)".
    pub(in crate::app) fn monitor_labels(&self) -> Vec<(String, String)> {
        self.state
            .work_areas
            .iter()
            .enumerate()
            .map(|(i, w)| {
                (
                    w.device_path.clone(),
                    pecofence_core::i18n::format(
                        "显示器 {0} ({1}×{2})",
                        &[
                            format!("{}", i + 1),
                            format!("{}", w.mon_right - w.mon_left),
                            format!("{}", w.mon_bottom - w.mon_top),
                        ],
                    ),
                )
            })
            .collect()
    }

    pub(in crate::app) fn swap_monitors(&mut self, a: &str, b: &str) {
        let n = self.state.swap_monitors(a, b);
        if n == 0 {
            self.settings_toast(pecofence_core::i18n::text("这两个显示器上没有栅栏"));
            return;
        }
        self.end_peek_now();
        self.relayout_from_state();
        self.schedule_save();
        self.settings_toast(&pecofence_core::i18n::format(
            "已交换 {0} 个栅栏的显示器",
            &[n.to_string()],
        ));
    }

    /// Re-applies every fence's saved geometry to its window (after a swap / restore / import).
    pub(in crate::app) fn relayout_from_state(&mut self) {
        if !self.state.save_allowed {
            return;
        }
        self.state.ensure_layout();
        self.sync_layout_windows(true);
        self.refresh_all();
        self.push_settings_state();
    }

    pub(in crate::app) fn fence_of_hwnd(&self, hwnd: HWND) -> Option<ContainerId> {
        self.fences
            .iter()
            .find(|(_, w)| w.hwnd() == hwnd)
            .map(|(id, _)| *id)
    }

    /// Menu / Ctrl+wheel: one place that changes a fence's icon size and everything derived
    /// from it (window redraw, column snap, auto height, save).
    pub(in crate::app) fn apply_icon_size(&mut self, fence: ContentId, size: u32) {
        self.state.set_icon_size(fence, size);
        if let Some(w) = self.window_for(fence)
            && w.active_fence() == fence
        {
            if let Some(view) = w.files() {
                view.set_icon_size(size);
            };
        }
        let Some(host) = self.state.host_of(fence) else {
            return;
        };
        self.apply_column_snap(host);
        self.apply_auto_height(host);
        self.schedule_save();
    }

    /// Ctrl+wheel: 32 → 48 → 64 → 96, stopping at the ends. 32 / 48 / 96 are the desktop's
    /// small / medium / large; 64 stays as an intermediate step for existing configs.
    pub(in crate::app) fn step_icon_size(&mut self, fence: ContentId, larger: bool) {
        let Some(cur) = self.state.fence(fence).map(|f| f.view.icon_size) else {
            return;
        };
        const SIZES: [u32; 4] = [32, 48, 64, 96];
        let next = if larger {
            SIZES.iter().copied().find(|s| *s > cur)
        } else {
            SIZES.iter().rev().copied().find(|s| *s < cur)
        };
        if let Some(next) = next {
            self.apply_icon_size(fence, next);
        }
    }

    pub(in crate::app) fn begin_rename(&mut self, fence: ContentId) {
        // Inline rename lands with the FocusSession task; until then use the tray notification
        // to explain. Kept as a queue command so the UI is already wired.
        if let Some(w) = self.window_for(fence) {
            w.set_title_renaming(true);
            crate::rename::begin_inline_rename(
                w.hwnd(),
                fence,
                self.state
                    .fence(fence)
                    .map(|f| f.title.clone())
                    .unwrap_or_default(),
                self.queue.clone(),
                self.theme_mode,
            );
        }
    }

    /// "快速添加" from the settings page: a template's fence beside the inbox plus its rule,
    /// applied to the desktop right away. A template added before just gets shown.
    pub(in crate::app) fn add_template(&mut self, template: pecofence_core::rules::Template) {
        // The inbox may be a tab: its window is the host's.
        let inbox = self.state.inbox_id().and_then(|id| self.state.host_of(id));
        let centre = |r: RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let (x, y) = inbox
            .and_then(|id| self.fences.get(&id))
            .map(|w| centre(w.rect()))
            .or_else(|| {
                self.state
                    .work_areas
                    .first()
                    .map(|w| ((w.left + w.right) / 2, (w.top + w.bottom) / 2))
            })
            .unwrap_or((0, 0));
        let rect = self.place_new_fence(3, 200.0, x, y, inbox);
        match self.state.add_template(template, rect) {
            Ok(_) => {
                self.resync_windows();
                let entries = shell::enumerate_desktop();
                let moved = self.state.apply_rules_all(&entries);
                self.refresh_all();
                self.schedule_save();
                self.push_settings_state();
                self.settings_toast(&pecofence_core::i18n::format(
                    "已添加“{0}”，整理了 {1} 个项目",
                    &[template.title(), moved.to_string()],
                ));
            }
            Err(existing) => {
                self.settings_toast(&pecofence_core::i18n::format(
                    "“{0}”已存在",
                    &[template.title()],
                ));
                if let Some(id) = existing {
                    self.post_show_fence(id);
                }
            }
        }
    }

    pub(in crate::app) fn create_fence_at(&mut self, rect: RECT) {
        if self
            .state
            .new_fence(pecofence_core::i18n::text("新栅栏"), rect)
            .is_some()
        {
            self.resync_windows();
            self.schedule_save();
        }
    }

    /// Deletes a content instance. Only deleting a container's last tab removes its window.
    /// Caption Close: the window goes away, the fence and its content stay. The tray's
    /// "Closed fences" menu reopens it where it was.
    pub(in crate::app) fn close_fence(&mut self, host: ContainerId) {
        if self.state.set_closed(host, true) {
            self.resync_windows();
            self.schedule_save();
        }
    }

    pub(in crate::app) fn reopen_fence(&mut self, host: ContainerId) {
        if self.state.set_closed(host, false) {
            self.resync_windows();
            self.schedule_save();
        }
    }

    /// Caption Maximize / Restore: fill the work area of the fence's monitor, or go back
    /// to the bounds it had before.
    pub(in crate::app) fn toggle_maximize(&mut self, host: ContainerId) {
        let Some(w) = self.fences.get(&host) else {
            return;
        };
        if w.is_rolled() {
            self.toggle_roll(host);
        }
        let Some(w) = self.fences.get(&host) else {
            return;
        };
        let restore = self.state.container(host).and_then(|c| c.restore.clone());
        let rect = match restore {
            Some(geo) => {
                let Some(work) =
                    pecofence_core::geometry::resolve_work_area(&geo, &self.state.work_areas)
                        .cloned()
                else {
                    return;
                };
                let px = pecofence_core::geometry::denormalize(&geo, &work);
                if let Some(c) = self.state.container_mut(host) {
                    c.restore = None;
                }
                RECT {
                    left: px.left,
                    top: px.top,
                    right: px.right,
                    bottom: px.bottom,
                }
            }
            None => {
                let r = w.rect();
                let Some(wa) = self.work_area_at((r.left + r.right) / 2, (r.top + r.bottom) / 2)
                else {
                    return;
                };
                if let Some(c) = self.state.container_mut(host) {
                    c.restore = Some(c.geometry.clone());
                }
                RECT {
                    left: wa.left,
                    top: wa.top,
                    right: wa.right,
                    bottom: wa.bottom,
                }
            }
        };
        self.state.mark_dirty();
        let maximized = self
            .state
            .container(host)
            .is_some_and(|c| c.restore.is_some());
        w.set_maximized(maximized);
        w.set_bounds(rect);
        self.schedule_save();
    }

    pub(in crate::app) fn delete_fence(&mut self, fence: ContentId) {
        if self.state.delete_fence(fence) {
            self.resync_windows();
            self.refresh_all();
            self.schedule_save();
        }
    }

    /// Fences "dock to the top of the screen": the fence moves flush against the top of its
    /// work area, rolls up and expands on hover — a pull-down shelf.
    pub(in crate::app) fn dock_to_top(&mut self, fence: ContainerId) {
        let Some(w) = self.fences.get(&fence) else {
            return;
        };
        let r = w.rect();
        let Some(wa) = self.work_area_at((r.left + r.right) / 2, (r.top + r.bottom) / 2) else {
            return;
        };
        let h = r.bottom - r.top;
        let rect = RECT {
            left: r
                .left
                .clamp(wa.left, (wa.right - (r.right - r.left)).max(wa.left)),
            top: wa.top,
            right: r
                .left
                .clamp(wa.left, (wa.right - (r.right - r.left)).max(wa.left))
                + (r.right - r.left),
            bottom: wa.top + h,
        };
        w.set_bounds(rect);
        let expanded = if w.is_rolled() {
            w.expanded_height_px()
        } else {
            h
        };
        self.state
            .set_fence_bounds(fence, rect, w.is_rolled(), expanded);
        if !w.is_rolled() {
            self.toggle_roll(fence);
        }
        self.schedule_save();
    }

    pub(in crate::app) fn new_fence_near(&mut self, x: i32, y: i32) {
        let rect = self.place_new_fence(3, 200.0, x, y, None);
        self.create_fence_at(rect);
    }

    pub(in crate::app) fn new_spm_panel_near(
        &mut self,
        kind: SpmPanel,
        x: i32,
        y: i32,
        near: Option<ContainerId>,
    ) {
        let (title, provider, version, config, w, h) = match kind {
            SpmPanel::CiCd => {
                let (v, c) = pecofence_plugin_spm::ci_watch::live_config();
                (
                    "CI/CD",
                    pecofence_plugin_spm::ci_watch::PROVIDER_ID,
                    v,
                    serde_json::to_value(c).expect("CI watch config serializes"),
                    480.0,
                    780.0,
                )
            }
            SpmPanel::Planning => {
                let (v, c) = pecofence_plugin_spm::planning::live_config();
                (
                    "交付计划",
                    pecofence_plugin_spm::planning::PROVIDER_ID,
                    v,
                    serde_json::to_value(c).expect("planning config serializes"),
                    720.0,
                    780.0,
                )
            }
            SpmPanel::Board => {
                let (v, c) = pecofence_plugin_spm::board::live_config();
                (
                    "交付看板",
                    pecofence_plugin_spm::board::PROVIDER_ID,
                    v,
                    serde_json::to_value(c).expect("board config serializes"),
                    1120.0,
                    760.0,
                )
            }
            SpmPanel::Issues => {
                let (v, c) = pecofence_plugin_spm::issues::live_config();
                (
                    "我的问题",
                    pecofence_plugin_spm::issues::PROVIDER_ID,
                    v,
                    serde_json::to_value(c).expect("issues config serializes"),
                    480.0,
                    780.0,
                )
            }
        };
        let rect = self.place_new_fence_dip(w, h, x, y, near);
        if self
            .state
            .new_panel_fence(
                pecofence_core::i18n::text(title),
                rect,
                provider,
                version,
                config,
            )
            .is_some()
        {
            self.resync_windows();
            self.schedule_save();
        }
    }

    /// A board fence that opens in its timeline view. The view is set by a context the board
    /// reads once it is mounted, so the fence never starts on the wrong tab.
    pub(in crate::app) fn new_timeline_near(&mut self, x: i32, y: i32, near: Option<ContainerId>) {
        let (version, config) = pecofence_plugin_spm::board::live_config();
        let config = serde_json::to_value(config).expect("board config serializes");
        let rect = self.place_new_fence_dip(1120.0, 760.0, x, y, near);
        let Some(content) = self.state.new_panel_fence(
            pecofence_core::i18n::text("交付时间线"),
            rect,
            pecofence_plugin_spm::board::PROVIDER_ID,
            version,
            config,
        ) else {
            return;
        };
        self.resync_windows();
        self.schedule_save();
        if let Some(pecofence_core::FenceContentSpec::Panel { panel }) =
            self.state.fence(content).map(|f| f.content)
        {
            self.deliver_ci_context(
                pecofence_plugin_spm::board::PROVIDER_ID,
                Some(panel.instance_id.as_u128()),
                "board.timeline",
                "{}",
            );
        }
        self.process_panel_events();
    }

    pub(in crate::app) fn new_widget_near(
        &mut self,
        provider: &str,
        x: i32,
        y: i32,
        near: Option<ContainerId>,
    ) {
        let Some(desc) = self.panel_manager.borrow().descriptor(provider) else {
            return;
        };
        let Some(rules) = desc.grid else {
            return;
        };
        // Default span on the grid new fences use (settings icon size, two label lines).
        let metrics =
            crate::layout::GridMetrics::for_icon_size(self.state.config.settings.icon_size, 2)
                .with_line_h(self.ctx.chrome.label_line_h());
        let cell = pecofence_plugin_api::grid::Cell {
            w: metrics.cell_w,
            h: metrics.cell_h,
        };
        let span = rules.clamp(rules.default, cell, self.ctx.behavior.text_scale.get());
        let (width, height) = span.size(cell);
        let rect = self.place_new_fence_dip(width, height, x, y, near);
        if let Some(id) = self.state.new_widget_fence(
            pecofence_core::i18n::text(desc.display_name),
            rect,
            provider,
        ) {
            if let Some(host) = self.state.host_of(id)
                && let Some(container) = self.state.container_mut(host)
            {
                container.span = Some(pecofence_core::WidgetSpan {
                    columns: span.columns,
                    rows: span.rows,
                });
            }
            self.resync_windows();
            self.schedule_save();
            if desc.auto_edit_on_create
                && let Some(pecofence_core::FenceSnapshot {
                    content: pecofence_core::FenceContentSpec::Panel { panel },
                    ..
                }) = self.state.fence(id)
            {
                // Ask the provider for its editor, including its live body bounds,
                // colors and template, just like the on-panel Edit action.
                let result =
                    self.panel_manager
                        .borrow_mut()
                        .open_panel(&panel)
                        .and_then(|handle| {
                            let key = handle.key();
                            handle
                                .event(pecofence_plugin_api::PanelEvent::Invoke {
                                    action: 1,
                                    layout_revision: 0,
                                })
                                .map(|update| (key, update))
                        });
                if let Ok((key, update)) = result {
                    self.pending_panel_updates
                        .entry(key)
                        .or_default()
                        .merge(update);
                    self.process_panel_events();
                }
            }
        }
    }

    /// Work area (device px) containing the point, else the primary one.
    pub(in crate::app) fn work_area_at(&self, x: i32, y: i32) -> Option<WorkArea> {
        self.state
            .work_areas
            .iter()
            .find(|w| x >= w.left && x < w.right && y >= w.top && y < w.bottom)
            .or(self.state.work_areas.first())
            .cloned()
    }

    /// Picks a screen rectangle `cols` icon columns wide and `h_dip` tall for a new fence that
    /// does not overlap any existing fence: beside `near` (right, left, below, above) first,
    /// then a coarse scan of the work area, finally centred on the point. Result is clamped
    /// into the work area. The width is taken from the grid metrics so the column snap that
    /// runs right after creation is a no-op (otherwise it would grow the fence into a
    /// neighbour or past the work-area edge that was just checked here).
    pub(in crate::app) fn place_new_fence(
        &self,
        cols: u32,
        h_dip: f32,
        x: i32,
        y: i32,
        near: Option<ContainerId>,
    ) -> RECT {
        let view = pecofence_core::FenceView::default();
        let w_dip = crate::layout::GridMetrics::for_icon_size(
            self.state.config.settings.icon_size,
            view.label_lines,
        )
        .width_for_columns(cols);
        self.place_new_fence_dip(w_dip, h_dip, x, y, near)
    }

    /// Does `r` lie inside `work` without overlapping an existing fence window (gap/2 slack)?
    pub(in crate::app) fn rect_free(&self, r: &RECT, work: &WorkArea) -> bool {
        let fits = r.left >= work.left
            && r.top >= work.top
            && r.right <= work.right
            && r.bottom <= work.bottom;
        fits && !self.overlaps_fence(r, (12.0 * work.scale()) as i32)
    }

    pub(in crate::app) fn overlaps_fence(&self, r: &RECT, gap: i32) -> bool {
        self.fences.values().any(|f| {
            let o = f.rect();
            r.left < o.right - gap / 2
                && r.right > o.left + gap / 2
                && r.top < o.bottom - gap / 2
                && r.bottom > o.top + gap / 2
        })
    }

    /// `place_new_fence` for an explicit DIP size.
    pub(in crate::app) fn place_new_fence_dip(
        &self,
        w_dip: f32,
        h_dip: f32,
        x: i32,
        y: i32,
        near: Option<ContainerId>,
    ) -> RECT {
        let Some(work) = self.work_area_at(x, y) else {
            return RECT {
                left: x,
                top: y,
                right: x + w_dip as i32,
                bottom: y + h_dip as i32,
            };
        };
        let scale = work.scale();
        let (w, h) = ((w_dip * scale) as i32, (h_dip * scale) as i32);
        // Same 8 DIP gutter that drag-snapping leaves between windows.
        let gap = (8.0 * scale) as i32;
        let at = |left: i32, top: i32| RECT {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        let mut candidates = Vec::new();
        if let Some(src) = near.and_then(|id| self.fences.get(&id)).map(|f| f.rect()) {
            candidates.push(at(src.right + gap, src.top));
            candidates.push(at(src.left - gap - w, src.top));
            candidates.push(at(src.left, src.bottom + gap));
            candidates.push(at(src.left, src.top - gap - h));
        }
        candidates.push(at(x - w / 2, y - h / 2));
        if let Some(r) = candidates.iter().find(|r| self.rect_free(r, &work)) {
            return *r;
        }
        // Coarse scan, top-left to bottom-right.
        let step = (24.0 * scale) as i32;
        let mut top = work.top + gap;
        while top + h <= work.bottom {
            let mut left = work.left + gap;
            while left + w <= work.right {
                let r = at(left, top);
                if !self.overlaps_fence(&r, gap) {
                    return r;
                }
                left += step;
            }
            top += step;
        }
        // Everything is covered: centre on the point, clamped into the work area.
        let left = (x - w / 2).clamp(work.left, (work.right - w).max(work.left));
        let top = (y - h / 2).clamp(work.top, (work.bottom - h).max(work.top));
        at(left, top)
    }

    pub(in crate::app) fn toggle_roll(&mut self, fence: ContainerId) {
        // Frameless widgets have no title bar to roll up into.
        if self.is_frameless_widget(fence) {
            return;
        }
        if let Some(w) = self.fences.get(&fence) {
            let rolled = !w.is_rolled();
            w.set_rolled(rolled);
            if let Some(f) = self.state.container_mut(fence) {
                f.rolled_up = rolled;
            }
            self.state.mark_dirty();
            self.schedule_save();
        }
    }
}
