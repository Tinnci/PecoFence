use super::*;

impl FenceViewState {
    /// Re-crops the wallpaper under the window when its rect changed. While the height
    /// animates the crop is cut once for the taller end of the tween in either direction —
    /// the taller of the current height, the tween's target and the crop already in hand —
    /// so the moving bottom edge only reveals or conceals finished pixels. Liquid Glass
    /// instead follows the curved bottom bezel each frame. Returns whether the crop changed.
    pub(in crate::fence_window) fn update_backdrop(&mut self) -> bool {
        let r = window::window_rect(self.hwnd);
        self.update_backdrop_at(r)
    }

    /// Also accepts a pending pure move, so the GPU surface is prepared before Windows
    /// changes the HWND position. Only a tiny contrast sample is computed on the CPU.
    pub(in crate::fence_window) fn update_backdrop_at(&mut self, r: RECT) -> bool {
        let w = r.right - r.left;
        let mut h = r.bottom - r.top;
        // Liquid Glass's displacement field is rebuilt by the GPU renderer only on
        // size/DPI changes; position changes retain every uploaded image.
        if !self.gpu_material()
            && let Some(target) = self.height_target_px()
        {
            h = h.max(target);
        }
        if self.backdrop_crop.is_some()
            && let Some((l, t, cw, ch)) = self.backdrop_rect
            && (l, t, cw) == (r.left, r.top, w)
            && (ch == h || (!self.gpu_material() && self.height_animating() && ch >= h))
        {
            // Same rect, or a collapse / shrink whose crop (cut for the taller start) still
            // covers the visible band: the surface clips it.
            return false;
        }
        let want = (r.left, r.top, w, h);
        let cx = r.left + w / 2;
        let cy = r.top + h.min(r.bottom - r.top) / 2;
        // The set for this fence's *effective* material, so an override crops the right tint.
        let set = self.backdrops.for_mode(self.backdrop_mode());
        let hit = set
            .iter()
            .find(|b| cx >= b.left && cx < b.left + b.width && cy >= b.top && cy < b.top + b.height)
            .or(set.first());
        self.backdrop_crop = if self.gpu_material() && !set.is_empty() {
            Some(pecofence_render::liquid_glass::foreground_sample(
                set,
                [r.left, r.top, w, h],
            ))
        } else {
            hit.map(|b| b.crop_screen_rect(r.left, r.top, w, h))
        };
        self.backdrop_rect = Some(want);
        // The uploaded bitmap belongs to the old crop.
        if !self.gpu_material() {
            self.bitmaps.borrow_mut().remove(&self.backdrop_key);
        }
        true
    }

    /// Forces a fresh crop (new wallpaper set, material or theme) even at the same rect.
    pub(in crate::fence_window) fn invalidate_backdrop(&mut self) {
        self.backdrop_rect = None;
        self.update_backdrop();
    }

    /// Lays out the content panel below the title bar and resizes both surfaces.
    pub(in crate::fence_window) fn layout_panels(&mut self, w: i32, h: i32) -> Result<()> {
        // A content swap still moving would be laid out at the wrong size: settle it first.
        self.finish_content_swap_now();
        // Entrance / exit scales pivot on the window centre (visual units are physical px).
        self.motion
            .set_center(&self.root, w as f32 / 2.0, h as f32 / 2.0);
        self.update_shape_clip(w, h)?;
        self.chrome_panel.resize(w, h)?;
        let title_h = self.title_h_px();
        let content_h = (h - title_h).max(1);
        self.content_panel.resize(w, content_h)?;
        self.content_panel
            .visual
            .set_offset(0.0, title_h as f32, 0.0);
        self.content_panel
            .visual
            .set_visible(!self.animation.rolled_up || self.animation.roll_anim.is_some());
        Ok(())
    }

    /// The clip must follow every height-animation frame even while content stays frozen.
    /// It sits 1 px outside the plate: the chrome draws the antialiased outline itself, and
    /// a second antialiasing pass on the same pixels would thin the corner arcs.
    pub(in crate::fence_window) fn update_shape_clip(&self, w: i32, h: i32) -> Result<()> {
        if self.theme.is_liquid_glass() {
            self.motion.clip_rounded(
                &self.root,
                w as f32,
                h as f32,
                self.theme.corner_radius * self.scale(),
                1.0,
            )?;
        } else {
            self.motion.clear_clip(&self.root)?;
        }
        Ok(())
    }
}
