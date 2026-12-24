//! `FenceWindow`: the HWND-owning handle and its public API (create, set_items, set_tabs, show / hide, …).

use super::*;

mod chrome;
#[cfg(feature = "test-script")]
mod debug;
mod views;

pub struct FenceWindowSpec<'a> {
    pub fence_id: ContainerId,
    pub content_id: ContentId,
    pub title: &'a str,
    pub is_inbox: bool,
    pub rolled_up: bool,
    pub icon_size: u32,
    pub label_lines: u8,
    pub auto_height: bool,
    pub bounds: RECT,
    pub expanded_h_px: i32,
    pub items: Vec<ItemView>,
}

pub struct FenceWindow {
    pub id: ContainerId,
    pub(in crate::fence_window) window: Window,
    pub(in crate::fence_window) view: Rc<RefCell<Option<FenceViewState>>>,
    pub(in crate::fence_window) anchor: AnchorCell,
    pub(in crate::fence_window) _drop_target: Option<DropTargetRegistration>,
    pub(in crate::fence_window) panel_host: Rc<dyn FencePanelHost>,
}

impl Drop for FenceWindow {
    fn drop(&mut self) {
        // RevokeDragDrop needs a live HWND; otherwise OLE keeps its AddRef'd IDropTarget (and
        // with it the view state and the shadow window) forever.
        self._drop_target.take();
        // The uploaded wallpaper crop is keyed by HWND, which Windows may hand to the next
        // window: drop it so a new fence never starts with this one's backdrop.
        if let Ok(guard) = self.view.try_borrow()
            && let Some(v) = guard.as_ref()
            && let Ok(mut bitmaps) = v.bitmaps.try_borrow_mut()
        {
            bitmaps.remove(&v.backdrop_key);
        }
    }
}

impl FenceWindow {
    #[allow(dead_code)]
    pub fn create(ctx: &FenceContext, spec: FenceWindowSpec<'_>) -> Result<Self> {
        Self::create_inner(ctx, spec, true)
    }

    /// Creates a window without the initial empty `redraw()`. Callers must immediately follow
    /// with `set_content` and `set_tabs` before showing the window.
    pub(crate) fn create_deferred(
        ctx: &FenceContext,
        spec: FenceWindowSpec<'_>,
    ) -> Result<Self> {
        Self::create_inner(ctx, spec, false)
    }

    fn create_inner(
        ctx: &FenceContext,
        spec: FenceWindowSpec<'_>,
        initial_redraw: bool,
    ) -> Result<Self> {
        let FenceWindowSpec {
            fence_id,
            content_id,
            title,
            is_inbox,
            rolled_up,
            icon_size,
            label_lines,
            auto_height,
            bounds,
            expanded_h_px,
            items,
        } = spec;
        let view: Rc<RefCell<Option<FenceViewState>>> = Rc::new(RefCell::new(None));
        let accessibility = Rc::new(pecofence_platform::accessibility::WindowAccessibility::new());
        let handler = Self::make_handler(ctx, fence_id, view.clone(), accessibility.clone());
        let shadow = ShadowWindow::create(&ctx.shadow_class, ctx.shadow_style.get())?;

        let height = if rolled_up {
            (ctx.theme.borrow().title_height * (monitors::system_dpi().max(96) as f32 / 96.0))
                .round() as i32
        } else {
            bounds.bottom - bounds.top
        };
        // Desktop automation needs an activatable app window. Keep the production
        // transparency path: a GDI redirection bitmap would fill the clipped corners and
        // clear glass interior, hiding composition/desktop integration bugs in the audit.
        let extended_style = if cfg!(debug_assertions)
            && pecofence_core::brand::var_os("PECOFENCE_UI_TEST_WINDOWS").is_some()
        {
            style::EX_NOREDIRECTIONBITMAP
        } else {
            style::EX_NOACTIVATE | style::EX_TOOLWINDOW | style::EX_NOREDIRECTIONBITMAP
        };
        let window = WindowBuilder::new(&ctx.class)
            .title(title)
            .style(style::POPUP | style::THICKFRAME | style::CLIPCHILDREN | style::CLIPSIBLINGS)
            .ex_style(extended_style)
            .bounds(
                bounds.left,
                bounds.top,
                bounds.right - bounds.left,
                height.max(1),
            )
            .create(handler)?;
        let hwnd = window.hwnd();
        apply_window_shape(hwnd, &ctx.theme.borrow());
        let _ = dwm::set_border_color_none(hwnd);
        let _ = dwm::set_excluded_from_peek(hwnd, true);
        let _ = dwm::set_transitions_disabled(hwnd, true);
        apply_system_backdrop(
            hwnd,
            ctx.behavior.backdrop.get(),
            matches!(ctx.theme.borrow().mode, pecofence_render::ThemeMode::Dark),
        );
        // WM_NCCALCSIZE was not handled during CreateWindowEx. Remove its cached native
        // resize border BEFORE sizing the composition surfaces or showing the first frame.
        let initial_client = window.client_size();
        window.recalculate_frame()?;
        tracing::debug!(
            target: "pecofence::frame_shape",
            title, ?initial_client, client = ?window.client_size(),
            "initial nonclient layout corrected"
        );

        let target = ctx.stack.create_target(hwnd)?;
        let root = ctx.stack.compositor.create_container_visual();
        target.set_root(&root);
        let chrome_panel = Panel::new(&ctx.stack)?;
        let content_panel = Panel::new(&ctx.stack)?;
        root.children().insert_at_top(&chrome_panel.visual);
        root.children().insert_at_top(&content_panel.visual);

        let dpi = window.dpi().max(96);
        // Re-derive the rolled height with the window's real DPI.
        let theme = *ctx.theme.borrow();
        let mut state = FenceViewState {
            title_bar: TitleBar {
                title: title.to_string(),
                tabs: Vec::new(),
                tab_hover: None,
                tab_drag: None,
                tab_slide: Vec::new(),
                merge_gap: None,
                tab_natural_w: RefCell::new(Vec::new()),
                tab_settle: None,
                drop_tab: None,
                title_renaming: false,
                detach_pending: false,
                detach_cancelled: false,
                remote_drag: None,
                deco: TitleDeco::default(),
                up_hovered: false,
                chevron_hovered: false,
                panel_chrome: None,
                command_hovered: None,
                caption_hovered: None,
                maximized: false,
                pressed: None,
                press_inside: false,
                press_origin: (0, 0),
                chrome_fades: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                merge_hint: false,
                merge_t: Tween::at(0.0, Instant::now()),
                chrome_scene: None,
                chrome_busy: false,
                title_hover: false,
                pill_anim: None,
            },
            panel_host: PanelHost {
                is_panel: false,
                plugin_panel: None,
                input_capture_release: Rc::new(Cell::new(false)),
            },
            animation: WindowMotion {
                rolled_up,
                expanded_h_px: expanded_h_px.max(1),
                drag_peek_armed: false,
                grab_alpha: Tween::at(0.0, Instant::now()),
                grab_busy: false,
                click_pending: None,
                suppress_dblclk: false,
                roll_anim: None,
                roll_t: Tween::at(rolled_up as u8 as f32, Instant::now()),
                height_anim: None,
                vis_fade: None,
                vis_gen: 0,
                vis_deadline: None,
                retired: false,
                outgoing: Vec::new(),
                spares: Vec::new(),
                swap_gen: 0,
                swap_deadline: None,
                shadow_uploaded: None,
                shadow_alpha: Tween::at(1.0, Instant::now()),
                shadow_fading: false,
                peeking: false,
            },
            file_view: FileView {
                is_inbox,
                icon_size,
                label_lines,
                items,
                rbutton_swallow: false,
                renaming: None,
                unfold_cache: None,
                focus_visible: false,
                win_active: false,
                selection_inactive: Tween::at(1.0, Instant::now()),
                drop_inactive: Tween::at(0.0, Instant::now()),
                item_hover: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                item_sel: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                header_fades: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                drop_fades: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                drop_wash: Tween::at(0.0, Instant::now()),
                caret_alpha: Tween::at(0.0, Instant::now()),
                caret_shown: None,
                item_motion: HashMap::new(),
                file_scene: None,
                leaving: Vec::new(),
                content_busy: false,
                last_scroll: None,
                navigate_folders: false,
                layout: ViewLayout::Icons,
                sort: SortMode::Manual,
                sort_reverse: false,
                group_by_date: false,
                header_hover: None,
                column_widths: DetailColumns::DEFAULT_WIDTHS,
                columns_visible: [true; 3],
                col_drag: None,
                is_portal: false,
                portal_health: None,
                label_w: 0.0,
                hover: None,
                selected: HashSet::new(),
                scroll_y: 0.0,
                scroll_memory: HashMap::new(),
                scroll_restore: None,
                scroll_anim: None,
                icons: ctx.icons.clone(),
                drag: None,
                ole_drag: false,
                ole_drag_press: (0, 0),
                marquee: None,
                drop_item: None,
                drop_launch: false,
                drop_insert: None,
                scroll_drag: None,
                page_repeat: None,
                scrollbar_hot: false,
                sb_width: Tween::at(ScrollbarDraw::REST_WIDTH, Instant::now()),
                sb_alpha: Tween::at(
                    if ctx.behavior.hide_inactive_scrollbar.get() {
                        0.0
                    } else {
                        1.0
                    },
                    Instant::now(),
                ),
                sb_parts: Tween::at(0.0, Instant::now()),
                sb_arrow_fades: Fades::new(motion::FASTER, motion::FASTER, Curve::Linear),
                sb_pointer: None,
                sb_busy: false,
                drag_scroll: None,
                type_ahead: String::new(),
                type_ahead_at: None,
                pending_rename: None,
                cut: HashSet::new(),
                wheel_zoom_accum: 0,
                auto_height,
                spacing: Spacing::Normal,
                anchor_index: None,
                range_anchor: None,
                drop_hover: false,
            },
            fence_id,
            accessibility: accessibility.publisher(),
            active: content_id,
            mouse_inside: false,
            dpi,
            theme,
            base_theme: theme,
            glass_dark_text: Cell::new(None),
            backdrops: ctx.backdrops.borrow().clone(),
            backdrop_crop: None,
            backdrop_rect: None,
            backdrop_key: format!("backdrop:{:x}", hwnd.0 as isize),
            gpu_glass: RefCell::new(pecofence_render::gpu_glass::GpuGlass::default()),
            chrome_panel,
            content_panel,
            _target: target,
            root,
            chrome: ctx.chrome.clone(),
            bitmaps: ctx.bitmaps.clone(),
            queue: ctx.queue.clone(),
            tip: None,
            tip_target: None,
            tip_expires: None,
            tip_hidden_at: None,
            tip_wait: None,
            locked: false,
            backdrop_override: None,
            opacity: 1.0,
            style: FenceStyle::default(),
            widget_grid: None,
            frameless: false,
            device_lost: false,
            stack: ctx.stack.clone(),
            motion: ctx.motion.clone(),
            frames: ctx.frames.clone(),
            hwnd,
            shadow,
            behavior: ctx.behavior.clone(),
        };
        if rolled_up {
            let th = state.title_h_px();
            let _ = window.set_bounds(bounds.left, bounds.top, bounds.right - bounds.left, th);
        }
        state.update_backdrop();
        state.snap_chrome_fades();
        let (w, h) = window.client_size();
        state.layout_panels(w, h)?;
        if initial_redraw {
            state.redraw()?;
        }
        state.update_shadow();
        let shadow_hwnd = state.shadow.hwnd();
        *view.borrow_mut() = Some(state);

        let drop_target = DropTargetRegistration::register(
            hwnd,
            Box::new(FenceDropHandler {
                queue: ctx.queue.clone(),
                view: view.clone(),
                kind: DropKind::None,
                behavior: ctx.behavior.clone(),
                helper: dragdrop::DropTargetHelper::new(),
                data: None,
                last_description: None,
                right_button: false,
                over_stats: Default::default(),
            }),
        )
        .map_err(|e| tracing::warn!(error = %e, "RegisterDragDrop failed"))
        .ok();

        if let Some(a) = ctx.anchor.borrow_mut().as_mut() {
            a.register_fence(hwnd, Some(shadow_hwnd));
        }
        Ok(Self {
            id: fence_id,
            window,
            view,
            anchor: ctx.anchor.clone(),
            _drop_target: drop_target,
            panel_host: ctx.panel_host.clone(),
        })
    }

    pub fn hwnd(&self) -> HWND {
        self.window.hwnd()
    }

    /// Fades the window out (167 ms, shrinking to 0.97) ahead of its destruction. Returns
    /// true when the fade runs — the owner must keep the `FenceWindow` alive until
    /// `Command::Desktop(DesktopCmd::FadeOutDone)` arrives for its hwnd; false = already hidden, drop it now.
    /// The window leaves the desktop anchor at once so quick hide / show, Peek and re-anchoring
    /// no longer touch it, and nothing may show it again (`retired`).
    pub fn retire(&self) -> bool {
        let hwnd = self.hwnd();
        if let Some(v) = self.view.borrow_mut().as_mut() {
            v.animation.retired = true;
            // A dying window is not ticked any more: freeze motion in flight and stop the
            // hover-peek timers instead of leaving them to fire into a fading window.
            v.animation.roll_anim = None;
            v.animation.height_anim = None;
            window::kill_timer(hwnd, TIMER_PEEK_OPEN);
            window::kill_timer(hwnd, TIMER_PEEK_CLOSE);
        }
        if let Ok(mut guard) = self.anchor.try_borrow_mut()
            && let Some(a) = guard.as_mut()
        {
            a.unregister_fence(hwnd);
        }
        hide_with_fade(&self.view, hwnd, true, true)
    }

    pub fn rect(&self) -> RECT {
        self.window.window_rect()
    }

    /// One-line state summary for `--test-script dump`: what the compositor shows (root
    /// opacity / scale), the whole-window fade phase, roll state and the shadow's alpha.
    /// Explicit geometry from the app (layout, snapping, monitor changes) takes precedence over
    /// a running auto-height settle.
    pub fn set_bounds(&self, r: RECT) {
        self.with_view(|v| v.animation.height_anim = None);
        let _ = self
            .window
            .set_bounds(r.left, r.top, r.right - r.left, r.bottom - r.top);
    }

    /// A tab split/undo supplies complete geometry. Settle any hover expansion first
    /// so its old tween cannot pull the detached or restored window back on later frames.
    pub fn restore_geometry(&self, mut rect: RECT, rolled: bool, expanded_h: i32) {
        self.with_view(|v| {
            v.finish_content_swap_now();
            v.animation.roll_anim = None;
            v.animation.height_anim = None;
            v.animation.peeking = false;
            v.animation.rolled_up = rolled;
            v.animation.expanded_h_px = expanded_h;
            v.animation.roll_t = Tween::at(rolled as u8 as f32, Instant::now());
            let _ = v.motion.stop(&v.content_panel.visual, Prop::Opacity);
            v.content_panel.visual.set_opacity(1.0);
            v.content_panel.visual.set_visible(!rolled);
            rect.bottom = rect.top + if rolled { v.title_h_px() } else { expanded_h };
        });
        self.set_bounds(rect);
        self.with_view(|v| {
            let _ = v
                .layout_panels(rect.right - rect.left, rect.bottom - rect.top)
                .and_then(|_| v.redraw());
            v.update_shadow_now();
        });
    }

    pub(in crate::fence_window) fn with_view(&self, f: impl FnOnce(&mut FenceViewState)) {
        let _capture_boundary = super::interaction::CaptureReleaseBoundary {
            view: &self.view,
            hwnd: self.hwnd(),
        };
        if let Some(v) = self.view.borrow_mut().as_mut() {
            f(v);
        }
    }

    pub fn release_panel_view(&self) {
        self.with_view(|view| {
            view.panel_host.plugin_panel = None;
            view.title_bar.panel_chrome = None;
            view.title_bar.command_hovered = None;
        });
    }

    pub fn set_content(&self, content: &pecofence_core::FenceContentSpec) {
        let Some(capture_release) = self
            .view
            .borrow()
            .as_ref()
            .map(|view| view.panel_host.input_capture_release.clone())
        else {
            return;
        };
        let panel = match content {
            pecofence_core::FenceContentSpec::Panel { panel } => {
                match self.panel_host.open_panel(panel) {
                    Ok(panel) => Some(super::plugin_panel::PluginPanelContent::new(
                        panel,
                        capture_release,
                        self.panel_host.clone(),
                    )),
                    Err(error) => {
                        tracing::warn!(%error, provider = %panel.provider, "panel activation failed");
                        None
                    }
                }
            }
            pecofence_core::FenceContentSpec::Files { .. } => None,
        };
        self.with_view(|v| {
            v.panel_host.is_panel =
                matches!(content, pecofence_core::FenceContentSpec::Panel { .. });
            if v.panel_host.plugin_panel.as_ref().map(|panel| panel.key())
                != panel.as_ref().map(|panel| panel.key())
            {
                v.panel_host.plugin_panel = panel;
                v.title_bar.panel_chrome = None;
                v.title_bar.command_hovered = None;
                // Back to the app-wide material until the new panel publishes chrome.
                v.refresh_sheet();
            }
            if v.panel_host.plugin_panel.is_some() {
                v.replace_items(Vec::new());
                v.file_view.auto_height = false;
            }
            let _ = v.redraw_content();
        });
    }

    /// Screen rectangle of an item's label, for the rename popup.
    pub fn item_label_rect(&self, item: ItemId) -> Option<RECT> {
        self.view
            .borrow()
            .as_ref()
            .and_then(|v| v.item_label_rect(item))
    }

    pub fn device_lost(&self) -> bool {
        self.view.borrow().as_ref().is_some_and(|v| v.device_lost)
    }

    /// After the render stack rebuilt its device: new surfaces on the same visuals + redraw.
    pub fn recreate_surfaces(&self, stack: &RenderStack) {
        self.with_view(|v| {
            v.gpu_glass.borrow_mut().reset();
            // The spare panels belong to the lost device too; they are recreated on demand.
            v.finish_content_swap_now();
            v.animation.spares.clear();
            if let Err(e) = v
                .chrome_panel
                .recreate(stack)
                .and_then(|_| v.content_panel.recreate(stack))
            {
                tracing::error!(error = %e, "surface recreation failed");
                return;
            }
            for item in &mut v.file_view.items {
                item.icon = None;
                item.icon_failed = false;
                item.icon_waited = false;
                item.icon_fade = None;
            }
            v.device_lost = false;
            let (w, h) = window::window_rect_size(v.hwnd);
            if let Err(e) = v.layout_panels(w, h).and_then(|_| v.redraw()) {
                tracing::error!(error = %e, "redraw after device recovery failed");
            }
        });
    }

    /// A desktop switch changes the sampled pixels without changing window shape, layout,
    /// animations or icon resources.
    pub fn set_backdrops(&self, backdrops: Rc<BackdropSets>) {
        self.with_view(|v| {
            v.backdrops = backdrops;
            v.glass_dark_text.set(None);
            v.invalidate_backdrop();
            if let Err(error) = v.redraw() {
                tracing::warn!(%error, "redraw after wallpaper change failed");
            }
        });
    }

    pub fn set_theme(&self, theme: Theme, backdrops: Rc<BackdropSets>, shadow: ShadowStyle) {
        let hwnd = self.hwnd();
        apply_window_shape(hwnd, &theme);
        let mode = self
            .view
            .borrow()
            .as_ref()
            .map(|v| v.behavior.backdrop.get());
        if let Some(mode) = mode {
            apply_system_backdrop(
                hwnd,
                mode,
                matches!(theme.mode, pecofence_render::ThemeMode::Dark),
            );
        }
        let _ = self.window.recalculate_frame();
        self.with_view(|v| {
            if v.theme.mode != theme.mode {
                // comctl32 tips take their theme class at creation (DarkMode_Explorer):
                // rebuild on the next show so a tip never stays dark after a light switch.
                v.hide_tip();
                v.tip = None;
            }
            if v.theme.is_liquid_glass() != theme.is_liquid_glass() || v.theme.mode != theme.mode {
                v.glass_dark_text.set(None);
            }
            v.base_theme = theme;
            v.theme = v.sheet_theme();
            if !theme.is_liquid_glass() {
                v.gpu_glass.borrow_mut().reset();
            }
            v.backdrops = backdrops;
            v.shadow.set_style(shadow);
            v.update_shadow();
            v.invalidate_backdrop();
            let (w, h) = window::window_rect_size(v.hwnd);
            let _ = v.layout_panels(w, h);
            let _ = v.redraw();
        });
    }

    pub fn redraw(&self) {
        self.with_view(|v| {
            let _ = v.redraw();
        });
    }

    /// Redraws only if icons are still missing (used after the icon worker delivers results).
    pub fn redraw_if_pending_icons(&self) {
        self.with_view(|v| {
            if v.has_pending_icons() {
                let _ = v.redraw();
            }
        });
    }
}
