//! Outgoing OLE drag, internal reordering, and drag-over scroll/hover state on `FenceViewState`.

use super::policy::cached_opens_dropped_files;
use super::*;

impl FenceViewState {
    pub(super) fn drop_input_available(&self, pt: DragPoint) -> bool {
        if !self.input_lifecycle().window() {
            return false;
        }
        let r = window::window_rect(self.hwnd);
        pt.x >= r.left
            && pt.x < r.right
            && pt.y >= r.top
            && pt.y < r.bottom
            && (self.input_lifecycle().body() || pt.y - r.top < self.title_h_px())
    }

    pub(super) fn drop_commit_identity(&self, spot: DropSpot) -> DropCommitIdentity {
        DropCommitIdentity {
            active: self.active,
            tab: spot
                .tab
                .and_then(|i| self.title_bar.tabs.get(i))
                .map(|tab| tab.id),
            folder: spot
                .folder
                .and_then(|i| self.file_view.items.get(i))
                .map(|item| (item.id, item.path.clone())),
            launch: spot
                .launch
                .and_then(|i| self.file_view.items.get(i))
                .map(|item| (item.id, item.path.clone())),
            insertion: spot.insert.map(|index| {
                (
                    index,
                    self.file_view.items.iter().map(|item| item.id).collect(),
                )
            }),
            self_drop: spot.self_drop,
        }
    }

    /// Insertion index for reordering at a client-pixel point: only in a 手动-sorted virtual
    /// fence and only inside the item area.
    pub(in crate::fence_window) fn insertion_at(&self, x_px: i32, y_px: i32) -> Option<usize> {
        if self.animation.rolled_up
            || self.file_view.sort != SortMode::Manual
            || self.file_view.is_portal
        {
            return None;
        }
        let title_h = self.title_h_px();
        let (cw, ch) = self.content_size_px();
        if x_px < 0 || x_px >= cw || y_px < title_h || y_px >= title_h + ch {
            return None;
        }
        let scale = self.scale();
        let layout = self.layout(cw as f32 / scale);
        let x = x_px as f32 / scale;
        let y = (y_px - title_h) as f32 / scale - layout.fixed_top();
        if y < 0.0 {
            return None;
        }
        Some(layout.insertion_index(x, y + self.file_view.scroll_y, self.file_view.items.len()))
    }

    /// The insertion caret in visual content DIPs (`header_h` offsets rows below the header):
    /// at the live slot, or at the last slot while the caret fades out.
    pub(in crate::fence_window) fn insert_caret_dip(&self, header_h: f32) -> Option<Rect> {
        let i = self.file_view.drop_insert.or(self.file_view.caret_shown)?;
        let scale = self.scale();
        let (cw, _) = self.content_size_px();
        let layout = self.layout(cw as f32 / scale);
        let c = layout.insertion_caret(i, self.file_view.items.len());
        Some(Rect::from_xywh(
            c.x,
            c.y - self.file_view.scroll_y + header_h,
            c.w,
            c.h,
        ))
    }

    /// A folder item under a client-pixel point that is not one of `exclude` (the items being
    /// dragged): Explorer moves dropped files into it. The Recycle Bin item counts too (a drop
    /// on it recycles).
    pub(in crate::fence_window) fn folder_drop_target(
        &self,
        x_px: i32,
        y_px: i32,
        exclude: &[ItemId],
    ) -> Option<usize> {
        let i = self.hit_item(x_px, y_px)?;
        let it = self.file_view.items.get(i)?;
        let target = it.is_folder || pecofence_platform::shell::is_recycle_bin_path(&it.path);
        (target && !exclude.contains(&it.id)).then_some(i)
    }

    /// A program or a shortcut to one under a client-pixel point that is not one of `exclude`:
    /// files dropped on it open with it.
    pub(in crate::fence_window) fn launch_drop_target(
        &self,
        x_px: i32,
        y_px: i32,
        exclude: &[ItemId],
    ) -> Option<usize> {
        let i = self.hit_item(x_px, y_px)?;
        let it = self.file_view.items.get(i)?;
        (!exclude.contains(&it.id) && cached_opens_dropped_files(it)).then_some(i)
    }

    /// Resolves what a drag at screen point (sx, sy) targets in this window.
    pub(in crate::fence_window) fn drop_spot_at(
        &self,
        sx: i32,
        sy: i32,
        internal: Option<&InternalDrag>,
    ) -> DropSpot {
        self.drop_spot_with(sx, sy, internal, self.file_view.drop_launch)
    }

    /// `drop_spot_at` with programs as targets or not (`launch`: the drag carries files).
    pub(in crate::fence_window) fn drop_spot_with(
        &self,
        sx: i32,
        sy: i32,
        internal: Option<&InternalDrag>,
        launch: bool,
    ) -> DropSpot {
        let r = window::window_rect(self.hwnd);
        let (cx, cy) = (sx - r.left, sy - r.top);
        let mut spot = DropSpot::default();
        if self.title_bar.tabs.len() > 1 {
            spot.tab = self.tab_at(cx, cy);
            // Items dragged onto the pill of the fence they already belong to: Explorer shows
            // "not allowed" for a same-folder drop, and the drop would be a no-op anyway.
            if let (Some(i), Some(d)) = (spot.tab, internal)
                && self.title_bar.tabs.get(i).map(|t| t.id) == Some(d.from)
            {
                spot.tab = None;
                spot.self_drop = true;
                return spot;
            }
        }
        if spot.tab.is_some() {
            return spot;
        }
        let exclude: &[ItemId] = internal.map(|d| d.items.as_slice()).unwrap_or(&[]);
        spot.folder = self.folder_drop_target(cx, cy, exclude);
        if spot.folder.is_some() {
            return spot;
        }
        // Items dragged within their own fence keep reordering over a program icon (a
        // 程序 fence is all shortcuts); from anywhere else the program opens them.
        if launch && internal.is_none_or(|d| d.from != self.active) {
            spot.launch = self.launch_drop_target(cx, cy, exclude);
            if spot.launch.is_some() {
                return spot;
            }
        }
        if let Some(d) = internal
            && d.from == self.active
        {
            match self.insertion_at(cx, cy) {
                Some(i) => spot.insert = Some(i),
                None => spot.self_drop = true,
            }
        }
        spot
    }

    /// Shows the highlights for a drag target (`None` = drag left / dropped).
    pub(in crate::fence_window) fn apply_drop_feedback(&mut self, spot: Option<DropSpot>) {
        let (content_changed, chrome_changed) = self.set_drop_feedback(spot);
        if content_changed {
            let _ = self.redraw();
        } else if chrome_changed {
            let _ = self.redraw_chrome_only();
        }
    }

    /// Updates the drop highlight state without drawing; returns (content changed, chrome
    /// changed) for the caller's own redraw.
    pub(in crate::fence_window) fn set_drop_feedback(
        &mut self,
        spot: Option<DropSpot>,
    ) -> (bool, bool) {
        let (tab, folder, insert, wash) = match spot {
            Some(s) => (
                s.tab,
                s.folder.or(s.launch),
                s.insert,
                s.tab.is_none()
                    && s.folder.is_none()
                    && s.launch.is_none()
                    && s.insert.is_none()
                    && !s.self_drop,
            ),
            None => {
                self.file_view.drop_launch = false;
                (None, None, None, false)
            }
        };
        let now = Instant::now();
        let chrome_changed = self.title_bar.drop_tab != tab;
        let content_changed = self.file_view.drop_item != folder
            || self.file_view.drop_insert != insert
            || self.file_view.drop_hover != wash;
        self.title_bar.drop_tab = tab;
        self.file_view.drop_item = folder;
        self.file_view.drop_insert = insert;
        if self.file_view.drop_hover != wash {
            // Fluent fade in (83 ms) / direct exit (167 ms) for the fence-wide wash + ring.
            self.file_view.drop_hover = wash;
            let (to, dur) = if wash {
                (1.0, motion::FASTER)
            } else {
                (0.0, motion::FAST)
            };
            self.file_view
                .drop_wash
                .retarget(to, self.anim_dur(dur), Curve::Linear, now);
        }
        // The caret's position snaps between slots (a Win32 insert mark jumps too); only its
        // alpha fades, and it keeps its last slot while fading out.
        if insert.is_some() {
            self.file_view.caret_shown = insert;
        }
        let caret_to = insert.is_some() as u8 as f32;
        if (self.file_view.caret_alpha.target() - caret_to).abs() > f32::EPSILON {
            self.file_view.caret_alpha.retarget(
                caret_to,
                self.anim_dur(motion::FASTER),
                Curve::Linear,
                now,
            );
        }
        // Own selection greys out while a foreign drag hovers anything in the fence (Explorer's
        // view is inactive then): 83 ms both ways, like the wash / caret / tab fades, so the
        // one remaining drop-feedback element no longer pops. `tick` repaints the content while
        // it runs (a tab-head hover alone changes no content flag).
        let foreign = !self.file_view.ole_drag
            && (wash || folder.is_some() || insert.is_some() || tab.is_some());
        let inactive_to = foreign as u8 as f32;
        if (self.file_view.drop_inactive.target() - inactive_to).abs() > f32::EPSILON {
            self.file_view.drop_inactive.retarget(
                inactive_to,
                self.anim_dur(motion::FASTER),
                Curve::Linear,
                now,
            );
            if !self.file_view.selected.is_empty() {
                self.file_view.content_busy = true;
                self.frames.request();
            }
        }
        if spot.is_none() {
            self.end_drag_dwell();
        }
        (content_changed, chrome_changed)
    }

    /// Stops the drag dwell timer (drag left, dropped, or ended).
    pub(in crate::fence_window) fn end_drag_dwell(&mut self) {
        if self.animation.drag_peek_armed {
            self.animation.drag_peek_armed = false;
            window::kill_timer(self.hwnd, TIMER_DRAG_PEEK);
        }
    }

    /// Drag dwell bookkeeping for a drag hovering this window (called from DragEnter / DragOver
    /// after the highlights were updated): arms the rolled-fence unroll once. A drag resting on
    /// a tab head deliberately does NOT switch tabs (Explorer's own strip does not either, and
    /// a drop onto the head already lands in that tab's page); a switch mid-drag would also run
    /// the content cross-fade and clear the selection while the OLE loop is active.
    pub(in crate::fence_window) fn update_drag_dwell(&mut self, hover_peek: bool) {
        if self.animation.rolled_up
            && !self.animation.peeking
            && self.animation.roll_anim.is_none()
            && hover_peek
            && !self.animation.drag_peek_armed
        {
            // A rolled fence is one title-bar target: any position within it keeps the dwell.
            self.animation.drag_peek_armed = true;
            window::set_timer(self.hwnd, TIMER_DRAG_PEEK, Tooltip::hover_delay_ms());
        }
    }

    /// Renders the selected items exactly as they are on screen into a bitmap for the shell's
    /// drag image (`DI_GETDRAGIMAGE`), with the cursor's offset into it, so the translucent copy
    /// lifts off from the icons' own places instead of popping in at the cursor (Explorer's
    /// DefView answers this way for a small selection footprint). None = let the shell use its
    /// default image — the thumbnail stack with the item-count badge — which Explorer also
    /// falls back to for more than `DRAG_IMAGE_MAX_ITEMS` items or a footprint wider / taller
    /// than `DRAG_IMAGE_MAX_DIP`, so the image never blankets the drop target.
    pub(in crate::fence_window) fn render_drag_image(&self) -> Option<DragImage> {
        if self.animation.rolled_up || self.file_view.selected.is_empty() {
            return None;
        }
        let scale = self.scale();
        let (cw, ch) = self.content_size_px();
        let (width_dip, height_dip) = (cw as f32 / scale, ch as f32 / scale);
        let layout = self.layout(width_dip);
        let fixed = layout.fixed_top();
        let mut idx: Vec<usize> = self
            .file_view
            .selected
            .iter()
            .copied()
            .filter(|i| *i < self.file_view.items.len())
            .collect();
        idx.sort_unstable();
        // Cells in visual content DIPs, clipped to the viewport like a ListView's client area.
        let scene = self.committed_file_scene()?;
        let cells: Vec<(usize, CellRect)> = idx
            .iter()
            .filter_map(|&i| {
                let node = scene.node(self.file_view.items[i].id)?;
                let bounds = node.geometry.bounds;
                (node.alpha > 0.0).then_some((
                    i,
                    CellRect {
                        x: bounds.x,
                        y: bounds.y,
                        w: bounds.w,
                        h: bounds.h,
                    },
                ))
            })
            .filter(|(_, r)| r.y + r.h > fixed && r.y < height_dip)
            .collect();
        if cells.len() > DRAG_IMAGE_MAX_ITEMS {
            return None;
        }
        let first = cells.first()?.1;
        let (mut l, mut t, mut r, mut b) = (first.x, first.y, first.x + first.w, first.y + first.h);
        for (_, c) in &cells {
            l = l.min(c.x);
            t = t.min(c.y);
            r = r.max(c.x + c.w);
            b = b.max(c.y + c.h);
        }
        let (l, t, r, b) = (
            l.max(0.0),
            t.max(fixed),
            r.min(width_dip),
            b.min(height_dip),
        );
        let (bw, bh) = (r - l, b - t);
        if bw <= 0.0 || bh <= 0.0 || !drag_image_fits(bw, bh) {
            return None;
        }
        let (w_px, h_px) = ((bw * scale).ceil() as u32, (bh * scale).ceil() as u32);
        if w_px == 0 || h_px == 0 || w_px > 4096 || h_px > 4096 {
            return None;
        }
        // The image is anchored at the press point, not the live cursor: DI_GETDRAGIMAGE
        // arrives after the pointer has moved past the drag threshold (and mouse messages
        // coalesce), so on a 22 DIP row the cursor is often already outside the footprint;
        // the press is always inside the grabbed cell. The shell clamps the offset into the
        // bitmap, so a press outside the footprint (a selection that scrolled away from the
        // grabbed item) would make the image jump to the cursor: fall back to the shell's.
        let win = window::window_rect(self.hwnd);
        let (px, py) = self.file_view.ole_drag_press;
        let (press_x, press_y) = (win.left + px, win.top + py);
        let origin_x = win.left + (l * scale).round() as i32;
        let origin_y = win.top + self.title_h_px() + (t * scale).round() as i32;
        if press_x < origin_x
            || press_x >= origin_x + w_px as i32
            || press_y < origin_y
            || press_y >= origin_y + h_px as i32
        {
            return None;
        }
        let rt = self.stack.create_render_target(w_px, h_px).ok()?;
        let theme = self.theme;
        let chrome = self.chrome.clone();
        // Fresh uploads for the one-off target; the shared cache belongs to the surfaces.
        let mut bitmaps = BitmapCache::new();
        let transform = Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: 0.0,
            m32: 0.0,
        };
        let icon_px = (self.icon_dip() * scale).round() as u32;
        let keys: Vec<String> = {
            let icons = self.file_view.icons.borrow();
            cells
                .iter()
                .map(|(i, _)| icons.draw_key(&self.file_view.items[*i].icon_key, icon_px))
                .collect()
        };
        let drawn = match &layout {
            ItemLayout::Grid(grid) => {
                let items: Vec<ItemCell<'_>> = cells
                    .iter()
                    .zip(keys.iter())
                    .map(|((i, c), key)| {
                        let item = &self.file_view.items[*i];
                        ItemCell {
                            x: c.x - l,
                            y: c.y - t,
                            w: c.w,
                            h: c.h,
                            icon_key: key,
                            icon: item.icon.as_deref(),
                            label: item.label.as_deref().unwrap_or(&item.name),
                            hover: 0.0,
                            selection: 0.0,
                            pressed: false,
                            focused: false,
                            dimmed: false,
                            failed: item.icon_failed,
                            drop_target: 0.0,
                            alpha: 1.0,
                            icon_alpha: 1.0,
                            full_label: None,
                        }
                    })
                    .collect();
                let content = ContentDraw {
                    items: &items,
                    group_headers: &[],
                    icon_size: self.file_view.icon_size as f32,
                    label_lines: self.file_view.label_lines,
                    line_h: grid.metrics.line_h,
                    icon_top: grid.metrics.icon_top,
                    label_gap: grid.metrics.label_gap,
                    scrollbar: None,
                    empty_text: None,
                    drop_highlight: 0.0,
                    marquee: None,
                    insert_caret: None,
                    insert_caret_alpha: 0.0,
                    selection_inactive: 0.0,
                };
                rt.draw(|session| {
                    session.set_transform(&transform);
                    chrome.draw_content(session, &theme, scale, &mut bitmaps, bw, bh, &content)
                })
            }
            ItemLayout::Rows { metrics, .. } => {
                let cols = self.columns_for(width_dip);
                let rows: Vec<RowCell<'_>> = cells
                    .iter()
                    .zip(keys.iter())
                    .map(|((i, c), key)| {
                        let item = &self.file_view.items[*i];
                        RowCell {
                            y: c.y - t,
                            h: c.h,
                            icon_key: key,
                            icon: item.icon.as_deref(),
                            name: item.label.as_deref().unwrap_or(&item.name),
                            date: item.date_label.as_deref().unwrap_or(""),
                            type_name: item.type_label.as_deref().unwrap_or(""),
                            size: item.size_label.as_deref().unwrap_or(""),
                            hover: 0.0,
                            selection: 0.0,
                            pressed: false,
                            focused: false,
                            dimmed: false,
                            failed: item.icon_failed,
                            drop_target: 0.0,
                            alpha: 1.0,
                            icon_alpha: 1.0,
                        }
                    })
                    .collect();
                let draw = RowsDraw {
                    rows: &rows,
                    group_headers: &[],
                    columns: RowColumns {
                        name_x: cols.name_x - l,
                        name_w: cols.name_w,
                        date: cols.date.map(|(x, w)| (x - l, w)),
                        type_: cols.type_.map(|(x, w)| (x - l, w)),
                        size: cols.size.map(|(x, w)| (x - l, w)),
                    },
                    header_labels: HeaderLabels::default(),
                    icon_size: metrics.icon,
                    header_h: 0.0,
                    sort_column: None,
                    sort_descending: false,
                    header_hover: &[],
                    header_pressed: None,
                    scrollbar: None,
                    empty_text: None,
                    drop_highlight: 0.0,
                    marquee: None,
                    insert_caret: None,
                    insert_caret_alpha: 0.0,
                    selection_inactive: 0.0,
                };
                rt.draw(|session| {
                    session.set_transform(&transform);
                    chrome.draw_rows(
                        session,
                        None,
                        &theme,
                        scale,
                        &mut bitmaps,
                        bw,
                        bh,
                        &draw,
                        None,
                    )
                })
            }
        };
        if let Err(e) = drawn {
            tracing::debug!(error = %e, "drag image render failed; shell default used");
            return None;
        }
        let bgra = rt.read_pixels().ok()?;
        // The shell places the image at cursor - offset: with the offset taken at the press
        // point the copy lands pixel-exactly over the source, displaced by whatever the pointer
        // has moved since (a ListView's LVN_BEGINDRAG anchor).
        Some(DragImage {
            width: w_px,
            height: h_px,
            offset: (press_x - origin_x, press_y - origin_y),
            bgra,
        })
    }
}
