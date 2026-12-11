//! Overlay scrollbar geometry, hit-testing, hover/expand/contract animation, draw, and press handling.

use super::*;

impl FenceViewState {
    /// Overlay scrollbar geometry (None when nothing overflows / rolled).
    pub(in crate::fence_window) fn scrollbar_geometry(&self) -> Option<ScrollbarGeom> {
        self.scrollbar_geometry_for(self.file_view.scroll_y)
    }

    /// Geometry with the thumb placed for `scroll_y` (the glide's destination, for the
    /// track-repeat hit test).
    pub(in crate::fence_window) fn scrollbar_geometry_for(
        &self,
        scroll_y: f32,
    ) -> Option<ScrollbarGeom> {
        if self.animation.rolled_up {
            return None;
        }
        let (layout, view_h) = self.scroll_extent();
        let max_scroll = layout.max_scroll(view_h);
        if max_scroll <= 0.0 {
            return None;
        }
        let band_top = layout.fixed_top();
        let (track_top, track_h) = scrollbar_track(band_top, view_h);
        let content_h = layout.content_height();
        let thumb_h = scrollbar_thumb_h(track_h, view_h, content_h);
        let thumb_y =
            track_top + (track_h - thumb_h) * (scroll_y.clamp(0.0, max_scroll) / max_scroll);
        Some(ScrollbarGeom {
            band_top,
            band_h: view_h,
            track_top,
            track_h,
            thumb_y,
            thumb_h,
            max_scroll,
            view_h,
            content_h,
        })
    }

    /// Scrollbar part under a client-pixel point (the 12 DIP strip along the right edge).
    pub(in crate::fence_window) fn scrollbar_hit(
        &self,
        x_px: i32,
        y_px: i32,
    ) -> Option<(ScrollHit, ScrollbarGeom)> {
        self.scrollbar_hit_for(x_px, y_px, self.file_view.scroll_y)
    }

    pub(in crate::fence_window) fn scrollbar_hit_for(
        &self,
        x_px: i32,
        y_px: i32,
        scroll_y: f32,
    ) -> Option<(ScrollHit, ScrollbarGeom)> {
        let title_h = self.title_h_px();
        if y_px < title_h {
            return None;
        }
        let g = self.scrollbar_geometry_for(scroll_y)?;
        let scale = self.scale();
        let (cw, _) = self.content_size_px();
        let x = x_px as f32 / scale;
        let y = (y_px - title_h) as f32 / scale;
        if x < cw as f32 / scale - SCROLLBAR_HOT_DIP || y < g.band_top || y > g.band_top + g.band_h
        {
            return None;
        }
        // The arrow buttons are hit even while the bar rests thin (WinUI keeps them in the
        // tree at opacity 0); the press itself expands the bar at once.
        let hit = if y < g.track_top {
            ScrollHit::ArrowUp
        } else if y > g.track_top + g.track_h {
            ScrollHit::ArrowDown
        } else if y < g.thumb_y {
            ScrollHit::TrackAbove
        } else if y > g.thumb_y + g.thumb_h {
            ScrollHit::TrackBelow
        } else {
            ScrollHit::Thumb
        };
        Some((hit, g))
    }

    /// The bar to draw: width, alpha, the track / arrow reveal and the arrow hover fades
    /// sampled from their tweens (None once faded out).
    pub(in crate::fence_window) fn scrollbar_draw(&self) -> Option<ScrollbarDraw> {
        let g = self.scrollbar_geometry()?;
        let now = Instant::now();
        let alpha = self.file_view.sb_alpha.value_at(now);
        if alpha <= 0.0 {
            return None;
        }
        // Win32 button semantics: the pressed fill shows only while the pointer is on the
        // held button (the repeat pauses off it too).
        let pressed = |h: ScrollHit| {
            self.file_view.page_repeat == Some(h) && self.file_view.sb_pointer == Some(h)
        };
        Some(ScrollbarDraw {
            thumb_y: g.thumb_y,
            thumb_h: g.thumb_h,
            width: self.file_view.sb_width.value_at(now),
            alpha,
            parts: self.file_view.sb_parts.value_at(now),
            band_top: g.band_top,
            band_h: g.band_h,
            arrow_hover: [
                self.file_view
                    .sb_arrow_fades
                    .value(&ScrollHit::ArrowUp, now),
                self.file_view
                    .sb_arrow_fades
                    .value(&ScrollHit::ArrowDown, now),
            ],
            arrow_pressed: [pressed(ScrollHit::ArrowUp), pressed(ScrollHit::ArrowDown)],
        })
    }

    /// Pointer over scrollbar part `hit` (None = off the bar): keeps the hot zone (expand /
    /// contract delays) and the arrow buttons' PointerOver fades (83 ms) current. Returns
    /// whether the pointer is on the bar.
    pub(in crate::fence_window) fn set_scrollbar_pointer(
        &mut self,
        hit: Option<ScrollHit>,
    ) -> bool {
        self.set_scrollbar_zone(hit.is_some());
        let now = Instant::now();
        let animate = self.motion.enabled();
        for arrow in [ScrollHit::ArrowUp, ScrollHit::ArrowDown] {
            // Hover only while nothing else on the bar is held (a thumb drag passing over a
            // button must not light it).
            let on = hit == Some(arrow)
                && self.file_view.scroll_drag.is_none()
                && self.file_view.page_repeat.is_none_or(|h| h == arrow);
            self.file_view
                .sb_arrow_fades
                .set(animate, arrow, on as u8 as f32, now);
        }
        if std::mem::replace(&mut self.file_view.sb_pointer, hit) != hit
            && (self.file_view.page_repeat.is_some() || self.file_view.sb_arrow_fades.busy(now))
        {
            self.start_scrollbar_anim();
        }
        hit.is_some()
    }

    /// Thumb held (drag) or track held (page repeat): WinUI Pressed = expanded, no delays.
    pub(in crate::fence_window) fn scrollbar_pressed(&self) -> bool {
        self.file_view.scroll_drag.is_some() || self.file_view.page_repeat.is_some()
    }

    pub(in crate::fence_window) fn start_scrollbar_anim(&mut self) {
        self.file_view.sb_busy = true;
        self.frames.request();
    }

    /// Fades the indicator towards what `scrollbar_visible` says (83 ms linear, WinUI
    /// ScrollBarOpacityChangeDuration). Cheap when nothing changes: called at draw time too.
    pub(in crate::fence_window) fn sync_scrollbar_alpha(&mut self) {
        let want = if self.scrollbar_visible() { 1.0 } else { 0.0 };
        if (self.file_view.sb_alpha.target() - want).abs() < f32::EPSILON {
            return;
        }
        let dur = self.anim_dur(motion::FASTER);
        self.file_view
            .sb_alpha
            .retarget(want, dur, Curve::Linear, Instant::now());
        self.start_scrollbar_anim();
    }

    /// Widens / narrows the thumb (167 ms decelerate, WinUI ScrollBarExpand/ContractDuration);
    /// the track fill and arrow buttons fade in / out alongside (83 ms linear,
    /// ScrollBarOpacityChangeDuration).
    pub(in crate::fence_window) fn scrollbar_width_to(&mut self, width: f32) {
        if (self.file_view.sb_width.target() - width).abs() < f32::EPSILON {
            return;
        }
        let now = Instant::now();
        let dur = self.anim_dur(motion::FAST);
        self.file_view
            .sb_width
            .retarget(width, dur, Curve::Decelerate, now);
        let parts = if width >= ScrollbarDraw::EXPANDED_WIDTH {
            1.0
        } else {
            0.0
        };
        self.file_view
            .sb_parts
            .retarget(parts, self.anim_dur(motion::FASTER), Curve::Linear, now);
        self.start_scrollbar_anim();
    }

    /// Pointer entered / left the 12 DIP hot zone: arms the WinUI begin delays (0.4 s before
    /// expanding, 0.5 s before contracting); re-entering within the contract delay cancels it
    /// so the bar stays wide. Safe while the bar is pressed: a press keeps it wide, so
    /// leaving the zone mid-drag only records the fact (`end_scrollbar_press` uses it). With
    /// animations off the width changes at once: the delays belong to the XAML expand /
    /// contract storyboards, which are disabled along with the motion.
    pub(in crate::fence_window) fn set_scrollbar_zone(&mut self, inside: bool) {
        if self.file_view.scrollbar_hot == inside {
            return;
        }
        self.file_view.scrollbar_hot = inside;
        let immediate = !self.motion.enabled();
        if inside {
            window::kill_timer(self.hwnd, TIMER_SCROLLBAR_CONTRACT);
            if self.file_view.sb_width.target() < ScrollbarDraw::EXPANDED_WIDTH
                && self.scrollbar_geometry().is_some()
            {
                if immediate {
                    self.scrollbar_width_to(ScrollbarDraw::EXPANDED_WIDTH);
                } else {
                    window::set_timer(self.hwnd, TIMER_SCROLLBAR_EXPAND, SCROLLBAR_EXPAND_BEGIN_MS);
                }
            }
        } else {
            window::kill_timer(self.hwnd, TIMER_SCROLLBAR_EXPAND);
            if !self.scrollbar_pressed()
                && self.file_view.sb_width.target() > ScrollbarDraw::REST_WIDTH
            {
                if immediate {
                    self.scrollbar_width_to(ScrollbarDraw::REST_WIDTH);
                } else {
                    window::set_timer(
                        self.hwnd,
                        TIMER_SCROLLBAR_CONTRACT,
                        SCROLLBAR_CONTRACT_BEGIN_MS,
                    );
                }
            }
        }
        self.sync_scrollbar_alpha();
    }

    /// Thumb or track pressed: expands at once (a press must not wait out the hover delay).
    pub(in crate::fence_window) fn scrollbar_press(&mut self) {
        window::kill_timer(self.hwnd, TIMER_SCROLLBAR_EXPAND);
        window::kill_timer(self.hwnd, TIMER_SCROLLBAR_CONTRACT);
        self.scrollbar_width_to(ScrollbarDraw::EXPANDED_WIDTH);
        self.note_scroll_activity();
    }

    /// Press on the overlay scrollbar (WM_LBUTTONDOWN, or the second click of a rapid pair
    /// arriving as WM_LBUTTONDBLCLK): starts a thumb drag, or pages once on the track and
    /// arms the auto-repeat. Returns None when the point is off the bar; otherwise whether the
    /// caller — with no borrow held — must start the repeat timer besides taking capture.
    pub(in crate::fence_window) fn press_scrollbar(
        &mut self,
        x_px: i32,
        y_px: i32,
    ) -> Option<bool> {
        let (hit, g) = self.scrollbar_hit(x_px, y_px)?;
        let repeat = match hit {
            ScrollHit::Thumb => {
                // A glide in flight would fight the thumb: stop it.
                self.file_view.scroll_anim = None;
                self.snap_scroll();
                self.file_view.scroll_drag = Some(ScrollDrag {
                    start_y_px: y_px,
                    start_scroll: self.file_view.scroll_y,
                });
                false
            }
            // Track: one animated page now, then auto-repeat while held (TIMER_SCROLL_REPEAT)
            // until the thumb reaches the pointer. Arrow buttons: one row, repeating while
            // held (RepeatButton, 50 ms interval).
            ScrollHit::TrackAbove
            | ScrollHit::TrackBelow
            | ScrollHit::ArrowUp
            | ScrollHit::ArrowDown => {
                let step = scroll_step_for(hit, g.view_h, self.scroll_extent().0.row_step());
                self.scroll_to(self.scroll_target() + step, motion::SLOW);
                self.file_view.page_repeat = Some(hit);
                self.set_scrollbar_pointer(Some(hit));
                true
            }
        };
        self.file_view.scrollbar_hot = true;
        self.scrollbar_press();
        let _ = self.redraw_content();
        Some(repeat)
    }

    /// Ends a thumb drag / track repeat (release, capture loss, Escape): the contract delay
    /// starts now unless the pointer is still on the bar, and the hide countdown restarts.
    /// Returns whether one was running.
    pub(in crate::fence_window) fn end_scrollbar_press(&mut self) -> bool {
        let had = self.file_view.scroll_drag.take().is_some()
            | self.file_view.page_repeat.take().is_some();
        if had {
            self.snap_scroll();
            window::kill_timer(self.hwnd, TIMER_SCROLL_REPEAT);
            if !self.file_view.scrollbar_hot {
                window::set_timer(
                    self.hwnd,
                    TIMER_SCROLLBAR_CONTRACT,
                    SCROLLBAR_CONTRACT_BEGIN_MS,
                );
            }
            self.note_scroll_activity();
        }
        had
    }

    /// Whether the inactive-scrollbar rule wants the indicator shown: pointer over the fence
    /// or the bar, bar held, or activity within the last 2 s (`sync_scrollbar_alpha` fades
    /// towards this).
    pub(in crate::fence_window) fn scrollbar_visible(&self) -> bool {
        if !self.behavior.hide_inactive_scrollbar.get() {
            return true;
        }
        self.mouse_inside
            || self.file_view.scrollbar_hot
            || self.scrollbar_pressed()
            || self
                .file_view
                .last_scroll
                .is_some_and(|t| t.elapsed().as_millis() < SCROLLBAR_LINGER_MS as u128)
    }
}
