//! Debug state inspection, synthetic test input, and typography geometry tests.

use super::super::*;
use super::FenceWindow;
#[cfg(test)]
use super::chrome::text_change_height;

impl FenceWindow {
    pub fn debug_state(&self) -> String {
        let guard = self.view.borrow();
        let Some(v) = guard.as_ref() else {
            return "view=None".to_string();
        };
        let fade = match v.animation.vis_fade {
            None => "none".to_string(),
            Some(VisFade::Showing) => "showing".to_string(),
            Some(VisFade::Hiding { destroy }) => format!("hiding(destroy={destroy})"),
        };
        let r = self.window.window_rect();
        let origin = window::screen_to_client(
            self.hwnd(),
            pecofence_platform::POINT {
                x: r.left,
                y: r.top,
            },
        );
        format!(
            "title={:?} opacity={:.2} scale={:.3} fade={fade} retired={} rolled={} rolling={} peeking={} items={} tabs={} selected={} focused={:?} shadow_visible={} shadow_alpha={} layout={:?} locked={} auto_height={} active={} scroll={:.1} client={:?} client_offset=({},{}) chrome={:?} glass={:?} wallpaper_uploads={} title_size={} tab_fonts={:?} tab_rects={:?} capture={} tab_drag={} window_drag={} detach_pending={} semantic_nodes={} input_window={} input_body={} pressed={} marquee={} scrollbar_press={} frameless={} widget_grid={} title_height_px={} expanded_height_px={}",
            v.title_bar.title,
            v.root.opacity(),
            v.root.scale().x,
            v.animation.retired,
            v.animation.rolled_up,
            v.animation.roll_anim.is_some(),
            v.animation.peeking,
            v.file_view.items.len(),
            v.title_bar.tabs.len(),
            v.file_view.selected.len(),
            v.file_view
                .anchor_index
                .and_then(|i| v.file_view.items.get(i))
                .map(|it| &it.name),
            desktop::is_visible(v.shadow.hwnd()),
            v.shadow.alpha(),
            v.file_view.layout,
            v.locked,
            v.file_view.auto_height,
            v.active,
            v.file_view.scroll_y,
            self.window.client_size(),
            -origin.x,
            -origin.y,
            v.chrome_panel.size_px(),
            v.gpu_glass.borrow().stats(),
            v.bitmaps.borrow().glass_wallpaper_uploads(),
            v.style.title_size,
            v.title_bar
                .tabs
                .iter()
                .map(|t| (&t.title, t.title_size))
                .collect::<Vec<_>>(),
            v.tab_rects(),
            window::get_capture() == self.hwnd(),
            v.title_bar.tab_drag.is_some(),
            v.title_bar.remote_drag.is_some(),
            v.title_bar.detach_pending,
            v.panel_host.plugin_panel.as_ref().map_or_else(
                || v.committed_file_scene()
                    .map_or(0, |scene| scene.semantics().len()),
                |panel| panel.semantic_count(),
            ) + v
                .committed_chrome_scene()
                .map_or(0, |scene| scene.semantics().len()),
            v.input_lifecycle().window(),
            v.input_lifecycle().body(),
            v.title_bar.pressed.is_some(),
            v.file_view.marquee.is_some(),
            v.scrollbar_pressed(),
            v.frameless,
            v.widget_grid.is_some(),
            v.title_h_px(),
            v.animation.expanded_h_px,
        )
    }

    /// Opt-in native regression input; never compiled into a release build.
    /// Pointer samples exercise the production coalescer without moving the user's cursor.
    #[cfg(debug_assertions)]
    pub fn test_input(&self, action: &str, x: i32, y: i32) {
        if pecofence_core::brand::var_os("PECOFENCE_UI_TEST_WINDOWS").is_none() {
            return;
        }
        let hwnd = self.hwnd();
        let (action, x, y) = if action.starts_with("caption-") && action != "caption-down" {
            use pecofence_render::fence_chrome::CaptionButton;
            let (button, action) = match action {
                "caption-max-down" => (CaptionButton::Maximize, "down"),
                "caption-max-up" => (CaptionButton::Maximize, "up"),
                "caption-close-down" => (CaptionButton::Close, "down"),
                "caption-close-up" => (CaptionButton::Close, "up"),
                "caption-max-outside-up" => (CaptionButton::Maximize, "outside-up"),
                "caption-edges" => (CaptionButton::Maximize, "edges"),
                _ => return,
            };
            let point = {
                let view = self.view.borrow();
                let Some(view) = view.as_ref() else {
                    return;
                };
                let Some(scene) = view.committed_chrome_scene() else {
                    return;
                };
                let target = crate::fence_window::chrome_scene::ChromeTarget::Caption(button);
                let Some(node) = scene.semantics().iter().find(|node| node.id == target) else {
                    return;
                };
                (
                    ((node.rect.x + node.rect.w * 0.5) * view.scale()).round() as i32,
                    ((node.rect.y + node.rect.h * 0.5) * view.scale()).round() as i32,
                )
            };
            if action == "edges" {
                for x in [point.0, self.window.client_size().0 - 1] {
                    let screen =
                        window::client_to_screen(hwnd, pecofence_platform::POINT { x, y: 0 });
                    assert_eq!(
                        window::send_message(
                            hwnd,
                            msg::WM_NCHITTEST,
                            0,
                            msg::make_lparam(screen.x, screen.y)
                        ),
                        msg::HTCLIENT
                    );
                }
                return;
            }
            if action == "outside-up" {
                ("up", 1, 1)
            } else {
                (action, point.0, point.1)
            }
        } else {
            (action, x, y)
        };
        match action {
            "pointer" => self.with_view(|v| {
                if let Some(drag) = v.title_bar.remote_drag.as_mut() {
                    drag.track_pointer((x, y), window::drag_threshold());
                    if drag.pending_pointer.is_some() {
                        v.frames.request();
                    }
                }
            }),
            "capture-lost" => window::release_capture(),
            // `vk <code> 0`: one key press; `wheel <x> <y>` / `wheel-up <x> <y>`: one notch.
            "vk" => {
                window::send_message(hwnd, msg::WM_KEYDOWN, x as usize, 0);
            }
            "wheel" | "wheel-up" => {
                let p = window::client_to_screen(hwnd, pecofence_platform::POINT { x, y });
                let delta: i16 = if action == "wheel" { -120 } else { 120 };
                window::send_message(
                    hwnd,
                    msg::WM_MOUSEWHEEL,
                    (delta as u16 as usize) << 16,
                    msg::make_lparam(p.x, p.y),
                );
            }
            _ => {
                let (message, key, point) = match action {
                    "down" => (msg::WM_LBUTTONDOWN, 1, (x, y)),
                    "move" => (msg::WM_MOUSEMOVE, 1, (x, y)),
                    "up" => (msg::WM_LBUTTONUP, 0, (x, y)),
                    "caption-down" => {
                        let p = window::client_to_screen(hwnd, pecofence_platform::POINT { x, y });
                        (msg::WM_NCLBUTTONDOWN, msg::HTCAPTION as usize, (p.x, p.y))
                    }
                    "pointer-up" => {
                        let p = window::screen_to_client(hwnd, pecofence_platform::POINT { x, y });
                        (msg::WM_LBUTTONUP, 0, (p.x, p.y))
                    }
                    "escape" => (msg::WM_KEYDOWN, msg::VK_ESCAPE as usize, (0, 0)),
                    "right" => (msg::WM_RBUTTONDOWN, 0, (x, y)),
                    _ => return,
                };
                window::send_message(hwnd, message, key, msg::make_lparam(point.0, point.1));
            }
        }
    }
}

#[cfg(test)]
mod typography_geometry_tests {
    use super::text_change_height;

    #[test]
    fn text_changes_settle_roll_targets_and_preserve_expanded_manual_bounds() {
        assert_eq!(text_change_height(36, 280, 60, true, false), 60);
        assert_eq!(text_change_height(60, 280, 36, true, false), 36);
        assert_eq!(text_change_height(180, 280, 60, false, false), 180);
        assert_eq!(text_change_height(140, 280, 60, false, true), 280);
        assert_eq!(text_change_height(140, 280, 60, true, true), 60);
        assert_eq!(text_change_height(40, 50, 60, false, false), 61);
    }
}
