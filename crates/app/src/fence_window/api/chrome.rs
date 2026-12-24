//! Chrome, tabs, theme, roll-up, and appearance methods on `FenceWindow`.

use super::super::*;
use super::FenceWindow;

pub(in crate::fence_window) fn text_change_height(
    current: i32,
    expanded: i32,
    title: i32,
    rolled: bool,
    rolling: bool,
) -> i32 {
    if rolled {
        title
    } else if rolling {
        expanded.max(title + 1)
    } else {
        current.max(title + 1)
    }
}

impl FenceWindow {
    /// The fence-title rename popup opened / closed. While it is open a hover peek stays
    /// expanded (the popup is part of the fence); closing it restarts the close countdown.
    pub fn set_title_renaming(&self, on: bool) {
        self.with_view(|v| {
            if v.title_bar.title_renaming != on {
                v.title_bar.title_renaming = on;
                if !on {
                    v.resume_peek_close();
                }
            }
        });
    }

    pub fn set_title(&self, title: &str) {
        self.with_view(|v| {
            if v.title_bar.title == title {
                return;
            }
            v.title_bar.title = title.to_string();
            let _ = v.redraw();
        });
    }

    /// The icon-title font or content typography changed: refit labels and snap
    /// file layout to its newly measured metrics. Icons stay cached.
    pub fn on_typography_changed(&self) {
        let mut bounds = None;
        self.with_view(|v| {
            let old_height = v.theme.title_height;
            v.theme.title_height = v.chrome.title_height();
            for item in &mut v.file_view.items {
                item.label = None;
            }
            v.file_view.unfold_cache = None;
            v.title_bar.tab_natural_w.borrow_mut().clear();
            v.title_bar.tab_slide.clear();
            v.title_bar.tab_settle = None;
            v.hide_tip();
            v.tip = None;
            v.snap_item_motion();
            if old_height != v.theme.title_height {
                // Settle a roll using its intended state. Resize only after the borrow
                // ends: WM_SIZE can re-enter this window synchronously.
                let rolling = v.animation.roll_anim.is_some();
                let rolled = v.roll_target();
                v.animation.roll_anim = None;
                v.animation.height_anim = None;
                v.animation.rolled_up = rolled;
                v.animation.roll_t = Tween::at(rolled as u8 as f32, Instant::now());
                let _ = v.motion.stop(&v.content_panel.visual, Prop::Opacity);
                v.content_panel.visual.set_opacity(1.0);
                v.content_panel.visual.set_visible(!rolled);
                v.animation.expanded_h_px = v.animation.expanded_h_px.max(v.title_h_px() + 1);
                let mut rect = window::window_rect(v.hwnd);
                let height = text_change_height(
                    rect.bottom - rect.top,
                    v.animation.expanded_h_px,
                    v.title_h_px(),
                    rolled,
                    rolling,
                );
                rect.bottom = rect.top + height;
                bounds = Some(rect);
            } else {
                let _ = v.redraw();
            }
        });
        if let Some(rect) = bounds {
            self.set_bounds(rect);
            self.with_view(|v| {
                let _ = v
                    .layout_panels(rect.right - rect.left, rect.bottom - rect.top)
                    .and_then(|_| v.redraw());
                v.update_shadow_now();
            });
        }
    }

    /// Replaces the container's tab strip and selects the mounted content.
    pub fn set_tabs(&self, mut tabs: Vec<TabView>, active: ContentId) {
        self.with_view(|v| {
            // A tab drag in progress shows its own provisional order: a refresh with the same set
            // of tabs (the SwitchTab pushed on button-down) keeps that order, updating titles only.
            if v.title_bar.tab_drag.is_some()
                && v.title_bar.tabs.len() == tabs.len()
                && v.title_bar
                    .tabs
                    .iter()
                    .all(|t| tabs.iter().any(|n| n.id == t.id))
            {
                let order: Vec<ContentId> = v.title_bar.tabs.iter().map(|t| t.id).collect();
                tabs.sort_by_key(|t| order.iter().position(|id| *id == t.id).unwrap_or(0));
            }
            let same_titles = v.title_bar.tabs.len() == tabs.len()
                && v.title_bar.tabs.iter().zip(tabs.iter()).all(|(a, b)| {
                    a.id == b.id
                        && a.title == b.title
                        && a.color == b.color
                        && a.title_size == b.title_size
                        && a.title_color == b.title_color
                });
            let same_set = v.title_bar.tabs.len() == tabs.len()
                && v.title_bar
                    .tabs
                    .iter()
                    .all(|t| tabs.iter().any(|n| n.id == t.id));
            let active_changed = v.active != active;
            let old_active = v.active;
            let old_idx = v.title_bar.tabs.iter().position(|t| t.id == v.active);
            let new_idx = tabs.iter().position(|t| t.id == active);
            let old_pill = old_idx.and_then(|i| v.tab_rects().get(i).copied());
            let now = Instant::now();
            // Painted x per tab before the change: a reorder (左移 / 右移, or a width change)
            // slides the pills from there to their new slots (167 ms point-to-point).
            let prev: Vec<(ContentId, f32)> = v
                .title_bar
                .tabs
                .iter()
                .map(|t| t.id)
                .zip(v.tab_draw_xs(now))
                .collect();
            let old_ids: Vec<ContentId> = v.title_bar.tabs.iter().map(|t| t.id).collect();
            let had_strip = v.title_bar.tabs.len() > 1;
            v.title_bar.tabs = tabs;
            v.active = active;
            if !same_titles {
                // Reorder, rename, or a tab added / removed (merge, tear-off, close): the
                // survivors slide from where they were painted into their new slots (WinUI
                // TabView neighbours moving into the vacated slot); a drag in progress keeps
                // its own provisional positions.
                if v.title_bar.tab_drag.is_none() {
                    v.sync_tab_slides(&prev, now);
                } else if !same_set {
                    v.title_bar.tab_slide.clear();
                    v.title_bar.tab_settle = None;
                }
            }
            if !same_set {
                // Per-id state of tabs that left goes with them; index-keyed hover fades
                // would otherwise replay on whichever neighbour inherited the index.
                let ids: Vec<ContentId> = v.title_bar.tabs.iter().map(|t| t.id).collect();
                v.title_bar.tab_slide.retain(|(id, _)| ids.contains(id));
                if v.title_bar
                    .tab_settle
                    .is_some_and(|(id, _)| !ids.contains(&id))
                {
                    v.title_bar.tab_settle = None;
                }
                v.title_bar.chrome_fades.prune(now, |k| {
                    !matches!(k, ChromeKey::Tab(_) | ChromeKey::TabDrop(_))
                });
                // Closed / merged / detached tabs take their remembered offsets with them.
                v.file_view.scroll_memory.retain(|id, _| ids.contains(id));
                // A pill that just joined a strip fades in (83 ms linear).
                if had_strip || v.title_bar.tabs.len() > 1 {
                    let animate = v.motion.enabled();
                    for id in ids.iter().filter(|id| !old_ids.contains(id)) {
                        v.title_bar
                            .chrome_fades
                            .snap(ChromeKey::TabNew(*id), 1.0, now);
                        v.title_bar
                            .chrome_fades
                            .set(animate, ChromeKey::TabNew(*id), 0.0, now);
                    }
                    v.frames.request();
                }
            }
            if active_changed {
                v.file_view.selected.clear();
                v.file_view.anchor_index = None;
                v.file_view.range_anchor = None;
                v.file_view.focus_visible = false;
                v.file_view.hover = None;
                v.reset_item_fades();
                // Explorer tabs keep their own scroll offset: remember the outgoing tab's and
                // come back to the incoming tab's (0 when it was never shown). The incoming
                // items arrive in `set_items`, which re-applies `scroll_restore`.
                if v.title_bar.tabs.iter().any(|t| t.id == old_active) {
                    v.file_view
                        .scroll_memory
                        .insert(old_active, v.scroll_target());
                }
                let restored = v
                    .file_view
                    .scroll_memory
                    .get(&active)
                    .copied()
                    .unwrap_or(0.0);
                v.file_view.scroll_anim = None;
                v.file_view.scroll_y = restored;
                v.file_view.scroll_restore = Some(restored);
                // A real switch between two existing tabs (click, Ctrl+Tab) — not creation,
                // merge, detach or closing the active tab — gets the content swap and the pill
                // glide. Rolled / animating fences and animations-off snap as before.
                if let (Some(o), Some(n)) = (old_idx, new_idx)
                    && o != n
                    && !v.animation.rolled_up
                    && !v.height_animating()
                    && v.motion.enabled()
                {
                    v.begin_content_swap(if n > o { 1 } else { -1 });
                    // While a drag has already reordered the strip the pressed tab carries the
                    // fill itself; otherwise the pill glides (167 ms decelerate, the Fluent
                    // selection-indicator curve).
                    let dragging = v
                        .title_bar
                        .tab_drag
                        .as_ref()
                        .is_some_and(|d| d.index != d.start_index);
                    if !dragging
                        && let (Some((ox, ow)), Some(&(nx, nw))) = (old_pill, v.tab_rects().get(n))
                    {
                        let now = Instant::now();
                        let tween = |from: f32, to: f32| {
                            v.motion
                                .tween(from, to, motion::FAST, Curve::Decelerate, now)
                        };
                        v.title_bar.pill_anim = Some((tween(ox, nx), tween(ow, nw)));
                        v.frames.request();
                    }
                }
            }
            if !active_changed {
                // A strip refresh with the same active tab must not leave a stale pending
                // offset for a later `set_items`.
                v.file_view.scroll_restore = None;
            }
            if !same_titles || active_changed {
                v.title_bar.tab_hover = None;
                v.title_bar.drop_tab = None;
                let _ = v.redraw_chrome_only();
            }
        });
    }

    /// Portal title decorations and folder double-click behaviour for the fence being shown.
    /// After a tab was torn off by dragging: this (host) window still holds the mouse capture
    /// and from now on moves `hwnd` (the new fence window) with the cursor until release.
    /// `change` restores the original host and order on Escape or right button.
    pub fn take_cancelled_detach(&self) -> bool {
        self.view
            .borrow_mut()
            .as_mut()
            .is_some_and(|v| std::mem::take(&mut v.title_bar.detach_cancelled))
    }

    pub fn begin_remote_drag(&self, hwnd: HWND, change: pecofence_core::TabDetach) {
        let r = window::window_rect(hwnd);
        let pt = window::cursor_pos();
        let mut started = false;
        self.with_view(|v| {
            tracing::debug!(
                pending = v.title_bar.detach_pending,
                offset = ?(pt.x - r.left, pt.y - r.top),
                "begin_remote_drag"
            );
            if !v.title_bar.detach_pending {
                return;
            }
            v.title_bar.detach_pending = false;
            v.title_bar.remote_drag = Some(RemoteDrag {
                hwnd,
                fence: change.detached,
                offset: (pt.x - r.left, pt.y - r.top),
                merge_target: 0,
                merge_x: i32::MIN,
                moved_once: false,
                origin: WindowDragOrigin::Tab(Box::new(change)),
                press: (pt.x, pt.y),
                last_pointer: (pt.x, pt.y),
                pending_pointer: Some((pt.x, pt.y)),
                started: true,
                requests: 1,
                applied: 0,
            });
            v.frames.request();
            started = true;
        });
        if started {
            // Esc with a stationary pointer must reach this window's WM_KEYDOWN: the pointer
            // now rests on the torn-off window, so keep the keyboard focus with the capture
            // (no borrow held: SetFocus re-enters the handler). The GetKeyState poll in
            // WM_MOUSEMOVE stays as the fallback when another thread owns the foreground.
            window::set_focus(self.hwnd());
        }
    }

    /// Highlights (or clears) this window's title as a drag-to-merge target: the wash + ring
    /// fade in over 83 ms and out over 167 ms, and a tabbed strip opens an insertion gap at
    /// the slot under pointer screen `x` (neighbours slide 167 ms). Cheap when nothing changed:
    /// the hint is re-sent for every pointer move along the target.
    pub fn set_merge_hint(&self, on: bool, x: i32) {
        self.with_view(|v| {
            let mut changed = v.set_merge_gap(on.then_some(x));
            if v.title_bar.merge_hint != on {
                v.title_bar.merge_hint = on;
                let (to, dur) = if on {
                    (1.0, motion::FASTER)
                } else {
                    (0.0, motion::FAST)
                };
                v.title_bar
                    .merge_t
                    .retarget(to, v.anim_dur(dur), Curve::Linear, Instant::now());
                changed = true;
            }
            if changed {
                let _ = v.redraw_chrome_only();
            }
        });
    }

    /// Where a fence dropped on this title at pointer screen `x` lands in the strip (the slot
    /// the merge gap sits at); `tabs.len()` = append.
    pub fn merge_slot_at(&self, x: i32) -> usize {
        self.view
            .borrow()
            .as_ref()
            .map_or(usize::MAX, |v| v.merge_slot_at(x))
    }

    /// The content instance currently mounted in this container window.
    pub fn active_fence(&self) -> ContentId {
        self.view
            .borrow()
            .as_ref()
            .map(|v| v.active)
            .expect("live container window has initialized content")
    }

    /// Item whose inline rename edit this window currently shows (see `set_renaming`).
    pub fn renaming_item(&self) -> Option<ItemId> {
        self.view
            .borrow()
            .as_ref()
            .and_then(|v| v.file_view.renaming)
    }

    pub fn is_rolled(&self) -> bool {
        self.view
            .borrow()
            .as_ref()
            .is_some_and(|v| v.animation.rolled_up || v.animation.peeking)
    }

    pub fn icon_size(&self) -> u32 {
        self.view
            .borrow()
            .as_ref()
            .map(|v| v.file_view.icon_size)
            .unwrap_or(48)
    }

    /// Ends a peek without rolling back (the fence stays expanded).
    pub fn commit_expanded(&self) {
        self.with_view(|v| {
            v.animation.peeking = false;
            v.animation.rolled_up = false;
        });
    }

    /// Animates to the rolled/expanded state.
    pub fn set_rolled(&self, rolled: bool) {
        self.with_view(|v| {
            v.animation.peeking = false;
            if v.animation.rolled_up == rolled && v.animation.roll_anim.is_none() {
                return;
            }
            if !rolled && v.animation.expanded_h_px <= v.title_h_px() {
                v.animation.expanded_h_px = v.title_h_px() + (200.0 * v.scale()) as i32;
            }
            v.start_roll_anim(rolled);
        });
    }

    pub fn expanded_height_px(&self) -> i32 {
        self.view
            .borrow()
            .as_ref()
            .map(|v| v.animation.expanded_h_px)
            .unwrap_or(0)
    }

    pub fn set_auto_height(&self, on: bool) {
        self.with_view(|v| v.file_view.auto_height = on);
    }

    pub fn set_locked(&self, on: bool) {
        self.with_view(|v| v.locked = on);
    }

    /// Whether the caption Maximize button shows Restore.
    pub fn set_maximized(&self, on: bool) {
        self.with_view(|v| {
            if v.title_bar.maximized != on {
                v.title_bar.maximized = on;
                let _ = v.redraw_chrome_only();
            }
        });
    }

    /// Re-reads the window's DPI and relayouts if it drifted (logon-time 96-DPI windows).
    pub fn check_dpi(&self) -> bool {
        let hwnd = self.hwnd();
        let dpi = monitors::dpi_for_window(hwnd);
        let mut changed = false;
        self.with_view(|v| {
            if v.apply_dpi(dpi) {
                changed = true;
                v.update_backdrop();
                let (w, h) = window::window_rect_size(hwnd);
                if let Err(e) = v.layout_panels(w, h).and_then(|_| v.redraw()) {
                    tracing::error!(error = %e, "relayout after DPI drift failed");
                }
                v.update_shadow();
            }
        });
        changed
    }

    /// Per-fence material/opacity override (None = follow the global setting).
    pub fn set_appearance(&self, backdrop: Option<BackdropMode>, opacity: f32) {
        self.with_view(|v| {
            if v.backdrop_override != backdrop || (v.opacity - opacity).abs() > f32::EPSILON {
                v.backdrop_override = backdrop;
                v.opacity = opacity;
                apply_system_backdrop(
                    v.hwnd,
                    v.backdrop_mode(),
                    matches!(v.theme.mode, pecofence_render::ThemeMode::Dark),
                );
                v.invalidate_backdrop();
                let _ = v.redraw();
            }
        });
    }

    /// Per-fence colour wash, title colour and title size.
    pub fn set_style(&self, style: FenceStyle) {
        self.with_view(|v| {
            if v.style != style {
                let previous_ink = v.material_foreground().text_primary;
                v.style = style;
                if previous_ink != v.material_foreground().text_primary {
                    let _ = v.redraw();
                } else {
                    let _ = v.redraw_chrome_only();
                }
            }
        });
    }

    /// Frameless widget windows have a zero-height title bar in their own theme copy,
    /// so every title-relative layout, hit test and paint path follows without a
    /// special case. `title_height` is the shared theme's value to restore.
    pub fn set_frameless(&self, frameless: bool, title_height: f32) {
        self.with_view(|v| {
            let height = if frameless { 0.0 } else { title_height };
            if v.frameless == frameless && v.theme.title_height == height {
                return;
            }
            v.frameless = frameless;
            v.theme.title_height = height;
            v.update_grab_handle();
            let (w, h) = window::window_rect_size(v.hwnd);
            let _ = v.layout_panels(w, h);
            let _ = v.redraw();
        });
    }

    /// Title bar height in DIPs as this window draws it (0 for frameless widgets).
    pub fn title_height_dip(&self) -> f32 {
        self.view
            .borrow()
            .as_ref()
            .map_or(0.0, |v| v.theme.title_height)
    }

    /// Widget windows snap live resizing to whole cells of this grid.
    pub fn set_widget_grid(&self, grid: Option<WidgetGrid>) {
        self.with_view(|v| v.widget_grid = grid);
    }

    /// Drops every cached icon (global icon processing changed); they reload lazily.
    pub fn drop_icons(&self) {
        self.with_view(|v| {
            for item in &mut v.file_view.items {
                item.icon = None;
                item.icon_failed = false;
                item.icon_waited = false;
                item.icon_fade = None;
            }
            let _ = v.redraw();
        });
    }

    /// Height the window should have when auto-height is on (None when off / rolled).
    pub fn auto_height_px(&self) -> Option<i32> {
        self.view.borrow().as_ref().and_then(|v| v.auto_height_px())
    }

    /// Applies a new expanded height. `animate` (auto-height following an item change) glides
    /// the bottom edge there over 250 ms; otherwise, or when the animation declines (hidden
    /// window, animations off, roll in progress), the window snaps. The returned rectangle is
    /// the final geometry either way; the caller decides whether it is a user edit or only
    /// a derived projection. The borrow is released before SetWindowPos because WM_SIZE
    /// re-enters the handler.
    pub fn apply_height(&self, height_px: i32, animate: bool) -> RECT {
        let animated = {
            let mut guard = self.view.borrow_mut();
            match guard.as_mut() {
                Some(v) => {
                    v.animation.expanded_h_px = height_px;
                    animate && v.start_height_anim(height_px)
                }
                None => false,
            }
        };
        let mut r = self.window.window_rect();
        r.bottom = r.top + height_px;
        if !animated {
            self.set_bounds(r);
        }
        r
    }
}
