//! Non-client hit-test, activation, and title-row mouse messages.

use crate::commands::FenceCmd;

use super::*;

// Keep DWM materials in their "active" state even though we never activate.
pub(super) fn on_ncactivate_acrylic(
    _h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    Some(window::def_window_proc(hwnd, msg::WM_NCACTIVATE, 1, -1))
}

/// Frameless widgets move by any area that is not one of their controls, like a
/// title bar; the caption path then also gives drag-snapping, merge and the menu.
fn frameless_drag(v: &FenceViewState, x: i32, y: i32) -> bool {
    v.frameless
        && v.panel_host
            .plugin_panel
            .as_ref()
            .is_some_and(|panel| !panel.control_at_client(x, y, v.title_h_px(), v.scale()))
}

pub(super) fn on_nchittest(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, .. } = h;
    let x = msg::lo_i16(lparam);
    let y = msg::hi_i16(lparam);
    // WindowFromPoint & friends send WM_NCHITTEST synchronously while another
    // arm may hold the borrow: degrade to HTCLIENT instead of panicking.
    let Ok(guard) = view.try_borrow() else {
        return Some(msg::HTCLIENT);
    };
    let Some(v) = guard.as_ref() else {
        return Some(msg::HTCLIENT);
    };
    let scale = v.scale();
    let border = (RESIZE_BORDER_DIP * scale).round() as i32;
    let title_h = v
        .committed_chrome_scene()
        .map_or(0, |scene| (scene.height() * scale).round() as i32);
    let rect = window::window_rect(hwnd);
    let left = x - rect.left;
    let top = y - rect.top;
    let right = rect.right - x;
    let bottom = rect.bottom - y;
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if left < 0 || top < 0 || left >= w || top >= h {
        return Some(msg::HTNOWHERE);
    }
    let rolled = v.animation.rolled_up;
    // Tab headers take clicks (switch / drag out); the rest of the title
    // row keeps moving the window.
    // A caption button owns its complete painted box, including the top/right
    // edge of a maximized fence. Other title controls retain resize borders.
    let control = v.title_control_at(left, top);
    if top < title_h
        && super::super::chrome_scene::control_owns_client(
            control,
            left >= border && right > border,
        )
    {
        return Some(msg::HTCLIENT);
    }
    if v.locked {
        // Locked: no resize edges; the title still takes clicks/menus.
        return Some(if top < title_h || frameless_drag(v, left, top) {
            msg::HTCAPTION
        } else {
            msg::HTCLIENT
        });
    }
    if rolled {
        // Title-only (Fences): only the width resizes; the rest of the strip,
        // corners included, moves the window.
        return Some(if left < border {
            msg::HTLEFT
        } else if right <= border {
            msg::HTRIGHT
        } else {
            msg::HTCAPTION
        });
    }
    let code = match (
        left < border,
        right <= border,
        top < border,
        bottom <= border,
    ) {
        (true, _, true, _) => msg::HTTOPLEFT,
        (_, true, true, _) => msg::HTTOPRIGHT,
        (true, _, _, true) => msg::HTBOTTOMLEFT,
        (_, true, _, true) => msg::HTBOTTOMRIGHT,
        (true, _, _, _) => msg::HTLEFT,
        (_, true, _, _) => msg::HTRIGHT,
        (_, _, true, _) => msg::HTTOP,
        (_, _, _, true) => msg::HTBOTTOM,
        _ if top < title_h => msg::HTCAPTION,
        _ if frameless_drag(v, left, top) => msg::HTCAPTION,
        _ => msg::HTCLIENT,
    };
    Some(code)
}

pub(super) fn on_ncmousemove(
    h: &HandlerCtx,
    hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view,
        behavior,
        peek_armed,
        menu_open,
        in_size_move,
        ..
    } = h;
    let mut guard = view.borrow_mut();
    if let Some(v) = guard.as_mut() {
        v.set_mouse_inside(true);
        let is_title = wparam as isize == msg::HTCAPTION;
        let (item, title) = v.set_hover(None, is_title);
        if title {
            let _ = v.redraw_chrome_only();
        }
        if item && !v.animation.rolled_up {
            let _ = v.redraw_content();
        }
        // Click-to-expand pressed and now moving: hand the drag to the
        // system move loop (the press itself was swallowed).
        if let Some((px, py)) = v.animation.click_pending
            && window::key_down(msg::VK_LBUTTON)
        {
            let (tx, ty) = window::drag_threshold();
            let (cx, cy) = (msg::lo_i16(lparam), msg::hi_i16(lparam));
            if (cx - px).abs() > tx || (cy - py).abs() > ty {
                v.animation.click_pending = None;
                drop(guard);
                window::send_message(
                    hwnd,
                    msg::WM_SYSCOMMAND,
                    SC_MOVE_CAPTION,
                    msg::make_lparam(px, py),
                );
                return Some(0);
            }
        }
        if v.animation.rolled_up
            && !v.animation.peeking
            && v.animation.roll_anim.is_none()
            && behavior.hover_peek.get()
            && !behavior.click_to_expand.get()
            && !in_size_move.get()
            && !menu_open.get()
            && !peek_armed.replace(true)
        {
            window::set_timer(hwnd, TIMER_PEEK_OPEN, Tooltip::hover_delay_ms());
        }
        if v.animation.peeking {
            window::kill_timer(hwnd, TIMER_PEEK_CLOSE);
        }
        window::track_mouse_leave_nc(hwnd);
    }
    None
}

pub(super) fn on_ncmouseleave(
    h: &HandlerCtx,
    hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view, peek_armed, ..
    } = h;
    // Leaving the title into the content is not leaving the window; leaving
    // onto a menu / an overlapping fence is, even while the cursor is still
    // inside our RECT.
    let inside = super::pointer_still_inside(hwnd, peek_armed);
    let mut guard = view.borrow_mut();
    if let Some(v) = guard.as_mut() {
        if !inside {
            v.set_mouse_inside(false);
            v.animation.click_pending = None;
        }
        if v.title_bar.title_hover {
            v.title_bar.title_hover = false;
            let _ = v.redraw_chrome_only();
        }
        if v.animation.peeking {
            window::set_timer(hwnd, TIMER_PEEK_CLOSE, PEEK_CLOSE_MS);
        }
    }
    None
}

pub(super) fn on_nclbuttondown(
    h: &HandlerCtx,
    hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view,
        queue,
        behavior,
        peek_armed,
        ..
    } = h;
    // Title press (drag start / click): raise above the other fences once the
    // modal move loop returns. A pending hover-peek must not open inside that
    // loop (SC_MOVE caption press or SC_SIZE edge press alike).
    window::kill_timer(hwnd, TIMER_PEEK_OPEN);
    peek_armed.set(false);
    if let Some(v) = view.borrow_mut().as_mut() {
        v.animation.suppress_dblclk = false;
        v.hide_tip();
        v.cancel_pending_rename();
    }
    queue.push(Command::Fence(FenceCmd::RaiseFence(hwnd)));
    if wparam as isize == msg::HTCAPTION {
        let start = (msg::lo_i16(lparam), msg::hi_i16(lparam));
        let rect = window::window_rect(hwnd);
        let custom = {
            let mut guard = view.borrow_mut();
            if let Some(v) = guard.as_mut() {
                if v.locked {
                    return Some(0);
                }
                if v.theme.is_liquid_glass() {
                    v.animation.height_anim = None;
                    v.title_bar.remote_drag = Some(RemoteDrag {
                        hwnd,
                        fence: v.fence_id,
                        offset: (start.0 - rect.left, start.1 - rect.top),
                        merge_target: 0,
                        merge_x: i32::MIN,
                        moved_once: false,
                        origin: WindowDragOrigin::Caption {
                            rect,
                            click_expand: behavior.click_to_expand.get()
                                && v.animation.rolled_up
                                && !v.animation.peeking
                                && v.animation.roll_anim.is_none(),
                        },
                        press: start,
                        last_pointer: start,
                        pending_pointer: None,
                        started: false,
                        requests: 0,
                        applied: 0,
                    });
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if custom {
            focus_session(view, hwnd);
            window::set_capture(hwnd);
            return Some(0);
        }
    }
    if wparam as isize == msg::HTCAPTION && behavior.click_to_expand.get() {
        // Swallow the press: a release without a drag expands the rolled
        // fence (WM_NCLBUTTONUP); a drag hands over to SC_MOVE.
        let mut guard = view.borrow_mut();
        if let Some(v) = guard.as_mut()
            && v.animation.rolled_up
            && !v.animation.peeking
            && v.animation.roll_anim.is_none()
        {
            v.animation.click_pending = Some((msg::lo_i16(lparam), msg::hi_i16(lparam)));
            return Some(0);
        }
    }
    None
}

pub(super) fn on_nclbuttonup(
    h: &HandlerCtx,
    _hwnd: HWND,
    _wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, queue, .. } = h;
    let fence_id = h.fence_id;
    let expand = view.borrow_mut().as_mut().is_some_and(|v| {
        let e = v.animation.click_pending.take().is_some();
        if e {
            // The next press may arrive as WM_NCLBUTTONDBLCLK; it must not
            // re-roll the fence this click just expanded.
            v.animation.suppress_dblclk = true;
        }
        e
    });
    if expand {
        queue.push(Command::Fence(FenceCmd::ToggleRollUp(fence_id)));
        return Some(0);
    }
    None
}

pub(super) fn on_nclbuttondblclk(
    h: &HandlerCtx,
    _hwnd: HWND,
    wparam: usize,
    _lparam: isize,
) -> Option<isize> {
    let HandlerCtx { view, queue, .. } = h;
    let fence_id = h.fence_id;
    // Frameless widgets have no title bar to roll up into.
    let frameless = view
        .try_borrow()
        .ok()
        .is_some_and(|g| g.as_ref().is_some_and(|v| v.frameless));
    if wparam as isize == msg::HTCAPTION && frameless {
        return Some(0);
    }
    if wparam as isize == msg::HTCAPTION {
        let suppressed = view
            .borrow_mut()
            .as_mut()
            .is_some_and(|v| std::mem::take(&mut v.animation.suppress_dblclk));
        if suppressed {
            // Second half of a double-click on a title that the first click
            // already expanded (click-to-expand): same click, nothing to do.
            return Some(0);
        }
        let was_peeking = view.borrow_mut().as_mut().map(|v| {
            let p = v.animation.peeking;
            v.animation.peeking = false;
            p
        });
        if was_peeking == Some(true) {
            // Already expanded by peek: commit the expanded state.
            queue.push(Command::Fence(FenceCmd::CommitExpanded(fence_id)));
        } else {
            queue.push(Command::Fence(FenceCmd::ToggleRollUp(fence_id)));
        }
        return Some(0);
    }
    None
}

pub(super) fn on_ncrbuttonup(
    h: &HandlerCtx,
    hwnd: HWND,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    let HandlerCtx {
        view,
        queue,
        peek_armed,
        ..
    } = h;
    if wparam as isize == msg::HTCAPTION {
        // The peek must not open under the TrackPopupMenuEx loop.
        window::kill_timer(hwnd, TIMER_PEEK_OPEN);
        peek_armed.set(false);
        let Some(fence) = view
            .try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|v| v.active))
        else {
            return Some(0);
        };
        queue.push(Command::Fence(FenceCmd::FenceMenu {
            fence,
            x: msg::lo_i16(lparam),
            y: msg::hi_i16(lparam),
        }));
        return Some(0);
    }
    None
}
