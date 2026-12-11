use super::*;

impl FenceViewState {
    /// `label_w` is the width the label must fit: the cell width for icons, the name column's
    /// text width for rows. Changing it drops every fitted label.
    pub(in crate::fence_window) fn ensure_icons_and_labels(&mut self, label_w: f32) {
        let icon_px = (self.icon_dip() * self.scale()).round() as u32;
        if (self.file_view.label_w - label_w).abs() > 0.5 {
            self.file_view.label_w = label_w;
            for item in &mut self.file_view.items {
                item.label = None;
            }
            self.file_view.unfold_cache = None;
        }
        let details = self.file_view.layout == ViewLayout::Details;
        let now = Instant::now();
        let mut started = false;
        let mut icons = self.file_view.icons.borrow_mut();
        for item in &mut self.file_view.items {
            if item.icon.is_none() && !item.icon_failed {
                match icons.get(&item.icon_key, &item.path, icon_px, item.icon_only) {
                    Lookup::Ready(Some(img)) => {
                        item.icon = Some(img);
                        if item.icon_waited {
                            // Delivered by the worker: cross-fade over the loading tile (167 ms
                            // linear); a synchronous cache hit shows at once.
                            item.icon_waited = false;
                            item.icon_fade =
                                Some(
                                    self.motion
                                        .tween(0.0, 1.0, motion::FAST, Curve::Linear, now),
                                );
                            started = true;
                        }
                    }
                    Lookup::Ready(None) => item.icon_failed = true,
                    Lookup::Pending => item.icon_waited = true,
                }
            }
            if item.label.is_none() {
                item.label = Some(match self.file_view.layout {
                    ViewLayout::Icons => pecofence_render::text::fit_lines(
                        &item.name,
                        &self.chrome.label_format(),
                        (label_w - pecofence_render::fence_chrome::ICON_LABEL_SIDE_INSET * 2.0)
                            .max(1.0),
                        self.file_view.label_lines as u32,
                    ),
                    _ => pecofence_render::text::fit_width(
                        &item.name,
                        &self.chrome.row_format(),
                        label_w,
                    ),
                });
            }
            if details {
                if item.date_label.is_none() {
                    item.date_label = Some(item.date_text());
                }
                if item.type_label.is_none() {
                    item.type_label =
                        Some(fileinfo::type_name(&item.path, item.is_folder).unwrap_or_default());
                }
                if item.size_label.is_none() {
                    item.size_label = Some(item.size_text());
                }
            }
        }
        drop(icons);
        if started {
            self.frames.request();
        }
    }

    /// True when some item is still waiting for its icon.
    pub fn has_pending_icons(&self) -> bool {
        self.file_view
            .items
            .iter()
            .any(|i| i.icon.is_none() && !i.icon_failed)
    }

    /// Redraws the chrome surface only (backdrop/title); the content surface is untouched.
    pub fn redraw_chrome_only(&mut self) -> Result<()> {
        self.draw_chrome_panel()
    }

    /// `Ok(false)` from a surface draw means the GPU device is gone: ask the app to rebuild the
    /// stack once, then recreate our surfaces (`recreate_surfaces`).
    pub(in crate::fence_window) fn note_draw_result(&mut self, ok: bool) {
        if !ok && !self.device_lost {
            self.device_lost = true;
            tracing::warn!(fence = %self.fence_id, "composition surface lost its device");
            self.queue.push(Command::Desktop(DesktopCmd::DeviceLost));
        }
    }

    pub fn redraw(&mut self) -> Result<()> {
        self.draw_chrome_panel()?;
        if self.animation.rolled_up && self.animation.roll_anim.is_none() {
            return Ok(());
        }
        self.redraw_content()
    }

    pub(in crate::fence_window) fn columns_for(&self, width_dip: f32) -> DetailColumns {
        match self.file_view.layout {
            ViewLayout::Details => DetailColumns::for_width_with(
                width_dip,
                self.file_view.column_widths,
                self.file_view.columns_visible,
            ),
            _ => DetailColumns {
                name_x: 8.0,
                name_w: (width_dip - 16.0).max(40.0),
                date: None,
                type_: None,
                size: None,
            },
        }
    }

    /// Fills `unfold_cache` for item `i` at `cell_w` unless it already holds that entry: one
    /// DirectWrite layout pass per anchor / width / name change instead of one per redraw.
    pub(in crate::fence_window) fn refresh_unfold_cache(&mut self, i: usize, cell_w: f32) {
        let it = &self.file_view.items[i];
        let fresh = self
            .file_view
            .unfold_cache
            .as_ref()
            .is_some_and(|c| c.id == it.id && c.cell_w == cell_w && c.name == it.name);
        if fresh {
            return;
        }
        let (text, lines) = pecofence_render::text::fit_lines_counted(
            &it.name,
            &self.chrome.label_format(),
            (cell_w - pecofence_render::fence_chrome::ICON_LABEL_SIDE_INSET * 2.0).max(1.0),
            MAX_UNFOLD_LINES,
        );
        self.file_view.unfold_cache = Some(UnfoldCache {
            id: it.id,
            cell_w,
            name: it.name.clone(),
            text,
            lines,
        });
    }

    pub(in crate::fence_window) fn redraw_content(&mut self) -> Result<()> {
        if self
            .panel_host
            .plugin_panel
            .as_ref()
            .is_some_and(|panel| panel.invalidation.needs_layout())
        {
            let (width, height) = window::window_rect_size(self.hwnd);
            self.layout_panels(width, height)?;
            if let Some(panel) = &mut self.panel_host.plugin_panel {
                panel.invalidation.layout_resolved();
            }
        }
        if self.panel_host.plugin_panel.is_some() {
            let foreground = self.material_foreground();
            let rect = window::window_rect(self.hwnd);
            let cx = (rect.left + rect.right) / 2;
            let cy = (rect.top + rect.bottom) / 2;
            let set = self.backdrops.for_mode(self.backdrop_mode());
            let wallpaper_luminance = set
                .iter()
                .find(|b| {
                    cx >= b.left && cx < b.left + b.width && cy >= b.top && cy < b.top + b.height
                })
                .or(set.first())
                .map(|b| b.wallpaper_luminance);
            let paper = pecofence_plugin_api::PaperEnvironment {
                style: match self.behavior.widget_paper_style.get() {
                    pecofence_core::WidgetPaperStyle::Adaptive => {
                        pecofence_plugin_api::PaperStyle::Adaptive
                    }
                    pecofence_core::WidgetPaperStyle::Light => {
                        pecofence_plugin_api::PaperStyle::Light
                    }
                    pecofence_core::WidgetPaperStyle::Soft => {
                        pecofence_plugin_api::PaperStyle::Soft
                    }
                    pecofence_core::WidgetPaperStyle::Dark => {
                        pecofence_plugin_api::PaperStyle::Dark
                    }
                },
                brightness: self.behavior.widget_paper_brightness.get(),
                wallpaper_luminance,
            };
            let panel = self
                .panel_host
                .plugin_panel
                .as_mut()
                .expect("plugin panel is present");
            let exposure = panel.exposure();
            panel.set_container_state(
                if self.title_bar.tabs.len() > 1 {
                    pecofence_plugin_api::Grouping::Tabbed
                } else {
                    pecofence_plugin_api::Grouping::Single
                },
                exposure,
                exposure != pecofence_plugin_api::Exposure::Hidden,
            );
            let drawn = panel.draw(
                &self.content_panel,
                self.dpi,
                self.behavior.text_scale.get(),
                (u64::from(self.stack.device_generation()) << 32) | u64::from(self.dpi),
                &foreground,
                paper,
            );
            panel.wake_capture_release(self.hwnd);
            self.note_draw_result(drawn?);
            self.publish_accessibility();
            return Ok(());
        }
        if self.row_metrics().is_some() {
            return self.redraw_rows();
        }
        let (cw, ch) = self.content_size_px();
        let scale = self.scale();
        let width_dip = cw as f32 / scale;
        let height_dip = ch as f32 / scale;
        let layout = self.layout(width_dip);
        let ItemLayout::Grid(grid) = &layout else {
            return Ok(());
        };
        let max_scroll = grid.max_scroll(height_dip);
        self.file_view.scroll_y = self.file_view.scroll_y.clamp(0.0, max_scroll);
        self.ensure_icons_and_labels(grid.metrics.cell_w);

        let now = Instant::now();
        self.prune_content_motion(now);
        let mut file_scene = self.prepare_file_scene(&layout, now);
        self.sync_scrollbar_alpha();
        let alphas = self.item_alphas(now);
        let scroll = self.file_view.scroll_y;
        let dragging = self.file_view.ole_drag;
        let cut = self.file_view.cut.clone();
        let pressed = match self.title_bar.pressed {
            Some(PressTarget::Item(i)) if self.title_bar.press_inside => Some(i),
            _ => None,
        };
        let focused = self
            .file_view
            .focus_visible
            .then_some(self.file_view.anchor_index)
            .flatten();
        // The selected anchor item shows its full name (Windows desktop): only when the fitted
        // label had to be shortened, and never under an open rename edit.
        let unfold = self.file_view.anchor_index.filter(|&a| {
            a < self.file_view.items.len()
                && self.file_view.selected.contains(&a)
                && !dragging
                && self.file_view.renaming != Some(self.file_view.items[a].id)
        });
        let shortened = unfold.filter(|&i| {
            let it = &self.file_view.items[i];
            it.label.as_deref().unwrap_or(&it.name) != it.name
        });
        if let Some(i) = shortened {
            self.refresh_unfold_cache(i, grid.metrics.cell_w);
        }
        let full: Option<(&str, u32)> = shortened.and_then(|i| {
            let id = self.file_view.items[i].id;
            self.file_view
                .unfold_cache
                .as_ref()
                .filter(|c| c.id == id)
                .map(|c| (c.text.as_str(), c.lines))
        });
        if let Some((index, (_, lines))) = shortened.zip(full) {
            file_scene.promote(
                index,
                (lines as f32 - self.file_view.label_lines as f32).max(0.0) * grid.metrics.line_h,
            );
        }
        let keys: Vec<String> = {
            let icons = self.file_view.icons.borrow();
            let px = (self.file_view.icon_size as f32 * scale).round() as u32;
            self.file_view
                .items
                .iter()
                .map(|i| icons.draw_key(&i.icon_key, px))
                .collect()
        };
        // Removed items fade out beneath everything else (painted first).
        let mut cells: Vec<ItemCell<'_>> = self
            .file_view
            .leaving
            .iter()
            .map(|l| ItemCell {
                x: l.x,
                y: l.y - scroll,
                w: l.w,
                h: l.h,
                icon_key: &l.icon_key,
                icon: l.icon.as_deref(),
                label: &l.label,
                hover: 0.0,
                selection: 0.0,
                pressed: false,
                focused: false,
                dimmed: false,
                failed: l.failed,
                drop_target: 0.0,
                alpha: l.alpha.value_at(now),
                icon_alpha: 1.0,
                full_label: None,
            })
            .collect();
        cells.extend(self.file_view.items.iter().enumerate().map(|(i, item)| {
            let node = &file_scene.nodes[i];
            let c = node.geometry.bounds;
            ItemCell {
                x: c.x,
                y: c.y,
                w: c.w,
                h: c.h,
                icon_key: &keys[i],
                icon: item.icon.as_deref(),
                label: item.label.as_deref().unwrap_or(&item.name),
                hover: alphas[i].0,
                selection: alphas[i].1,
                pressed: pressed == Some(i) && !dragging,
                focused: focused == Some(i),
                dimmed: cut.contains(&item.id),
                failed: item.icon_failed,
                drop_target: alphas[i].2,
                alpha: node.alpha,
                icon_alpha: item.icon_fade.map_or(1.0, |t| t.value_at(now)),
                full_label: if unfold == Some(i) { full } else { None },
            }
        }));
        let group_headers = group_header_draws(&layout, scroll, 0.0);
        let scrollbar = self.scrollbar_draw();
        let content = ContentDraw {
            items: &cells,
            group_headers: &group_headers,
            icon_size: self.file_view.icon_size as f32,
            label_lines: self.file_view.label_lines,
            line_h: grid.metrics.line_h,
            icon_top: grid.metrics.icon_top,
            label_gap: grid.metrics.label_gap,
            scrollbar,
            empty_text: Some(self.empty_text()),
            drop_highlight: self.file_view.drop_wash.value_at(now),
            marquee: self.marquee_rect_dip(),
            insert_caret: self.insert_caret_dip(0.0),
            insert_caret_alpha: self.file_view.caret_alpha.value_at(now),
            selection_inactive: self.selection_inactive_now(now),
        };
        let theme = self.material_foreground();
        let chrome = self.chrome.clone();
        let bitmaps = self.bitmaps.clone();
        let ok = self
            .content_panel
            .draw_candidate(self.dpi, |session, wd, hd| {
                chrome.draw_content(
                    session,
                    &theme,
                    scale,
                    &mut bitmaps.borrow_mut(),
                    wd,
                    hd,
                    &content,
                )
            })?;
        if ok {
            self.file_view.file_scene = Some(file_scene);
            self.publish_accessibility();
        }
        self.note_draw_result(ok);
        self.note_content_fades(now);
        Ok(())
    }

    /// List / Details: rows below an optional fixed header.
    pub(in crate::fence_window) fn redraw_rows(&mut self) -> Result<()> {
        let Some(metrics) = self.row_metrics() else {
            return Ok(());
        };
        let (cw, ch) = self.content_size_px();
        let scale = self.scale();
        let width_dip = cw as f32 / scale;
        let height_dip = ch as f32 / scale;
        let layout = self.layout(width_dip);
        let view_h = (height_dip - metrics.header_h).max(1.0);
        let max_scroll = layout.max_scroll(view_h);
        self.file_view.scroll_y = self.file_view.scroll_y.clamp(0.0, max_scroll);
        let cols = self.columns_for(width_dip);
        let text_w = (cols.name_w - metrics.icon - 8.0 - 4.0).max(20.0);
        self.ensure_icons_and_labels(text_w);

        let now = Instant::now();
        self.prune_content_motion(now);
        let file_scene = self.prepare_file_scene(&layout, now);
        self.sync_scrollbar_alpha();
        let alphas = self.item_alphas(now);
        let scroll = self.file_view.scroll_y;
        let dragging = self.file_view.ole_drag;
        let cut = self.file_view.cut.clone();
        let pressed_item = match self.title_bar.pressed {
            Some(PressTarget::Item(i)) if self.title_bar.press_inside => Some(i),
            _ => None,
        };
        let header_pressed = match self.title_bar.pressed {
            Some(PressTarget::Header(c)) if self.title_bar.press_inside => Some(header_column(c)),
            _ => None,
        };
        let focused = self
            .file_view
            .focus_visible
            .then_some(self.file_view.anchor_index)
            .flatten();
        // Header cell hover fades (Details only).
        let header_alphas: Vec<(HeaderColumn, f32)> = if metrics.header_h > 0.0 {
            let animate = self.motion.enabled();
            let hovered = self.file_view.header_hover.map(header_column);
            let shown = [
                Some(HeaderColumn::Name),
                cols.date.map(|_| HeaderColumn::Date),
                cols.type_.map(|_| HeaderColumn::Type),
                cols.size.map(|_| HeaderColumn::Size),
            ];
            for c in shown.into_iter().flatten() {
                self.file_view
                    .header_fades
                    .set(animate, c, (hovered == Some(c)) as u8 as f32, now);
            }
            let out = shown
                .into_iter()
                .flatten()
                .map(|c| (c, self.file_view.header_fades.value(&c, now)))
                .collect();
            self.file_view.header_fades.prune(now, |_| true);
            out
        } else {
            self.file_view.header_fades.clear();
            Vec::new()
        };
        let icon_px = (metrics.icon * scale).round() as u32;
        let keys: Vec<String> = {
            let icons = self.file_view.icons.borrow();
            self.file_view
                .items
                .iter()
                .map(|i| icons.draw_key(&i.icon_key, icon_px))
                .collect()
        };
        // Removed rows fade out beneath everything else (painted first).
        let mut rows: Vec<RowCell<'_>> = self
            .file_view
            .leaving
            .iter()
            .map(|l| RowCell {
                y: l.y - scroll + metrics.header_h,
                h: l.h,
                icon_key: &l.icon_key,
                icon: l.icon.as_deref(),
                name: &l.label,
                date: &l.date,
                type_name: &l.type_,
                size: &l.size,
                hover: 0.0,
                selection: 0.0,
                pressed: false,
                focused: false,
                dimmed: false,
                failed: l.failed,
                drop_target: 0.0,
                alpha: l.alpha.value_at(now),
                icon_alpha: 1.0,
            })
            .collect();
        rows.extend(self.file_view.items.iter().enumerate().map(|(i, item)| {
            let node = &file_scene.nodes[i];
            let c = node.geometry.bounds;
            RowCell {
                y: c.y,
                h: c.h,
                icon_key: &keys[i],
                icon: item.icon.as_deref(),
                name: item.label.as_deref().unwrap_or(&item.name),
                date: item.date_label.as_deref().unwrap_or(""),
                type_name: item.type_label.as_deref().unwrap_or(""),
                size: item.size_label.as_deref().unwrap_or(""),
                hover: alphas[i].0,
                selection: alphas[i].1,
                pressed: pressed_item == Some(i) && !dragging,
                focused: focused == Some(i),
                dimmed: cut.contains(&item.id),
                failed: item.icon_failed,
                drop_target: alphas[i].2,
                alpha: node.alpha,
                icon_alpha: item.icon_fade.map_or(1.0, |t| t.value_at(now)),
            }
        }));
        let group_headers = group_header_draws(&layout, scroll, metrics.header_h);
        let scrollbar = self.scrollbar_draw();
        let empty_text = Some(self.empty_text());
        let marquee = self.marquee_rect_dip().map(|m| Rect {
            left: m.left,
            top: m.top + metrics.header_h,
            right: m.right,
            bottom: m.bottom + metrics.header_h,
        });
        let draw = RowsDraw {
            rows: &rows,
            group_headers: &group_headers,
            columns: RowColumns {
                name_x: cols.name_x,
                name_w: cols.name_w,
                date: cols.date,
                type_: cols.type_,
                size: cols.size,
            },
            header_labels: HeaderLabels {
                name: pecofence_core::i18n::text("名称"),
                date: pecofence_core::i18n::text("修改日期"),
                type_: pecofence_core::i18n::text("类型"),
                size: pecofence_core::i18n::text("大小"),
            },
            icon_size: metrics.icon,
            header_h: metrics.header_h,
            sort_column: sort_column(self.file_view.sort),
            sort_descending: self.file_view.sort_reverse,
            header_hover: &header_alphas,
            header_pressed,
            scrollbar,
            empty_text,
            drop_highlight: self.file_view.drop_wash.value_at(now),
            marquee,
            insert_caret: self.insert_caret_dip(metrics.header_h),
            insert_caret_alpha: self.file_view.caret_alpha.value_at(now),
            selection_inactive: self.selection_inactive_now(now),
        };
        let theme = self.material_foreground();
        let chrome = self.chrome.clone();
        let bitmaps = self.bitmaps.clone();
        let wallpaper = self.backdrops.for_mode(self.backdrop_mode()).clone();
        let backdrop = if self.theme.is_liquid_glass() && !wallpaper.is_empty() {
            let r = self.backdrop_rect.unwrap_or_else(|| {
                let r = window::window_rect(self.hwnd);
                (r.left, r.top, r.right - r.left, r.bottom - r.top)
            });
            Some(Backdrop::GpuGlass {
                material: &self.gpu_glass,
                wallpaper: &wallpaper,
                rect: [r.0, r.1, r.2, r.3],
                scale,
                seed: self.paper_seed(),
            })
        } else {
            None
        };
        let opacity = self.material_opacity();
        let ok = self
            .content_panel
            .draw_candidate_ex(self.dpi, |session, clip, wd, hd| {
                chrome.draw_rows(
                    session,
                    Some(clip),
                    &theme,
                    scale,
                    &mut bitmaps.borrow_mut(),
                    wd,
                    hd,
                    &draw,
                    backdrop.as_ref().map(|b| (b, opacity, self.style.tint)),
                )
            })?;
        if ok {
            self.file_view.file_scene = Some(file_scene);
            self.publish_accessibility();
        }
        self.note_draw_result(ok);
        self.note_content_fades(now);
        Ok(())
    }
}

/// Localised caption of a "按时间分组" section (literal keys keep `check-locales.py` honest).
pub(in crate::fence_window) fn bucket_caption(bucket: DateBucket) -> &'static str {
    match bucket {
        DateBucket::Today => pecofence_core::i18n::text("今天"),
        DateBucket::Yesterday => pecofence_core::i18n::text("昨天"),
        DateBucket::ThisWeek => pecofence_core::i18n::text("本周"),
        DateBucket::ThisMonth => pecofence_core::i18n::text("本月"),
        DateBucket::Earlier => pecofence_core::i18n::text("更早"),
    }
}

/// Section headers of `layout` in surface DIPs: scrolled by `scroll` and, for rows, pushed
/// below the fixed column header by `header_h` (the same offset the row cells get). Headers
/// are static: item motion glides the items, the bands stay where the new layout puts them.
pub(in crate::fence_window) fn group_header_draws(
    layout: &ItemLayout,
    scroll: f32,
    header_h: f32,
) -> Vec<GroupHeaderDraw<'static>> {
    layout
        .headers()
        .into_iter()
        .map(|h| GroupHeaderDraw {
            y: h.rect.y - scroll + header_h,
            h: h.rect.h,
            text: bucket_caption(h.bucket),
        })
        .collect()
}
