//! Sizing, moving, window-position, syscommand, and DPI-change messages.

use crate::commands::FenceCmd;

use super::*;

pub(super) fn on_windowposchanging(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    lparam: isize,
) -> Option<isize> {
    if !anchor::is_anchoring() {
        // SAFETY: lparam is the WINDOWPOS of the message being processed.
        unsafe { window::windowpos_deny_zorder_change(lparam) };
    }
    // Prepare the new sampling transform before the HWND moves. The following WM_MOVE
    // finds the same rectangle and only moves the shadow. Resizes remain in WM_SIZE,
    // after the composition surfaces and their rounded clip have the new dimensions.
    if let Ok(mut guard) = h.view.try_borrow_mut()
        && let Some(v) = guard.as_mut()
        && v.theme.is_liquid_glass()
        // SAFETY: this is the WINDOWPOS of the message; fences are top-level windows.
        && let Some(next) = unsafe {
            window::windowpos_move_rect(lparam, window::window_rect(hwnd))
        }
    {
        let started = Instant::now();
        let old_ink = v.material_foreground().text_primary;
        if v.update_backdrop_at(next) {
            if old_ink != v.material_foreground().text_primary || v.row_metrics().is_some() {
                let _ = v.redraw();
            } else {
                let _ = v.redraw_chrome_only();
            }
            tracing::trace!(
                us = started.elapsed().as_micros(),
                "GPU glass move preparation"
            );
        }
    }
    None
}

pub(super) fn on_size(h: &HandlerCtx, hwnd: HWND, _wparam: usize, lparam: isize) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    let started = Instant::now();
    let w = msg::lo_i16(lparam);
    let h = msg::hi_i16(lparam);
    let mut guard = view.borrow_mut();
    if let Some(v) = guard.as_mut() {
        // A window created during early logon may have reported 96 DPI
        // before the display settled; re-read it on every size change.
        v.apply_dpi(monitors::dpi_for_window(hwnd));
        v.update_backdrop();
        let crop_done = Instant::now();
        let drawn = if v.height_animating() {
            // Frame-clock resize: the content surface is frozen at its
            // expanded size; only the chrome (backdrop, rim) follows.
            v.update_shape_clip(w, h)
                .and_then(|_| v.chrome_panel.resize(w, h))
                .and_then(|_| v.draw_chrome_panel())
        } else {
            // The cell grid is re-laid out for the new width: old origins
            // would glide to the wrong places.
            v.snap_item_motion();
            v.layout_panels(w, h).and_then(|_| v.redraw())
        };
        if let Err(e) = drawn {
            tracing::error!(error = %e, "fence resize/redraw failed");
        }
        let draw_done = Instant::now();
        v.update_shadow();
        if tracing::enabled!(target: "pecofence::frame_shape", tracing::Level::TRACE)
            && v.theme.is_liquid_glass()
        {
            let r = window::window_rect(hwnd);
            let origin = window::screen_to_client(
                hwnd,
                pecofence_platform::POINT {
                    x: r.left,
                    y: r.top,
                },
            );
            if let Ok((clip, radius)) = v.motion.rounded_clip_bounds(&v.root) {
                tracing::trace!(
                    target: "pecofence::frame_shape",
                    title = %v.title_bar.title,
                    window_w = r.right - r.left, window_h = r.bottom - r.top,
                    client_w = w, client_h = h,
                    inset_x = -origin.x, inset_y = -origin.y,
                    chrome_w = v.chrome_panel.size_px().0,
                    chrome_h = v.chrome_panel.size_px().1,
                    clip_w = clip.x, clip_h = clip.y,
                    radius_x = radius.x, radius_y = radius.y,
                    peeking = v.animation.peeking,
                    "shape frame"
                );
            }
        }
        tracing::trace!(
            target: "pecofence::render_timing",
            w, h,
            crop_us = crop_done.duration_since(started).as_micros(),
            draw_us = draw_done.duration_since(crop_done).as_micros(),
            shadow_us = draw_done.elapsed().as_micros(),
            "resize stages"
        );
    }
    tracing::trace!(w, h, us = started.elapsed().as_micros(), "WM_SIZE frame");
    Some(0)
}

pub(super) fn on_move(
    h: &HandlerCtx,
    _hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    let mut guard = view.borrow_mut();
    if let Some(v) = guard.as_mut() {
        let old_ink = v.material_foreground().text_primary;
        if v.update_backdrop() {
            if old_ink != v.material_foreground().text_primary
                || v.panel_host.plugin_panel.is_some()
                || (v.theme.is_liquid_glass() && v.row_metrics().is_some())
            {
                // Moving clear glass across a light/dark boundary also changes the icon labels.
                let _ = v.redraw();
            } else {
                let _ = v.redraw_chrome_only();
            }
        }
        v.update_shadow();
    }
    Some(0)
}

pub(super) fn on_entersizemove(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view,
        peek_armed,
        in_size_move,
        rect_at_enter,
        move_start,
        grab_offset,
        merge_target,
        merge_x,
        ..
    } = h;
    in_size_move.set(true);
    // The user owns the rect now: an auto-height settle must not fight it.
    if let Ok(mut guard) = view.try_borrow_mut()
        && let Some(v) = guard.as_mut()
    {
        v.animation.height_anim = None;
    }
    let (r, pt) = (window::window_rect(hwnd), window::cursor_pos());
    let (start_x, start_y) = move_start.take().unwrap_or((pt.x, pt.y));
    rect_at_enter.set(r);
    grab_offset.set((start_x - r.left, start_y - r.top));
    merge_target.set(0);
    merge_x.set(i32::MIN);
    window::kill_timer(hwnd, TIMER_PEEK_OPEN);
    window::kill_timer(hwnd, TIMER_PEEK_CLOSE);
    peek_armed.set(false);
    None
}

pub(super) fn on_exitsizemove(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view,
        queue,
        in_size_move,
        rect_at_enter,
        merge_target,
        ..
    } = h;
    let fence_id = h.fence_id;
    in_size_move.set(false);
    let rect = window::window_rect(hwnd);
    let at_enter = rect_at_enter.get();
    let same_size = (rect.right - rect.left, rect.bottom - rect.top)
        == (
            at_enter.right - at_enter.left,
            at_enter.bottom - at_enter.top,
        );
    // Esc in the system move loop restores the rect but leaves the cursor
    // where it is (possibly on another fence's title): never merge then.
    let cancelled = rect == at_enter || window::key_down(msg::VK_ESCAPE);
    let merge_into = if same_size && !cancelled {
        merge_target_under_cursor(hwnd)
    } else {
        None
    };
    if merge_target.replace(0) != 0 {
        queue.push(Command::Fence(FenceCmd::MergeHint {
            target: HWND(std::ptr::null_mut()),
            x: 0,
        }));
    }
    let peeking = {
        let mut guard = view.borrow_mut();
        match guard.as_mut() {
            Some(v) => {
                // Record the user's height, but never a transient
                // mid-animation one (it would be persisted as expanded_h).
                if !v.animation.rolled_up && !v.height_animating() {
                    v.animation.expanded_h_px = rect.bottom - rect.top;
                }
                v.animation.peeking
            }
            None => false,
        }
    };
    queue.push(Command::Fence(FenceCmd::FenceBoundsChanged {
        fence: fence_id,
        rect,
    }));
    if let Some(into) = merge_into {
        queue.push(Command::Fence(FenceCmd::MergeFence {
            fence: fence_id,
            into,
            x: window::cursor_pos().x,
        }));
    }
    if peeking {
        // The close timer was cancelled on WM_ENTERSIZEMOVE; its arm
        // re-checks the cursor and re-arms while it is still inside.
        window::set_timer(hwnd, TIMER_PEEK_CLOSE, PEEK_CLOSE_MS);
    }
    Some(0)
}

pub(super) fn on_syscommand(
    h: &HandlerCtx,
    _hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    let cmd = (wparam & 0xFFF0) as u32;
    // Desktop fences must never minimize (e.g. from taskbar "Show desktop" / Minimize All).
    if cmd == 0xF020 {
        tracing::info!("blocked SC_MINIMIZE on desktop fence");
        return Some(0);
    }
    let locked = view
        .try_borrow()
        .ok()
        .and_then(|g| g.as_ref().map(|v| v.locked))
        .unwrap_or(false);
    if locked && (cmd == msg::SC_MOVE || cmd == msg::SC_SIZE) {
        return Some(0);
    }
    if cmd == msg::SC_MOVE || cmd == msg::SC_SIZE {
        h.move_start
            .set((wparam == SC_MOVE_CAPTION).then(|| (msg::lo_i16(lparam), msg::hi_i16(lparam))));
    }
    None
}

pub(super) fn on_sizing(
    h: &HandlerCtx,
    _hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    // Fences-style: the width snaps to whole icon columns and the height to
    // whole rows, so a fence never shows a partial column or row.
    let guard = view.try_borrow().ok()?;
    let v = guard.as_ref()?;
    if v.panel_host.plugin_panel.is_some() {
        // Widgets snap to whole fence icon cells.
        let grid = v.widget_grid.filter(|_| !v.animation.rolled_up)?;
        let scale = v.scale();
        let text_scale = v.behavior.text_scale.get();
        drop(guard);
        // SAFETY: lParam is the RECT* being sized for this message.
        let rect = unsafe { &mut *(lparam as *mut RECT) };
        let span = grid.rules.span_for_size(
            (rect.right - rect.left) as f32 / scale,
            (rect.bottom - rect.top) as f32 / scale,
            grid.cell,
            text_scale,
        );
        let (w, h) = span.size(grid.cell);
        let (w, h) = ((w * scale).round() as i32, (h * scale).round() as i32);
        const LEFT_EDGES: [usize; 3] = [1, 4, 7]; // WMSZ_LEFT, TOPLEFT, BOTTOMLEFT
        const TOP_EDGES: [usize; 3] = [3, 4, 5]; // WMSZ_TOP, TOPLEFT, TOPRIGHT
        if LEFT_EDGES.contains(&wparam) {
            rect.left = rect.right - w;
        } else {
            rect.right = rect.left + w;
        }
        if TOP_EDGES.contains(&wparam) {
            rect.top = rect.bottom - h;
        } else {
            rect.bottom = rect.top + h;
        }
        return Some(1);
    }
    let scale = v.scale();
    let metrics = v.grid_metrics();
    let cell_px = (metrics.cell_w * scale).max(1.0);
    let pad_px = metrics.pad_x * 2.0 * scale;
    // Rows (List / Details) have no column rhythm: free width, row-snapped
    // height below the title (+ fixed header).
    let rows_layout = v.row_metrics();
    let (row_px, fixed_px) = match rows_layout {
        Some(rm) => (
            (rm.row_h * scale).max(1.0),
            v.title_h_px() as f32 + (rm.header_h + rm.pad_y * 2.0) * scale + 2.0,
        ),
        None => (
            (metrics.cell_h * scale).max(1.0),
            v.title_h_px() as f32 + metrics.pad_y * 2.0 * scale + 2.0,
        ),
    };
    let rolled = v.animation.rolled_up;
    // "按时间分组" interleaves header bands with the rows: no whole-row rhythm to snap to.
    let grouped = v.file_view.group_by_date && {
        let (cw, _) = v.content_size_px();
        v.layout(cw as f32 / scale).is_grouped()
    };
    let title_h = v.title_h_px();
    drop(guard);
    // SAFETY: lParam is the RECT* being sized for this message.
    let rect = unsafe { &mut *(lparam as *mut RECT) };
    const WMSZ_LEFT: usize = 1;
    const WMSZ_TOP: usize = 3;
    const WMSZ_TOPLEFT: usize = 4;
    const WMSZ_TOPRIGHT: usize = 5;
    const WMSZ_BOTTOMLEFT: usize = 7;
    if rows_layout.is_none() {
        let w = (rect.right - rect.left) as f32;
        let cols = ((w - pad_px) / cell_px).round().max(1.0);
        let snapped = (pad_px + cols * cell_px).round() as i32;
        if matches!(wparam, WMSZ_LEFT | WMSZ_TOPLEFT | WMSZ_BOTTOMLEFT) {
            rect.left = rect.right - snapped;
        } else {
            rect.right = rect.left + snapped;
        }
    }
    if rolled {
        // A rolled fence is exactly one title bar tall whatever edge is
        // dragged (keyboard SC_SIZE can still send top / bottom codes).
        rect.bottom = rect.top + title_h;
    } else if !grouped {
        let h = (rect.bottom - rect.top) as f32;
        let rows = ((h - fixed_px) / row_px).round().max(1.0);
        let snapped_h = (fixed_px + rows * row_px).round() as i32;
        if matches!(wparam, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
            rect.top = rect.bottom - snapped_h;
        } else {
            rect.bottom = rect.top + snapped_h;
        }
    }
    Some(1)
}

pub(super) fn on_moving(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        queue,
        behavior,
        grab_offset,
        merge_target,
        merge_x,
        ..
    } = h;
    // Drag-to-merge: light up the title of the fence under the cursor.
    let target = merge_target_under_cursor(hwnd)
        .map(|h| h.0 as isize)
        .unwrap_or(0);
    // SAFETY: lParam is the RECT* of the window being dragged for this
    // message.
    let rect = unsafe { &mut *(lparam as *mut RECT) };
    // Start from where the cursor says the window is (grab offset kept), not
    // from the previous, possibly snapped, position.
    let pt = window::cursor_pos();
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let (gx, gy) = grab_offset.get();
    rect.left = pt.x - gx;
    rect.top = pt.y - gy;
    rect.right = rect.left + w;
    rect.bottom = rect.top + h;
    // Snapping and merging fight: the 8 px snap would hold the dragged fence
    // at the target's outer edge while the cursor is already on its title.
    // Follow the cursor freely over a target.
    if behavior.snapping.get() && target == 0 {
        // Snap to other fences and the work area (8 px gap, 10 px capture).
        let scale = monitors::dpi_for_window(hwnd).max(96) as f32 / 96.0;
        snap_rect(
            rect,
            hwnd,
            (SNAP_GAP_DIP as f32 * scale) as i32,
            (SNAP_DIST_DIP as f32 * scale) as i32,
        );
    }
    // Re-sent while the pointer moves along a target's strip so the
    // insertion gap follows it (cheap: the target ignores an unchanged slot).
    let target_changed = merge_target.replace(target) != target;
    if target_changed || (target != 0 && merge_x.replace(pt.x) != pt.x) {
        merge_x.set(pt.x);
        queue.push(Command::Fence(FenceCmd::MergeHint {
            target: HWND(target as *mut core::ffi::c_void),
            x: pt.x,
        }));
    }
    Some(1)
}

pub(super) fn on_dpichanged(
    h: &HandlerCtx,
    hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    let new_dpi = msg::lo_u16(wparam) as u32;
    // SAFETY: WM_DPICHANGED's lParam points to a RECT owned by the system for the
    // duration of the message.
    let suggested = unsafe { *(lparam as *const RECT) };
    {
        let mut guard = view.borrow_mut();
        if let Some(v) = guard.as_mut() {
            let old_dpi = v.dpi;
            let effective_dpi = new_dpi.max(96);
            if old_dpi > 0 && new_dpi > 0 && effective_dpi != old_dpi {
                let ratio = effective_dpi as f32 / old_dpi as f32;
                let (gx, gy) = h.grab_offset.get();
                h.grab_offset.set((
                    (gx as f32 * ratio).round() as i32,
                    (gy as f32 * ratio).round() as i32,
                ));
                if let Some(drag) = v.title_bar.remote_drag.as_mut() {
                    drag.offset = (
                        (drag.offset.0 as f32 * ratio).round() as i32,
                        (drag.offset.1 as f32 * ratio).round() as i32,
                    );
                }
            }
            v.apply_dpi(new_dpi);
        }
    }
    let prev_size = window::window_rect_size(hwnd);
    let _ = window::set_window_bounds(
        hwnd,
        suggested.left,
        suggested.top,
        suggested.right - suggested.left,
        suggested.bottom - suggested.top,
    );
    let next_size = window::window_rect_size(hwnd);
    // Windows sends WM_SIZE synchronously when set_window_bounds changes the size,
    // which already updates backdrop, layout, redraw, and shadow. Only run this
    // fallback when the recommended physical size is unchanged.
    if next_size == prev_size
        && let Some(v) = view.borrow_mut().as_mut()
    {
        v.update_backdrop();
        let (w, h) = next_size;
        let drawn = if v.height_animating() {
            // Frame-clock resize: the content surface is frozen at its
            // expanded size; only the chrome (backdrop, rim) follows.
            v.update_shape_clip(w, h)
                .and_then(|_| v.chrome_panel.resize(w, h))
                .and_then(|_| v.draw_chrome_panel())
        } else {
            v.layout_panels(w, h).and_then(|_| v.redraw())
        };
        if let Err(error) = drawn {
            tracing::error!(%error, "redraw after DPI change failed");
        }
        v.update_shadow();
    }
    Some(0)
}
