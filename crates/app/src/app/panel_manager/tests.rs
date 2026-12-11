use super::*;

#[cfg(test)]
mod endpoint_tests {
    use super::spm_endpoint;

    #[test]
    fn instance_scopes_spm_endpoint() {
        let endpoint = |instance| spm_endpoint("S-1-5-21-123".into(), 7, instance).unwrap();
        let default = endpoint(None);
        assert_eq!(default, r"\\.\pipe\pecofence.spmd.v2.S-1-5-21-123.7");
        assert_eq!(endpoint(Some("  ")), default);

        let lab_a = endpoint(Some("lab-a"));
        let lab_b = endpoint(Some("lab-b"));
        assert_ne!(lab_a, lab_b);
        assert!(lab_a.starts_with(&(default.clone() + ".i-")));
        assert!(lab_b.starts_with(&(default + ".i-")));
    }
}

#[cfg(test)]
mod theme_host_tests {
    use super::*;

    #[test]
    fn paper_preferences_and_monitor_changes_invalidate_the_theme_snapshot() {
        let host = ThemeHost::new();
        let theme = pecofence_render::Theme::dark();
        let mut paper = pecofence_plugin_api::PaperEnvironment::default();
        host.sync_with_paper(&theme, paper);
        let first = host.snapshot().revision;
        paper.style = pecofence_plugin_api::PaperStyle::Adaptive;
        paper.wallpaper_luminance = Some(0.0);
        host.sync_with_paper(&theme, paper);
        let dark = host.snapshot().revision;
        assert!(dark > first);
        host.sync_with_paper(&theme, paper);
        assert_eq!(host.snapshot().revision, dark);
        paper.wallpaper_luminance = Some(1.0);
        host.sync_with_paper(&theme, paper);
        assert!(host.snapshot().revision > dark);
        assert_eq!(host.snapshot().paper, paper);
    }

    #[test]
    fn contrast_mode_and_system_pair_changes_invalidate_all_provider_tokens() {
        let host = ThemeHost::new();
        let plain = pecofence_render::Theme::dark();
        host.sync(&plain);
        let previous = host.epoch();
        let contrast = plain.with_contrast_colors([0, 0, 0], [255, 240, 160]);
        host.sync(&contrast);
        assert!(host.epoch() > previous);
        let snapshot = host.snapshot();
        assert!(snapshot.high_contrast);
        for status in [
            snapshot.accent,
            snapshot.danger,
            snapshot.warning,
            snapshot.success,
            snapshot.info,
            snapshot.text_secondary,
        ] {
            assert_eq!(status, snapshot.text_primary);
        }
        assert_eq!(snapshot.surface_panel, [0.0, 0.0, 0.0, 1.0]);
        let previous = host.epoch();
        host.sync(&plain.with_contrast_colors([255; 3], [0; 3]));
        assert!(host.epoch() > previous);
        assert_eq!(host.snapshot().text_primary, [0.0, 0.0, 0.0, 1.0]);
        host.sync(&plain);
        assert!(!host.snapshot().high_contrast);
    }

    #[test]
    fn control_state_colors_propagate_without_changing_the_body_palette() {
        let host = ThemeHost::new();
        let mut theme = pecofence_render::Theme::dark();
        host.sync(&theme);
        let revision = host.epoch();
        let primary = host.snapshot().text_primary;
        theme.subtle_pressed = pecofence_render::ColorF::new(0.2, 0.3, 0.4, 0.1);
        host.sync(&theme);
        assert!(host.epoch() > revision);
        assert_eq!(host.snapshot().text_primary, primary);
        assert_eq!(host.snapshot().control_pressed, [0.2, 0.3, 0.4, 0.1]);
    }

    #[test]
    fn accent_and_material_foreground_changes_propagate_without_a_mode_change() {
        let host = ThemeHost::new();
        let mut theme = pecofence_render::Theme::dark();
        host.sync(&theme);
        let revision = host.epoch();
        theme = theme.with_accent([240, 80, 40]);
        // Clear glass may choose dark text even while the user's theme is Dark.
        theme.text_primary = pecofence_render::Theme::light().text_primary;
        host.sync(&theme);
        let actual = host.snapshot();
        assert!(host.epoch() > revision);
        assert_eq!(
            actual.accent,
            [240.0 / 255.0, 80.0 / 255.0, 40.0 / 255.0, 1.0]
        );
        assert_eq!(
            actual.text_primary,
            [
                theme.text_primary.r,
                theme.text_primary.g,
                theme.text_primary.b,
                theme.text_primary.a
            ]
        );
    }

    // Tests build their own ThemeHost instead of the process-wide `theme_host()`
    // global: two tests sharing the global race on its epoch under the default
    // parallel test runner (a Light-mode sync in one test advanced the epoch
    // observed by the other).
    #[test]
    fn repeated_sync_of_same_theme_keeps_epoch_stable() {
        let host = ThemeHost::new();
        let theme = pecofence_render::Theme::dark();
        host.sync(&theme);
        let before = host.epoch();
        for _ in 0..100 {
            host.sync(&theme);
        }
        assert_eq!(
            host.epoch(),
            before,
            "identical tokens must not advance the epoch"
        );
        let first = host.snapshot();
        host.sync(&theme);
        assert_eq!(host.snapshot().as_ref(), first.as_ref());
    }

    #[test]
    fn mode_change_advances_epoch_and_revision() {
        let host = ThemeHost::new();
        host.sync(&pecofence_render::Theme::dark());
        let before = host.epoch();
        let other = match pecofence_render::Theme::dark().mode {
            pecofence_render::ThemeMode::Dark => pecofence_render::Theme::light(),
            _ => pecofence_render::Theme::dark(),
        };
        host.sync(&other);
        assert!(host.epoch() > before, "mode change must advance the epoch");
        assert_ne!(host.snapshot().revision, 0);
    }
}
