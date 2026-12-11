//! Everything that rasterises a surface: chrome panel, content grid, rows, backdrop crop, icon / label fitting and per-item fade sampling.

use crate::commands::DesktopCmd;

use super::*;

mod backdrop;
mod chrome;
mod content;

fn portal_empty_text(health: &pecofence_core::portal::PortalHealth) -> &'static str {
    use pecofence_core::portal::PortalHealth;
    match health {
        PortalHealth::Loading => pecofence_core::i18n::text("正在读取文件夹"),
        PortalHealth::Ready => pecofence_core::i18n::text("此文件夹为空。"),
        PortalHealth::Stale(_) => pecofence_core::i18n::text("文件夹不可用，内容可能已过期"),
    }
}

#[cfg(test)]
mod window_shape_tests {
    use super::corner_preference;
    use pecofence_platform::dwm::CornerPreference;
    use pecofence_render::{Theme, ThemeMode};

    #[test]
    fn dwm_rounding_matches_the_drawn_radius() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let fluent = Theme::for_mode(mode);
            assert_eq!(corner_preference(&fluent), CornerPreference::Round);
            let contrast = fluent.with_contrast_colors([0; 3], [255; 3]);
            assert_eq!(corner_preference(&contrast), CornerPreference::RoundSmall);
            assert_eq!(
                corner_preference(&fluent.with_liquid_glass()),
                CornerPreference::DoNotRound
            );
        }
    }
}

#[cfg(test)]
mod portal_presentation_tests {
    use super::portal_empty_text;
    use pecofence_core::portal::{PortalHealth, ReadFailure};

    #[test]
    fn unavailable_or_loading_is_not_reported_as_empty() {
        let empty = portal_empty_text(&PortalHealth::Ready);
        assert_ne!(portal_empty_text(&PortalHealth::Loading), empty);
        assert_ne!(
            portal_empty_text(&PortalHealth::Stale(ReadFailure::Open("offline".into()))),
            empty
        );
    }
}

pub(super) fn header_column(c: DetailColumn) -> HeaderColumn {
    match c {
        DetailColumn::Name => HeaderColumn::Name,
        DetailColumn::Date => HeaderColumn::Date,
        DetailColumn::Type => HeaderColumn::Type,
        DetailColumn::Size => HeaderColumn::Size,
    }
}

pub(super) fn sort_column(sort: SortMode) -> Option<HeaderColumn> {
    match sort {
        SortMode::Name => Some(HeaderColumn::Name),
        SortMode::Date => Some(HeaderColumn::Date),
        SortMode::Type => Some(HeaderColumn::Type),
        SortMode::Size => Some(HeaderColumn::Size),
        _ => None,
    }
}

pub(super) fn column_sort(c: DetailColumn) -> SortMode {
    match c {
        DetailColumn::Name => SortMode::Name,
        DetailColumn::Date => SortMode::Date,
        DetailColumn::Type => SortMode::Type,
        DetailColumn::Size => SortMode::Size,
    }
}

/// Title-row things whose state alpha fades (keys of the chrome [`Fades`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum ChromeKey {
    /// Title-row reveal (title-on-hover).
    Title,
    /// Title row hovered: row pill + chevron reveal.
    Hover,
    Up,
    Chevron,
    /// Rolled item count.
    Count,
    Tab(usize),
    /// A tab head with files dragged over it (drop-target look).
    TabDrop(usize),
    /// A tab that just joined the strip (merge, re-attach): 1 → 0 is its fade-in remainder,
    /// so the pill draws at alpha `1 - value` (Fluent Fade In, 83 ms linear).
    TabNew(ContentId),
}

/// The selected anchor's unfolded label: `text` is the full name fitted to `MAX_UNFOLD_LINES`
/// at `cell_w`, `lines` how many lines it takes (measured once, when the cache fills).
pub(super) struct UnfoldCache {
    pub(super) id: ItemId,
    pub(super) cell_w: f32,
    pub(super) name: String,
    pub(super) text: String,
    pub(super) lines: u32,
}

/// Applies (or removes) the DWM system backdrop for the chosen material.
pub(super) fn apply_system_backdrop(hwnd: HWND, mode: BackdropMode, dark: bool) {
    // DWM materials fall back to a solid colour on never-activated windows (verified on 26200),
    // so Acrylic is drawn by our own wallpaper pipeline; DWM is only told the colour mode.
    let _ = mode;
    let _ = dwm::set_system_backdrop(hwnd, dwm::SystemBackdrop::None);
    let _ = dwm::set_immersive_dark_mode(hwnd, dark);
}

/// DWM rounds Fluent windows at the theme's radius (Round = 8 DIP, RoundSmall = 4 DIP), so
/// the drawn rim and shadow meet its outline. Liquid Glass draws its own 24 DIP outline.
pub(super) fn apply_window_shape(hwnd: HWND, theme: &Theme) {
    let _ = dwm::set_nonclient_rendering(hwnd, !theme.is_liquid_glass());
    let _ = dwm::set_corner_preference(hwnd, corner_preference(theme));
}

pub(super) fn corner_preference(theme: &Theme) -> dwm::CornerPreference {
    if theme.is_liquid_glass() {
        dwm::CornerPreference::DoNotRound
    } else if theme.corner_radius >= 8.0 {
        dwm::CornerPreference::Round
    } else {
        dwm::CornerPreference::RoundSmall
    }
}

impl FenceViewState {
    /// The theme this fence draws with. A panel that publishes its own header
    /// (`PanelChrome`) is shown like a Windows Settings window: title bar and content
    /// are one matte paper sheet with no title fill or divider, whatever material the
    /// other fences use. Everything else follows the app-wide style.
    pub(super) fn sheet_theme(&self) -> Theme {
        let base = self.base_theme;
        let mut theme = match self.title_bar.panel_chrome.as_ref() {
            None => base,
            Some(_) if base.is_high_contrast() => base,
            Some(chrome) => match chrome.surface {
                None => base.with_paper(),
                // The panel's own ground decides light or dark paper (it follows the paper
                // preference, which can differ from the app mode), and the sheet takes
                // that exact colour.
                Some(ground) => {
                    let dark = pecofence_plugin_api::paper::luminance(ground) < 0.18;
                    let mode = if dark {
                        pecofence_render::ThemeMode::Dark
                    } else {
                        pecofence_render::ThemeMode::Light
                    };
                    let mut sheet = if mode == base.mode {
                        base
                    } else {
                        let mut other = Theme::for_mode(mode);
                        other.accent = base.accent;
                        other.title_height = base.title_height;
                        other
                    }
                    .with_paper();
                    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                    sheet.solid_fill =
                        ColorF::from_rgba8(byte(ground[0]), byte(ground[1]), byte(ground[2]), 0xFF);
                    sheet
                }
            },
        };
        if self.frameless {
            theme.title_height = 0.0;
        }
        theme
    }

    /// Title decorations as drawn: app-style fences (panel chrome) get Windows caption
    /// buttons instead of the roll-up chevron.
    pub(super) fn title_deco(&self) -> TitleDeco {
        TitleDeco {
            captions: self.title_bar.panel_chrome.is_some() && !self.frameless,
            ..self.title_bar.deco
        }
    }

    /// Re-derive the theme after the panel's chrome appeared or went away, and repaint.
    pub(super) fn refresh_sheet(&mut self) {
        let theme = self.sheet_theme();
        if theme == self.theme {
            return;
        }
        self.theme = theme;
        apply_window_shape(self.hwnd, &self.theme);
        if !self.theme.is_liquid_glass() {
            self.gpu_glass.borrow_mut().reset();
        }
        self.glass_dark_text.set(None);
        self.invalidate_backdrop();
        let (w, h) = window::window_rect_size(self.hwnd);
        let _ = self.layout_panels(w, h);
        let _ = self.redraw();
    }

    /// Liquid Glass and Paper render on the GPU from the shared wallpaper at the exact
    /// window rectangle; Fluent draws a CPU acrylic crop.
    pub(super) fn gpu_material(&self) -> bool {
        matches!(
            self.theme.material().backdrop_source(),
            pecofence_render::material::BackdropSource::Lens
                | pecofence_render::material::BackdropSource::Sheet
        )
    }

    /// Per-window paper fibre variation, stable across restarts.
    fn paper_seed(&self) -> f32 {
        (self.fence_id.as_u128() % 997) as f32
    }

    pub(super) fn material_opacity(&self) -> f32 {
        if self.behavior.floating.get() && self.gpu_material() {
            self.opacity.max(1.0)
        } else {
            self.opacity
        }
    }

    /// Adapt content to the clear plate instead of darkening the whole wallpaper.
    pub(super) fn material_foreground(&self) -> Theme {
        if self.theme.is_liquid_glass() && self.gpu_glass.borrow().failed() {
            return self.theme;
        }
        match &self.backdrop_crop {
            Some(image) if self.theme.is_liquid_glass() => {
                // The GPU renders a complete wallpaper-backed material, so floating
                // fences do not expose application text through a transparent centre.
                let theme = self.theme;
                let foreground = theme.over_glass_with_previous_ink(
                    image,
                    self.material_opacity(),
                    self.style.tint,
                    self.glass_dark_text.get(),
                );
                self.glass_dark_text
                    .set(Some(foreground.text_primary.r < 0.5));
                foreground
            }
            _ => self.theme,
        }
    }

    /// Drops the per-item fades: the view now shows a different list (tab switch, layout
    /// change), so nothing should cross-fade from the old one.
    pub(super) fn reset_item_fades(&mut self) {
        self.file_view.item_hover.clear();
        self.file_view.item_sel.clear();
        self.file_view.drop_fades.clear();
    }

    /// Syncs the per-item hover / selection / drop-target fades from the logical state and
    /// samples them: one `(hover, selection, drop_target)` alpha triple per item. Called at the
    /// top of every content draw.
    pub(super) fn item_alphas(&mut self, now: Instant) -> Vec<(f32, f32, f32)> {
        let animate = self.motion.enabled();
        let dragging = self.file_view.ole_drag;
        for (i, it) in self.file_view.items.iter().enumerate() {
            let hover = (self.file_view.hover == Some(i) && !dragging) as u8 as f32;
            self.file_view.item_hover.set(animate, it.id, hover, now);
            let sel = self.file_view.selected.contains(&i) as u8 as f32;
            self.file_view.item_sel.set(animate, it.id, sel, now);
            let drop = (self.file_view.drop_item == Some(i)) as u8 as f32;
            self.file_view.drop_fades.set(animate, it.id, drop, now);
        }
        let out = self
            .file_view
            .items
            .iter()
            .map(|it| {
                (
                    self.file_view.item_hover.value(&it.id, now),
                    self.file_view.item_sel.value(&it.id, now),
                    self.file_view.drop_fades.value(&it.id, now),
                )
            })
            .collect();
        // Fades that settled at 0 go; ids that left the list were dropped in `replace_items`
        // (no per-draw id set: this runs every frame of a glide).
        self.file_view.item_hover.prune(now, |_| true);
        self.file_view.item_sel.prune(now, |_| true);
        self.file_view.drop_fades.prune(now, |_| true);
        out
    }

    /// Drops finished layout / icon motion before a content draw (a finished tween sits at its
    /// end value, so nothing changes visually) and folds the caret away once it has faded out.
    pub(super) fn prune_content_motion(&mut self, now: Instant) {
        self.file_view.item_motion.retain(|_, m| !m.done(now));
        self.file_view.leaving.retain(|l| !l.alpha.is_done(now));
        for item in &mut self.file_view.items {
            if item.icon_fade.is_some_and(|t| t.is_done(now)) {
                item.icon_fade = None;
            }
        }
        if self.file_view.drop_insert.is_none() && self.file_view.caret_alpha.is_done(now) {
            self.file_view.caret_shown = None;
        }
    }

    /// Notes whether a content fade / motion is still running after a draw and keeps the frame
    /// clock ticking while it is.
    pub(super) fn note_content_fades(&mut self, now: Instant) {
        self.file_view.content_busy = self.file_view.item_hover.busy(now)
            || self.file_view.item_sel.busy(now)
            || self.file_view.header_fades.busy(now)
            || self.file_view.drop_fades.busy(now)
            || !self.file_view.selection_inactive.is_done(now)
            || !self.file_view.drop_inactive.is_done(now)
            || !self.file_view.drop_wash.is_done(now)
            || !self.file_view.caret_alpha.is_done(now)
            || self.file_view.item_motion.values().any(|m| !m.done(now))
            || self.file_view.leaving.iter().any(|l| !l.alpha.is_done(now))
            || self
                .file_view
                .items
                .iter()
                .any(|i| i.icon_fade.is_some_and(|t| !t.is_done(now)));
        if self.file_view.content_busy {
            self.frames.request();
        }
    }

    /// Selection colour blend for this draw: the activation cross-fade, pushed towards neutral
    /// grey (1) while a drag from elsewhere hovers the fence (`drop_inactive`, 83 ms) —
    /// Explorer's view is inactive then and only the drop target reads accent.
    pub(super) fn selection_inactive_now(&self, now: Instant) -> f32 {
        let base = self.file_view.selection_inactive.value_at(now);
        let foreign = self.file_view.drop_inactive.value_at(now).clamp(0.0, 1.0);
        base + (1.0 - base) * foreign
    }

    /// Empty-state caption for the fence being shown.
    pub(super) fn empty_text(&self) -> &'static str {
        if self.file_view.is_inbox {
            pecofence_core::i18n::text("没有未归类的项目")
        } else if self.file_view.drop_hover {
            pecofence_core::i18n::text("松开以放入")
        } else if self.file_view.is_portal {
            portal_empty_text(
                self.file_view
                    .portal_health
                    .as_ref()
                    .unwrap_or(&pecofence_core::portal::PortalHealth::Loading),
            )
        } else {
            pecofence_core::i18n::text("将项目拖到此处")
        }
    }

    /// Syncs the title-row fades from the logical state and samples them for this draw.
    pub(super) fn title_state(&mut self, now: Instant) -> TitleState {
        let animate = self.motion.enabled();
        let title_visible = self.title_visible_target();
        let rolled = self.roll_target();
        let f = &mut self.title_bar.chrome_fades;
        f.set(animate, ChromeKey::Title, title_visible as u8 as f32, now);
        f.set(
            animate,
            ChromeKey::Hover,
            self.title_bar.title_hover as u8 as f32,
            now,
        );
        f.set(
            animate,
            ChromeKey::Up,
            self.title_bar.up_hovered as u8 as f32,
            now,
        );
        f.set(
            animate,
            ChromeKey::Chevron,
            self.title_bar.chevron_hovered as u8 as f32,
            now,
        );
        f.set(animate, ChromeKey::Count, rolled as u8 as f32, now);
        let ntabs = if self.title_bar.tabs.len() > 1 {
            self.title_bar.tabs.len()
        } else {
            0
        };
        for i in 0..ntabs {
            f.set(
                animate,
                ChromeKey::Tab(i),
                (self.title_bar.tab_hover == Some(i)) as u8 as f32,
                now,
            );
            f.set(
                animate,
                ChromeKey::TabDrop(i),
                (self.title_bar.drop_tab == Some(i)) as u8 as f32,
                now,
            );
        }
        let inside = self.title_bar.press_inside;
        TitleState {
            title: f.value(&ChromeKey::Title, now),
            hover: f.value(&ChromeKey::Hover, now),
            up_hover: f.value(&ChromeKey::Up, now),
            up_pressed: self.title_bar.pressed == Some(PressTarget::Up) && inside,
            chevron_hover: f.value(&ChromeKey::Chevron, now),
            chevron_pressed: self.title_bar.pressed == Some(PressTarget::Chevron) && inside,
            count: f.value(&ChromeKey::Count, now),
            merge_hint: self.title_bar.merge_t.value_at(now),
            caption_hover: self.title_bar.caption_hovered,
            caption_pressed: match self.title_bar.pressed {
                Some(PressTarget::Caption(button)) if inside => Some(button),
                _ => None,
            },
            maximized: self.title_bar.maximized,
        }
    }

    /// Places the title-row fades at their rest values (first draw: nothing fades in).
    pub(super) fn snap_chrome_fades(&mut self) {
        let now = Instant::now();
        let title = self.title_visible_target() as u8 as f32;
        self.title_bar
            .chrome_fades
            .snap(ChromeKey::Title, title, now);
        self.title_bar
            .chrome_fades
            .snap(ChromeKey::Count, self.roll_target() as u8 as f32, now);
    }
}
