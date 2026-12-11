//! Pure scroll math, scrollbar geometry helpers, and scroll interaction state types.

use super::*;

/// Wheel distance (DIPs, positive = content moves up) for `notches` notches (fractional for
/// touchpads) under the user's `SPI_GETWHEELSCROLLLINES` setting: `WHEEL_PAGESCROLL`
/// (`u32::MAX`) scrolls a viewport, 0 disables the wheel, otherwise List / Details scroll
/// `lines` rows per notch (Explorer's default 3) while the icon grid scrolls one grid row per
/// notch (comctl32's icon-view behaviour; a grid row is already several list rows tall).
pub(in crate::fence_window) fn wheel_step_dip(
    lines: u32,
    notches: f32,
    row_step: f32,
    view_h: f32,
    grid: bool,
) -> f32 {
    if lines == 0 {
        return 0.0;
    }
    let per_notch = if lines == u32::MAX {
        view_h
    } else if grid {
        row_step
    } else {
        row_step * lines as f32
    };
    per_notch * notches
}

/// Duration of an animated scroll over `distance_dip` (WinUI: 5 ms per pixel, 50..=1000 ms),
/// capped so short wheel notches and page jumps stay snappy: 250 ms for wheel notches, 333 ms
/// for keyboard / page jumps, 83 ms for track / arrow auto-repeat ticks, zero (next frame)
/// for precision-touchpad sub-notch deltas.
pub(in crate::fence_window) fn scroll_anim_duration(distance_dip: f32, cap: Duration) -> Duration {
    motion::scroll_duration(distance_dip).min(cap)
}

/// Marquee auto-scroll speed (DIP/s) for a pointer `overshoot_dip` outside the item area.
pub(in crate::fence_window) fn marquee_scroll_speed(overshoot_dip: f32) -> f32 {
    (overshoot_dip.abs() * MARQUEE_SCROLL_GAIN).clamp(MARQUEE_SCROLL_MIN, MARQUEE_SCROLL_MAX)
}

/// OLE drag auto-scroll: direction (-1 up / +1 down) and depth into the edge zone (0 at the
/// zone's inner boundary, 1 at the band edge) for a client-px pointer inside the item band
/// `top..=bottom`; None outside both zones (a pointer above the band is on the title / header,
/// whose hover has its own meaning).
pub(in crate::fence_window) fn drag_scroll_zone(
    cy: i32,
    top: i32,
    bottom: i32,
    zone_px: i32,
) -> Option<(i8, f32)> {
    let zone_px = zone_px.max(1);
    if cy < top || cy > bottom {
        return None;
    }
    if cy < top + zone_px {
        let depth = (top + zone_px - cy) as f32 / zone_px as f32;
        return Some((-1, depth.clamp(0.0, 1.0)));
    }
    if cy > bottom - zone_px {
        let depth = (cy - (bottom - zone_px)) as f32 / zone_px as f32;
        return Some((1, depth.clamp(0.0, 1.0)));
    }
    None
}

/// OLE drag auto-scroll speed (DIP/s): ramps from a crawl at the zone boundary to about one
/// row per 50 ms at the very edge (Explorer's cadence), clamped so large icon cells do not fly.
pub(in crate::fence_window) fn drag_scroll_speed(depth: f32, row_step: f32) -> f32 {
    let max = (row_step / 0.05).clamp(DRAG_SCROLL_MIN, DRAG_SCROLL_MAX);
    DRAG_SCROLL_MIN + (max - DRAG_SCROLL_MIN) * depth.clamp(0.0, 1.0)
}

/// Overlay scrollbar geometry in content DIPs (WinUI ScrollBar): the bar spans the scrollable
/// band (`band_top`, `band_h`); a 12 DIP arrow button sits at each end and the thumb travels
/// the track between them.
#[derive(Clone, Copy, Debug)]
pub(in crate::fence_window) struct ScrollbarGeom {
    pub(in crate::fence_window) band_top: f32,
    pub(in crate::fence_window) band_h: f32,
    pub(in crate::fence_window) track_top: f32,
    pub(in crate::fence_window) track_h: f32,
    pub(in crate::fence_window) thumb_y: f32,
    pub(in crate::fence_window) thumb_h: f32,
    pub(in crate::fence_window) max_scroll: f32,
    pub(in crate::fence_window) view_h: f32,
    pub(in crate::fence_window) content_h: f32,
}

/// Thumb travel inside a scrollable band `view_h` tall below `fixed_top`: the arrow buttons
/// (12 DIP each, always in layout so the thumb never jumps when the bar expands) are excluded.
pub(in crate::fence_window) fn scrollbar_track(fixed_top: f32, view_h: f32) -> (f32, f32) {
    let button = pecofence_render::fence_chrome::ScrollbarDraw::BUTTON_H;
    (fixed_top + button, (view_h - 2.0 * button).max(1.0))
}

/// Thumb length for a viewport `view_h` over `content_h` on a `track_h` track.
pub(in crate::fence_window) fn scrollbar_thumb_h(track_h: f32, view_h: f32, content_h: f32) -> f32 {
    (track_h * view_h / content_h)
        .max(SCROLLBAR_THUMB_MIN)
        .min(track_h)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::fence_window) enum ScrollHit {
    Thumb,
    TrackAbove,
    TrackBelow,
    /// The RepeatButton above the track (one row per tick).
    ArrowUp,
    ArrowDown,
}

/// Offset change one press / repeat tick of `hit` makes: a viewport on the track (SB_PAGEUP /
/// SB_PAGEDOWN), one row on the arrows (SB_LINEUP / SB_LINEDOWN); 0 for the thumb.
pub(in crate::fence_window) fn scroll_step_for(hit: ScrollHit, view_h: f32, row_step: f32) -> f32 {
    match hit {
        ScrollHit::Thumb => 0.0,
        ScrollHit::TrackAbove => -view_h,
        ScrollHit::TrackBelow => view_h,
        ScrollHit::ArrowUp => -row_step,
        ScrollHit::ArrowDown => row_step,
    }
}

/// Thumb being dragged.
pub(in crate::fence_window) struct ScrollDrag {
    pub(in crate::fence_window) start_y_px: i32,
    pub(in crate::fence_window) start_scroll: f32,
}

/// Edge auto-scroll while an OLE drag (files from outside or our own items) hovers near the
/// top / bottom of the item area. Ticked by the frame clock, not by `DragOver` (OLE's ~50 ms
/// cadence would stutter).
#[derive(Clone, Copy, Debug)]
pub(in crate::fence_window) struct DragScroll {
    /// -1 scrolls up, +1 down.
    pub(in crate::fence_window) dir: i8,
    /// Depth into the edge zone, 0..=1 (drives the speed).
    pub(in crate::fence_window) depth: f32,
    /// When the pointer entered this zone (the scroll starts after `DRAG_SCROLL_ARM`).
    pub(in crate::fence_window) armed_at: Instant,
    /// Previous frame the scroll advanced.
    pub(in crate::fence_window) last: Instant,
    /// Last screen point from DragEnter / DragOver: the drop highlight is re-resolved there as
    /// the content moves under a stationary pointer.
    pub(in crate::fence_window) pt: DragPoint,
}

/// Rounds a DIP offset to a whole device pixel at `scale` (mirrors `Px::snap`): the content
/// surface then rasterises cells on pixel boundaries, so icons and 1 px rings stay crisp.
pub(in crate::fence_window) fn snap_offset(v: f32, scale: f32) -> f32 {
    (v * scale).round() / scale
}
