use super::super::chrome_scene::{ChromeInput, ChromeScene};
use super::*;

impl FenceViewState {
    /// Draws the chrome (backdrop, tabs or title, rim, chevron).
    pub(in crate::fence_window) fn draw_chrome_panel(&mut self) -> Result<()> {
        let now = Instant::now();
        let state = self.title_state(now);
        // DIP height the crop covers (taller than the surface mid height animation).
        let crop_h = self
            .backdrop_rect
            .map_or(0.0, |(_, _, _, h)| h as f32 / self.scale());
        let crop = self.backdrop_crop.as_ref().map(|img| BackdropCrop {
            image: img,
            key: &self.backdrop_key,
            height: crop_h,
        });
        let wallpaper = self.backdrops.for_mode(self.backdrop_mode()).clone();
        let backdrop = match (self.backdrop_mode(), crop) {
            (BackdropMode::Acrylic, _) if self.gpu_material() && !wallpaper.is_empty() => {
                let (x, y, w, h) = self.backdrop_rect.unwrap_or_else(|| {
                    let r = window::window_rect(self.hwnd);
                    (r.left, r.top, r.right - r.left, r.bottom - r.top)
                });
                Backdrop::GpuGlass {
                    material: &self.gpu_glass,
                    wallpaper: &wallpaper,
                    rect: [x, y, w, h],
                    scale: self.scale(),
                    seed: self.paper_seed(),
                }
            }
            (BackdropMode::Acrylic, Some(crop)) => Backdrop::Glass(crop, self.scale()),
            _ => Backdrop::Solid,
        };
        let bitmaps = self.bitmaps.clone();
        // A panel that publishes its own header names the title row.
        let title = self
            .title_bar
            .panel_chrome
            .as_ref()
            .filter(|c| !c.title.is_empty() && self.title_bar.tabs.len() <= 1)
            .map_or_else(|| self.title_bar.title.clone(), |c| c.title.clone());
        let commands: Vec<pecofence_render::fence_chrome::TitleCommandDraw> = self
            .title_bar
            .panel_chrome
            .as_ref()
            .map(|c| {
                c.commands
                    .iter()
                    .enumerate()
                    .map(
                        |(i, command)| pecofence_render::fence_chrome::TitleCommandDraw {
                            glyph: command.glyph,
                            enabled: command.enabled,
                            hover: (self.title_bar.command_hovered == Some(i)) as u8 as f32,
                            pressed: self.title_bar.pressed == Some(PressTarget::Command(i))
                                && self.title_bar.press_inside,
                        },
                    )
                    .collect()
            })
            .unwrap_or_default();
        let command_labels: Vec<&str> = self
            .title_bar
            .panel_chrome
            .as_ref()
            .map(|c| {
                c.commands
                    .iter()
                    .map(|command| command.label.as_str())
                    .collect()
            })
            .unwrap_or_default();
        let mut title_chrome = pecofence_render::fence_chrome::TitleChrome {
            subtitle: self
                .title_bar
                .panel_chrome
                .as_ref()
                .map_or("", |c| c.subtitle.as_str()),
            status: self
                .title_bar
                .panel_chrome
                .as_ref()
                .and_then(|c| c.status.as_ref())
                .map(|s| (s.text.as_str(), s.severity)),
            commands: &commands,
            controls: &[],
        };
        let rolled = self.roll_target();
        // A roll set / cancelled without the animation (reduced motion, retire, external
        // geometry) leaves the progress tween behind: rest it at the settled state.
        if self.animation.roll_anim.is_none()
            && (self.animation.roll_t.target() - self.animation.rolled_up as u8 as f32).abs()
                > f32::EPSILON
        {
            self.animation.roll_t = Tween::at(self.animation.rolled_up as u8 as f32, now);
        }
        let roll_t = self.animation.roll_t.value_at(now);
        // The count is drawn while it fades out after expanding, not only while rolled.
        let count =
            (self.panel_host.plugin_panel.is_none() && (rolled || state.count > 0.0)).then(|| {
                pecofence_core::i18n::format("{0} 项", &[format!("{}", self.file_view.items.len())])
            });
        let opacity = self.material_opacity();
        let theme = self.material_foreground();
        let scale = self.scale();
        let chrome = self.chrome.clone();
        let rects = self.tab_rects();
        let xs = self.tab_draw_xs(now);
        let active = self.active_index();
        // A pressed tab counts as dragged only past the drag threshold; a plain click keeps the
        // pressed caption and the SwitchTab pill glide.
        let dragging = self
            .title_bar
            .tab_drag
            .as_ref()
            .filter(|d| d.moved)
            .map(|d| d.index);
        // A dragged tab carries the active fill itself: no pill glide underneath it.
        if dragging.is_some() {
            self.title_bar.pill_anim = None;
        }
        // Active pill mid-glide: drawn at the tweened place instead of on the active tab.
        let pill = self
            .title_bar
            .pill_anim
            .map(|(x, w)| (x.value_at(now), w.value_at(now)));
        if self
            .title_bar
            .pill_anim
            .is_some_and(|(x, w)| x.is_done(now) && w.is_done(now))
        {
            self.title_bar.pill_anim = None;
        }
        let deco = self.title_deco();
        let style = self.style;
        let pressed_tab = match self.title_bar.pressed {
            Some(PressTarget::Tab(t)) if self.title_bar.press_inside => Some(t),
            _ => None,
        };
        let tabs: Vec<TabDraw<'_>> = self
            .title_bar
            .tabs
            .iter()
            .zip(rects.iter())
            .enumerate()
            .map(|(i, (t, (x, w)))| TabDraw {
                key: t.id.as_u128(),
                x: xs.get(i).copied().unwrap_or(*x),
                w: *w,
                title: &t.title,
                title_size: t.title_size,
                title_color: t.title_color,
                active: i == active,
                hover: self.title_bar.chrome_fades.value(&ChromeKey::Tab(i), now),
                pressed: pressed_tab == Some(i),
                color: t.color.map(|c| ColorF::from_rgba8(c[0], c[1], c[2], 0xFF)),
                drop_target: self
                    .title_bar
                    .chrome_fades
                    .value(&ChromeKey::TabDrop(i), now),
                dragging: dragging == Some(i),
                alpha: 1.0
                    - self
                        .title_bar
                        .chrome_fades
                        .value(&ChromeKey::TabNew(t.id), now),
            })
            .collect();
        let chrome_scene = ChromeScene::new(ChromeInput {
            active: self.active,
            dpi: self.dpi,
            device: self.stack.device_generation(),
            surface: self.chrome_panel.surface_epoch(),
            size: self.chrome_panel.size_px(),
            title_height: theme.title_height,
            title: &title,
            tabs: &tabs,
            deco,
            rolled,
            commands: &command_labels,
            maximized: self.title_bar.maximized,
            state,
            command_states: &commands,
        })
        .with_clipped_captions(
            tabs.iter()
                .filter(|tab| !chrome.tab_title_fits(tab.title, tab.w, tab.title_size, &theme))
                .map(|tab| ContentId::from_u128(tab.key)),
        );
        title_chrome.controls = chrome_scene.controls();
        let ok = self
            .chrome_panel
            .draw_candidate(self.dpi, |session, wd, hd| {
                chrome.draw(
                    session,
                    &mut bitmaps.borrow_mut(),
                    &theme,
                    scale,
                    wd,
                    hd,
                    backdrop,
                    &title,
                    count.as_deref(),
                    rolled,
                    roll_t,
                    opacity,
                    &tabs,
                    pill,
                    deco,
                    state,
                    style,
                    &title_chrome,
                )
            })?;
        if ok {
            self.title_bar.chrome_scene = Some(chrome_scene);
            self.publish_accessibility();
        }
        self.note_draw_result(ok);
        let ntabs = self.title_bar.tabs.len();
        self.title_bar.chrome_fades.prune(now, |k| match k {
            ChromeKey::Tab(i) | ChromeKey::TabDrop(i) => *i < ntabs,
            ChromeKey::TabNew(id) => self.title_bar.tabs.iter().any(|t| t.id == *id),
            _ => true,
        });
        self.title_bar.tab_slide.retain(|(_, t)| !t.is_done(now));
        if self
            .title_bar
            .tab_settle
            .is_some_and(|(_, t)| t.is_done(now))
        {
            self.title_bar.tab_settle = None;
        }
        self.title_bar.chrome_busy = self.title_bar.chrome_fades.busy(now)
            || self.title_bar.pill_anim.is_some()
            || !self.title_bar.merge_t.is_done(now)
            || !self.title_bar.tab_slide.is_empty()
            || self.title_bar.tab_settle.is_some();
        if self.title_bar.chrome_busy {
            self.frames.request();
        }
        Ok(())
    }
}
