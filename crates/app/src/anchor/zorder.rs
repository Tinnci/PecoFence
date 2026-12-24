//! Desktop z-order anchoring, Peek banding, and Show-Desktop recovery.

use super::*;

impl DesktopAnchor {
    /// Peek in progress: keep every fence (and shadow) in the topmost band, ordered like
    /// `fences` (last = on top). Used instead of host insertion while `peeking`, so windows
    /// created / detached / raised mid-peek end up above the dimmer instead of behind it.
    pub(super) fn place_peek_band(&mut self) {
        self.with_anchoring(|s| {
            for (f, shadow) in s.fences.clone() {
                for h in std::iter::once(f).chain(shadow) {
                    // Fences created during the peek (resync_windows) are not topmost yet.
                    let _ = desktop::set_topmost(h, true);
                }
                let _ = desktop::raise_in_band(f);
                if let Some(sh) = shadow {
                    let _ = desktop::insert_after(sh, f);
                }
            }
        });
    }

    /// Re-resolves the icon host and re-inserts every fence (and the sentinel) above it.
    pub fn reanchor(&mut self, reason: &str) {
        if self.peeking {
            // Fences live in the topmost band during Peek; insert_above / send_to_bottom would
            // strip WS_EX_TOPMOST and drop them behind the dimmer. Re-apply the peek band
            // instead. (`set_peek(false)` clears `peeking` before calling us, so the restore
            // path still does the normal desktop-band placement.)
            tracing::debug!(reason, "reanchor during peek: reordering in topmost band");
            self.place_peek_band();
            return;
        }
        let resolved = desktop::resolve_icon_host(self.generation);
        if resolved != self.host {
            tracing::info!(reason, old = ?self.host, new = ?resolved, "icon host changed");
            self.host = resolved;
        } else {
            tracing::debug!(reason, "reanchor");
        }
        let Some(host) = self.host else {
            tracing::warn!("no icon host found; falling back to HWND_BOTTOM");
            self.with_anchoring(|s| {
                for w in s.all_windows() {
                    let _ = desktop::send_to_bottom(w);
                }
            });
            return;
        };
        let host_topmost = desktop::is_topmost(host.host);
        if host_topmost || self.show_desktop_topmost {
            self.promote_above_raised_host(reason);
            return;
        }
        self.with_anchoring(|s| {
            let mode = s.mode;
            let place = |w: HWND| -> Result<()> {
                match mode {
                    ZMode::InsertAboveHost => desktop::insert_above(w, host.host),
                    ZMode::HwndBottom => desktop::send_to_bottom(w),
                }
            };
            let _ = place(s.sentinel.hwnd());
            // Each fence is inserted directly above the host, so the *last* one placed ends up
            // lowest. Iterate in reverse: the end of `fences` (newest / last raised) is on top.
            for (f, shadow) in s.fences.clone().into_iter().rev() {
                if desktop::is_iconic(f) {
                    desktop::show_no_activate(f);
                }
                if let Err(e) = place(f) {
                    tracing::warn!(hwnd = ?f, error = %e, "anchor SetWindowPos failed");
                }
                if let Some(sh) = shadow {
                    let _ = desktop::insert_after(sh, f);
                }
            }
        });
        // On Windows 11 24H2, clicking the bottom-right "Show desktop" button raises Progman
        // above the entire normal z-order band (even when `is_topmost(Progman)` reports false or
        // switches asynchronously), so `HWND_TOP` in the normal band leaves fences stuck below
        // Progman. Promote to `WS_EX_TOPMOST` while Show Desktop is active; cleared as soon as
        // a normal app takes foreground or Progman drops back down.
        if self.behavior == ShowDesktopBehavior::KeepVisible
            && !self.fences.is_empty()
            && self.desktop_is_raised_over_us()
        {
            self.promote_above_raised_host(reason);
        }
    }

    pub(super) fn clear_show_desktop_topmost(&mut self, reason: &str) {
        if !self.show_desktop_topmost {
            return;
        }
        self.with_anchoring(|s| {
            for w in s.all_windows() {
                let _ = desktop::set_topmost(w, false);
            }
        });
        self.show_desktop_topmost = false;
        tracing::info!(reason, "cleared show-desktop topmost promotion");
    }

    pub(super) fn promote_above_raised_host(&mut self, reason: &str) {
        if !self.show_desktop_topmost {
            tracing::info!(
                reason,
                "promoting fences to topmost band above raised desktop host"
            );
        }
        self.show_desktop_topmost = true;
        self.with_anchoring(|s| {
            let _ = desktop::set_topmost(s.sentinel.hwnd(), true);
            for (f, shadow) in s.fences.clone().into_iter().rev() {
                if desktop::is_iconic(f) {
                    desktop::show_no_activate(f);
                }
                let _ = desktop::set_topmost(f, true);
                if let Some(sh) = shadow {
                    let _ = desktop::set_topmost(sh, true);
                    let _ = desktop::insert_after(sh, f);
                }
            }
        });
    }

    pub(super) fn with_anchoring(&mut self, f: impl FnOnce(&mut Self)) {
        ANCHORING.with(|a| a.set(true));
        f(self);
        ANCHORING.with(|a| a.set(false));
    }

    /// Is `hwnd`'s root window the desktop icon host (or another Explorer desktop window)?
    pub(super) fn is_desktop_window(&self, hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let root = desktop::root_ancestor(hwnd);
        if let Some(h) = self.host
            && root == h.host
        {
            return true;
        }
        let cls = desktop::class_name(root);
        (cls == "Progman" || cls == "WorkerW")
            && desktop::window_pid(root) == desktop::window_pid(desktop::shell_window())
    }

    /// Have our windows ended up *below* the host? (Explorer raised the desktop.)
    pub(super) fn desktop_is_raised_over_us(&self) -> bool {
        let Some(h) = self.host else { return false };
        desktop::is_below(h.host, SENTINEL_CLASS) || desktop::is_below(h.host, FENCE_CLASS)
    }

    /// Are all our windows directly above the host (contiguous block ending at host)?
    pub(super) fn is_anchored(&self) -> bool {
        let Some(h) = self.host else { return false };
        if self.show_desktop_topmost {
            // While Show Desktop keeps Progman raised in its shell band, our fences stay
            // promoted in the topmost band; system surfaces may sit between them and Progman.
            return !self.desktop_is_raised_over_us();
        }
        let ours = self.all_windows();
        let windows = desktop::top_level_windows();
        let Some(host_index) = windows.iter().position(|&w| w == h.host) else {
            return false;
        };
        let mut remaining = ours.len();
        for &cursor in windows[..host_index].iter().rev() {
            if ours.contains(&cursor) {
                remaining -= 1;
                if remaining == 0 {
                    return true;
                }
            } else if desktop::has_visible_surface(cursor) {
                return false;
            }
        }
        false
    }

    /// Taskbar "Show desktop" (bottom-right click) and Win+D minimize app windows even when
    /// foreground stays on `Shell_TrayWnd`. Re-anchor immediately and run the fast retry ladder
    /// so fences stay visible above the raised desktop host.
    pub(super) fn on_minimize_event(&mut self) {
        if self.peeking || self.behavior == ShowDesktopBehavior::HideWithDesktop {
            return;
        }
        let raised = self.desktop_is_raised_over_us();
        let anchored = self.is_anchored();
        if raised || !anchored {
            tracing::info!(
                raised,
                anchored,
                zorder = %self.zorder_report(false),
                "minimize event triggered reanchor"
            );
        }
        self.ensure_anchored("minimize");
        self.retry_step = 0;
        self.sentinel.set_timer(TIMER_RETRY, RETRY_DELAYS_MS[0]);
    }

    pub fn on_foreground(&mut self, hwnd: HWND) {
        if let Some(callback) = self.on_foreground_changed.as_ref() {
            callback();
        }
        let root = desktop::root_ancestor(hwnd);
        let cls = desktop::class_name(root);
        // Transient Windows 11 snap/task-switcher surfaces are not foreign applications.
        // They may hand focus back without sending a second foreground event.
        if cls == "XamlExplorerHostIslandWindow" {
            return;
        }
        if self.peeking {
            // Peek is a glance: the first foreign window that comes to the front ends it. Our
            // own windows (fences, dimmer, rename popup, menus) do not.
            let ours = cls == FENCE_CLASS
                || cls == SENTINEL_CLASS
                || cls.starts_with("PecoFence.")
                || cls == "#32768";
            if !ours && !root.0.is_null() {
                tracing::debug!(%cls, "foreground changed during peek; ending it");
                if let Some(cb) = self.on_peek_interrupted.as_ref() {
                    cb();
                }
            }
            return;
        }
        let is_desktop = self.is_desktop_window(hwnd);
        let raised = self.desktop_is_raised_over_us();
        let anchored = self.is_anchored();
        if is_desktop || raised || self.show_desktop_active || !anchored {
            tracing::info!(
                ?hwnd,
                %cls,
                is_desktop,
                raised,
                anchored,
                show_desktop = self.show_desktop_active,
                "foreground desktop/shell transition"
            );
        } else if cls == "Shell_TrayWnd" {
            tracing::debug!(
                ?hwnd,
                %cls,
                is_desktop,
                raised,
                anchored,
                show_desktop = self.show_desktop_active,
                "foreground desktop/shell transition"
            );
        } else {
            tracing::debug!(?hwnd, %cls, is_desktop, raised, "foreground changed");
        }

        if is_desktop {
            self.set_raw_input_sink(true);
            self.quick.pending_click = Some((Instant::now(), window::cursor_pos()));
        } else {
            self.set_raw_input_sink(false);
            self.quick.pending_click = None;
            self.quick.marquee_origin = None;
        }

        if is_desktop && raised {
            if !self.show_desktop_active {
                tracing::info!("show-desktop detected (desktop raised above fences)");
            }
            self.show_desktop_active = true;
            if self.behavior == ShowDesktopBehavior::HideWithDesktop {
                return;
            }
        } else if !is_desktop && (self.show_desktop_active || self.show_desktop_topmost) {
            if self.show_desktop_active {
                tracing::info!("show-desktop ended");
                self.show_desktop_active = false;
            }
            if self.show_desktop_topmost && cls != "Shell_TrayWnd" {
                self.clear_show_desktop_topmost(&cls);
            }
        }

        // Explorer may reorder the host slightly after the foreground event, so verify now and
        // again on a short retry ladder.
        self.ensure_anchored("foreground");
        self.retry_step = 0;
        self.sentinel.set_timer(TIMER_RETRY, RETRY_DELAYS_MS[0]);
    }

    /// Peek (Fences Win+Space): float every fence into the topmost band above `over` (the
    /// dimmer windows, if any) and pause anchoring; `false` restores the desktop z-band.
    pub fn set_peek(&mut self, on: bool, over: &[HWND]) {
        if on == self.peeking {
            return;
        }
        self.peeking = on;
        if on {
            self.with_anchoring(|s| {
                for w in over {
                    let _ = desktop::set_topmost(*w, true);
                }
                for (f, shadow) in s.fences.clone() {
                    for h in std::iter::once(f).chain(shadow) {
                        let _ = desktop::set_topmost(h, true);
                    }
                    let _ = desktop::raise_in_band(f);
                    if let Some(sh) = shadow {
                        let _ = desktop::insert_after(sh, f);
                    }
                }
            });
            tracing::info!(count = self.fences.len(), "peek on");
        } else {
            self.with_anchoring(|s| {
                for (f, shadow) in s.fences.clone() {
                    for h in std::iter::once(f).chain(shadow) {
                        let _ = desktop::set_topmost(h, false);
                    }
                }
            });
            self.show_desktop_topmost = false;
            self.reanchor("peek off");
            tracing::info!("peek off");
        }
        // Restore from current policy, including windows/exclusions changed during Peek.
        self.reconcile_visibility(&[]);
    }

    /// Re-anchors only if the host changed or our block is no longer directly above it.
    pub(super) fn ensure_anchored(&mut self, reason: &str) {
        if self.peeking {
            return;
        }
        // A hide that failed at startup (desktop not ready) is retried on every tick, not only
        // when the z-order is off, so the setting converges with reality without a toggle.
        if self.icons.pending && self.icons.pending_attempts < HIDE_ICONS_MAX_ATTEMPTS {
            self.icons.pending_attempts += 1;
            if self.hide_desktop_icons() {
                tracing::info!(
                    attempts = self.icons.pending_attempts,
                    "desktop icons hidden on retry"
                );
                self.icons.pending = false;
                self.icons.pending_attempts = 0;
            }
        }
        let resolved = desktop::resolve_icon_host(self.generation);
        if resolved != self.host || !self.is_anchored() {
            #[derive(Debug)]
            #[allow(dead_code)]
            struct FirstFenceState {
                hwnd: HWND,
                visible: bool,
                iconic: bool,
                cloaked: bool,
            }
            let first_fence = self.fences.first().map(|(f, _)| FirstFenceState {
                hwnd: *f,
                visible: desktop::is_visible(*f),
                iconic: desktop::is_iconic(*f),
                cloaked: desktop::is_cloaked(*f),
            });
            tracing::info!(
                reason,
                host_changed = resolved != self.host,
                ?first_fence,
                "reanchoring desktop fences"
            );
            self.reanchor(reason);
            self.reconcile_visibility(&[]);
            if !self.is_anchored() {
                tracing::warn!(
                    reason,
                    zorder = %self.zorder_report(false),
                    "fences still not anchored after reanchor"
                );
            }
        }
    }
}
