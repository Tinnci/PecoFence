//! Details-mode row metrics, column widths, and unified `ItemLayout` adapter.

use super::*;

/// Row metrics in DIPs. Baseline rows and the fixed Details header are 28 tall;
/// measured text can grow each band independently. Icons stay at 20 DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowMetrics {
    pub row_h: f32,
    pub icon: f32,
    pub header_h: f32,
    pub group_header_h: f32,
    pub pad_y: f32,
}

impl RowMetrics {
    pub const fn list() -> Self {
        Self {
            row_h: 28.0,
            icon: 20.0,
            header_h: 0.0,
            group_header_h: GROUP_HEADER_H,
            pad_y: 4.0,
        }
    }

    pub const fn details() -> Self {
        Self {
            row_h: 28.0,
            icon: 20.0,
            header_h: 28.0,
            group_header_h: GROUP_HEADER_H,
            pad_y: 4.0,
        }
    }

    pub fn with_text_metrics(mut self, row_line_h: f32, group_line_h: f32) -> Self {
        self.row_h = text_band_height(self.row_h, row_line_h);
        if self.header_h > 0.0 {
            self.header_h = text_band_height(self.header_h, row_line_h);
        }
        self.group_header_h = text_band_height(GROUP_HEADER_H, group_line_h);
        self
    }
}

/// Column split of the details view for a content width (DIPs). Narrow fences drop the type,
/// then the date column, so the name always keeps at least ~120 DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DetailColumns {
    pub name_x: f32,
    pub name_w: f32,
    pub date: Option<(f32, f32)>,
    pub type_: Option<(f32, f32)>,
    pub size: Option<(f32, f32)>,
}

impl DetailColumns {
    pub const DATE_W: f32 = 136.0;
    pub const TYPE_W: f32 = 108.0;
    pub const SIZE_W: f32 = 76.0;
    pub const GUTTER: f32 = 8.0;

    pub const DEFAULT_WIDTHS: [f32; 3] = [Self::DATE_W, Self::TYPE_W, Self::SIZE_W];
    pub const MIN_COL_W: f32 = 40.0;
    pub const MAX_COL_W: f32 = 480.0;
    /// Half-width of the grab zone on a column's left edge (DIPs).
    pub const DIVIDER_GRIP: f32 = 5.0;

    #[cfg(test)]
    pub fn for_width(width: f32) -> Self {
        Self::for_width_with(width, Self::DEFAULT_WIDTHS, [true; 3])
    }

    /// `widths` = user-sized (修改日期, 类型, 大小) column widths; `visible` = which of them the
    /// user shows (header context menu). A hidden column is neither placed nor reserved.
    pub fn for_width_with(width: f32, widths: [f32; 3], visible: [bool; 3]) -> Self {
        let clamp = |w: f32| w.clamp(Self::MIN_COL_W, Self::MAX_COL_W);
        let (date_w, type_w, size_w) = (clamp(widths[0]), clamp(widths[1]), clamp(widths[2]));
        let name_x = 8.0;
        let min_name = 120.0;
        let mut right = width - Self::GUTTER;
        let mut size = None;
        let mut date = None;
        let mut type_ = None;
        // Drop order when narrow: type first, then date, then size; Explorer order on screen
        // is 名称, 修改日期, 类型, 大小, so lay the survivors out right-to-left in that order.
        // Each column only costs its width (+ gutter after the first) when it is shown.
        let mut avail = right - name_x - min_name;
        let mut include = |shown: bool, w: f32| -> bool {
            if !shown {
                return false;
            }
            let cost = if avail < right - name_x - min_name {
                w + Self::GUTTER
            } else {
                w
            };
            if avail >= cost {
                avail -= cost;
                true
            } else {
                false
            }
        };
        let want_size = include(visible[2], size_w);
        let want_date = include(visible[0], date_w);
        let want_type = include(visible[1], type_w);
        if want_size {
            size = Some((right - size_w, size_w));
            right -= size_w + Self::GUTTER;
        }
        if want_type {
            type_ = Some((right - type_w, type_w));
            right -= type_w + Self::GUTTER;
        }
        if want_date {
            date = Some((right - date_w, date_w));
            right -= date_w + Self::GUTTER;
        }
        Self {
            name_x,
            name_w: (right - name_x).max(40.0),
            date,
            type_,
            size,
        }
    }

    /// The column whose left-edge divider is under a content-local x (header resize grip).
    /// Dragging that divider resizes this column (Explorer resizes the column to the LEFT of a
    /// divider; here the name column is elastic, so the right-hand column takes the drag).
    pub fn divider_at(&self, x: f32) -> Option<DetailColumn> {
        let near = |c: Option<(f32, f32)>| {
            c.is_some_and(|(cx, _)| (x - (cx - Self::GUTTER / 2.0)).abs() <= Self::DIVIDER_GRIP)
        };
        if near(self.date) {
            Some(DetailColumn::Date)
        } else if near(self.type_) {
            Some(DetailColumn::Type)
        } else if near(self.size) {
            Some(DetailColumn::Size)
        } else {
            None
        }
    }

    /// Which column a content-local x falls in (header hit test).
    pub fn column_at(&self, x: f32) -> Option<DetailColumn> {
        let hit = |c: Option<(f32, f32)>| c.is_some_and(|(cx, cw)| x >= cx && x < cx + cw);
        if hit(self.size) {
            Some(DetailColumn::Size)
        } else if hit(self.type_) {
            Some(DetailColumn::Type)
        } else if hit(self.date) {
            Some(DetailColumn::Date)
        } else if x >= self.name_x && x < self.name_x + self.name_w {
            Some(DetailColumn::Name)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetailColumn {
    Name,
    Date,
    Type,
    Size,
}

/// The one layout abstraction fence windows use: an icon grid, or rows (List / Details).
pub enum ItemLayout {
    Grid(Grid),
    Rows {
        metrics: RowMetrics,
        width: f32,
        bands: Bands,
    },
}

impl ItemLayout {
    #[cfg(test)]
    pub fn rows(metrics: RowMetrics, width: f32, count: usize) -> Self {
        Self::rows_grouped(metrics, width, count, &[])
    }

    pub fn rows_grouped(
        metrics: RowMetrics,
        width: f32,
        count: usize,
        spans: &[GroupSpan],
    ) -> Self {
        Self::Rows {
            metrics,
            width,
            bands: Bands::new(
                1,
                metrics.row_h,
                metrics.pad_y,
                count,
                spans,
                metrics.group_header_h,
            ),
        }
    }

    fn bands(&self) -> &Bands {
        match self {
            Self::Grid(g) => &g.bands,
            Self::Rows { bands, .. } => bands,
        }
    }

    /// Full content width the header bands span (rows know it; the grid's headers run from
    /// its left pad to the right edge of the last column).
    fn header_width(&self) -> f32 {
        match self {
            Self::Grid(g) => g.metrics.pad_x * 2.0 + g.columns as f32 * g.metrics.cell_w,
            Self::Rows { width, .. } => *width,
        }
    }

    #[cfg(test)]
    pub fn columns(&self) -> usize {
        match self {
            Self::Grid(g) => g.columns,
            Self::Rows { .. } => 1,
        }
    }

    #[cfg(test)]
    pub fn row_count(&self) -> usize {
        self.bands().total_rows()
    }

    /// Items are shown under "按时间分组" section headers.
    pub fn is_grouped(&self) -> bool {
        self.bands().is_grouped()
    }

    /// Section headers in scrollable-content coordinates (below the fixed details header).
    pub fn headers(&self) -> Vec<GroupHeader> {
        self.bands().headers(self.header_width())
    }

    /// The header band item `index` opens a group under, if any (scroll-into-view reveals it).
    pub fn group_header_of(&self, index: usize) -> Option<CellRect> {
        self.bands().header_of_first(index, self.header_width())
    }

    /// Scrollable content height, excluding a fixed details header.
    pub fn content_height(&self) -> f32 {
        self.bands().content_height
    }

    /// Height of the part that does not scroll (details header).
    pub fn fixed_top(&self) -> f32 {
        match self {
            Self::Grid(_) => 0.0,
            Self::Rows { metrics, .. } => metrics.header_h,
        }
    }

    /// One wheel notch / one keyboard row.
    pub fn row_step(&self) -> f32 {
        match self {
            Self::Grid(g) => g.metrics.cell_h,
            Self::Rows { metrics, .. } => metrics.row_h,
        }
    }

    pub fn top_pad(&self) -> f32 {
        match self {
            Self::Grid(g) => g.metrics.pad_y,
            Self::Rows { metrics, .. } => metrics.pad_y,
        }
    }

    /// Rect of item `index` in scrollable-content coordinates (below the fixed header).
    pub fn cell(&self, index: usize) -> CellRect {
        match self {
            Self::Grid(g) => g.cell(index),
            Self::Rows {
                metrics,
                width,
                bands,
            } => CellRect {
                x: 0.0,
                y: bands.cell_y(index),
                w: *width,
                h: metrics.row_h,
            },
        }
    }

    /// Keyboard neighbour of `index`: `dx` steps along the list (clamped to its ends); `dy`
    /// rows up / down — the item of the target row whose centre is nearest horizontally,
    /// crossing group headers — or None when there is no such row (no wrap between rows).
    pub fn neighbour(&self, index: usize, dx: i32, dy: i32, count: usize) -> Option<usize> {
        match self {
            Self::Grid(g) => g.bands.neighbour(index, dx, dy, count, |i| g.centre_x(i)),
            Self::Rows { bands, .. } => bands.neighbour(index, dx, dy, count, |_| 0.0),
        }
    }

    /// Insertion index (0..=count) for a drop at a scrollable-content point.
    pub fn insertion_index(&self, x: f32, y: f32, count: usize) -> usize {
        match self {
            Self::Grid(g) => g.insertion_index(x, y, count),
            Self::Rows { bands, .. } => bands.insertion_rounded(y).min(count),
        }
    }

    /// 2-DIP insertion caret before display index `index` (`index == count` = after the last
    /// item), in scrollable-content coordinates.
    pub fn insertion_caret(&self, index: usize, count: usize) -> CellRect {
        match self {
            Self::Grid(g) => {
                if count == 0 {
                    let c = g.cell(0);
                    return CellRect {
                        x: c.x,
                        y: c.y,
                        w: 2.0,
                        h: c.h,
                    };
                }
                let (_, _, col) = g.bands.place(index);
                if index < count || col != 0 {
                    let c = g.cell(index);
                    CellRect {
                        x: (c.x - 1.0).max(0.0),
                        y: c.y,
                        w: 2.0,
                        h: c.h,
                    }
                } else {
                    // After a full last row: right edge of the last cell.
                    let c = g.cell(count - 1);
                    CellRect {
                        x: c.x + c.w - 1.0,
                        y: c.y,
                        w: 2.0,
                        h: c.h,
                    }
                }
            }
            Self::Rows { metrics, width, .. } => {
                let y = if index < count {
                    self.cell(index).y
                } else if count == 0 {
                    metrics.pad_y
                } else {
                    let c = self.cell(count - 1);
                    c.y + c.h
                };
                CellRect {
                    x: 0.0,
                    y: y - 1.0,
                    w: *width,
                    h: 2.0,
                }
            }
        }
    }

    /// Index under a scrollable-content point (already adjusted for scroll and header).
    #[cfg(test)]
    pub fn hit_test(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        match self {
            Self::Grid(g) => g.hit_test(x, y, count),
            Self::Rows {
                metrics,
                width,
                bands,
            } => {
                if y < metrics.pad_y || x < 0.0 || x >= *width {
                    return None;
                }
                bands.hit(0, y).filter(|&i| i < count)
            }
        }
    }

    /// Maximum scroll offset for a scrollable viewport of `view_height` DIPs.
    pub fn max_scroll(&self, view_height: f32) -> f32 {
        (self.content_height() - view_height).max(0.0)
    }
}
