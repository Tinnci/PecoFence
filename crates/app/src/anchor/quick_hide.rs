//! Quick-Hide desktop double-click / marquee detection and desktop icon visibility.

use super::*;

impl DesktopAnchor {
    pub(super) fn set_raw_input_sink(&mut self, on: bool) {
        if on == self.quick.sink_registered {
            return;
        }
        let r = if on {
            rawinput::register_mouse_sink(self.sentinel.hwnd())
        } else {
            rawinput::unregister_mouse_sink()
        };
        match r {
            Ok(()) => {
                self.quick.sink_registered = on;
                tracing::debug!(on, "raw input sink");
            }
            Err(e) => tracing::warn!(on, error = %e, "RegisterRawInputDevices failed"),
        }
    }

    /// `WM_INPUT` on the sentinel: left button down/up on the bare desktop drive quick hide
    /// (double-click) and the marquee → new fence gesture.
    pub(super) fn on_raw_input(&mut self, lparam: isize) {
        let Some(buttons) = rawinput::mouse_buttons_from_wm_input(lparam) else {
            return;
        };
        if buttons.left_up {
            self.on_desktop_button_up();
            // Second click of the double-click released without dragging: toggle now rather
            // than 300 ms later (TIMER_QUICKHIDE stays armed as the fallback for a lost up).
            if let Some(origin) = self.quick.pending_toggle.take() {
                self.sentinel.kill_timer(TIMER_QUICKHIDE);
                if self.quick_hide_drag_started(origin) {
                    tracing::debug!("quick hide cancelled (drag/marquee started)");
                } else {
                    self.toggle_fences_hidden();
                }
            }
        }
        if !buttons.left_down {
            return;
        }
        let pt = window::cursor_pos();
        let hit = desktop::window_from_point(pt.x, pt.y);
        let root = desktop::root_ancestor(hit);
        if self.all_windows().contains(&root) || !self.is_desktop_window(hit) {
            self.quick.pending_click = None;
            self.quick.marquee_origin = None;
            return;
        }
        if !self.quick.fences_hidden {
            self.quick.marquee_origin = Some(pt);
        }
        if !self.quick_hide_enabled {
            return;
        }
        let now = Instant::now();
        let (sx, sy) = rawinput::double_click_slop_px();
        let limit = rawinput::double_click_time_ms() as u128;
        if let Some((t0, p0)) = self.quick.pending_click.take()
            && now.duration_since(t0).as_millis() <= limit
            && (pt.x - p0.x).abs() <= sx.max(4)
            && (pt.y - p0.y).abs() <= sy.max(4)
        {
            tracing::info!(?pt, "double-click on empty desktop → quick hide on release");
            self.quick.pending_toggle = Some(pt);
            self.sentinel.set_timer(TIMER_QUICKHIDE, QUICKHIDE_DELAY_MS);
        } else {
            self.quick.pending_click = Some((now, pt));
        }
    }

    /// Left button released: a large enough drag that started on the bare desktop becomes a
    /// "new fence here" offer. Explorer's own marquee selects nothing while icons are hidden.
    pub(super) fn on_desktop_button_up(&mut self) {
        let Some(origin) = self.quick.marquee_origin.take() else {
            return;
        };
        let pt = window::cursor_pos();
        let w = (pt.x - origin.x).abs();
        let h = (pt.y - origin.y).abs();
        if w < MARQUEE_MIN_PX || h < MARQUEE_MIN_PX {
            return;
        }
        let rect = RECT {
            left: origin.x.min(pt.x),
            top: origin.y.min(pt.y),
            right: origin.x.max(pt.x),
            bottom: origin.y.max(pt.y),
        };
        tracing::info!(?rect, "desktop marquee → offer new fence");
        // A marquee that began with the second click of a double-click is not a quick hide.
        self.quick.pending_toggle = None;
        self.sentinel.kill_timer(TIMER_QUICKHIDE);
        if let Some(cb) = self.on_marquee.as_ref() {
            cb(rect);
        }
    }

    /// The pointer left the double-click spot (twice the drag threshold) since the second
    /// click: the user is dragging a marquee, not asking for a quick hide.
    pub(super) fn quick_hide_drag_started(&self, origin: POINT) -> bool {
        let now = window::cursor_pos();
        let (sx, sy) = window::drag_threshold();
        (now.x - origin.x).abs() > sx * 2 || (now.y - origin.y).abs() > sy * 2
    }

    pub fn fences_hidden(&self) -> bool {
        self.quick.fences_hidden
    }

    /// Applies visibility to every live registered window, including retained HWNDs.
    /// Retired windows unregister before fading out and must never be revived here.
    /// `entrances` only selects the animation; it does not decide visibility.
    pub fn reconcile_visibility(&self, entrances: &[HWND]) {
        for &(fence, shadow) in &self.fences {
            let show = self.peeking
                || !self.quick.fences_hidden
                || self.quick_hide_excluded.contains(&(fence.0 as isize));
            if show {
                if desktop::is_cloaked(fence) {
                    let _ = desktop::set_cloak(fence, false);
                }
                if desktop::is_iconic(fence) {
                    desktop::show_no_activate(fence);
                }
            }
            set_fence_visible(fence, shadow, show, entrances.contains(&fence));
        }
    }

    /// Marks a fence as exempt from quick hide (Fences "排除出快速隐藏").
    pub fn set_quick_hide_excluded(&mut self, hwnd: HWND, excluded: bool) {
        if excluded {
            self.quick_hide_excluded.insert(hwnd.0 as isize);
        } else {
            self.quick_hide_excluded.remove(&(hwnd.0 as isize));
        }
    }

    pub fn toggle_fences_hidden(&mut self) {
        let hide = !self.quick.fences_hidden;
        self.quick.fences_hidden = hide;
        if !hide {
            self.reanchor("fences shown again");
        }
        self.reconcile_visibility(&[]);
        tracing::info!(
            hidden = hide,
            count = self.fences.len(),
            "fences visibility toggled"
        );
    }

    /// Hides the real desktop icons (writing the crash-recovery marker first).
    pub fn hide_desktop_icons(&mut self) -> bool {
        if self.host.is_none() {
            self.host = desktop::resolve_icon_host(self.generation);
        }
        let Some(h) = self.host else { return false };
        if shell_icons::desktop_icons_hidden() {
            if self.icons.marker.exists() {
                // Our previous run (and its watchdog) died without restoring: take ownership
                // again so exit restores the icons; this session's watchdog covers a crash.
                tracing::info!("desktop icons still hidden by our previous run; adopting");
                self.icons.we_hid_them = true;
            } else {
                tracing::info!("desktop icons already hidden by user/other tool; leaving as is");
            }
            return true;
        }
        if let Some(dir) = self.icons.marker.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.icons.marker, b"pecofence hid desktop icons\n");
        match shell_icons::set_desktop_icons_hidden(true, h.def_view, h.host) {
            Some(true) => {
                self.icons.we_hid_them = true;
                tracing::info!("desktop icons hidden (0x7402)");
                true
            }
            other => {
                tracing::warn!(?other, "hiding desktop icons failed");
                let _ = std::fs::remove_file(&self.icons.marker);
                false
            }
        }
    }

    /// Requests hiding; if it cannot be done now (Explorer not ready) keeps retrying from
    /// ensure_anchored until it works or the retry budget is spent.
    pub fn request_hide_desktop_icons(&mut self) -> bool {
        if self.hide_desktop_icons() {
            self.icons.pending = false;
            self.icons.pending_attempts = 0;
            return true;
        }
        self.icons.pending = true;
        self.icons.pending_attempts = 0;
        tracing::warn!("hiding desktop icons failed; will retry when the desktop is ready");
        false
    }

    /// True after the retry budget was exhausted without success (caller should reset the
    /// setting and tell the user).
    pub fn hide_desktop_icons_gave_up(&self) -> bool {
        self.icons.pending && self.icons.pending_attempts >= HIDE_ICONS_MAX_ATTEMPTS
    }

    pub fn cancel_pending_hide(&mut self) {
        self.icons.pending = false;
        self.icons.pending_attempts = 0;
    }

    /// Restores the icons if (and only if) we hid them. Also cancels a pending retry, so turning
    /// the setting off never hides the icons later.
    pub fn restore_desktop_icons(&mut self) {
        self.cancel_pending_hide();
        if !self.icons.we_hid_them {
            return;
        }
        let host = self
            .host
            .or_else(|| desktop::resolve_icon_host(self.generation));
        if let Some(h) = host {
            match shell_icons::set_desktop_icons_hidden(false, h.def_view, h.host) {
                Some(false) => tracing::info!("desktop icons restored"),
                other => {
                    tracing::warn!(?other, "restoring desktop icons failed");
                    // Keep ownership and the crash-recovery marker until restoration
                    // succeeds. Explorer can be restarting or temporarily unresponsive.
                    return;
                }
            }
        } else {
            return;
        }
        self.icons.we_hid_them = false;
        let _ = std::fs::remove_file(&self.icons.marker);
    }

    /// True when a previous run left the marker behind (crashed without restoring).
    pub fn stale_marker_present(&self) -> bool {
        self.icons.marker.exists()
    }
}
