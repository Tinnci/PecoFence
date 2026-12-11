//! Icon grid cell geometry, date-group bands, and scrolling extents.

use super::*;

impl GridMetrics {
    pub fn for_icon_size(icon: u32, label_lines: u8) -> Self {
        let icon = icon as f32;
        let line_h = 16.0;
        Self {
            icon,
            // 4 px grid: icon + 32 wide (32→64, 48→80, 64→96, 96→128) so a 72 DIP label holds
            // six 12 px CJK glyphs (the 96 px desktop "large" size gets a 120 DIP label); no
            // side padding, so the first icon's left edge lands on the title's x = 16. 8 top
            // pad, 4 icon→label gap, two 16 px label lines, 4 bottom.
            cell_w: icon + 32.0,
            cell_h: icon + 8.0 + 4.0 + line_h * label_lines as f32 + 4.0,
            pad_x: 0.0,
            pad_y: 8.0,
            label_lines,
            line_h,
            icon_top: 8.0,
            label_gap: 4.0,
            group_header_h: GROUP_HEADER_H,
        }
    }

    /// Label line height from the system icon-title font (Accessibility text scaling): the
    /// cell grows with it, rounded up to the 4 px grid so cells stay on the grid (16 for the
    /// default 12 px font, i.e. a no-op). Apply before `with_spacing`.
    pub fn with_line_h(mut self, line_h: f32) -> Self {
        let line_h = (line_h.max(1.0) / 4.0).ceil() * 4.0;
        self.line_h = line_h;
        self.cell_h = self.icon + 8.0 + 4.0 + line_h * self.label_lines as f32 + 4.0;
        self
    }

    pub fn with_group_line_h(mut self, line_h: f32) -> Self {
        self.group_header_h = text_band_height(GROUP_HEADER_H, line_h);
        self
    }

    /// Fences "icon spacing": compact pulls cells in by 12/8 DIPs, loose pushes them out by
    /// 16/12 (4 px grid kept).
    pub fn with_spacing(mut self, spacing: pecofence_core::Spacing) -> Self {
        match spacing {
            pecofence_core::Spacing::Compact => {
                self.cell_w -= 12.0;
                // 4 + icon + 2 + label + 2 == cell_h: the label still ends inside the cell.
                self.cell_h -= 8.0;
                self.icon_top = 4.0;
                self.label_gap = 2.0;
            }
            pecofence_core::Spacing::Normal => {}
            pecofence_core::Spacing::Loose => {
                self.cell_w += 16.0;
                self.cell_h += 12.0;
            }
        }
        self
    }

    /// Outer fence width in DIPs holding exactly `cols` icon columns; this is the value column
    /// snapping converges to, so new fences must be created at it.
    pub fn width_for_columns(&self, cols: u32) -> f32 {
        self.pad_x * 2.0 + cols.max(1) as f32 * self.cell_w
    }
}

impl CellRect {
    #[cfg(test)]
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
}

impl Band {
    fn end(&self) -> usize {
        self.span.first + self.span.len
    }

    fn bottom(&self, row_h: f32) -> f32 {
        self.rows_y + self.rows as f32 * row_h
    }
}

impl Bands {
    pub(super) fn new(
        cols: usize,
        row_h: f32,
        pad_y: f32,
        count: usize,
        spans: &[GroupSpan],
        header_h: f32,
    ) -> Self {
        let cols = cols.max(1);
        let single = [GroupSpan {
            first: 0,
            len: count,
            bucket: None,
        }];
        // The spans must tile 0..count; anything else falls back to the plain layout.
        let tiles = spans.first().is_some_and(|s| s.first == 0)
            && spans
                .windows(2)
                .all(|w| w[0].first + w[0].len == w[1].first)
            && spans.last().is_some_and(|s| s.first + s.len == count);
        let spans: &[GroupSpan] = if tiles { spans } else { &single };
        let mut y = pad_y;
        let mut groups = Vec::with_capacity(spans.len());
        for &span in spans {
            let top = y;
            if span.has_header() {
                y += header_h;
            }
            let rows = span.len.div_ceil(cols);
            groups.push(Band {
                span,
                top,
                rows_y: y,
                rows,
            });
            y += rows as f32 * row_h;
        }
        Self {
            cols,
            row_h,
            count,
            groups,
            content_height: y + pad_y,
            header_h,
        }
    }

    pub(super) fn total_rows(&self) -> usize {
        self.groups.iter().map(|g| g.rows).sum()
    }

    pub(super) fn is_grouped(&self) -> bool {
        self.groups.len() > 1 || self.groups[0].span.has_header()
    }

    /// Index of the band holding `index`; indices past the end land in the last band (the
    /// insertion caret after the last item).
    pub(super) fn band_index(&self, index: usize) -> usize {
        self.groups
            .iter()
            .position(|g| index < g.end())
            .unwrap_or(self.groups.len() - 1)
    }

    /// (band index, row in the band, column) of `index`.
    pub(super) fn place(&self, index: usize) -> (usize, usize, usize) {
        let gi = self.band_index(index);
        let local = index.saturating_sub(self.groups[gi].span.first);
        (gi, local / self.cols, local % self.cols)
    }

    pub(super) fn cell_y(&self, index: usize) -> f32 {
        let (gi, row, _) = self.place(index);
        self.groups[gi].rows_y + row as f32 * self.row_h
    }

    pub(super) fn band_at(&self, y: f32) -> Option<&Band> {
        self.groups
            .iter()
            .find(|g| y >= g.top && y < g.bottom(self.row_h))
    }

    /// Item at column `col` under `y`: None inside a header band, in the empty tail of a
    /// group's last row, or outside every band (so a point never maps into another group).
    #[cfg(test)]
    pub(super) fn hit(&self, col: usize, y: f32) -> Option<usize> {
        let g = self.band_at(y)?;
        if y < g.rows_y || col >= self.cols {
            return None;
        }
        let row = ((y - g.rows_y) / self.row_h).floor() as usize;
        let i = g.span.first + row * self.cols + col;
        (row < g.rows && i < g.end()).then_some(i)
    }

    /// Band for an insertion point: the one under `y`, else the first / last.
    pub(super) fn band_near(&self, y: f32) -> &Band {
        self.band_at(y).unwrap_or_else(|| {
            if y < self.groups[0].top {
                &self.groups[0]
            } else {
                &self.groups[self.groups.len() - 1]
            }
        })
    }

    /// Insertion slot from a floored row and the caller's rounded column, clamped to the
    /// group under the point (grouping never applies to Manual sort, so this only matters for
    /// the single headerless group, where it is the plain-grid formula).
    pub(super) fn insertion(&self, y: f32, col: usize) -> usize {
        let g = self.band_near(y);
        let row = ((y - g.rows_y) / self.row_h).floor().max(0.0) as usize;
        (g.span.first + row * self.cols + col.min(self.cols)).min(g.end())
    }

    /// Row variant: the nearest row boundary.
    pub(super) fn insertion_rounded(&self, y: f32) -> usize {
        let g = self.band_near(y);
        let row = ((y - g.rows_y) / self.row_h).round().max(0.0) as usize;
        (g.span.first + row).min(g.end())
    }

    pub(super) fn headers(&self, width: f32) -> Vec<GroupHeader> {
        self.groups
            .iter()
            .enumerate()
            .filter_map(|(i, g)| {
                Some(GroupHeader {
                    rect: CellRect {
                        x: 0.0,
                        y: g.top,
                        w: width,
                        h: self.header_h,
                    },
                    group: i,
                    bucket: g.span.bucket?,
                })
            })
            .collect()
    }

    /// Header band of the group `index` opens, if it has one.
    pub(super) fn header_of_first(&self, index: usize, width: f32) -> Option<CellRect> {
        let g = self.groups.iter().find(|g| index < g.end())?;
        (g.span.first == index && g.span.has_header()).then_some(CellRect {
            x: 0.0,
            y: g.top,
            w: width,
            h: self.header_h,
        })
    }

    /// The row `steps` rows (signed) away from the row of `index`, crossing group boundaries:
    /// (band index, row), or None when the list ends before all steps are taken.
    pub(super) fn row_step(&self, index: usize, steps: i32) -> Option<(usize, usize)> {
        let (mut gi, mut row, _) = self.place(index);
        for _ in 0..steps.unsigned_abs() {
            if steps > 0 {
                if row + 1 < self.groups[gi].rows {
                    row += 1;
                } else {
                    gi = (gi + 1..self.groups.len()).find(|&j| self.groups[j].rows > 0)?;
                    row = 0;
                }
            } else if row > 0 {
                row -= 1;
            } else {
                gi = (0..gi).rev().find(|&j| self.groups[j].rows > 0)?;
                row = self.groups[gi].rows - 1;
            }
        }
        Some((gi, row))
    }

    /// Item indices in row `row` of band `gi`.
    pub(super) fn row_items(&self, gi: usize, row: usize) -> std::ops::Range<usize> {
        let g = &self.groups[gi];
        let start = g.span.first + row * self.cols;
        start..(start + self.cols).min(g.end())
    }

    pub(super) fn neighbour(
        &self,
        index: usize,
        dx: i32,
        dy: i32,
        count: usize,
        centre_x: impl Fn(usize) -> f32,
    ) -> Option<usize> {
        let count = count.min(self.count);
        if count == 0 || index >= count {
            return None;
        }
        if dy == 0 {
            let last = count as i64 - 1;
            return Some((index as i64 + i64::from(dx)).clamp(0, last) as usize);
        }
        let (gi, row) = self.row_step(index, dy)?;
        let cx = centre_x(index);
        self.row_items(gi, row)
            .filter(|&i| i < count)
            .min_by(|&a, &b| {
                (centre_x(a) - cx)
                    .abs()
                    .total_cmp(&(centre_x(b) - cx).abs())
            })
    }
}

/// Lays out `count` items inside a content area of `width` DIPs (below the title bar), with
/// vertical scroll offset `scroll_y`. Returns cell rects in content-local DIPs (already scrolled).
/// With group spans, every group starts a fresh row block under its header band.
impl Grid {
    #[cfg(test)]
    pub fn new(metrics: GridMetrics, width: f32, count: usize) -> Self {
        Self::grouped(metrics, width, count, &[])
    }

    pub fn grouped(metrics: GridMetrics, width: f32, count: usize, spans: &[GroupSpan]) -> Self {
        let usable = (width - metrics.pad_x * 2.0).max(metrics.cell_w);
        let columns = ((usable / metrics.cell_w).floor() as usize).max(1);
        let bands = Bands::new(
            columns,
            metrics.cell_h,
            metrics.pad_y,
            count,
            spans,
            metrics.group_header_h,
        );
        Self {
            metrics,
            columns,
            rows: bands.total_rows(),
            content_height: bands.content_height,
            bands,
        }
    }

    /// Rect of item `index` in content coordinates (before scrolling).
    pub fn cell(&self, index: usize) -> CellRect {
        let (gi, row, col) = self.bands.place(index);
        CellRect {
            x: self.metrics.pad_x + col as f32 * self.metrics.cell_w,
            y: self.bands.groups[gi].rows_y + row as f32 * self.metrics.cell_h,
            w: self.metrics.cell_w,
            h: self.metrics.cell_h,
        }
    }

    /// Index of the item under a content-local point (already adjusted for scroll).
    #[cfg(test)]
    pub fn hit_test(&self, x: f32, y: f32, count: usize) -> Option<usize> {
        if x < self.metrics.pad_x || y < self.metrics.pad_y {
            return None;
        }
        let col = ((x - self.metrics.pad_x) / self.metrics.cell_w).floor() as usize;
        if col >= self.columns {
            return None;
        }
        let idx = self.bands.hit(col, y)?;
        (idx < count && self.cell(idx).contains(x, y)).then_some(idx)
    }

    /// Maximum scroll offset for a viewport of `view_height` DIPs.
    pub fn max_scroll(&self, view_height: f32) -> f32 {
        (self.content_height - view_height).max(0.0)
    }

    /// Insertion index for a drop at content-local point (nearest cell boundary).
    pub fn insertion_index(&self, x: f32, y: f32, count: usize) -> usize {
        if count == 0 {
            return 0;
        }
        let colf = ((x - self.metrics.pad_x) / self.metrics.cell_w).max(0.0);
        self.bands.insertion(y, colf.round() as usize).min(count)
    }

    pub(super) fn centre_x(&self, index: usize) -> f32 {
        let c = self.cell(index);
        c.x + c.w / 2.0
    }
}
