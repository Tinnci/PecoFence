//! Fence windows and geometry: create / sync / resync windows, bounds, column snap, auto height,
//! display changes, monitors, new-fence placement, roll, title rename, hwnd lookup.

use super::App;
use super::visuals::{backdrop_mode_for, fence_style_for};
use crate::fence_window::FenceWindow;
use pecofence_core::geometry::WorkArea;
use pecofence_core::{ContainerId, ContentId, FenceKind, ViewLayout};
use pecofence_platform::{HWND, RECT, monitors, window};
use std::collections::HashMap;

fn monitor_topology_eq(a: &[WorkArea], b: &[WorkArea]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.device_path == y.device_path
                && x.mon_left == y.mon_left
                && x.mon_top == y.mon_top
                && x.mon_right == y.mon_right
                && x.mon_bottom == y.mon_bottom
                && x.dpi == y.dpi
        })
}

fn filter_valid_work_areas(areas: Vec<WorkArea>) -> Vec<WorkArea> {
    areas
        .into_iter()
        .filter(|a| a.mon_right > a.mon_left && a.mon_bottom > a.mon_top)
        .collect()
}

fn summarize_work_areas(areas: &[WorkArea]) -> String {
    areas
        .iter()
        .map(|a| {
            let name = a.device_path.strip_prefix(r"\\.\").unwrap_or(&a.device_path);
            format!("{name}:{}dpi[{},{},{},{}]", a.dpi, a.left, a.top, a.right, a.bottom)
        })
        .collect::<Vec<_>>()
        .join(",")
}

pub(in crate::app) fn work_areas() -> Vec<WorkArea> {
    monitors::enumerate()
        .into_iter()
        .map(|m| WorkArea {
            device_path: m.device_name.clone(),
            left: m.work_area.left,
            top: m.work_area.top,
            right: m.work_area.right,
            bottom: m.work_area.bottom,
            dpi: m.dpi,
            mon_left: m.bounds.left,
            mon_top: m.bounds.top,
            mon_right: m.bounds.right,
            mon_bottom: m.bounds.bottom,
        })
        .collect()
}

mod manage;

impl App {
    /// Creates/destroys/updates fence windows to match the state.
    pub(in crate::app) fn sync_fence_windows(&mut self) {
        if !self.state.save_allowed {
            return;
        }
        // Activate new/reconfigured sources without reading filesystem or Shell on the UI.
        self.state.reconcile_portal_sources();
        self.pump_portal_reads();
        self.ensure_portal_watchers();
        let live_panels: Vec<_> = self
            .state
            .fences()
            .iter()
            .filter_map(|fence| match &fence.content {
                pecofence_core::FenceContentSpec::Panel { panel } => Some(panel.clone()),
                _ => None,
            })
            .collect();
        self.panel_manager.borrow_mut().retain_specs(&live_panels);
        // Only host fences own a window; fences hosted as tabs live inside their host's.
        // Every normalized container owns exactly one HWND, independently of its active tab.
        let hosts = self.state.host_fences();
        let ids: Vec<ContainerId> = hosts.iter().map(|f| f.container_id).collect();
        let gone: Vec<ContainerId> = self
            .fences
            .iter()
            .filter(|(id, w)| !ids.contains(id) || !window::is_window(w.hwnd()))
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            self.panel_mounts.retain(|_, host| *host != id);
            if let Some(w) = self.fences.remove(&id) {
                self.retire_window(w);
            }
        }
        for fence in hosts {
            let host = fence.container_id;
            let active = fence.id;
            let shown = &fence;
            let items = self.item_views(shown);
            let tabs = self.tab_views(host);
            if let Some(w) = self.fences.get(&host) {
                w.set_content(&shown.content);
                w.set_tabs(tabs, active);
                if let Some(view) = w.files() {
                    view.set_group_by_date(shown.view.group_by_date);
                };
                if let Some(view) = w.files() {
                    view.set_items(items);
                };
                // The window may have been kept across a layout switch (same ContainerId, other
                // per-fence view flags): push every persisted flag, not just items/title.
                self.apply_fence_view_inner(host, false, false);
                continue;
            }
            let px = self.state.fence_px_rect(&fence);
            let rect = RECT {
                left: px.left,
                top: px.top,
                right: px.right,
                bottom: px.bottom,
            };
            match FenceWindow::create_deferred(
                &self.ctx,
                crate::fence_window::FenceWindowSpec {
                    fence_id: host,
                    content_id: active,
                    title: &fence.title,
                    is_inbox: shown.kind == FenceKind::Inbox,
                    rolled_up: fence.rolled_up,
                    icon_size: shown.view.icon_size,
                    label_lines: shown.view.label_lines,
                    auto_height: fence.auto_height,
                    bounds: rect,
                    expanded_h_px: px.height(),
                    items,
                },
            ) {
                Ok(w) => {
                    w.set_content(&shown.content);
                    w.set_tabs(tabs, active);
                    self.fences.insert(host, w);
                    // Loading/synchronizing a saved fence must preserve its rectangle.
                    // User resizing and explicit icon/spacing changes still snap normally.
                    self.apply_fence_view_inner(host, false, false);
                }
                Err(e) => tracing::error!(
                    container_id = ?host,
                    content_id = ?active,
                    kind = ?shown.kind,
                    title_len = fence.title.chars().count(),
                    error = %e,
                    "fence window failed"
                ),
            }
        }
        self.reconcile_panel_mounts();
    }

    /// Reconcile provider lifetimes against all contents, not only the visible tabs. Moving
    /// a panel to another HWND ends its physical mount, never its logical instance.
    fn reconcile_panel_mounts(&mut self) {
        let specs: Vec<_> = self
            .state
            .fences()
            .into_iter()
            .filter_map(|f| match f.content {
                pecofence_core::FenceContentSpec::Panel { panel } => Some(panel),
                _ => None,
            })
            .collect();
        let mut active: HashMap<_, _> = self
            .state
            .host_fences()
            .into_iter()
            .filter_map(|f| match f.content {
                pecofence_core::FenceContentSpec::Panel { panel }
                    if self.fences.contains_key(&f.container_id) =>
                {
                    Some((panel.instance_id.as_u128(), f.container_id))
                }
                _ => None,
            })
            .collect();
        let mut manager = self.panel_manager.borrow_mut();
        for (id, opened) in manager.reconcile_fences(&specs) {
            if let Err(error) = opened {
                tracing::warn!(%error, instance = %id, "panel reconciliation failed");
                active.remove(&id);
                continue;
            }
            if self.panel_mounts.get(&id) == active.get(&id) && self.panel_mounts.contains_key(&id)
            {
                continue;
            }
            let _ = manager.detach_mount(id);
            if !active.contains_key(&id) {
                let _ = manager.set_exposure(id, pecofence_plugin_api::Exposure::Hidden);
            }
            if let Some(container) = active.get(&id)
                && let Some(window) = self.fences.get(container)
            {
                let exposure = if self.ctx.behavior.floating.get() {
                    pecofence_plugin_api::Exposure::Peek
                } else {
                    pecofence_plugin_api::Exposure::Desktop
                };
                let _ = manager.set_exposure(id, exposure);
                let rect = window.rect();
                let dpi = monitors::dpi_for_window(window.hwnd()).max(96);
                let scale = dpi as f32 / 96.0;
                let viewport = pecofence_plugin_api::RectDip {
                    x: 0.0,
                    y: 0.0,
                    w: (rect.right - rect.left) as f32 / scale,
                    h: ((rect.bottom - rect.top) as f32 / scale - window.title_height_dip())
                        .max(0.0),
                };
                if let Err(error) = manager.attach_mount(
                    id,
                    viewport,
                    dpi,
                    pecofence_plugin_api::Presentation::Workspace,
                ) {
                    tracing::warn!(%error, instance = %id, "panel remount failed");
                    active.remove(&id);
                }
            }
        }
        self.panel_mounts = active;
    }

    /// The window a fence is shown in (its own, or its tab host's).
    pub(in crate::app) fn window_for(&self, fence: ContentId) -> Option<&FenceWindow> {
        let content = self.state.fence(fence)?;
        self.fences.get(&content.container_id)
    }

    /// After tabs/fences were added, removed, merged or split: create/destroy windows, put new
    /// ones into the desktop z-band and show them.
    pub(in crate::app) fn resync_windows(&mut self) {
        let before: Vec<HWND> = self.fences.values().map(|w| w.hwnd()).collect();
        self.sync_fence_windows();
        self.finish_window_sync(&before);
    }

    /// Geometry/content must be applied before a new or retained window becomes visible.
    fn finish_window_sync(&mut self, before: &[HWND]) {
        let entrances: Vec<HWND> = self
            .fences
            .values()
            .map(|w| w.hwnd())
            .filter(|hwnd| !before.contains(hwnd))
            .collect();
        if let Some(a) = self.anchor.borrow_mut().as_mut() {
            a.reanchor("windows resynced");
            a.reconcile_visibility(&entrances);
        }
        self.push_settings_state();
    }

    pub(in crate::app) fn refresh_fence(&mut self, id: ContentId) {
        let Some(content) = self.state.fence(id) else {
            return;
        };
        let host = content.container_id;
        let Some(active) = self.state.active_tab_of(host) else {
            return;
        };
        if let Some(w) = self.fences.get(&host) {
            w.set_tabs(self.tab_views(host), active);
            if active == id
                && let Some(f) = self.state.fence(id)
            {
                // Grouping first: the layout glide must target the new sections.
                if let Some(view) = w.files() {
                    view.set_group_by_date(f.view.group_by_date);
                };
                w.set_content(&f.content);
                if let Some(view) = w.files() {
                    view.set_items(self.item_views(&f));
                };
                if let Some(view) = w.files() {
                    view.set_sort_indicator(f.view.sort, f.view.reverse);
                };
            }
        }
        self.apply_portal_deco(host);
        self.apply_auto_height(host);
        self.reconcile_panel_mounts();
    }

    /// Pushes the persisted per-fence flags (lock, quick-hide exclusion, appearance override)
    /// into the window and the anchor.
    pub(in crate::app) fn apply_fence_appearance(&mut self, id: ContainerId) {
        let Some(f) = self.state.window_content(id) else {
            return;
        };
        let Some(w) = self.fences.get(&id) else {
            return;
        };
        w.set_locked(f.locked);
        w.set_maximized(
            self.state
                .container(id)
                .is_some_and(|c| c.restore.is_some()),
        );
        let (bd, op) = f
            .appearance
            .as_ref()
            .map(|a| (a.backdrop.map(backdrop_mode_for), a.opacity.unwrap_or(1.0)))
            .unwrap_or((None, 1.0));
        w.set_appearance(bd, op);
        w.set_style(fence_style_for(&f));
        if let Some(a) = self.anchor.borrow_mut().as_mut() {
            a.set_quick_hide_excluded(w.hwnd(), f.exclude_from_quick_hide);
        }
    }

    /// Pushes every persisted per-fence view flag (icon size, auto height, lock/appearance,
    /// rolled state) into an existing window and re-applies the derived geometry rules. This is
    /// the one place that makes a window agree with its `Fence`, whatever path changed the
    /// state (startup, layout switch, display change).
    pub(in crate::app) fn apply_fence_view(&mut self, id: ContainerId) {
        self.apply_fence_view_with_snap(id, true);
    }

    pub(in crate::app) fn apply_fence_view_with_snap(
        &mut self,
        id: ContainerId,
        snap_geometry: bool,
    ) {
        self.apply_fence_view_inner(id, snap_geometry, true);
    }

    fn apply_fence_view_inner(
        &mut self,
        id: ContainerId,
        snap_geometry: bool,
        sync_content: bool,
    ) {
        // Geometry-ish flags (rolled, auto height, lock, appearance) belong to the host window;
        // content flags (icon size, layout, sort) to the tab being shown.
        // A window showing a single widget is frameless and never rolled up.
        let frameless = self.is_frameless_widget(id);
        if frameless && self.state.container(id).is_some_and(|c| c.rolled_up) {
            if let Some(container) = self.state.container_mut(id) {
                container.rolled_up = false;
            }
            self.state.mark_dirty();
        }
        if let Some(w) = self.fences.get(&id) {
            w.set_frameless(frameless, self.ctx.theme.borrow().title_height);
        }
        let Some(f) = self.state.window_content(id) else {
            return;
        };
        let shown = &f;
        {
            let Some(w) = self.fences.get(&id) else {
                return;
            };
            if sync_content {
                w.set_content(&shown.content);
            }
            if w.icon_size() != shown.view.icon_size {
                // Drops cached icons/labels, so only when it actually differs.
                if let Some(view) = w.files() {
                    view.set_icon_size(shown.view.icon_size);
                };
            }
            if let Some(view) = w.files() {
                view.set_layout(shown.view.layout);
            };
            if let Some(view) = w.files() {
                view.set_is_inbox(shown.kind == FenceKind::Inbox);
            };
            if let Some(view) = w.files() {
                view.set_spacing(shown.view.spacing);
            };
            if let Some(view) = w.files() {
                view.set_column_widths(
                    shown
                        .view
                        .column_widths
                        .unwrap_or(crate::layout::DetailColumns::DEFAULT_WIDTHS),
                );
            };
            if let Some(view) = w.files() {
                view.set_columns_visible(shown.view.columns_visible.unwrap_or([true; 3]));
            };
            if let Some(view) = w.files() {
                view.set_group_by_date(shown.view.group_by_date);
            };
            if let Some(view) = w.files() {
                view.set_sort_indicator(shown.view.sort, shown.view.reverse);
            };
            w.set_auto_height(f.auto_height && shown.content.is_files());
            if w.is_rolled() != f.rolled_up {
                w.set_rolled(f.rolled_up);
            }
        }
        self.apply_fence_appearance(id); // locked + backdrop/opacity + quick-hide exclusion
        self.apply_portal_deco(id);
        self.configure_widget_grid(id);
        if snap_geometry {
            self.apply_column_snap(id);
        }
        self.apply_auto_height(id);
    }

    pub(in crate::app) fn refresh_all(&mut self) {
        let ids: Vec<ContainerId> = self.fences.keys().copied().collect();
        for id in ids {
            let Some(active) = self.state.active_tab_of(id) else {
                continue;
            };
            if let Some(f) = self.state.fence(active)
                && let Some(w) = self.fences.get(&id)
            {
                w.set_tabs(self.tab_views(id), active);
                if let Some(view) = w.files() {
                    view.set_group_by_date(f.view.group_by_date);
                };
                w.set_content(&f.content);
                if let Some(view) = w.files() {
                    view.set_items(self.item_views(&f));
                };
            }
            self.apply_auto_height(id);
        }
        // Cut items that were moved away (Explorer pasted them) stop being dimmed.
        let before = self.cut_items.len();
        self.cut_items.retain(|id| self.state.item(*id).is_some());
        if self.cut_items.len() != before {
            self.push_cut_items();
        }
    }

    /// Auto-height (task 14): make the window exactly as tall as its grid needs.
    /// Column snapping (Fences): the width is a whole number of icon columns. Interactive
    /// resizing snaps in WM_SIZING; this applies the same rule to loaded fences, icon-size
    /// changes and DPI drift so a fence never sits at an unaligned width.
    pub(in crate::app) fn apply_column_snap(&mut self, id: ContainerId) {
        let Some(active) = self.state.active_tab_of(id) else {
            return;
        };
        if self
            .state
            .fence(active)
            .is_some_and(|f| !f.content.is_files())
        {
            // Widgets have their own grid: whole fence icon cells.
            self.apply_widget_grid(id);
            return;
        }

        let Some(f) = self.state.window_content(id) else {
            return;
        };
        let shown = &f;
        let Some(w) = self.fences.get(&id) else {
            return;
        };
        let r = w.rect();
        let scale = monitors::dpi_for_window(w.hwnd()).max(96) as f32 / 96.0;
        let metrics =
            crate::layout::GridMetrics::for_icon_size(shown.view.icon_size, shown.view.label_lines)
                .with_line_h(self.ctx.chrome.label_line_h())
                .with_spacing(shown.view.spacing);
        let rows_layout = match shown.view.layout {
            ViewLayout::Icons => None,
            ViewLayout::List => Some(crate::layout::RowMetrics::list()),
            ViewLayout::Details => Some(crate::layout::RowMetrics::details()),
        };
        let cell = metrics.cell_w * scale;
        let pad = metrics.pad_x * 2.0 * scale;
        let width = (r.right - r.left) as f32;
        let cols = ((width - pad) / cell).round().max(1.0);
        // List / Details rows have no column rhythm: the width stays as the user left it.
        let mut snapped = if rows_layout.is_some() {
            r.right - r.left
        } else {
            (pad + cols * cell).round() as i32
        };
        // The snap itself must never push a fence past the work-area edge: shift it left, and
        // if it would then leave the left edge instead, round the column count down.
        let (cx, cy) = ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
        let mut left = r.left;
        if let Some(wa) = self.work_area_at(cx, cy)
            && left + snapped > wa.right
        {
            left = (wa.right - snapped).max(wa.left);
            if left + snapped > wa.right && cols >= 2.0 {
                snapped = (pad + (cols - 1.0) * cell).round() as i32;
                left = wa.right - snapped;
            }
        }
        // Height: whole rows too (auto-height fences already get an exact row count; rolled
        // fences keep their title-only height).
        let rolled = w.is_rolled();
        let mut bottom = r.bottom;
        if !rolled && !f.auto_height {
            let title_h = (self.ctx.theme.borrow().title_height * scale).round();
            let (row, fixed) = match rows_layout {
                Some(rm) => (
                    rm.row_h * scale,
                    title_h + (rm.header_h + rm.pad_y * 2.0) * scale + 2.0,
                ),
                None => (
                    metrics.cell_h * scale,
                    title_h + metrics.pad_y * 2.0 * scale + 2.0,
                ),
            };
            let h = (r.bottom - r.top) as f32;
            let rows = ((h - fixed) / row).round().max(1.0);
            bottom = r.top + (fixed + rows * row).round() as i32;
        }
        if snapped == r.right - r.left && left == r.left && bottom == r.bottom {
            return;
        }
        let rect = RECT {
            left,
            top: r.top,
            right: left + snapped,
            bottom,
        };
        w.set_bounds(rect);
        let expanded = if rolled {
            w.expanded_height_px()
        } else {
            let h = rect.bottom - rect.top;
            w.apply_height(h, false);
            h
        };
        self.state.set_fence_bounds(id, rect, rolled, expanded);
        self.schedule_save();
    }

    /// A window is frameless when it shows exactly one first-party widget; tabbed
    /// groups keep their title bar so the tab strip stays reachable.
    pub(in crate::app) fn is_frameless_widget(&self, id: ContainerId) -> bool {
        self.state.container(id).is_some_and(|c| c.tabs.len() == 1)
            && self.widget_grid(id).is_some()
    }

    /// The grid a widget window snaps to: its provider's span rules and one fence icon
    /// cell at the widget's icon size and the live label line height (text scaling).
    pub(in crate::app) fn widget_grid(
        &self,
        id: ContainerId,
    ) -> Option<crate::fence_window::WidgetGrid> {
        if self.state.container(id)?.tabs.len() != 1 {
            return None;
        }
        let shown = self.state.window_content(id)?;
        let pecofence_core::FenceContentSpec::Panel { panel } = &shown.content else {
            return None;
        };
        let rules = self
            .panel_manager
            .borrow()
            .descriptor(&panel.provider)?
            .grid?;
        let metrics =
            crate::layout::GridMetrics::for_icon_size(shown.view.icon_size, shown.view.label_lines)
                .with_line_h(self.ctx.chrome.label_line_h());
        Some(crate::fence_window::WidgetGrid {
            rules,
            cell: pecofence_plugin_api::grid::Cell {
                w: metrics.cell_w,
                h: metrics.cell_h,
            },
        })
    }

    /// Loading and tab switching preserve geometry, but must still update the live
    /// resize rules and presentation (and clear them when a file tab becomes active).
    fn grouped_grid_widget(&self, id: ContainerId) -> bool {
        self.state.container(id).is_some_and(|c| c.tabs.len() > 1)
            && self
                .state
                .window_content(id)
                .is_some_and(|shown| match &shown.content {
                    pecofence_core::FenceContentSpec::Panel { panel } => self
                        .panel_manager
                        .borrow()
                        .descriptor(&panel.provider)
                        .is_some_and(|d| d.grid.is_some()),
                    _ => false,
                })
    }

    fn configure_widget_grid(&self, id: ContainerId) {
        let grid = self.widget_grid(id);
        let Some(w) = self.fences.get(&id) else {
            return;
        };
        w.set_widget_grid(grid);
        if grid.is_none() && self.grouped_grid_widget(id) {
            if let Some(panel) = w.panel() {
                panel.set_presentation(pecofence_plugin_api::Presentation::Compact);
            }
        }
        if let Some(grid) = grid {
            let scale = monitors::dpi_for_window(w.hwnd()).max(96) as f32 / 96.0;
            let rect = w.rect();
            let height = if w.is_rolled() {
                w.expanded_height_px()
            } else {
                rect.bottom - rect.top
            };
            let span = grid.rules.span_for_size(
                (rect.right - rect.left) as f32 / scale,
                height as f32 / scale,
                grid.cell,
                self.ctx.behavior.text_scale.get(),
            );
            if let Some(panel) = w.panel() {
                panel.set_presentation(span.presentation());
            }
        }
    }

    /// Size a widget window from its stored span (or, for windows saved before spans
    /// existed, the nearest span to its current size), and keep the span, the live
    /// resize grid and the capsule/full presentation in step. Runs on load, DPI and
    /// icon-size changes, text scaling and after every interactive resize.
    pub(in crate::app) fn apply_widget_grid(&mut self, id: ContainerId) {
        let grid = self.widget_grid(id);
        let Some(w) = self.fences.get(&id) else {
            return;
        };
        w.set_widget_grid(grid);
        let Some(grid) = grid else {
            if self.grouped_grid_widget(id) {
                if let Some(panel) = w.panel() {
                    panel.set_presentation(pecofence_plugin_api::Presentation::Compact);
                }
            }
            return;
        };
        let text_scale = self.ctx.behavior.text_scale.get();
        let scale = monitors::dpi_for_window(w.hwnd()).max(96) as f32 / 96.0;
        let r = w.rect();
        let rolled = w.is_rolled();
        let current_h = if rolled {
            w.expanded_height_px()
        } else {
            r.bottom - r.top
        };
        let stored = self.state.container(id).and_then(|c| c.span);
        let span = match stored {
            Some(span) => grid.rules.clamp(
                pecofence_plugin_api::grid::Span::new(span.columns, span.rows),
                grid.cell,
                text_scale,
            ),
            None => grid.rules.span_for_size(
                (r.right - r.left) as f32 / scale,
                current_h as f32 / scale,
                grid.cell,
                text_scale,
            ),
        };
        if let Some(panel) = w.panel() {
            panel.set_presentation(span.presentation());
        }
        let saved = pecofence_core::WidgetSpan {
            columns: span.columns,
            rows: span.rows,
        };
        if stored != Some(saved)
            && let Some(container) = self.state.container_mut(id)
        {
            container.span = Some(saved);
            self.state.mark_dirty();
            self.schedule_save();
        }
        let (wd, hd) = span.size(grid.cell);
        let (width, height) = ((wd * scale).round() as i32, (hd * scale).round() as i32);
        // Keep the widget on its work area: grow toward the top-left when it would cross
        // the right or bottom edge.
        let mut left = r.left;
        let mut top = r.top;
        if let Some(wa) = self.work_area_at((r.left + r.right) / 2, (r.top + r.bottom) / 2) {
            left = left.min(wa.right - width).max(wa.left);
            top = top.min(wa.bottom - height).max(wa.top);
        }
        let shown_h = if rolled { r.bottom - r.top } else { height };
        if left == r.left && top == r.top && r.right - r.left == width && current_h == height {
            return;
        }
        let rect = RECT {
            left,
            top,
            right: left + width,
            bottom: top + shown_h,
        };
        w.set_bounds(rect);
        if !rolled {
            w.apply_height(height, false);
        }
        self.state.set_fence_bounds(id, rect, rolled, height);
        self.schedule_save();
    }

    pub(in crate::app) fn apply_auto_height(&mut self, id: ContainerId) {
        let Some(active) = self.state.active_tab_of(id) else {
            return;
        };
        if self
            .state
            .fence(active)
            .is_some_and(|f| !f.content.is_files())
        {
            return;
        }

        let Some(w) = self.fences.get(&id) else {
            return;
        };
        let Some(h) = w.auto_height_px() else { return };
        let r = w.rect();
        if r.bottom - r.top == h {
            return;
        }
        // Auto-height is a projection of current contents, not a user geometry edit. Keep
        // the document's manually chosen bounds; observations must not schedule persistence.
        // Animation completion likewise publishes geometry only for explicit roll changes.
        w.apply_height(h, true);
    }

    pub(in crate::app) fn on_display_changed(&mut self) {
        self.end_peek_now();
        let next = filter_valid_work_areas(work_areas());
        if next.is_empty() {
            tracing::warn!("display change reported no valid monitors; keeping previous layout");
            return;
        }
        let topology_changed = !monitor_topology_eq(&self.state.work_areas, &next);
        let before = summarize_work_areas(&self.state.work_areas);
        let after = summarize_work_areas(&next);
        if topology_changed {
            tracing::info!(
                topology_changed,
                monitors = next.len(),
                before = %before,
                after = %after,
                "display layout changed"
            );
        } else {
            tracing::debug!(
                topology_changed,
                monitors = next.len(),
                before = %before,
                after = %after,
                "display work area changed"
            );
        }
        self.state.work_areas = next;
        if !self.state.save_allowed {
            return;
        }
        self.state.ensure_layout();
        self.sync_layout_windows(topology_changed);
    }

    /// One ordered layout transition for monitor changes and restored/imported layouts.
    pub(in crate::app) fn sync_layout_windows(&mut self, rebuild_backdrops: bool) {
        let before: Vec<HWND> = self.fences.values().map(|w| w.hwnd()).collect();
        self.sync_fence_windows();
        for fence in self.state.host_fences() {
            if let Some(w) = self.fences.get(&fence.container_id) {
                let px = self.state.fence_px_rect(&fence);
                // State, not the window: sync_fence_windows has just made the window agree, and
                // a fence rolled in the old layout but expanded in the new one needs px.height().
                let h = if fence.rolled_up {
                    window::window_rect_size(w.hwnd()).1
                } else {
                    px.height()
                };
                w.set_bounds(RECT {
                    left: px.left,
                    top: px.top,
                    right: px.right,
                    bottom: px.top + h,
                });
            }
        }
        // Only force-rebuild backdrops when monitor bounds/DPI or layout explicitly changed.
        // Work-area-only broadcasts (e.g. taskbar jitter on wake) reuse the existing backdrops.
        self.refresh_visuals(rebuild_backdrops);
        self.finish_window_sync(&before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_area(device: &str, bottom: i32, mon_bottom: i32, dpi: u32) -> WorkArea {
        WorkArea {
            device_path: device.into(),
            left: 0,
            top: 0,
            right: 1920,
            bottom,
            dpi,
            mon_left: 0,
            mon_top: 0,
            mon_right: 1920,
            mon_bottom,
        }
    }

    #[test]
    fn monitor_topology_ignores_work_area_only_changes() {
        let a = vec![sample_area(r"\\.\DISPLAY1", 1032, 1080, 120)];
        let taskbar_moved = vec![sample_area(r"\\.\DISPLAY1", 1080, 1080, 120)];
        let dpi_changed = vec![sample_area(r"\\.\DISPLAY1", 1032, 1080, 144)];
        let res_changed = vec![sample_area(r"\\.\DISPLAY1", 1152, 1200, 120)];
        assert!(monitor_topology_eq(&a, &taskbar_moved));
        assert!(!monitor_topology_eq(&a, &dpi_changed));
        assert!(!monitor_topology_eq(&a, &res_changed));
    }

    #[test]
    fn filter_valid_work_areas_drops_empty_monitors() {
        let valid = sample_area(r"\\.\DISPLAY1", 1032, 1080, 120);
        let mut empty_w = sample_area(r"\\.\DISPLAY2", 1032, 1080, 96);
        empty_w.mon_right = empty_w.mon_left;
        let mut empty_h = sample_area(r"\\.\DISPLAY3", 1032, 1080, 96);
        empty_h.mon_bottom = empty_h.mon_top;

        let filtered = filter_valid_work_areas(vec![empty_w, valid.clone(), empty_h]);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].device_path, valid.device_path);
    }
}

/// The SPM panels a menu can create.
pub(in crate::app) enum SpmPanel {
    Planning,
    Board,
    CiCd,
    Issues,
}
