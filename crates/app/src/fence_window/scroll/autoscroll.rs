//! Per-frame edge auto-scroll during OLE drags and marquee selection.

use super::*;

impl FenceViewState {
    /// Edge auto-scroll bookkeeping for a drag hovering at screen point `pt` (see
    /// `DragScroll`): enters / leaves / re-arms the zone; the scrolling itself runs in `tick`.
    pub(in crate::fence_window) fn update_drag_scroll(&mut self, pt: DragPoint) {
        let r = window::window_rect(self.hwnd);
        let cy = pt.y - r.top;
        let (top, bottom) = self.marquee_band_px();
        let zone_px = (DRAG_SCROLL_ZONE_DIP * self.scale()) as i32;
        let zone = drag_scroll_zone(cy, top, bottom, zone_px).filter(|_| self.scroll_max() > 0.0);
        let Some((dir, depth)) = zone else {
            if self.file_view.drag_scroll.take().is_some() && self.snap_scroll() {
                // Auto-scroll ended between pixels: `content_busy` makes the next tick redraw
                // the content at the snapped offset (nothing else flags the content then).
                self.file_view.content_busy = true;
                self.frames.request();
            }
            return;
        };
        match self.file_view.drag_scroll.as_mut() {
            Some(ds) if ds.dir == dir => {
                ds.depth = depth;
                ds.pt = pt;
            }
            _ => {
                let now = Instant::now();
                self.file_view.drag_scroll = Some(DragScroll {
                    dir,
                    depth,
                    armed_at: now,
                    last: now,
                    pt,
                });
            }
        }
        self.frames.request();
    }

    /// One frame of OLE drag edge auto-scroll. Returns true while it keeps scrolling; pinned
    /// at an end it stops ticking (the next DragOver re-requests a frame).
    pub(in crate::fence_window) fn drag_autoscroll(&mut self, now: Instant) -> bool {
        let Some(ds) = self.file_view.drag_scroll else {
            return false;
        };
        if now.saturating_duration_since(ds.armed_at) < DRAG_SCROLL_ARM {
            if let Some(d) = self.file_view.drag_scroll.as_mut() {
                d.last = now;
            }
            // Still arming: nothing moved, so no redraw — only keep the clock ticking.
            self.frames.request();
            return false;
        }
        let dt = now
            .saturating_duration_since(ds.last)
            .as_secs_f32()
            .min(0.05);
        if let Some(d) = self.file_view.drag_scroll.as_mut() {
            d.last = now;
        }
        let (layout, view_h) = self.scroll_extent();
        let speed = drag_scroll_speed(ds.depth, layout.row_step());
        let old = self.file_view.scroll_y;
        self.file_view.scroll_anim = None;
        self.file_view.scroll_y =
            (old + ds.dir as f32 * speed * dt).clamp(0.0, layout.max_scroll(view_h));
        if self.file_view.scroll_y == old {
            return false;
        }
        // The content moved under a (possibly stationary) pointer: the folder highlight /
        // insertion caret follow the newly exposed rows. The frame's redraw shows it.
        let spot = self.drop_spot_at(ds.pt.x, ds.pt.y, FenceDropHandler::internal().as_ref());
        let (_, chrome_changed) = self.set_drop_feedback(Some(spot));
        if chrome_changed {
            let _ = self.redraw_chrome_only();
        }
        self.note_scroll_activity();
        true
    }

    /// One frame of marquee auto-scroll: a velocity proportional to how far the pointer is
    /// outside the item area, applied per frame so band and items glide. Returns true while
    /// it moved (pinned at an end it stops ticking; the next WM_MOUSEMOVE re-arms).
    pub(in crate::fence_window) fn marquee_autoscroll(&mut self, now: Instant) -> bool {
        let Some(m) = self.file_view.marquee.as_ref() else {
            return false;
        };
        let Some(last) = m.auto_last else {
            return false;
        };
        let (px, py) = m.pointer;
        let (top, bottom) = self.marquee_band_px();
        let overshoot = if py < top {
            py - top
        } else if py > bottom {
            py - bottom
        } else {
            0
        };
        if overshoot == 0 {
            if let Some(m) = self.file_view.marquee.as_mut() {
                m.auto_last = None;
            }
            // Auto-scroll came to rest: land on a whole device pixel (one more redraw).
            return self.snap_scroll();
        }
        let dt = now.saturating_duration_since(last).as_secs_f32().min(0.05);
        let speed = marquee_scroll_speed(overshoot as f32 / self.scale());
        let (layout, view_h) = self.scroll_extent();
        let old = self.file_view.scroll_y;
        self.file_view.scroll_anim = None;
        self.file_view.scroll_y =
            (old + overshoot.signum() as f32 * speed * dt).clamp(0.0, layout.max_scroll(view_h));
        if let Some(m) = self.file_view.marquee.as_mut() {
            m.auto_last = Some(now);
            m.cur = (px, py.clamp(top, bottom));
        }
        if self.file_view.scroll_y == old {
            return false;
        }
        self.note_scroll_activity();
        true
    }
}
