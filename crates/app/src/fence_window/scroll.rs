//! Scroll offset and glide, overlay scrollbar geometry / hit / draw / press, wheel step, and the per-frame auto-scrolls (marquee edge, OLE drag edge).

use crate::commands::FenceCmd;

use super::*;

mod autoscroll;
mod math;
mod scrollbar;

pub(in crate::fence_window) use math::*;

impl FenceViewState {
    /// Scrollable layout and viewport height (DIPs) of the content panel. While the fence is
    /// rolled up the panel is 1 px tall, so the viewport is the remembered expanded height
    /// instead: the offset the user left stays within the real range and the fence unrolls
    /// exactly where it was (a collapsed container has no viewport of its own).
    pub(super) fn scroll_extent(&self) -> (ItemLayout, f32) {
        let scale = self.scale();
        let (cw, ch) = self.content_size_px();
        let layout = self.layout(cw as f32 / scale);
        let ch = if self.animation.rolled_up && self.animation.roll_anim.is_none() {
            let title_h = self.title_h_px();
            self.animation.expanded_h_px.max(title_h + 40) - title_h
        } else {
            ch
        };
        let view_h = (ch as f32 / scale - layout.fixed_top()).max(1.0);
        (layout, view_h)
    }

    pub(super) fn scroll_max(&self) -> f32 {
        let (layout, view_h) = self.scroll_extent();
        layout.max_scroll(view_h)
    }

    /// Where the scroll offset is heading: the glide's destination while one runs, else the
    /// offset itself. Input that adds to the scroll adds to this, so notches accumulate.
    pub(super) fn scroll_target(&self) -> f32 {
        self.file_view
            .scroll_anim
            .map_or(self.file_view.scroll_y, |t| t.target())
    }

    /// Animated scroll to `target` (clamped to the content): WinUI ScrollPresenter's glide,
    /// 5 ms per DIP within 50..=1000 ms then capped at `cap`, decelerate (0,0,0,1). A running
    /// glide is retargeted from its current value so the motion stays continuous. A zero `cap`
    /// means "apply on the next frame, no glide" (precision-touchpad deltas tracking 1:1); the
    /// frame clock still coalesces a 120 Hz stream into one redraw per compositor frame. With
    /// animations off the offset snaps at once and `scroll_anim` stays None (callers redraw).
    pub(super) fn scroll_to(&mut self, target: f32, cap: Duration) {
        if self.animation.rolled_up && self.animation.roll_anim.is_none() {
            // Nothing to scroll: the content is hidden and must reappear where it was.
            return;
        }
        // Every glide ends on a whole device pixel (WinUI ScrollPresenter pixel-snaps at
        // rest), so icons and hairlines are crisp once the motion stops.
        let target = snap_offset(target, self.scale()).clamp(0.0, self.scroll_max());
        if (target - self.scroll_target()).abs() > 0.01 {
            self.dismiss_rename_for_scroll();
        }
        let now = Instant::now();
        let dist = (target - self.file_view.scroll_y).abs();
        // Every scroll input counts as activity, including one pinned at an end: WinUI shows
        // the indicator on any wheel notch, so a hidden bar reappears even at the boundary.
        self.note_scroll_activity();
        if !self.motion.enabled() {
            self.file_view.scroll_anim = None;
            if dist > 0.0 {
                self.file_view.scroll_y = target;
                self.request_hover_refresh();
            }
            return;
        }
        if self.file_view.scroll_anim.is_none() && dist < 0.01 {
            return;
        }
        let dur = scroll_anim_duration(dist, cap);
        match self.file_view.scroll_anim.as_mut() {
            Some(t) if !t.is_done(now) => t.retarget(target, dur, Curve::Decelerate, now),
            _ => {
                self.file_view.scroll_anim = Some(Tween::new(
                    self.file_view.scroll_y,
                    target,
                    dur,
                    Curve::Decelerate,
                    now,
                ));
            }
        }
        self.frames.request();
    }

    /// The user scrolled the content while the inline rename edit was open: commit it
    /// (comctl32 ListView dismisses label edit on scroll) instead of leaving the popup
    /// floating over the wrong row. Taking `renaming` here keeps a second notch from posting
    /// again; the popup itself closes from the command loop, outside this borrow.
    pub(super) fn dismiss_rename_for_scroll(&mut self) {
        if self.file_view.renaming.take().is_some() {
            self.queue
                .push(Command::Fence(FenceCmd::EndItemRename { commit: true }));
        }
    }

    /// Rounds the offset to a whole device pixel and clamps it (WinUI ScrollPresenter rests on
    /// pixel boundaries). Returns whether it changed.
    pub(super) fn snap_scroll(&mut self) -> bool {
        let old = self.file_view.scroll_y;
        self.file_view.scroll_y = snap_offset(old, self.scale()).clamp(0.0, self.scroll_max());
        self.file_view.scroll_y != old
    }

    /// Scrolls so item `index` is fully visible (relative to where the offset is heading):
    /// animated for keyboard navigation, immediate when the caller needs final geometry now.
    pub(super) fn scroll_into_view(&mut self, index: usize, animate: bool) {
        let (layout, view_h) = self.scroll_extent();
        let cell = layout.cell(index);
        // The first item of a "按时间分组" section brings its header along.
        let top = layout.group_header_of(index).map_or(cell.y, |h| h.y);
        let base = self.scroll_target();
        let target = if top < base {
            top - layout.top_pad()
        } else if cell.y + cell.h > base + view_h {
            cell.y + cell.h + layout.top_pad() - view_h
        } else {
            return;
        };
        if animate {
            self.scroll_to(target, motion::SLOW);
        } else {
            self.file_view.scroll_anim = None;
            self.file_view.scroll_y = target.clamp(0.0, layout.max_scroll(view_h));
            self.note_scroll_activity();
        }
    }

    /// Scroll / scrollbar activity: restarts the inactive-scrollbar countdown (2 s, WinUI
    /// ScrollView) and fades the indicator in if it was hidden. `SetTimer` neither re-enters
    /// the window procedure nor touches geometry, so `tick` may call this.
    pub(super) fn note_scroll_activity(&mut self) {
        self.file_view.last_scroll = Some(Instant::now());
        if self.behavior.hide_inactive_scrollbar.get() {
            window::set_timer(self.hwnd, TIMER_SCROLLBAR, SCROLLBAR_LINGER_MS + 50);
        }
        self.sync_scrollbar_alpha();
    }
}
