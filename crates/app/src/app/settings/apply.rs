//! Applying settings diffs, toggling Windows desktop icons, and refreshing interface language.

use crate::anchor::ShowDesktopBehavior;
use crate::app::App;
use crate::app::visuals::backdrop_mode_for;
use pecofence_core::ShowDesktopSetting;
use pecofence_platform::desktop;

impl App {
    /// Both rescue buttons and the tray use the same idempotent operation. A second
    /// request must still repair Explorer's state if it changed outside PecoFence.
    pub(in crate::app) fn set_desktop_icons_hidden(&mut self, hidden: bool) -> Result<(), String> {
        if self.apply_desktop_icons_hidden(hidden) {
            self.state.config.settings.hide_real_icons = hidden;
            self.settings_mutated();
            self.desktop_icons_setting_changed();
            self.settings_toast(if hidden {
                pecofence_core::i18n::text("Windows 桌面图标已重新隐藏。")
            } else {
                pecofence_core::i18n::text("桌面图标已显示，可点击“重新隐藏桌面图标”恢复隐藏。")
            });
            Ok(())
        } else {
            self.push_settings_state();
            let issue =
                pecofence_core::i18n::text("桌面图标状态未能更改，请等待资源管理器恢复后重试。");
            self.settings_error(issue);
            Err(issue.into())
        }
    }

    /// The special desktop items (Recycle Bin, ...) enter or leave the inbox fence together
    /// with the hide-real-icons setting: resync now rather than at the next folder event.
    pub(in crate::app) fn desktop_icons_setting_changed(&mut self) {
        self.sync_desktop_if_available("hide-real-icons toggled");
        self.refresh_all();
        self.push_workspace_summary();
    }

    pub(super) fn apply_desktop_icons_hidden(&self, hidden: bool) -> bool {
        let mut guard = self.anchor.borrow_mut();
        let Some(a) = guard.as_mut() else {
            return false;
        };
        if hidden {
            return a.hide_desktop_icons();
        }
        a.restore_desktop_icons();
        if pecofence_platform::shell_icons::desktop_icons_hidden()
            && let Some(h) = desktop::resolve_icon_host(a.generation)
        {
            let _ = pecofence_platform::shell_icons::set_desktop_icons_hidden(
                false, h.def_view, h.host,
            );
            // Clear our recovery marker only after Explorer actually restored the icons.
            a.restore_desktop_icons();
        }
        !pecofence_platform::shell_icons::desktop_icons_hidden()
    }

    /// Applies an application-owned settings candidate, reacting to what changed.
    pub(in crate::app) fn apply_settings(&mut self, new: pecofence_core::Settings) {
        let old = self.state.config.settings.clone();
        self.apply_settings_from(old, new, false);
    }

    pub(super) fn apply_settings_from(
        &mut self,
        old: pecofence_core::Settings,
        mut new: pecofence_core::Settings,
        force_integrations: bool,
    ) {
        if !force_integrations && new == old {
            return;
        }
        if force_integrations || new.autostart != old.autostart {
            if let Err(issue) = pecofence_platform::autostart::set_product_enabled(
                new.autostart,
                self.launch_portable,
                self.launch_config_dir.as_deref(),
            ) {
                new.autostart = old.autostart;
                self.settings_error(&issue.to_string());
            }
            if pecofence_platform::process::is_packaged() {
                // Store installs: Windows owns the startup task, so hand the user the switch.
                let _ = self.shell_port.open(
                    std::path::Path::new("ms-settings:startupapps"),
                    None,
                    None,
                );
            }
        }
        if (force_integrations || new.hide_real_icons != old.hide_real_icons)
            && !self.apply_desktop_icons_hidden(new.hide_real_icons)
        {
            new.hide_real_icons = old.hide_real_icons;
            self.settings_error(pecofence_core::i18n::text(
                "桌面图标状态未能更改，请稍后重试。",
            ));
        }
        let icons_toggled = new.hide_real_icons != old.hide_real_icons;
        if (force_integrations || new.quick_hide.enabled != old.quick_hide.enabled)
            && let Some(a) = self.anchor.borrow_mut().as_mut()
        {
            a.quick_hide_enabled = new.quick_hide.enabled;
        }
        if (force_integrations || new.show_desktop != old.show_desktop)
            && let Some(a) = self.anchor.borrow_mut().as_mut()
        {
            a.behavior = match new.show_desktop {
                ShowDesktopSetting::KeepVisible => ShowDesktopBehavior::KeepVisible,
                ShowDesktopSetting::HideWithDesktop => ShowDesktopBehavior::HideWithDesktop,
            };
        }
        self.ctx.behavior.hover_peek.set(new.roll_up.hover_peek);
        self.ctx.behavior.snapping.set(new.snapping.enabled);
        self.ctx
            .behavior
            .click_to_expand
            .set(new.roll_up.click_to_expand);
        self.ctx
            .behavior
            .title_on_hover
            .set(new.roll_up.title_on_hover);
        self.ctx
            .behavior
            .hide_inactive_scrollbar
            .set(new.roll_up.hide_inactive_scrollbar);
        let chrome_changed = new.roll_up.title_on_hover != old.roll_up.title_on_hover
            || new.roll_up.hide_inactive_scrollbar != old.roll_up.hide_inactive_scrollbar;
        if chrome_changed {
            for w in self.fences.values() {
                w.redraw();
            }
        }
        self.ctx
            .behavior
            .backdrop
            .set(backdrop_mode_for(new.backdrop));
        let visual_changed = new.theme != old.theme
            || new.theme_style != old.theme_style
            || new.backdrop != old.backdrop;
        let paper_changed = new.widget_paper_style != old.widget_paper_style
            || new.widget_paper_brightness != old.widget_paper_brightness;
        if paper_changed {
            crate::rename::end_active(true);
            self.ctx
                .behavior
                .widget_paper_style
                .set(new.widget_paper_style);
            self.ctx
                .behavior
                .widget_paper_brightness
                .set(new.widget_paper_brightness);
        }
        let icons_changed = new.icons != old.icons;
        self.state.config.settings = new;
        self.refresh_language();
        self.state.mark_dirty();
        self.schedule_save();
        self.sync_peek_hotkey();
        self.sync_ci_hotkey();
        if icons_toggled {
            self.desktop_icons_setting_changed();
        }
        if icons_changed {
            self.apply_icon_variant();
        }
        if visual_changed {
            self.refresh_visuals(true);
        }
        if paper_changed && !visual_changed {
            for window in self.fences.values() {
                window.redraw();
            }
        }
        self.push_settings_state();
    }

    pub(in crate::app) fn refresh_language(&mut self) {
        let language = self
            .state
            .config
            .settings
            .language
            .resolve(pecofence_platform::locale::ui_language());
        if language == pecofence_core::i18n::language() {
            return;
        }
        pecofence_core::i18n::set_language(language);
        tracing::info!(language = language.tag(), "interface language changed");
        if !self.settings_dispatching.get()
            && let Some(host) = &self.settings
        {
            host.update_language();
        }
        for window in self.fences.values() {
            window.redraw();
        }
        self.push_settings_state();
    }
}
