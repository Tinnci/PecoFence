use super::super::FencePanelHost;
use super::super::*;
use super::handle::PanelHandle;
use pecofence_plugin_api::ThemeSnapshot;
use pecofence_plugin_api::design::{ControlInteraction, FrameInvalidation, PixelGrid};
use pecofence_plugin_api::{
    Exposure, FrameInput, Grouping, InstanceKey, PanelEvent, PanelUpdate, PreparedFrame,
    Presentation, RectDip,
};

pub(in crate::fence_window) struct PluginPanelContent {
    pub(super) handle: PanelHandle,
    panel_host: Rc<dyn FencePanelHost>,
    pub(super) committed: Option<Rc<dyn PreparedFrame>>,
    storage: Option<(u64, u32, u64)>,
    pub(in crate::fence_window) pressed: Option<(u64, u64, Rc<dyn PreparedFrame>)>,
    pub(super) capture_release_pending: Rc<Cell<bool>>,
    pub(in crate::fence_window) invalidation: FrameInvalidation,
    pub(in crate::fence_window) interaction: ControlInteraction,
    viewport: RectDip,
    feedback_theme: ThemeSnapshot,
    fallback_feedback_radius: f32,
    text_formats: RefCell<pecofence_render::TextFormatCache>,
    /// Opacity of the frameless widget's grab handle (0 hidden … 1 shown).
    pub(in crate::fence_window) grab: f32,
}

impl PluginPanelContent {
    pub fn new(
        handle: PanelHandle,
        capture_release_pending: Rc<Cell<bool>>,
        panel_host: Rc<dyn FencePanelHost>,
    ) -> Self {
        Self {
            handle,
            panel_host,
            committed: None,
            storage: None,
            pressed: None,
            capture_release_pending,
            invalidation: FrameInvalidation::Content,
            interaction: ControlInteraction::default(),
            viewport: RectDip::default(),
            feedback_theme: ThemeSnapshot::dark(),
            fallback_feedback_radius: pecofence_plugin_api::design::CONTROL_RADIUS,
            text_formats: RefCell::default(),
            grab: 0.0,
        }
    }

    /// Cancel a pointer gesture without discarding the successfully published frame.
    /// Return capture ownership before clearing it; native ReleaseCapture must run
    /// outside the view borrow because WM_CAPTURECHANGED is synchronous.
    pub(super) fn cancel_pointer(&mut self) -> bool {
        let captured = self.pressed.take().is_some();
        self.capture_release_pending
            .set(self.capture_release_pending.get() || captured);
        self.interaction.pressed = None;
        self.interaction.hovered = None;
        captured
    }

    pub(in crate::fence_window) fn cancel_input(&mut self) -> bool {
        let captured = self.cancel_pointer();
        self.interaction.focused = None;
        captured
    }

    pub(in crate::fence_window) fn wake_capture_release(&self, hwnd: HWND) {
        if self.capture_release_pending.get() {
            // Host commands can redraw outside this fence's window procedure.
            // Wake its pump without borrowing it synchronously or synthesizing
            // WM_CANCELMODE (a delayed cancel must not cancel a newer gesture).
            window::post_message(hwnd, WM_APP_PLUGIN_CAPTURE_RELEASE, 0, 0);
        }
    }

    pub(super) fn capture_lost(&mut self) {
        self.cancel_pointer();
        // The OS already moved ownership away. Do not release a later owner.
        self.capture_release_pending.set(false);
    }

    pub(super) fn release_at(&mut self, x: f32, y: f32) -> Option<(u64, u64, u64)> {
        self.interaction.pressed = None;
        let (control, action, down_frame) = self.pressed.take()?;
        let down_identity = down_frame.identity();
        let current = self.committed.as_ref()?;
        pecofence_plugin_api::design::released_action(
            down_identity,
            current.identity(),
            down_frame.hit_tree(),
            current.hit_tree(),
            control,
            self.hit_at(x, y),
        )
        .filter(|released| *released == action)
        .map(|action| (control, action, down_identity.layout_revision))
    }

    pub(super) fn bind_storage(&mut self, surface_epoch: u64, dpi: u32, device_epoch: u64) {
        let storage = Some((surface_epoch, dpi, device_epoch));
        if self.storage != storage {
            self.committed = None;
            self.cancel_input();
            self.storage = storage;
            self.invalidation.request(FrameInvalidation::Layout);
        }
    }

    pub fn accessibility_frame(
        &self,
        surface: u64,
        dpi: u32,
        device: u64,
    ) -> Option<&dyn PreparedFrame> {
        if self.storage != Some((surface, dpi, device))
            || !self.handle.active.get()
            || self.exposure() == Exposure::Hidden
        {
            return None;
        }
        self.committed.as_deref()
    }

    pub(in crate::fence_window) fn invoke_committed(
        &self,
        control: u64,
        action: u64,
        layout_revision: u64,
    ) -> pecofence_plugin_api::Result<PanelUpdate> {
        if !self.handle.active.get()
            || self.exposure() == Exposure::Hidden
            || !self.committed.as_ref().is_some_and(|frame| {
                frame.identity().layout_revision == layout_revision
                    && frame
                        .hit_tree()
                        .iter()
                        .any(|hit| hit.id == control && hit.action == action)
            })
        {
            return Err(pecofence_plugin_api::Error::Invalid(
                "stale or unavailable panel action".into(),
            ));
        }
        self.handle.event(PanelEvent::Invoke {
            action,
            layout_revision,
        })
    }

    #[cfg(feature = "test-script")]
    pub fn semantic_count(&self) -> usize {
        self.committed
            .as_ref()
            .map_or(0, |frame| frame.semantics().len())
    }

    pub fn key(&self) -> InstanceKey {
        self.handle.key()
    }

    pub fn set_presentation(&self, presentation: Presentation) {
        self.handle.set_presentation(presentation);
    }

    pub fn presentation(&self) -> Presentation {
        self.handle.presentation()
    }

    pub fn exposure(&self) -> Exposure {
        self.handle.exposure()
    }

    pub fn set_container_state(&self, grouping: Grouping, exposure: Exposure, active: bool) {
        self.handle.set_container_state(grouping, exposure, active);
    }

    pub fn draw(
        &mut self,
        surface: &Panel,
        dpi: u32,
        text_scale: f32,
        device_epoch: u64,
        theme: &Theme,
        paper: pecofence_plugin_api::PaperEnvironment,
    ) -> Result<bool> {
        self.invalidation.request(FrameInvalidation::Content);
        self.bind_storage(surface.surface_epoch(), dpi, device_epoch);
        let (width_px, height_px) = surface.size_px();
        let scale = dpi.max(96) as f32 / 96.0;
        let viewport = RectDip {
            x: 0.0,
            y: 0.0,
            w: width_px as f32 / scale,
            h: height_px as f32 / scale,
        };
        if self.handle.exposure.get() == Exposure::Hidden || !self.handle.active.get() {
            self.committed = None;
            self.cancel_input();
            self.invalidation.request(FrameInvalidation::Content);
            // A skipped hidden frame is not a graphics-device failure.
            return Ok(true);
        }
        // Sync the fence window's live theme into the shared theme host, then
        // let the panel know when the derived tokens changed. The epoch only
        // advances on actual token changes, so this is free in steady state.
        let synced_theme = self.panel_host.sync_theme(theme, paper);
        let theme_revision = synced_theme.snapshot.revision;
        if self.handle.theme_revision.get() != theme_revision {
            self.handle.theme_revision.set(theme_revision);
            let _ = self
                .handle
                .event(PanelEvent::ThemeChanged {
                    revision: theme_revision,
                })
                .map(|_| ());
        }
        let candidate = match self.handle.panel.borrow_mut().prepare_frame(FrameInput {
            viewport,
            locale: pecofence_core::i18n::language().tag(),
            presentation: self.handle.presentation.get(),
            grouping: self.handle.grouping.get(),
            exposure: self.handle.exposure.get(),
            active: self.handle.active.get(),
            text_scale,
            theme_epoch: synced_theme.epoch,
            device_epoch,
        }) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(%error, "panel frame preparation rejected");
                return Ok(true);
            }
        };
        let feedback_theme = synced_theme.snapshot;
        let mut interaction = self.interaction.clone();
        interaction.reconcile_viewport(candidate.hit_tree(), viewport);
        let grab = self.grab;
        let mut paint_error = None;
        let paint_frame = candidate.clone();
        let mut formats = self.text_formats.borrow_mut();
        let drawn = surface.draw_candidate(dpi, |session, _width, _height| {
            session.clear(ColorF {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            });
            let mut canvas =
                pecofence_render::Direct2dCanvas::with_text_cache(session, &mut formats);
            let paint = paint_frame.paint(&mut canvas).and_then(|_| {
                canvas_feedback(
                    &mut canvas,
                    viewport,
                    &interaction,
                    paint_frame.as_ref(),
                    &feedback_theme,
                    scale,
                    pecofence_plugin_api::design::ContentScale::new(viewport, text_scale)
                        .value(pecofence_plugin_api::design::CONTROL_RADIUS),
                    grab,
                )
            });
            if let Err(error) = paint {
                paint_error = Some(error);
                return Err(windows_core::Error::from_hresult(PANEL_PAINT_REJECTED));
            }
            Ok(())
        });
        if let Some(error) = paint_error {
            tracing::warn!(%error, "panel paint rejected");
            return rejected_paint_result(drawn);
        }
        let drawn = drawn?;
        if drawn {
            self.viewport = viewport;
            self.feedback_theme = (*feedback_theme).clone();
            self.fallback_feedback_radius =
                pecofence_plugin_api::design::ContentScale::new(viewport, text_scale)
                    .value(pecofence_plugin_api::design::CONTROL_RADIUS);
            self.interaction = interaction;
            self.committed = Some(candidate);
            self.invalidation = FrameInvalidation::Clean;
        }
        Ok(drawn)
    }

    /// Whether a window-client point (pixels) lands on an interactive widget control.
    pub(in crate::fence_window) fn control_at_client(
        &self,
        x_px: i32,
        y_px: i32,
        title_px: i32,
        scale: f32,
    ) -> bool {
        self.hit_at(
            x_px as f32 / scale.max(0.01),
            (y_px - title_px) as f32 / scale.max(0.01),
        )
        .is_some()
    }

    pub(super) fn hit_at(&self, x: f32, y: f32) -> Option<&pecofence_plugin_api::HitNode> {
        if !self.viewport.contains(x, y) {
            return None;
        }
        self.committed
            .as_ref()?
            .hit_tree()
            .iter()
            .rev()
            .find(|node| node.rect.contains(x, y))
    }

    pub(super) fn inspect_event(&self, id: Option<u64>) -> PanelEvent {
        let frame = self.committed.as_ref();
        let action = frame.and_then(|f| {
            f.hit_tree()
                .iter()
                .find(|h| Some(h.id) == id)
                .map(|h| h.action)
        });
        PanelEvent::Inspect {
            action,
            layout_revision: frame.map_or(0, |f| f.identity().layout_revision),
        }
    }

    pub(super) fn focusable_hits(&self) -> Vec<pecofence_plugin_api::HitNode> {
        self.committed
            .as_ref()
            .map(|frame| {
                frame
                    .hit_tree()
                    .iter()
                    .filter(|hit| {
                        pecofence_plugin_api::design::control_visible(hit.rect, self.viewport)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn repaint_feedback(
        &mut self,
        surface: &Panel,
        dpi: u32,
        device_epoch: u64,
    ) -> Result<bool> {
        self.invalidation.request(FrameInvalidation::Feedback);
        if self.storage != Some((surface.surface_epoch(), dpi, device_epoch)) {
            return Ok(true);
        }
        let Some(frame) = &self.committed else {
            return Ok(true);
        };
        let scale = dpi.max(96) as f32 / 96.0;
        let mut error = None;
        let mut formats = self.text_formats.borrow_mut();
        let drawn = surface.draw_candidate(dpi, |session, _, _| {
            session.clear(ColorF::new(0.0, 0.0, 0.0, 0.0));
            let mut canvas =
                pecofence_render::Direct2dCanvas::with_text_cache(session, &mut formats);
            if let Err(issue) = frame.paint(&mut canvas).and_then(|_| {
                canvas_feedback(
                    &mut canvas,
                    self.viewport,
                    &self.interaction,
                    frame.as_ref(),
                    &self.feedback_theme,
                    scale,
                    self.fallback_feedback_radius,
                    self.grab,
                )
            }) {
                error = Some(issue);
                return Err(windows_core::Error::from_hresult(PANEL_PAINT_REJECTED));
            }
            Ok(())
        });
        if let Some(error) = error {
            tracing::warn!(%error, "panel feedback paint rejected");
            return rejected_paint_result(drawn);
        }
        if matches!(drawn, Ok(true)) {
            self.invalidation.feedback_committed();
        }
        drawn
    }
}

impl Drop for PluginPanelContent {
    fn drop(&mut self) {
        // The window, not a mounted component, owns native capture effects.
        // Unmounting must retain release work even after this frame is gone.
        self.cancel_input();
    }
}

// Customer-defined FACILITY_ITF error, distinct from native D2D/Composition failures.
pub(in crate::fence_window) const PANEL_PAINT_REJECTED: windows_core::HRESULT =
    windows_core::HRESULT(0xA0040001u32 as i32);

/// Preserve native surface errors and device-loss signals for host recovery.
pub(in crate::fence_window) fn rejected_paint_result(result: Result<bool>) -> Result<bool> {
    match result {
        Err(error) if error.code() == PANEL_PAINT_REJECTED => Ok(true),
        other => other,
    }
}

pub(in crate::fence_window) fn canvas_feedback(
    canvas: &mut dyn pecofence_plugin_api::Canvas,
    viewport: RectDip,
    state: &ControlInteraction,
    frame: &dyn PreparedFrame,
    theme: &ThemeSnapshot,
    scale: f32,
    radius: f32,
    grab: f32,
) -> pecofence_plugin_api::Result<()> {
    canvas.push_clip(viewport)?;
    let painted = state
        .paint_with_radii(
            canvas,
            frame.hit_tree(),
            theme,
            PixelGrid::new(scale),
            |id| frame.control_corner_radius(id).unwrap_or(radius),
        )
        .and_then(|_| paint_grab_handle(canvas, viewport, grab, PixelGrid::new(scale)));
    painted.and(canvas.pop_clip())
}

/// Frameless widgets show a small grab handle at the top centre while the pointer is
/// over them, so it is clear the window can be dragged (bottom-sheet style). A warm
/// mid grey reads on both the paper widgets and the clock's glass.
fn paint_grab_handle(
    canvas: &mut dyn pecofence_plugin_api::Canvas,
    viewport: RectDip,
    grab: f32,
    grid: PixelGrid,
) -> pecofence_plugin_api::Result<()> {
    if grab <= 0.0 || viewport.w < 48.0 {
        return Ok(());
    }
    const WIDTH: f32 = 32.0;
    const HEIGHT: f32 = 4.0;
    let rect = RectDip {
        x: grid.snap(viewport.x + (viewport.w - WIDTH) / 2.0),
        y: grid.snap(viewport.y + 5.0),
        w: WIDTH,
        h: HEIGHT,
    };
    canvas.fill_rounded_rect(rect, HEIGHT / 2.0, [0.47, 0.43, 0.38, 0.6 * grab.min(1.0)])
}
