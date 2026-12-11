//! Icon grid layout in DIPs: cell geometry, hit testing, scrolling extents.

use pecofence_core::DateBucket;
use pecofence_plugin_api::file_geometry::text_band_height;

mod grid;
mod rows;
#[cfg(test)]
mod tests;

pub use pecofence_core::{GroupSpan, group_spans};
pub use rows::{DetailColumn, DetailColumns, ItemLayout, RowMetrics};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridMetrics {
    pub icon: f32,
    pub cell_w: f32,
    pub cell_h: f32,
    pub pad_x: f32,
    pub pad_y: f32,
    pub label_lines: u8,
    pub line_h: f32,
    /// Top pad above the icon and gap between icon and label; the renderer positions the icon
    /// and label from these so a spacing change cannot push the label out of the cell.
    pub icon_top: f32,
    pub label_gap: f32,
    pub group_header_h: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const GROUP_HEADER_H: f32 = 24.0;

/// A section header to draw: its band in scrollable-content DIPs and the group it heads.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroupHeader {
    pub rect: CellRect,
    pub group: usize,
    pub bucket: DateBucket,
}

/// Vertical structure shared by the icon grid and the row layouts: every group is an optional
/// header band followed by a block of whole rows of `cols` cells, `row_h` tall. Ungrouped =
/// one headerless group holding everything, which reproduces the plain grid exactly.
#[derive(Clone, Debug)]
pub struct Bands {
    cols: usize,
    row_h: f32,
    count: usize,
    groups: Vec<Band>,
    content_height: f32,
    header_h: f32,
}

#[derive(Clone, Copy, Debug)]
struct Band {
    span: GroupSpan,
    /// Top of the header band (== `rows_y` without a header).
    top: f32,
    rows_y: f32,
    rows: usize,
}

/// Lays out `count` items inside a content area of `width` DIPs (below the title bar), with
/// vertical scroll offset `scroll_y`. Returns cell rects in content-local DIPs (already scrolled).
/// With group spans, every group starts a fresh row block under its header band.
pub struct Grid {
    pub metrics: GridMetrics,
    pub columns: usize,
    /// Rows over all groups.
    #[allow(dead_code)]
    pub rows: usize,
    pub content_height: f32,
    bands: Bands,
}
