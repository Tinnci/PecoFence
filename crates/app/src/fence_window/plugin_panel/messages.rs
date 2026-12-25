use super::super::interaction::flush_capture_release;
use super::super::*;
use super::content::PluginPanelContent;
use crate::commands::PanelCmd;
use pecofence_plugin_api::design::{ControlInteraction, FrameInvalidation};
use pecofence_plugin_api::{Exposure, HostCommand, PanelEvent, PanelUpdate};

impl FenceViewState {
    pub(in crate::fence_window) fn redraw_plugin_feedback(&mut self) {
        let device_epoch = (u64::from(self.stack.device_generation()) << 32) | u64::from(self.dpi);
        if let Some(panel) = &mut self.panel_host.plugin_panel {
            match panel.repaint_feedback(&self.content_panel, self.dpi, device_epoch) {
                Ok(ok) => self.note_draw_result(ok),
                Err(error) => tracing::warn!(%error, "panel feedback redraw failed"),
            }
        }
    }

    pub(in crate::fence_window) fn apply_plugin_update(
        &mut self,
        update: PanelUpdate,
    ) -> Result<()> {
        let mut redraw_content = update.relayout;
        let mut redraw_chrome = false;
        let mut relayout = update.relayout;
        for command in update.commands {
            match command {
                HostCommand::AppEvent { topic, json } => self
                    .queue
                    .push(Command::Panel(PanelCmd::AppEvent { topic, json })),
                HostCommand::Invalidate => redraw_content = true,
                HostCommand::SetTitle(title) => {
                    if self.title_bar.title != title {
                        self.title_bar.title = title.clone();
                        if let Some(tab) = self
                            .title_bar
                            .tabs
                            .iter_mut()
                            .find(|tab| tab.id == self.active)
                        {
                            tab.title = title;
                        }
                        redraw_chrome = true;
                    }
                }
                HostCommand::RequestMode(mode) => {
                    if let Some(panel) = &self.panel_host.plugin_panel {
                        panel.set_presentation(mode);
                    }
                    relayout = true;
                    redraw_content = true;
                }
                HostCommand::SetChrome(chrome) => {
                    if self.title_bar.panel_chrome.as_ref() != Some(&chrome) {
                        if self
                            .title_bar
                            .command_hovered
                            .is_some_and(|i| i >= chrome.commands.len())
                        {
                            self.title_bar.command_hovered = None;
                        }
                        let first = self.title_bar.panel_chrome.is_none();
                        self.title_bar.panel_chrome = Some(chrome);
                        redraw_chrome = true;
                        if first {
                            self.refresh_sheet();
                        }
                    }
                }
                HostCommand::PersistConfig(bytes) => {
                    if let Some(panel) = &self.panel_host.plugin_panel {
                        self.queue.push(Command::Panel(PanelCmd::ConfigChanged {
                            key: panel.key(),
                            bytes,
                        }));
                    }
                }
                HostCommand::RequestTextInput {
                    action,
                    initial,
                    multiline,
                    style,
                } => {
                    if let Some(panel) = &self.panel_host.plugin_panel {
                        self.queue.push(Command::Panel(PanelCmd::TextRequested {
                            key: panel.key(),
                            action,
                            initial,
                            multiline,
                            style,
                        }));
                    }
                }
            }
        }
        if redraw_content && let Some(panel) = &self.panel_host.plugin_panel {
            self.queue
                .push(Command::Panel(PanelCmd::WakeChanged { key: panel.key() }));
        }
        if redraw_content && let Some(panel) = &mut self.panel_host.plugin_panel {
            panel.invalidation.request(if relayout {
                FrameInvalidation::Layout
            } else {
                FrameInvalidation::Content
            });
        }
        if !desktop::is_visible(self.hwnd) {
            return Ok(());
        }
        if redraw_chrome {
            self.redraw_chrome_only()?;
        }
        if redraw_content && (!self.animation.rolled_up || self.animation.roll_anim.is_some()) {
            self.redraw_content()?;
        }
        Ok(())
    }
}

pub(in crate::fence_window) fn handle_message(
    handler: &super::super::handler::HandlerCtx,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> Option<isize> {
    {
        let mut guard = handler.view.try_borrow_mut().ok()?;
        let view = guard.as_mut()?;
        let device_epoch = (u64::from(view.stack.device_generation()) << 32) | u64::from(view.dpi);
        if let Some(panel) = view.panel_host.plugin_panel.as_mut() {
            panel.bind_storage(view.content_panel.surface_epoch(), view.dpi, device_epoch);
        }
    }
    // A cancelled old body press must release capture before the current
    // message can start a new native title/tab gesture on this same HWND.
    let hwnd = handler.view.borrow().as_ref()?.hwnd;
    flush_capture_release(&handler.view, hwnd);
    if message == WM_APP_PLUGIN_CAPTURE_RELEASE {
        return Some(0);
    }
    let mut guard = handler.view.try_borrow_mut().ok()?;
    let view = guard.as_mut()?;
    view.panel_host.plugin_panel.as_ref()?;
    if message == msg::WM_GETMINMAXINFO {
        let scale = view.scale();
        let presentation = view
            .panel_host
            .plugin_panel
            .as_ref()
            .map(PluginPanelContent::presentation)
            .unwrap_or_default();
        let text_scale = view.behavior.text_scale.get();
        // Widget spans include the title bar; other panels add it to their content minimum.
        let (minimum_width, minimum_height) = match view.widget_grid {
            Some(grid) => {
                let (w, h) = grid.rules.minimum_size(grid.cell, text_scale);
                ((w * scale).round() as i32, (h * scale).round() as i32)
            }
            None => {
                let (w, h) = presentation.minimum_size(text_scale);
                (
                    (w * scale).round() as i32,
                    view.title_h_px() + (h * scale).round() as i32,
                )
            }
        };
        // A panel's content minimum applies only while expanded. SetWindowPos
        // also consults this constraint during the roll tween; enforcing the
        // body minimum then leaves an empty plate after its content is hidden.
        let minimum_height = panel_minimum_height(
            minimum_height,
            view.title_h_px(),
            view.animation.rolled_up,
            view.animation.roll_anim.is_some(),
        );
        // SAFETY: this branch is only reached for WM_GETMINMAXINFO.
        unsafe {
            window::minmaxinfo_set_min_track(lparam, minimum_width, minimum_height);
        }
        return Some(0);
    }
    // Frozen content surfaces remain available during roll/fade animations, but
    // their controls must not remain interactive while concealed or retiring.
    let input_available =
        view.input_lifecycle().body()
            && view.panel_host.plugin_panel.as_ref().is_some_and(|panel| {
                panel.handle.active.get() && panel.exposure() != Exposure::Hidden
            });
    if !input_available {
        let panel = view.panel_host.plugin_panel.as_mut()?;
        let feedback_changed = panel.interaction != ControlInteraction::default();
        let captured = panel.cancel_input();
        if feedback_changed {
            // The frozen body can be revealed again without a new source frame.
            // Clear its old focus/press ink as well as the corresponding state.
            view.redraw_plugin_feedback();
        }
        let hwnd = view.hwnd;
        drop(guard);
        if captured && window::get_capture() == hwnd {
            window::release_capture();
        }
        return None;
    }
    if message == msg::WM_SETCURSOR && msg::lo_i16(lparam) as isize == msg::HTCLIENT {
        let point = window::screen_to_client(view.hwnd, window::cursor_pos());
        let scale = view.scale();
        if !view.animation.rolled_up
            && view
                .panel_host
                .plugin_panel
                .as_ref()?
                .hit_at(
                    point.x as f32 / scale,
                    (point.y - view.title_h_px()) as f32 / scale,
                )
                .is_some()
        {
            drop(guard);
            window::set_standard_cursor(StandardCursor::Hand);
            return Some(1);
        }
    }
    let scale = view.scale();
    let x = msg::lo_i16(lparam) as f32 / scale;
    let y = (msg::hi_i16(lparam) as i32 - view.title_h_px()) as f32 / scale;
    let header_dragging = view.title_bar.tab_drag.is_some()
        || view.title_bar.remote_drag.is_some()
        || view.title_bar.detach_pending;
    let panel = view.panel_host.plugin_panel.as_mut()?;
    match message {
        msg::WM_MOUSEMOVE => {
            let hit = panel.hit_at(x, y).map(|hit| hit.id);
            if panel.interaction.hover(hit) {
                let event = panel.inspect_event(hit);
                view.redraw_plugin_feedback();
                forward_panel_event(view, event);
            }
            // Continue the ordinary handler for title/peek/mouse-leave tracking.
            None
        }
        msg::WM_MOUSELEAVE => {
            if panel.interaction.hover(None) {
                let event = panel.inspect_event(None);
                view.redraw_plugin_feedback();
                forward_panel_event(view, event);
            }
            None
        }
        msg::WM_KILLFOCUS => {
            let captured = panel.cancel_input();
            view.redraw_plugin_feedback();
            let hwnd = view.hwnd;
            drop(guard);
            if captured && window::get_capture() == hwnd {
                window::release_capture();
            }
            None
        }
        msg::WM_KEYDOWN
            if wparam as u32 == msg::VK_ESCAPE
                && !header_dragging
                && (panel.pressed.is_some() || panel.interaction.focused.is_some()) =>
        {
            let captured = panel.cancel_input();
            view.redraw_plugin_feedback();
            let hwnd = view.hwnd;
            drop(guard);
            if captured && window::get_capture() == hwnd {
                window::release_capture();
            }
            Some(0)
        }
        // WM_CANCELMODE is sent before modal menus and other system input
        // ownership changes, even when keyboard focus has not changed yet.
        msg::WM_CANCELMODE => {
            let captured = panel.cancel_pointer();
            view.redraw_plugin_feedback();
            let hwnd = view.hwnd;
            drop(guard);
            if captured && window::get_capture() == hwnd {
                window::release_capture();
            }
            None
        }
        msg::WM_MOUSEWHEEL if !view.animation.rolled_up => {
            // Wheel coordinates are screen-relative; content DIPs start below the title.
            let point = window::screen_to_client(
                view.hwnd,
                pecofence_platform::POINT {
                    x: msg::lo_i16(lparam) as i32,
                    y: msg::hi_i16(lparam) as i32,
                },
            );
            let delta = msg::hi_u16(wparam) as u16 as i16 as f32;
            let event = PanelEvent::Scroll {
                x: point.x as f32 / scale,
                y: (point.y - view.title_h_px()) as f32 / scale,
                lines: -delta / 120.0 * 3.0,
            };
            forward_panel_event(view, event);
            Some(0)
        }
        msg::WM_KEYDOWN
            if !window::key_down(msg::VK_CONTROL)
                && !window::key_down(0x12)
                && !header_dragging
                && let Some(key) =
                    forwarded_key(wparam as u32, panel.interaction.focused.is_some()) =>
        {
            let event = PanelEvent::Key {
                key,
                shift: window::key_down(msg::VK_SHIFT),
            };
            forward_panel_event(view, event);
            Some(0)
        }
        msg::WM_KEYDOWN if !window::key_down(msg::VK_CONTROL) && !window::key_down(0x12) => {
            match wparam as u32 {
                0x09 => {
                    let hits = panel.focusable_hits();
                    panel
                        .interaction
                        .focus_next(&hits, window::key_down(msg::VK_SHIFT));
                    let event = panel.inspect_event(panel.interaction.focused);
                    view.redraw_plugin_feedback();
                    forward_panel_event(view, event);
                    Some(0)
                }
                0x0D | 0x20 if panel.interaction.focused.is_some() => {
                    // Do not repeatedly invoke an edit/action while a key is held.
                    if lparam & (1 << 30) == 0 {
                        let focused = panel.interaction.focused;
                        let target = panel.committed.as_ref().and_then(|frame| {
                            frame
                                .hit_tree()
                                .iter()
                                .find(|hit| Some(hit.id) == focused)
                                .map(|hit| (hit.id, hit.action, frame.identity().layout_revision))
                        });
                        if let Some((control, action, layout_revision)) = target
                            && let Err(error) =
                                view.invoke_plugin_control(control, action, layout_revision)
                        {
                            tracing::warn!(%error, "keyboard panel action failed");
                        }
                    }
                    Some(0)
                }
                _ => None,
            }
        }
        msg::WM_CHAR
            if matches!(wparam, 0x09 | 0x0D | 0x20) && panel.interaction.focused.is_some() =>
        {
            Some(0)
        }
        msg::WM_LBUTTONDOWN if y >= 0.0 => {
            panel.pressed = panel.hit_at(x, y).and_then(|hit| {
                panel
                    .committed
                    .as_ref()
                    .map(|frame| (hit.id, hit.action, frame.clone()))
            });
            panel.interaction.focused = None;
            panel.interaction.pressed = panel.pressed.as_ref().map(|(id, _, _)| *id);
            panel.interaction.hovered = panel.interaction.pressed;
            let capture = panel.pressed.is_some();
            panel.capture_release_pending.set(false);
            view.redraw_plugin_feedback();
            let hwnd = view.hwnd;
            drop(guard);
            if capture {
                window::set_capture(hwnd);
            }
            Some(0)
        }
        msg::WM_LBUTTONUP if y >= 0.0 || panel.pressed.is_some() => {
            let invoke = panel.release_at(x, y);
            if let Some((control, action, layout_revision)) = invoke
                && let Err(error) = view.invoke_plugin_control(control, action, layout_revision)
            {
                tracing::warn!(%error, "pointer panel action failed");
            }
            view.redraw_plugin_feedback();
            drop(guard);
            window::release_capture();
            Some(0)
        }
        msg::WM_CAPTURECHANGED => {
            panel.capture_lost();
            view.redraw_plugin_feedback();
            None
        }
        _ => None,
    }
}

/// Navigation keys go to the content unless a focused host control owns them
/// (Enter/Space invoke it, Esc clears host focus first).
fn forwarded_key(vk: u32, host_focus: bool) -> Option<pecofence_plugin_api::PanelKey> {
    use pecofence_plugin_api::PanelKey;
    Some(match vk {
        0x25 => PanelKey::Left,
        0x26 => PanelKey::Up,
        0x27 => PanelKey::Right,
        0x28 => PanelKey::Down,
        0x21 => PanelKey::PageUp,
        0x22 => PanelKey::PageDown,
        0x24 => PanelKey::Home,
        0x23 => PanelKey::End,
        0x74 => PanelKey::Refresh,
        0x0D if !host_focus => PanelKey::Enter,
        0x1B if !host_focus => PanelKey::Escape,
        _ => return None,
    })
}

/// Run a command the panel published in its chrome (title-row button, UIA invoke).
pub(in crate::fence_window) fn invoke_chrome_command(view: &mut FenceViewState, index: usize) {
    let Some(command) = view
        .title_bar
        .panel_chrome
        .as_ref()
        .and_then(|chrome| chrome.commands.get(index))
        .filter(|command| command.enabled)
    else {
        return;
    };
    forward_panel_event(view, PanelEvent::Command { id: command.id });
}

fn forward_panel_event(view: &mut FenceViewState, event: PanelEvent) {
    let Some(panel) = view.panel_host.plugin_panel.as_ref() else {
        return;
    };
    match panel.handle.event(event) {
        Ok(update) => {
            if let Err(error) = view.apply_plugin_update(update) {
                tracing::warn!(%error, "panel input update failed");
            }
        }
        Err(error) => tracing::warn!(%error, "panel input rejected"),
    }
}

pub(in crate::fence_window) fn panel_minimum_height(
    expanded: i32,
    title: i32,
    rolled: bool,
    rolling: bool,
) -> i32 {
    if rolled || rolling {
        title.max(1)
    } else {
        expanded
    }
}
