use super::super::interaction::finish_capture_release;
use super::super::*;
use super::content::{
    PANEL_PAINT_REJECTED, PluginPanelContent, canvas_feedback, rejected_paint_result,
};
use super::handle::PanelHandle;
use super::messages::panel_minimum_height;
use pecofence_plugin_api::ThemeSnapshot;
use pecofence_plugin_api::design::{ControlInteraction, FrameInvalidation};
use pecofence_plugin_api::{
    Exposure, FrameInput, Grouping, InstanceKey, MountContext, MountKey, PanelEvent, PanelInstance,
    PanelUpdate, PreparedFrame, Presentation, RectDip, StopReason,
};

#[cfg(test)]
mod candidate_error_tests {
    use super::*;

    #[test]
    fn panel_minimum_allows_both_roll_directions_and_restores_expanded_constraint() {
        for scale in [1.0_f32, 1.5, 2.0] {
            let title = (36.0 * scale) as i32;
            for expanded in [(96.0 * scale) as i32, (316.0 * scale) as i32] {
                assert_eq!(
                    panel_minimum_height(expanded, title, false, false),
                    expanded
                );
                assert_eq!(panel_minimum_height(expanded, title, false, true), title);
                assert_eq!(panel_minimum_height(expanded, title, true, true), title);
                assert_eq!(panel_minimum_height(expanded, title, true, false), title);
            }
        }
        assert_eq!(panel_minimum_height(96, 0, true, false), 1);
    }

    struct TestPanel {
        prepares: Rc<Cell<u64>>,
        fail: Rc<Cell<bool>>,
    }
    struct TestFrame {
        scene: pecofence_plugin_api::scene::Scene,
        fail: Rc<Cell<bool>>,
    }
    impl PreparedFrame for TestFrame {
        fn identity(&self) -> pecofence_plugin_api::FrameIdentity {
            self.scene.identity()
        }
        fn control_corner_radius(&self, id: u64) -> Option<f32> {
            self.scene.control_corner_radius(id)
        }
        fn hit_tree(&self) -> &[pecofence_plugin_api::HitNode] {
            self.scene.hit_tree()
        }
        fn semantics(&self) -> &[pecofence_plugin_api::SemanticNode] {
            self.scene.semantics()
        }
        fn paint(
            &self,
            canvas: &mut dyn pecofence_plugin_api::Canvas,
        ) -> pecofence_plugin_api::Result<()> {
            self.scene.paint(canvas)?;
            if self.fail.get() {
                Err(pecofence_plugin_api::Error::Backend(
                    "injected partial paint failure".into(),
                ))
            } else {
                Ok(())
            }
        }
    }
    impl PanelInstance for TestPanel {
        fn mount(&mut self, _: MountContext) -> pecofence_plugin_api::Result<()> {
            Ok(())
        }
        fn event(&mut self, _: PanelEvent) -> pecofence_plugin_api::Result<PanelUpdate> {
            Ok(PanelUpdate::default())
        }
        fn prepare_frame(
            &mut self,
            input: FrameInput,
        ) -> pecofence_plugin_api::Result<Rc<dyn PreparedFrame>> {
            use pecofence_plugin_api::{
                FontRole, FrameIdentity,
                scene::{NodeStyle, Scene, SceneNode},
            };
            let revision = self.prepares.get() + 1;
            self.prepares.set(revision);
            let scene = Scene::new(
                FrameIdentity {
                    mount_key: MountKey {
                        instance: InstanceKey {
                            id: 1,
                            activation: 1,
                        },
                        generation: 1,
                    },
                    frame_revision: revision,
                    layout_revision: revision,
                    theme_epoch: input.theme_epoch,
                    device_epoch: input.device_epoch,
                },
                input.viewport,
                vec![SceneNode {
                    id: 1,
                    parent: None,
                    rect: RectDip {
                        x: 4.0,
                        y: 4.0,
                        w: 72.0,
                        h: 32.0,
                    },
                    role: "button".into(),
                    name: "Action".into(),
                    text: "Action".into(),
                    action: Some(7),
                    style: NodeStyle {
                        stroke: None,
                        size: 14.0,
                        weight: 400,
                        font: FontRole::Text,
                        foreground: [1.0; 4],
                        fill: Some([0.2, 0.3, 0.4, 1.0]),
                        radius: 4.0,
                        text_inset: [0.0; 2],
                        align: Default::default(),
                        path: None,
                    },
                }],
            )?;
            Ok(Rc::new(TestFrame {
                scene,
                fail: self.fail.clone(),
            }))
        }
        fn unmount(&mut self, _: MountKey) {}
        fn begin_stop(&mut self, _: StopReason) {}
    }

    #[test]
    fn host_feedback_uses_committed_shape_instead_of_global_fallback() {
        let mut provider = TestPanel {
            prepares: Rc::new(Cell::new(0)),
            fail: Rc::new(Cell::new(false)),
        };
        let input = FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w: 120.0,
                h: 80.0,
            },
            locale: "en",
            presentation: Presentation::Compact,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale: 1.0,
            theme_epoch: 1,
            device_epoch: 1,
        };
        let frame = provider.prepare_frame(input).unwrap();
        let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
        canvas_feedback(
            &mut canvas,
            input.viewport,
            &ControlInteraction {
                hovered: Some(1),
                ..Default::default()
            },
            frame.as_ref(),
            &ThemeSnapshot::dark(),
            2.0,
            99.0,
            0.0,
        )
        .unwrap();
        assert!(canvas.is_balanced());
        assert!(
            matches!(canvas.commands(), [pecofence_canvas_test::DrawCommand::PushClip(_),
            pecofence_canvas_test::DrawCommand::FillRoundedRect(rect, radius, _),
            pecofence_canvas_test::DrawCommand::PopClip] if *rect == frame.hit_tree()[0].rect && *radius == 4.0)
        );
    }

    #[test]
    fn host_preserves_committed_input_on_paint_failure_and_invalidates_discarded_storage() {
        let _ole = pecofence_platform::com::OleGuard::init().unwrap();
        let stack = RenderStack::new().unwrap();
        let mut surface = Panel::new(&stack).unwrap();
        surface.resize(120, 80).unwrap();
        let prepares = Rc::new(Cell::new(0));
        let fail = Rc::new(Cell::new(false));
        let capture_release = Rc::new(Cell::new(false));
        struct DummyPanelHost;
        impl FencePanelHost for DummyPanelHost {
            fn open_panel(
                &self,
                _spec: &pecofence_core::PanelSpec,
            ) -> pecofence_plugin_api::Result<PanelHandle> {
                unreachable!()
            }
            fn sync_theme(
                &self,
                _theme: &pecofence_render::Theme,
                _paper: pecofence_plugin_api::PaperEnvironment,
            ) -> SyncedTheme {
                SyncedTheme {
                    snapshot: std::sync::Arc::new(ThemeSnapshot::dark()),
                    epoch: 1,
                }
            }
        }
        let mut content = PluginPanelContent::new(
            PanelHandle::new(
                InstanceKey {
                    id: 1,
                    activation: 1,
                },
                Box::new(TestPanel {
                    prepares: prepares.clone(),
                    fail: fail.clone(),
                }),
            ),
            capture_release.clone(),
            Rc::new(DummyPanelHost),
        );
        let theme = Theme::dark();
        assert!(
            content
                .draw(
                    &surface,
                    96,
                    1.0,
                    1,
                    &theme,
                    pecofence_plugin_api::PaperEnvironment::default()
                )
                .unwrap()
        );
        let committed = content.committed.as_ref().unwrap().clone();
        let press = |content: &mut PluginPanelContent| {
            content.pressed = Some((1, 7, committed.clone()));
            content.interaction.pressed = Some(1);
            content.interaction.hovered = Some(1);
            content.interaction.focused = Some(1);
        };
        press(&mut content);
        assert_eq!(content.release_at(10.0, 10.0), Some((1, 7, 1)));
        assert_eq!(content.release_at(10.0, 10.0), None, "one release only");
        press(&mut content);
        assert!(content.cancel_pointer());
        assert_eq!(
            content.interaction.focused,
            Some(1),
            "capture loss keeps keyboard focus"
        );
        assert!(content.interaction.hovered.is_none());
        assert!(content.repaint_feedback(&surface, 96, 1).unwrap());
        assert_eq!(
            content.release_at(10.0, 10.0),
            None,
            "cancelled pointer cannot invoke unchanged layout"
        );
        assert_eq!(
            prepares.get(),
            1,
            "cancellation replays the published frame"
        );
        assert!(Rc::ptr_eq(content.committed.as_ref().unwrap(), &committed));
        press(&mut content);
        assert!(content.cancel_input());
        assert_eq!(content.interaction, ControlInteraction::default());
        assert!(!content.cancel_input(), "cancellation is idempotent");
        assert!(
            capture_release.replace(false),
            "cancel retains the native release effect"
        );
        assert!(
            !capture_release.replace(false),
            "one native release per cancellation"
        );
        assert_eq!(
            content.release_at(10.0, 10.0),
            None,
            "Escape/focus suspension cannot invoke"
        );
        content.invalidation.request(FrameInvalidation::Layout);
        fail.set(true);
        assert!(
            content
                .draw(
                    &surface,
                    96,
                    1.0,
                    1,
                    &theme,
                    pecofence_plugin_api::PaperEnvironment::default()
                )
                .unwrap()
        );
        assert!(Rc::ptr_eq(content.committed.as_ref().unwrap(), &committed));
        assert_eq!(content.hit_at(10.0, 10.0).unwrap().action, 7);
        assert!(content.invalidation.needs_layout());
        fail.set(false);
        assert!(content.repaint_feedback(&surface, 96, 1).unwrap());
        assert_eq!(
            prepares.get(),
            2,
            "feedback must not prepare a source frame"
        );
        assert!(content.invalidation.needs_layout());
        press(&mut content);
        surface.resize(240, 80).unwrap();
        content.bind_storage(surface.surface_epoch(), 96, 1);
        content.bind_storage(surface.surface_epoch(), 96, 1);
        assert!(
            capture_release.replace(false),
            "storage cancellation survives repeated binding"
        );
        assert!(!capture_release.replace(false));
        assert!(content.committed.is_none());
        assert!(content.hit_at(10.0, 10.0).is_none());
        content.set_container_state(Grouping::Single, Exposure::Hidden, false);
        assert!(
            content
                .draw(
                    &surface,
                    96,
                    1.0,
                    1,
                    &theme,
                    pecofence_plugin_api::PaperEnvironment::default()
                )
                .unwrap(),
            "hidden content is not device loss"
        );
        assert_eq!(prepares.get(), 2);
        content.set_container_state(Grouping::Single, Exposure::Desktop, true);
        assert!(
            content
                .draw(
                    &surface,
                    96,
                    1.0,
                    1,
                    &theme,
                    pecofence_plugin_api::PaperEnvironment::default()
                )
                .unwrap()
        );
        assert_eq!(prepares.get(), 3);
        assert_eq!(content.invalidation, FrameInvalidation::Clean);
        let frame = content.committed.as_ref().unwrap().clone();
        content.pressed = Some((1, 7, frame));
        content.interaction.pressed = Some(1);
        drop(content);
        assert!(
            capture_release.replace(false),
            "unmount cannot drop native capture release"
        );
        assert!(!capture_release.get());
    }

    #[test]
    fn rejected_plugin_paint_does_not_mask_device_loss_or_native_surface_failure() {
        assert!(
            rejected_paint_result(Err(windows_core::Error::from_hresult(PANEL_PAINT_REJECTED)))
                .unwrap()
        );
        assert!(!rejected_paint_result(Ok(false)).unwrap());
        let native = windows_core::HRESULT(0x80004005u32 as i32);
        assert_eq!(
            rejected_paint_result(Err(windows_core::Error::from_hresult(native)))
                .unwrap_err()
                .code(),
            native
        );
    }

    #[test]
    fn deferred_release_only_affects_its_native_capture_owner() {
        let class = WindowClass::register(
            &format!("PecoFence.CaptureReleaseTest.{}", std::process::id()),
            window::ClassOptions::default(),
        )
        .unwrap();
        let losses = Rc::new(Cell::new(0));
        let observed = losses.clone();
        let owner = WindowBuilder::new(&class)
            .bounds(-10000, -10000, 40, 40)
            .create(Box::new(move |_, message, _, _| {
                if message == msg::WM_CAPTURECHANGED {
                    observed.set(observed.get() + 1);
                }
                None
            }))
            .unwrap();
        let other = WindowBuilder::new(&class)
            .bounds(-10000, -10000, 40, 40)
            .create(Box::new(|_, _, _, _| None))
            .unwrap();
        window::set_capture(owner.hwnd());
        assert_eq!(window::get_capture(), owner.hwnd());
        finish_capture_release(owner.hwnd(), false);
        assert_eq!(window::get_capture(), owner.hwnd());
        finish_capture_release(other.hwnd(), true);
        assert_eq!(
            window::get_capture(),
            owner.hwnd(),
            "unrelated HWND keeps capture"
        );
        finish_capture_release(owner.hwnd(), true);
        assert!(window::get_capture().0.is_null());
        assert_eq!(
            losses.get(),
            1,
            "native capture notification is synchronous"
        );
        finish_capture_release(owner.hwnd(), true);
        assert_eq!(losses.get(), 1);
        window::set_capture(other.hwnd());
        finish_capture_release(owner.hwnd(), true);
        assert_eq!(
            window::get_capture(),
            other.hwnd(),
            "late release cannot steal capture"
        );
        window::release_capture();
    }
}
