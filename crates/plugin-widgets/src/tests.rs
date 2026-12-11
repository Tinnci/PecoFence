use super::*;
use crate::frame::{
    BACKGROUND, Colors, HEADER_META, WidgetFrame, assert_controls_fit, lerp_color, paper,
};
use chrono::{Local, NaiveDate};
use pecofence_canvas_test::HeadlessCanvas;
use pecofence_plugin_api::design::{ContentScale, LayoutTracker};
use pecofence_plugin_api::scene::Scene;

#[test]
fn contrast_calendar_selection_has_a_border_without_an_extra_hit_target() {
    let input = FrameInput {
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 330.0,
        },
        locale: "zh-CN",
        presentation: Presentation::Compact,
        grouping: Grouping::Single,
        exposure: Exposure::Desktop,
        active: true,
        text_scale: 1.5,
        theme_epoch: 1,
        device_epoch: 1,
    };
    let mut frame = crate::test_frame(1, 0, input);
    let mut theme = ThemeSnapshot::dark();
    theme.high_contrast = true;
    theme.surface_subtle = [0.0; 4];
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        Some(20),
        Colors::from_theme(Some(&theme)),
        true,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion::REST,
    );
    let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
    let selected = scene
        .nodes()
        .iter()
        .find(|node| node.action == Some(DAY_BASE + 20))
        .unwrap();
    assert_eq!(selected.style.stroke.unwrap().rgba, theme.text_primary);
    assert_eq!(selected.style.fill.unwrap()[3], 0.0);
    assert_eq!(
        scene
            .nodes()
            .iter()
            .filter(|node| node.style.stroke.is_some())
            .count(),
        1
    );
    let hit = scene
        .hit_tree()
        .iter()
        .find(|hit| hit.action == DAY_BASE + 20)
        .unwrap();
    let semantic = scene
        .semantics()
        .iter()
        .find(|node| node.id == selected.id)
        .unwrap();
    assert_eq!(hit.rect, selected.rect);
    assert_eq!(semantic.rect, hit.rect);
    assert_eq!(scene.hit_tree().len(), 32);
    let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
    scene.paint(&mut canvas).unwrap();
    assert!(canvas.is_balanced());
    assert!(
        canvas
            .commands()
            .iter()
            .any(|command| matches!(command, pecofence_canvas_test::DrawCommand::DrawRect(_, _)))
    );
}

#[test]
fn capsule_clock_uses_the_available_height_instead_of_clipping_a_large_layout() {
    for factor in [1.0, 1.5, 2.0, 2.25] {
        let input = FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w: 360.0,
                h: 48.0,
            },
            locale: "en",
            presentation: Presentation::Capsule,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale: factor,
            theme_epoch: 1,
            device_epoch: 1,
        };
        let mut frame = crate::test_frame(1, 0, input);
        build_clock(
            &mut frame,
            WidgetConfig::default(),
            Colors::from_theme(None),
            false,
            600,
        );
        // The strip keeps the time (and the date when there is room) inside its
        // height instead of clipping the full layout.
        let time = frame.nodes.iter().find(|n| n.id == 1).unwrap();
        assert!(time.rect.y >= 0.0);
        assert!(time.rect.y + time.rect.h <= 48.0);
        assert!(time.style.size <= 32.0);
        assert_eq!(time.style.font, FontRole::Serif);
        let logical_w = 360.0 / factor;
        assert_eq!(
            frame.nodes.iter().any(|n| n.id == 2),
            logical_w >= 300.0,
            "date beside the time only when it fits"
        );
    }
}

#[test]
fn widget_text_scaling_reflows_and_keeps_paint_hit_and_semantic_rects_together() {
    let mut tracker = LayoutTracker::default();
    let mut previous_revision = 0;
    for factor in [1.0, 1.25, 1.5, 2.0, 2.25] {
        let input = FrameInput {
            viewport: RectDip {
                x: 9.0,
                y: 13.0,
                w: 600.0,
                h: 500.0,
            },
            locale: "zh-CN",
            presentation: Presentation::Compact,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale: factor,
            theme_epoch: 1,
            device_epoch: 1,
        };
        let mut frame = crate::test_frame(1, 0, input);
        build_panel_header(
            &mut frame,
            "便笺",
            "正文",
            &[HeaderAction {
                id: 2,
                content: Control::Text("编辑"),
                kind: design::ButtonKind::Accent,
                action: Some(1),
                width: 64.0,
            }],
            Colors::from_theme(None),
        );
        let frame = frame.finish(&mut tracker).unwrap();
        let hit = &frame.hit_tree()[0];
        let semantic = frame
            .semantics()
            .iter()
            .find(|node| node.action == Some(hit.action))
            .unwrap();
        let node = frame
            .nodes()
            .iter()
            .find(|node| node.rect == hit.rect)
            .unwrap();
        assert_eq!(hit.rect, semantic.rect);
        assert_eq!(hit.rect, node.rect);
        assert!(hit.rect.x + hit.rect.w <= input.viewport.x + input.viewport.w);
        assert_eq!(node.style.size, design::BODY * factor);
        assert!(frame.identity().layout_revision > previous_revision);
        previous_revision = frame.identity().layout_revision;
        let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
        frame.paint(&mut canvas).unwrap();
        assert!(canvas.is_balanced());
    }
}

#[test]
fn month_offsets_cross_year_boundaries() {
    assert_eq!(
        month_for(NaiveDate::from_ymd_opt(2026, 1, 15).unwrap(), -1),
        (2025, 12)
    );
    assert_eq!(
        month_for(NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(), 1),
        (2027, 1)
    );
}

#[test]
fn leap_month_paints_dates_and_matching_hit_targets() {
    let mut frame = WidgetFrame {
        identity: FrameIdentity {
            mount_key: MountKey {
                instance: InstanceKey {
                    id: 1,
                    activation: 1,
                },
                generation: 1,
            },
            frame_revision: 1,
            layout_revision: 1,
            theme_epoch: 1,
            device_epoch: 1,
        },
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 330.0,
        },
        clip: RectDip {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 330.0,
        },
        scale: ContentScale::new(
            RectDip {
                x: 0.0,
                y: 0.0,
                w: 420.0,
                h: 330.0,
            },
            1.0,
        ),
        nodes: Vec::new(),
        body_font: None,
    };
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        None,
        Colors::from_theme(None),
        true,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion::REST,
    );
    let frame = frame.finish(&mut LayoutTracker::default()).unwrap();
    assert_eq!(frame.hit_tree().len(), 32); // month controls + 29 dates
    assert!(
        frame
            .hit_tree()
            .iter()
            .any(|hit| hit.action == DAY_BASE + 29)
    );
    assert!(
        !frame
            .hit_tree()
            .iter()
            .any(|hit| hit.action == DAY_BASE + 30)
    );
    assert_eq!(
        frame.hit_tree().len(),
        frame
            .semantics()
            .iter()
            .filter(|node| node.action.is_some())
            .count()
    );
    let mut canvas = HeadlessCanvas::default();
    frame.paint(&mut canvas).unwrap();
    assert!(canvas.is_balanced());
}
fn identity_frame(width: f32, height: f32, text_scale: f32) -> WidgetFrame {
    crate::test_frame(
        1,
        1,
        FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w: width,
                h: height,
            },
            locale: "en",
            presentation: Presentation::Compact,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale,
            theme_epoch: 1,
            device_epoch: 1,
        },
    )
}

fn calendar_scene(offset: i32, sunday: bool, scale: f32) -> Scene {
    let mut frame = identity_frame(420.0, 330.0, scale);
    build_calendar(
        &mut frame,
        WidgetConfig {
            week_starts_on_sunday: sunday,
            ..Default::default()
        },
        offset,
        None,
        Colors::from_theme(None),
        false,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion::REST,
    );
    frame.finish(&mut LayoutTracker::default()).unwrap()
}

#[test]
fn header_summary_uses_the_full_row_below_buttons_at_large_text_sizes() {
    for width in [240.0, 320.0, 400.0, 560.0] {
        for scale in [1.0, 1.5, 2.0] {
            let mut frame = identity_frame(width, 500.0, scale);
            build_panel_header(
                &mut frame,
                "2026年10月",
                "今天 10月18日 周日 · 农历九月初九 · 重阳节",
                &[HeaderAction {
                    id: 99,
                    content: Control::Text("今天"),
                    kind: design::ButtonKind::Accent,
                    action: Some(TODAY),
                    width: 56.0,
                }],
                Colors::from_theme(None),
            );
            let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
            let title = scene.nodes().iter().find(|n| n.id == 1).unwrap();
            let meta = scene.nodes().iter().find(|n| n.id == HEADER_META).unwrap();
            let button = scene.nodes().iter().find(|n| n.id == 99).unwrap();
            assert!((meta.rect.w - (width - 2.0 * design::CONTENT_INSET * scale)).abs() < 0.01);
            assert!(meta.rect.y >= title.rect.y + title.rect.h);
            assert!(meta.rect.y >= button.rect.y + button.rect.h);
            assert!(meta.rect.y + meta.rect.h <= CONTENT_TOP * scale);
            assert!(title.rect.h >= title.style.size * 1.5);
            assert!(meta.name.contains("重阳节"));
        }
    }
}

#[test]
fn calendar_identity_tracks_civil_dates_and_weekdays_instead_of_slots() {
    let february = calendar_scene(0, false, 1.0);
    let march = calendar_scene(1, false, 1.0);
    let feb_day = february
        .semantics()
        .iter()
        .find(|n| n.name == "2024-02-01")
        .unwrap();
    let march_day = march
        .semantics()
        .iter()
        .find(|n| n.name == "2024-03-01")
        .unwrap();
    assert_ne!(feb_day.id, march_day.id);
    assert_eq!(feb_day.action, march_day.action); // existing day action numbering is unchanged
    let mut interaction = design::ControlInteraction {
        focused: Some(feb_day.id),
        ..Default::default()
    };
    interaction.reconcile(march.hit_tree());
    assert_eq!(
        interaction.focused, None,
        "focus cannot jump to the next month's same day number"
    );
    let sunday = calendar_scene(0, true, 1.5);
    let scaled_day = sunday
        .semantics()
        .iter()
        .find(|n| n.name == "2024-02-01")
        .unwrap();
    assert_eq!(scaled_day.id, feb_day.id);
    for label in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
        let before = february
            .semantics()
            .iter()
            .find(|n| n.name == label)
            .unwrap();
        let after = sunday.semantics().iter().find(|n| n.name == label).unwrap();
        assert_eq!(before.id, after.id);
    }
    for action in [PREVIOUS, NEXT, TODAY] {
        assert_eq!(
            february
                .hit_tree()
                .iter()
                .find(|n| n.action == action)
                .unwrap()
                .id,
            march
                .hit_tree()
                .iter()
                .find(|n| n.action == action)
                .unwrap()
                .id
        );
    }
    assert_ne!(
        calendar_day_id(NaiveDate::from_ymd_opt(-1, 1, 1).unwrap()),
        calendar_day_id(NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
    );
}

#[test]
fn clock_identity_survives_optional_date_and_layout_changes() {
    let mut scenes = Vec::new();
    for (width, height, scale) in [(250.0, 60.0, 1.0), (500.0, 60.0, 1.0), (500.0, 330.0, 1.5)] {
        let mut frame = identity_frame(width, height, scale);
        build_clock(
            &mut frame,
            WidgetConfig::default(),
            Colors::from_theme(None),
            false,
            600,
        );
        scenes.push(frame.finish(&mut LayoutTracker::default()).unwrap());
    }
    let ids = |scene: &Scene| scene.semantics().iter().map(|n| n.id).collect::<Vec<_>>();
    // Narrow strip: time only; wide strip: time and date; full: time, rule, date.
    assert_eq!(ids(&scenes[0]), [1]);
    assert_eq!(ids(&scenes[1]), [1, 2]);
    assert_eq!(ids(&scenes[2]), [1, 3, 2]);
    // The time and date keep their identity across every layout.
    let date = |scene: &Scene| {
        scene
            .semantics()
            .iter()
            .find(|n| n.id == 2)
            .unwrap()
            .name
            .clone()
    };
    assert_eq!(date(&scenes[1]), date(&scenes[2]));
}

#[test]
fn calendar_fills_six_weeks_and_marks_today_with_a_solid_accent() {
    let scene = calendar_scene(0, false, 1.0);
    let days: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|node| node.id >> 32 == 1)
        .collect();
    assert_eq!(days.len(), 42);
    assert_eq!(days.iter().filter(|node| node.action.is_some()).count(), 29);
    let theme = ThemeSnapshot::dark();
    let today = days.iter().find(|node| node.name == "2024-02-15").unwrap();
    assert_eq!(today.style.fill, Some(theme.accent));
    assert_eq!(today.style.foreground, theme.surface_panel);
    assert_eq!(today.rect.w, today.rect.h);
    assert_eq!(today.style.align, TextAlign::Center);
    let adjacent = days.iter().find(|node| node.name == "2024-01-29").unwrap();
    assert_eq!(adjacent.action, None);
    assert!(adjacent.style.foreground[3] < theme.text_secondary[3]);
}

#[test]
fn calendar_controls_fit_at_every_text_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0, 2.25] {
        for sunday in [false, true] {
            assert_controls_fit(&calendar_scene(0, sunday, scale));
        }
    }
}

#[test]
fn short_panels_draw_a_capsule_summary_with_lunar_context() {
    let mut frame = identity_frame(360.0, 48.0, 1.0);
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        None,
        Colors::from_theme(None),
        true,
        NaiveDate::from_ymd_opt(2024, 9, 17).unwrap(),
        MonthMotion::REST,
    );
    let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
    assert_eq!(scene.nodes().len(), 2);
    assert_eq!(scene.hit_tree()[0].action, TODAY);
    assert_eq!(
        scene.nodes()[1].text,
        "暂无2024年放假安排 · 9月17日 周二 · 农历八月十五 · 中秋节"
    );
    assert_controls_fit(&scene);
}

#[test]
fn holiday_badges_keep_the_paper_calendar_dates_and_interaction_intact() {
    let data = holidays::CalendarData::bundled();
    let today = NaiveDate::from_ymd_opt(2026, 10, 19).unwrap();
    for (width, height, scale) in [
        (400.0, 400.0, 1.0),
        (280.0, 320.0, 1.0),
        (400.0, 600.0, 1.5),
        (400.0, 600.0, 2.0),
        (480.0, 900.0, 2.25),
    ] {
        for contrast in [false, true] {
            let mut theme = ThemeSnapshot::dark();
            theme.high_contrast = contrast;
            let mut frame = identity_frame(width, height, scale);
            build_calendar_with_data(
                &mut frame,
                WidgetConfig::default(),
                0,
                Some(10),
                Colors::paper(Some(&theme)),
                true,
                today,
                MonthMotion::REST,
                &data,
            );
            let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
            assert_controls_fit(&scene);
            assert!(
                scene
                    .nodes()
                    .iter()
                    .any(|n| n.text.contains("国庆节调休 · 补班"))
            );
            let work = scene
                .semantics()
                .iter()
                .find(|n| n.id == calendar_day_id(today.with_day(10).unwrap()))
                .unwrap();
            assert!(work.name.contains("补班"));
            let holiday = scene
                .semantics()
                .iter()
                .find(|n| n.id == calendar_day_id(today.with_day(1).unwrap()))
                .unwrap();
            assert!(holiday.name.contains("国庆节假期"));
            for badge in scene.nodes().iter().filter(|n| n.id >> 32 == 4) {
                assert!(design::control_visible(badge.rect, scene.viewport()));
                let parent = scene
                    .nodes()
                    .iter()
                    .find(|n| Some(n.id) == badge.parent)
                    .unwrap();
                assert!(badge.rect.x >= parent.rect.x && badge.rect.y >= parent.rect.y);
                assert!(badge.rect.x + badge.rect.w <= parent.rect.x + parent.rect.w + 0.01);
                assert!(badge.rect.y + badge.rect.h <= parent.rect.y + parent.rect.h + 0.01);
                if contrast && !badge.text.is_empty() {
                    assert!(badge.style.stroke.is_some());
                }
            }
            // Lunar labels and the selected-date action remain available.
            if scene.nodes().iter().any(|n| n.id >> 32 == 3) {
                assert!(scene.nodes().iter().any(|n| n.text == "重阳节"));
            }
            assert!(
                scene
                    .hit_tree()
                    .iter()
                    .any(|hit| hit.action == DAY_BASE + 10)
            );
        }
    }
}

#[test]
fn month_change_fades_the_grid_and_slides_the_title() {
    let rest = calendar_scene(0, false, 1.0);
    let mut frame = identity_frame(420.0, 330.0, 1.0);
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        None,
        Colors::from_theme(None),
        false,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion {
            progress: 0.0,
            direction: 1.0,
        },
    );
    let start = frame.finish(&mut LayoutTracker::default()).unwrap();
    let title = |scene: &Scene| scene.nodes().iter().find(|n| n.id == 1).unwrap().clone();
    assert_eq!(title(&start).rect.x, title(&rest).rect.x + 16.0);
    let day = |scene: &Scene| {
        scene
            .nodes()
            .iter()
            .find(|n| n.name == "2024-02-15")
            .unwrap()
            .clone()
    };
    assert!(day(&start).style.fill.unwrap()[3] < day(&rest).style.fill.unwrap()[3]);
    // Hit geometry of the dates does not move while they fade.
    assert_eq!(day(&start).rect, day(&rest).rect);
}

#[test]
fn tweens_are_skipped_when_animation_effects_are_off() {
    assert!(Tween::start(motion::FAST, Curve::Decelerate, false).is_none());
    let tween = Tween::start(motion::FAST, Curve::Decelerate, true).unwrap();
    let end = tween.start + motion::FAST;
    assert_eq!(tween.progress(end), 1.0);
    assert!(tween.done(end));
    assert_eq!(tween.progress(tween.start), 0.0);
}

fn contrast(a: [f32; 4], b: [f32; 4]) -> f32 {
    let luminance = |c: [f32; 4]| {
        let channel = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c[0]) + 0.7152 * channel(c[1]) + 0.0722 * channel(c[2])
    };
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

#[test]
fn paper_palette_text_meets_wcag_aa_on_every_surface() {
    for surface in [paper::GROUND, paper::CARD] {
        for ink in [paper::INK, paper::INK_SECONDARY, paper::TERRACOTTA_INK] {
            assert!(contrast(ink, surface) >= 4.5, "{ink:?} on {surface:?}");
        }
    }
    assert!(contrast(paper::CREAM, paper::TERRACOTTA) >= 4.5);
    // Accent button text sits on a 14% terracotta wash over the ground.
    let wash = lerp_color(paper::GROUND, paper::TERRACOTTA, 0.14);
    assert!(contrast(paper::TERRACOTTA_INK, wash) >= 4.5);
}

#[test]
fn paper_widgets_draw_their_own_ground_serif_titles_and_paper_body() {
    let mut frame = identity_frame(420.0, 330.0, 1.0);
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        None,
        Colors::paper(None),
        false,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion::REST,
    );
    let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
    let ground = &scene.nodes()[0];
    assert_eq!(ground.id, BACKGROUND);
    assert_eq!(ground.style.fill, Some(paper::GROUND));
    assert_eq!(ground.action, None);
    let title = scene.nodes().iter().find(|n| n.id == 1).unwrap();
    assert_eq!(title.style.font, FontRole::Serif);
    // Body text uses the paper face; icon glyphs keep the icon font.
    let body: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| !n.text.is_empty() && n.id != 1)
        .collect();
    assert!(!body.is_empty());
    assert!(
        body.iter()
            .all(|n| matches!(n.style.font, FontRole::PaperBody | FontRole::Icons))
    );
    assert!(body.iter().any(|n| n.style.font == FontRole::PaperBody));
    let today = scene
        .nodes()
        .iter()
        .find(|n| n.name == "2024-02-15")
        .unwrap();
    assert_eq!(today.style.fill, Some(paper::TERRACOTTA));
    assert_eq!(today.style.foreground, paper::CREAM);
    assert_controls_fit(&scene);

    let mut contrast_theme = ThemeSnapshot::dark();
    contrast_theme.high_contrast = true;
    let system = Colors::paper(Some(&contrast_theme));
    assert_eq!(system.ground, None);
    assert_eq!(system.primary, contrast_theme.text_primary);
    // High contrast keeps the system text ramp as well as the system colors.
    let mut frame = identity_frame(420.0, 330.0, 1.0);
    build_calendar(
        &mut frame,
        WidgetConfig::default(),
        0,
        None,
        system,
        false,
        NaiveDate::from_ymd_opt(2024, 2, 15).unwrap(),
        MonthMotion::REST,
    );
    let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
    assert!(
        scene
            .nodes()
            .iter()
            .all(|n| n.style.font != FontRole::PaperBody)
    );
}

#[test]
fn paper_clock_fills_its_cells_with_serif_numerals_and_lunar_date() {
    let mut frame = identity_frame(400.0, 192.0, 1.0);
    build_clock(
        &mut frame,
        WidgetConfig::default(),
        Colors::paper(None),
        true,
        600,
    );
    let scene = frame.finish(&mut LayoutTracker::default()).unwrap();
    assert_eq!(scene.nodes()[0].style.fill, Some(paper::GROUND));
    let time = scene.nodes().iter().find(|n| n.id == 1).unwrap();
    assert_eq!(time.style.font, FontRole::Serif);
    assert_eq!(time.style.foreground, paper::INK);
    assert!(time.style.size >= 64.0, "numerals use the 5 × 2 cells");
    let rule = scene.nodes().iter().find(|n| n.id == 3).unwrap();
    assert_eq!(rule.style.fill, Some(paper::TERRACOTTA));
    let date = scene.nodes().iter().find(|n| n.id == 2).unwrap();
    assert!(date.text.contains("农历"));
    // Everything sits inside the widget.
    for node in scene.nodes() {
        assert!(node.rect.y >= 0.0 && node.rect.y + node.rect.h <= 192.0);
    }
    assert!(scene.hit_tree().is_empty());
}

#[test]
fn twelve_hour_clock_moves_the_meridiem_to_the_date_line() {
    use chrono::TimeZone;
    let afternoon = Local.with_ymd_and_hms(2026, 10, 18, 14, 5, 0).unwrap();
    let config = WidgetConfig {
        use_12_hour: true,
        ..Default::default()
    };
    let (time, date) = clock_text(config, afternoon, true);
    assert_eq!(time, "2:05");
    assert!(date.starts_with("下午 · 10月18日 周日"));
    let (time, date) = clock_text(WidgetConfig::default(), afternoon, false);
    assert_eq!(time, "14:05");
    assert_eq!(date, "Sunday, October 18");
}

#[test]
fn clock_faces_pick_their_font_and_digital_numerals_grow_taller() {
    let size_and_font = |face| {
        let mut frame = identity_frame(400.0, 192.0, 1.0);
        let config = WidgetConfig {
            face,
            ..Default::default()
        };
        build_clock(&mut frame, config, Colors::paper(None), false, 300);
        let time = frame.nodes.iter().find(|n| n.id == 1).unwrap().clone();
        (time.style.size, time.style.font, time.style.weight)
    };
    let (classic, classic_font, weight) = size_and_font(ClockFace::Classic);
    let (modern, modern_font, _) = size_and_font(ClockFace::Modern);
    let (digital, digital_font, _) = size_and_font(ClockFace::Digital);
    assert_eq!(
        (classic_font, modern_font, digital_font),
        (FontRole::Serif, FontRole::Display, FontRole::Condensed)
    );
    assert_eq!(weight, 300);
    assert!(
        digital > modern && digital > classic,
        "{digital} vs {modern}/{classic}"
    );
    assert!(digital <= 192.0 * 0.52 + 0.01);
}

#[test]
fn dynamic_weight_settles_back_on_the_chosen_weight() {
    assert_eq!(pulse_weight(300, 0.0), 600);
    assert_eq!(pulse_weight(300, 1.0), 300);
    assert_eq!(pulse_weight(700, 0.0), 400);
    assert_eq!(pulse_weight(700, 1.0), 700);
    let mid = pulse_weight(400, 0.5);
    assert!((400..=700).contains(&mid) && mid.is_multiple_of(100));
}

#[test]
fn clock_menu_offers_faces_weights_and_toggles_and_applies_them() {
    let config = WidgetConfig::default();
    let items = menu_items_for(Kind::Clock, config, true);
    let faces: Vec<_> = items
        .iter()
        .filter(|i| i.submenu.as_deref() == Some("表盘样式"))
        .collect();
    assert_eq!(faces.len(), 3);
    assert!(faces[0].checked && faces[0].label == "经典衬线");
    // The bundled serif has one weight, so weight and dynamic weight are off for it.
    let weights: Vec<_> = items
        .iter()
        .filter(|i| i.submenu.as_deref() == Some("字重"))
        .collect();
    assert_eq!(weights.len(), 4);
    assert!(weights.iter().all(|i| !i.enabled));
    let digital = apply_menu_action(Kind::Clock, config, CLOCK_FACE_BASE + 2).unwrap();
    assert_eq!(digital.face, ClockFace::Digital);
    let items = menu_items_for(Kind::Clock, digital, false);
    assert!(
        items
            .iter()
            .filter(|i| i.submenu.as_deref() == Some("Weight"))
            .all(|i| i.enabled)
    );
    let light = apply_menu_action(Kind::Clock, digital, CLOCK_WEIGHT_BASE).unwrap();
    assert_eq!(light.weight, ClockWeight::Light);
    let dynamic = apply_menu_action(Kind::Clock, light, CLOCK_DYNAMIC).unwrap();
    assert!(dynamic.dynamic_weight);
    // Options are saved as part of the version-1 configuration.
    let json = serde_json::to_string(&dynamic).unwrap();
    let back: WidgetConfig = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (back.face, back.weight, back.dynamic_weight),
        (ClockFace::Digital, ClockWeight::Light, true)
    );
    let old: WidgetConfig = serde_json::from_str(r#"{"showSeconds":true}"#).unwrap();
    assert_eq!(
        (old.face, old.weight),
        (ClockFace::Classic, ClockWeight::Semibold)
    );
    // Clock options do nothing on a calendar, and vice versa.
    assert_eq!(
        apply_menu_action(Kind::Calendar, config, CLOCK_DYNAMIC),
        None
    );
    assert!(
        apply_menu_action(Kind::Calendar, config, CALENDAR_SUNDAY_FIRST)
            .unwrap()
            .week_starts_on_sunday
    );
}
