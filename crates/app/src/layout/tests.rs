use super::*;

/// The default icon-title font (12 px, 16 line) reproduces today's cells exactly; a
/// scaled font grows the cell on the 4 px grid, before spacing is applied.
#[test]
fn scaled_text_bands_drive_rows_headers_hits_and_scroll_extents_together() {
    let spans = [
        GroupSpan {
            first: 0,
            len: 2,
            bucket: Some(DateBucket::Today),
        },
        GroupSpan {
            first: 2,
            len: 1,
            bucket: Some(DateBucket::Yesterday),
        },
    ];
    for line_h in [16.0, 24.0, 36.0] {
        let metrics = RowMetrics::details().with_text_metrics(line_h, line_h);
        assert!(metrics.row_h >= line_h + 8.0);
        assert!(metrics.header_h >= line_h + 8.0);
        assert!(metrics.group_header_h >= line_h + 8.0);
        let layout = ItemLayout::rows_grouped(metrics, 400.0, 3, &spans);
        assert_eq!(layout.fixed_top(), metrics.header_h);
        assert_eq!(layout.cell(0).y, metrics.pad_y + metrics.group_header_h);
        assert_eq!(
            layout.content_height(),
            metrics.pad_y * 2.0 + metrics.group_header_h * 2.0 + metrics.row_h * 3.0
        );
        for header in layout.headers() {
            assert_eq!(header.rect.h, metrics.group_header_h);
            assert_eq!(
                layout.hit_test(10.0, header.rect.y + header.rect.h / 2.0, 3),
                None
            );
        }
        for i in 0..3 {
            let cell = layout.cell(i);
            assert_eq!(layout.hit_test(10.0, cell.y + cell.h / 2.0, 3), Some(i));
        }
        assert_eq!(layout.max_scroll(50.0), layout.content_height() - 50.0);
        let list = RowMetrics::list().with_text_metrics(line_h, line_h);
        assert_eq!(list.header_h, 0.0);
    }
}

#[test]
fn grid_group_bands_grow_without_changing_icon_or_column_geometry() {
    let base = GridMetrics::for_icon_size(48, 2);
    let metrics = base.with_group_line_h(36.0);
    assert_eq!(metrics.icon, base.icon);
    assert_eq!(metrics.cell_w, base.cell_w);
    assert_eq!(metrics.cell_h, base.cell_h);
    let spans = [GroupSpan {
        first: 0,
        len: 2,
        bucket: Some(DateBucket::Today),
    }];
    let layout = ItemLayout::Grid(Grid::grouped(metrics, 320.0, 2, &spans));
    assert_eq!(layout.headers()[0].rect.h, 44.0);
    assert_eq!(layout.cell(0).y, base.pad_y + 44.0);
    assert_eq!(layout.hit_test(10.0, base.pad_y + 30.0, 2), None);
    assert_eq!(layout.hit_test(10.0, base.pad_y + 45.0, 2), Some(0));
}

#[test]
fn line_height_follows_the_icon_title_font_on_the_grid() {
    let base = GridMetrics::for_icon_size(48, 2);
    assert_eq!(base.with_line_h(16.0), base);
    assert_eq!(base.with_line_h(15.0), base, "rounds up to the 4 px grid");
    let big = GridMetrics::for_icon_size(48, 2).with_line_h(20.0);
    assert_eq!(big.line_h, 20.0);
    assert_eq!(big.cell_h, base.cell_h + 8.0);
    assert_eq!(big.cell_w, base.cell_w);
    let odd = GridMetrics::for_icon_size(48, 1).with_line_h(17.0);
    assert_eq!(odd.line_h, 20.0);
    assert_eq!(odd.cell_h % 4.0, 0.0);
    let compact = GridMetrics::for_icon_size(48, 2)
        .with_line_h(20.0)
        .with_spacing(pecofence_core::Spacing::Compact);
    assert_eq!(compact.cell_h, big.cell_h - 8.0);
}

#[test]
fn columns_and_hit_test() {
    let g = Grid::new(GridMetrics::for_icon_size(48, 2), 320.0, 7);
    assert_eq!(g.columns, 4);
    assert_eq!(g.bands.total_rows(), 2);
    let c = g.cell(4);
    assert_eq!(g.hit_test(c.x + 1.0, c.y + 1.0, 7), Some(4));
    assert_eq!(g.hit_test(1.0, 1.0, 7), None);
    assert_eq!(g.hit_test(c.x + 1.0, 10_000.0, 7), None);
}

/// New fences are created at `width_for_columns`, which must be a fixed point of the
/// column snap (`round((w - 2*pad) / cell)` columns → same width) or they would grow on
/// the first sync and drift on every start.
#[test]
fn default_fence_width_is_a_column_snap_fixed_point() {
    let m = GridMetrics::for_icon_size(48, 2);
    assert_eq!(m.width_for_columns(3), 240.0);
    assert_eq!(m.width_for_columns(4), 320.0);
    for cols in 1..8u32 {
        let w = m.width_for_columns(cols);
        let snapped_cols = ((w - m.pad_x * 2.0) / m.cell_w).round();
        assert_eq!(snapped_cols, cols as f32);
        assert_eq!(m.pad_x * 2.0 + snapped_cols * m.cell_w, w);
    }
}

#[test]
fn detail_columns_drop_from_the_right_when_narrow() {
    let wide = DetailColumns::for_width(480.0);
    assert!(wide.size.is_some() && wide.date.is_some() && wide.type_.is_some());
    // Explorer order: name, date, type, size.
    let (dx, _) = wide.date.unwrap();
    let (tx, _) = wide.type_.unwrap();
    let (sx, _) = wide.size.unwrap();
    assert!(wide.name_x < dx && dx < tx && tx < sx);
    assert_eq!(wide.column_at(sx + 1.0), Some(DetailColumn::Size));
    assert_eq!(wide.column_at(10.0), Some(DetailColumn::Name));
    let narrow = DetailColumns::for_width(200.0);
    assert!(narrow.type_.is_none() && narrow.date.is_none());
    assert!(narrow.name_w >= 40.0);
}

#[test]
fn label_stays_inside_the_cell_for_every_spacing() {
    for icon in [32u32, 48, 64, 96] {
        for lines in [1u8, 2] {
            for spacing in [
                pecofence_core::Spacing::Compact,
                pecofence_core::Spacing::Normal,
                pecofence_core::Spacing::Loose,
            ] {
                let m = GridMetrics::for_icon_size(icon, lines).with_spacing(spacing);
                // Every size stays on the 4 px grid the column snap relies on.
                assert_eq!(
                    m.cell_w % 4.0,
                    0.0,
                    "{spacing:?} icon {icon}: cell_w {}",
                    m.cell_w
                );
                let label_bottom = m.icon_top + m.icon + m.label_gap + m.line_h * lines as f32;
                assert!(
                    label_bottom <= m.cell_h - 2.0,
                    "{spacing:?} icon {icon} lines {lines}: label bottom {label_bottom} vs cell {}",
                    m.cell_h
                );
            }
        }
    }
}

#[test]
fn detail_columns_skip_hidden_columns() {
    let all = DetailColumns::for_width_with(480.0, DetailColumns::DEFAULT_WIDTHS, [true; 3]);
    let no_type =
        DetailColumns::for_width_with(480.0, DetailColumns::DEFAULT_WIDTHS, [true, false, true]);
    assert!(no_type.type_.is_none());
    assert!(no_type.date.is_some() && no_type.size.is_some());
    assert!(no_type.name_w > all.name_w);
    // Hiding the widest column lets a narrow fence keep the others (340 DIP: 大小 and
    // 类型 + gutter fit once 修改日期 is hidden).
    let narrow =
        DetailColumns::for_width_with(340.0, DetailColumns::DEFAULT_WIDTHS, [false, true, true]);
    assert!(narrow.date.is_none() && narrow.type_.is_some() && narrow.size.is_some());
}

#[test]
fn insertion_index_and_caret_follow_cells() {
    let l = ItemLayout::Grid(Grid::new(GridMetrics::for_icon_size(48, 2), 320.0, 6));
    let c1 = l.cell(1);
    // Left half of cell 1 -> before it; right half -> after it.
    assert_eq!(l.insertion_index(c1.x + 4.0, c1.y + 4.0, 6), 1);
    assert_eq!(l.insertion_index(c1.x + c1.w - 4.0, c1.y + 4.0, 6), 2);
    assert_eq!(l.insertion_index(10_000.0, 10_000.0, 6), 6);
    let caret = l.insertion_caret(1, 6);
    assert_eq!(caret.x, c1.x - 1.0);
    assert_eq!(caret.w, 2.0);
    // After the last item of a full row: the last cell's right edge.
    let last = l.cell(3);
    let end = l.insertion_caret(4, 4);
    assert_eq!(end.x, last.x + last.w - 1.0);
    let rows = ItemLayout::rows(RowMetrics::list(), 200.0, 3);
    assert_eq!(rows.insertion_index(10.0, 4.0 + 28.0 * 1.6, 3), 2);
    assert_eq!(rows.insertion_index(10.0, 9_999.0, 3), 3);
    assert_eq!(rows.insertion_caret(3, 3).y, 4.0 + 3.0 * 28.0 - 1.0);
}

#[test]
fn detail_columns_honour_user_widths_and_expose_dividers() {
    let c = DetailColumns::for_width_with(600.0, [200.0, 60.0, 100.0], [true; 3]);
    assert_eq!(c.date.unwrap().1, 200.0);
    assert_eq!(c.type_.unwrap().1, 60.0);
    assert_eq!(c.size.unwrap().1, 100.0);
    let (dx, _) = c.date.unwrap();
    assert_eq!(c.divider_at(dx - 4.0), Some(DetailColumn::Date));
    assert_eq!(c.divider_at(dx + 30.0), None);
    // Widths clamp so a dragged column can never eat the whole fence.
    let tiny = DetailColumns::for_width_with(600.0, [1.0, 1.0, 1.0], [true; 3]);
    assert_eq!(tiny.size.unwrap().1, DetailColumns::MIN_COL_W);
}

#[test]
fn rows_layout_hit_tests_by_row() {
    let l = ItemLayout::rows(RowMetrics::details(), 300.0, 5);
    assert_eq!(l.columns(), 1);
    assert_eq!(l.fixed_top(), 28.0);
    let c = l.cell(2);
    assert_eq!(l.hit_test(10.0, c.y + 1.0, 5), Some(2));
    assert_eq!(l.hit_test(10.0, 1.0, 5), None);
    assert_eq!(l.hit_test(10.0, c.y + 1000.0, 5), None);
    assert_eq!(l.content_height(), 4.0 * 2.0 + 5.0 * 28.0);
}

fn overlaps(a: CellRect, b: CellRect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

/// Two headerless namespace items, five 今天, one 更早, in a 4-column grid.
fn grouped_grid() -> (GridMetrics, ItemLayout) {
    let m = GridMetrics::for_icon_size(48, 2);
    let spans = group_spans(
        [None, None]
            .into_iter()
            .chain(std::iter::repeat_n(Some(DateBucket::Today), 5))
            .chain([Some(DateBucket::Earlier)]),
    );
    assert_eq!(spans.len(), 3);
    (m, ItemLayout::Grid(Grid::grouped(m, 320.0, 8, &spans)))
}

#[test]
fn group_spans_detects_runs_in_delivered_order() {
    let spans = group_spans([
        None,
        Some(DateBucket::Earlier),
        Some(DateBucket::Earlier),
        Some(DateBucket::Today),
    ]);
    assert_eq!(
        spans,
        vec![
            GroupSpan {
                first: 0,
                len: 1,
                bucket: None
            },
            GroupSpan {
                first: 1,
                len: 2,
                bucket: Some(DateBucket::Earlier)
            },
            GroupSpan {
                first: 3,
                len: 1,
                bucket: Some(DateBucket::Today)
            },
        ]
    );
    assert!(group_spans(std::iter::empty()).is_empty());
}

#[test]
fn grouped_grid_stacks_header_bands_and_row_blocks() {
    let (m, l) = grouped_grid();
    assert!(l.is_grouped());
    assert_eq!(l.columns(), 4);
    let headers = l.headers();
    assert_eq!(headers.len(), 2, "the namespace run has no header");
    // Namespace run: one row at the top pad; then the 今天 header, two rows (4 + 1);
    // then the 更早 header and its single row.
    assert_eq!(l.cell(0).y, m.pad_y);
    assert_eq!(l.cell(1).x, m.pad_x + m.cell_w);
    assert_eq!(headers[0].rect.y, m.pad_y + m.cell_h);
    assert_eq!(headers[0].rect.h, GROUP_HEADER_H);
    assert_eq!(headers[0].bucket, DateBucket::Today);
    assert_eq!(headers[0].group, 1);
    assert_eq!(l.cell(2).y, headers[0].rect.y + GROUP_HEADER_H);
    assert_eq!(l.cell(2).x, m.pad_x, "each group starts a fresh row");
    assert_eq!(l.cell(5).x, m.pad_x + 3.0 * m.cell_w);
    assert_eq!(l.cell(6).y, l.cell(2).y + m.cell_h);
    assert_eq!(l.cell(6).x, m.pad_x);
    assert_eq!(headers[1].rect.y, l.cell(6).y + m.cell_h);
    assert_eq!(headers[1].bucket, DateBucket::Earlier);
    assert_eq!(l.cell(7).y, headers[1].rect.y + GROUP_HEADER_H);
    assert_eq!(l.row_count(), 4);
    assert_eq!(
        l.content_height(),
        m.pad_y * 2.0 + 4.0 * m.cell_h + 2.0 * GROUP_HEADER_H
    );
    assert_eq!(l.max_scroll(100.0), l.content_height() - 100.0);
    for i in 0..8 {
        for j in 0..8 {
            assert!(i == j || !overlaps(l.cell(i), l.cell(j)), "{i} vs {j}");
        }
        for h in &headers {
            assert!(!overlaps(l.cell(i), h.rect), "{i} under a header");
        }
    }
}

#[test]
fn grouped_grid_hit_tests_never_cross_groups() {
    let (m, l) = grouped_grid();
    for i in 0..8 {
        let c = l.cell(i);
        assert_eq!(l.hit_test(c.x + c.w / 2.0, c.y + c.h / 2.0, 8), Some(i));
        assert_eq!(l.hit_test(c.x + 1.0, c.y + 1.0, 8), Some(i));
    }
    for h in l.headers() {
        assert_eq!(l.hit_test(10.0, h.rect.y + 1.0, 8), None);
        assert_eq!(l.hit_test(300.0, h.rect.y + h.rect.h - 0.5, 8), None);
    }
    // Empty tail of a short row: right of the two namespace items, right of item 6.
    let c0 = l.cell(0);
    assert_eq!(l.hit_test(c0.x + 2.0 * c0.w + 5.0, c0.y + 5.0, 8), None);
    let c6 = l.cell(6);
    assert_eq!(l.hit_test(c6.x + c6.w + 5.0, c6.y + 5.0, 8), None);
    assert_eq!(l.hit_test(c6.x + 3.0 * c6.w + 5.0, c6.y + 5.0, 8), None);
    // Below everything.
    assert_eq!(l.hit_test(10.0, l.content_height() + 1.0, 8), None);
    let _ = m;
}

#[test]
fn neighbour_crosses_group_headers_by_nearest_column() {
    let (_, l) = grouped_grid();
    assert_eq!(l.neighbour(0, 0, 1, 8), Some(2), "down into 今天 row 0");
    assert_eq!(l.neighbour(1, 0, 1, 8), Some(3));
    assert_eq!(
        l.neighbour(5, 0, 1, 8),
        Some(6),
        "short row: nearest column"
    );
    assert_eq!(l.neighbour(3, 0, -1, 8), Some(1));
    assert_eq!(
        l.neighbour(4, 0, -1, 8),
        Some(1),
        "nearest when the row above is short"
    );
    assert_eq!(l.neighbour(6, 0, -1, 8), Some(2));
    assert_eq!(l.neighbour(7, 0, -1, 8), Some(6));
    assert_eq!(l.neighbour(7, 0, 1, 8), None, "no wrap past the last row");
    assert_eq!(l.neighbour(0, 0, -1, 8), None);
    assert_eq!(
        l.neighbour(1, 1, 0, 8),
        Some(2),
        "right crosses into the next group"
    );
    assert_eq!(l.neighbour(7, 1, 0, 8), Some(7), "clamped at the end");
    assert_eq!(l.neighbour(0, -1, 0, 8), Some(0));
    assert_eq!(l.neighbour(0, 0, 3, 8), Some(7), "three rows down");
    assert_eq!(l.neighbour(0, 0, 4, 8), None, "page past the end");
    assert_eq!(l.neighbour(7, 0, -3, 8), Some(0));
    assert_eq!(l.neighbour(8, 0, 1, 8), None);
    // Plain grid: the old `cur ± cols` arithmetic.
    let plain = ItemLayout::Grid(Grid::new(GridMetrics::for_icon_size(48, 2), 320.0, 10));
    assert_eq!(plain.neighbour(1, 0, 1, 10), Some(5));
    assert_eq!(plain.neighbour(6, 0, -1, 10), Some(2));
    // A short last row takes the nearest column instead of refusing to move.
    assert_eq!(plain.neighbour(7, 0, 1, 10), Some(9));
    assert_eq!(plain.neighbour(9, 0, 1, 10), None);
    assert_eq!(plain.neighbour(9, 1, 0, 10), Some(9));
    let rows = ItemLayout::rows(RowMetrics::list(), 200.0, 3);
    assert_eq!(rows.neighbour(0, 0, 1, 3), Some(1));
    assert_eq!(rows.neighbour(2, 0, 1, 3), None);
}

#[test]
fn plain_grid_is_one_headerless_group() {
    let m = GridMetrics::for_icon_size(48, 2);
    let plain = Grid::new(m, 320.0, 7);
    let one = Grid::grouped(
        m,
        320.0,
        7,
        &[GroupSpan {
            first: 0,
            len: 7,
            bucket: None,
        }],
    );
    // Spans that do not tile the items are ignored rather than trusted.
    let broken = Grid::grouped(
        m,
        320.0,
        7,
        &[GroupSpan {
            first: 0,
            len: 3,
            bucket: Some(DateBucket::Today),
        }],
    );
    for g in [&plain, &one, &broken] {
        assert_eq!(g.columns, 4);
        assert_eq!(g.bands.total_rows(), 2);
        assert_eq!(g.content_height, m.pad_y * 2.0 + 2.0 * m.cell_h);
        for i in 0..7 {
            assert_eq!(g.cell(i), plain.cell(i));
            assert_eq!(
                g.cell(i),
                CellRect {
                    x: m.pad_x + (i % 4) as f32 * m.cell_w,
                    y: m.pad_y + (i / 4) as f32 * m.cell_h,
                    w: m.cell_w,
                    h: m.cell_h,
                }
            );
        }
    }
    let l = ItemLayout::Grid(one);
    assert!(!l.is_grouped());
    assert!(l.headers().is_empty());
    assert_eq!(l.group_header_of(0), None);
    let empty = ItemLayout::Grid(Grid::new(m, 320.0, 0));
    assert_eq!(empty.content_height(), m.pad_y * 2.0);
    assert_eq!(empty.insertion_caret(0, 0).y, m.pad_y);
}

#[test]
fn grouped_rows_layout_interleaves_header_bands() {
    let spans = group_spans([
        Some(DateBucket::Today),
        Some(DateBucket::Today),
        Some(DateBucket::Yesterday),
    ]);
    let l = ItemLayout::rows_grouped(RowMetrics::details(), 300.0, 3, &spans);
    let m = RowMetrics::details();
    let headers = l.headers();
    assert_eq!(headers.len(), 2);
    assert_eq!(headers[0].rect.y, m.pad_y);
    assert_eq!(headers[0].rect.w, 300.0);
    assert_eq!(l.cell(0).y, m.pad_y + GROUP_HEADER_H);
    assert_eq!(l.cell(1).y, l.cell(0).y + m.row_h);
    assert_eq!(headers[1].rect.y, l.cell(1).y + m.row_h);
    assert_eq!(l.cell(2).y, headers[1].rect.y + GROUP_HEADER_H);
    assert_eq!(
        l.content_height(),
        m.pad_y * 2.0 + 3.0 * m.row_h + 2.0 * GROUP_HEADER_H
    );
    assert_eq!(l.fixed_top(), m.header_h);
    for h in &headers {
        assert_eq!(l.hit_test(10.0, h.rect.y + 2.0, 3), None);
    }
    for i in 0..3 {
        let c = l.cell(i);
        assert_eq!(l.hit_test(10.0, c.y + c.h / 2.0, 3), Some(i));
    }
    assert_eq!(l.group_header_of(0), Some(headers[0].rect));
    assert_eq!(l.group_header_of(1), None);
    assert_eq!(l.group_header_of(2), Some(headers[1].rect));
    assert_eq!(l.insertion_caret(3, 3).y, l.cell(2).y + m.row_h - 1.0);
    assert_eq!(
        l.neighbour(1, 0, 1, 3),
        Some(2),
        "down across the 昨天 header"
    );
    assert_eq!(l.neighbour(2, 0, -1, 3), Some(1));
}
