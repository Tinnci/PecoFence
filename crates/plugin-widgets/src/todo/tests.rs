use super::*;
use pecofence_canvas_test::HeadlessCanvas;

#[test]
fn todo_config_round_trips_and_rejects_empty_titles() {
    let config = TodoConfig {
        next_id: 2,
        tasks: vec![TodoTask {
            id: 1,
            title: "Buy milk".into(),
            done: false,
        }],
    };
    let bytes: Arc<[u8]> = serde_json::to_vec(&config).unwrap().into();
    assert_eq!(parse(&PanelConfig { version: 1, bytes }).unwrap(), config);
    let invalid: Arc<[u8]> = br#"{"tasks":[{"title":" ","done":false}]}"#.as_slice().into();
    assert!(
        parse(&PanelConfig {
            version: 1,
            bytes: invalid
        })
        .is_err()
    );
    let oversized = TodoConfig {
        next_id: 2,
        tasks: (0..MAX_TASKS)
            .map(|_| TodoTask {
                id: 1,
                title: "📝".repeat(MAX_TITLE_CHARS),
                done: false,
            })
            .collect(),
    };
    let bytes: Arc<[u8]> = serde_json::to_vec(&oversized).unwrap().into();
    assert!(bytes.len() > MAX_CONFIG_BYTES);
    assert!(parse(&PanelConfig { version: 1, bytes }).is_err());
}

#[test]
fn rejected_changes_preserve_tasks_and_previous_undo() {
    let original = TodoConfig {
        next_id: 2,
        tasks: vec![TodoTask {
            id: 1,
            title: "Original".into(),
            done: true,
        }],
    };
    let mut config = original.clone();
    let previous = TodoConfig::default();
    let mut undo = Some(previous.clone());
    let mut invalid = original.clone();
    invalid.tasks[0].title = "x".repeat(MAX_TITLE_CHARS + 1);
    assert!(apply_change(&mut config, &mut undo, invalid).is_err());
    assert_eq!(config, original);
    assert_eq!(undo, Some(previous.clone()));
    let unchanged = config.clone();
    assert!(
        apply_change(&mut config, &mut undo, unchanged)
            .unwrap()
            .is_none()
    );
    assert_eq!(undo, Some(previous));
}

#[test]
fn edited_and_cleared_tasks_can_be_restored_without_losing_completion() {
    let original = TodoConfig {
        next_id: 2,
        tasks: vec![TodoTask {
            id: 1,
            title: "原始标题".into(),
            done: true,
        }],
    };
    let mut config = original.clone();
    let mut undo = None;
    let mut edited = original.clone();
    edited.tasks[0].title = "修正后的标题".into();
    let saved = apply_change(&mut config, &mut undo, edited.clone())
        .unwrap()
        .unwrap();
    assert_eq!(
        parse(&PanelConfig {
            version: 1,
            bytes: saved
        })
        .unwrap(),
        edited
    );
    assert_eq!(undo, Some(original));
    apply_change(&mut config, &mut undo, TodoConfig::default()).unwrap();
    assert!(config.tasks.is_empty());
    let restore = undo.clone().unwrap();
    let saved = apply_change(&mut config, &mut undo, restore)
        .unwrap()
        .unwrap();
    assert_eq!(
        parse(&PanelConfig {
            version: 1,
            bytes: saved
        })
        .unwrap(),
        edited
    );
}

#[test]
fn todo_frame_paginates_visible_rows() {
    let input = FrameInput {
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 330.0,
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
    let mut frame = crate::test_frame(1, 1, input);
    let config = TodoConfig {
        next_id: 21,
        tasks: (0..20)
            .map(|n| TodoTask {
                id: n + 1,
                title: format!("Task {n}"),
                done: false,
            })
            .collect(),
    };
    let capacity = page_capacity(
        design::ContentScale::new(input.viewport, input.text_scale)
            .logical_viewport()
            .h,
    );
    build_todo(
        &mut frame,
        &config,
        1,
        capacity,
        true,
        Colors::from_theme(None),
        false,
        None,
    );
    let frame = frame.finish(&mut design::LayoutTracker::default()).unwrap();
    assert_eq!(
        frame
            .hit_tree()
            .iter()
            .filter(|n| (TASK_BASE..EDIT_BASE).contains(&n.action))
            .count(),
        capacity
    );
    assert!(frame.hit_tree().iter().any(|node| node.action == UNDO));
    for slot in 0..capacity {
        let index = capacity + slot;
        let toggle = frame
            .hit_tree()
            .iter()
            .find(|n| n.action == TASK_BASE + index as u64)
            .unwrap();
        let edit = frame
            .hit_tree()
            .iter()
            .find(|n| n.action == EDIT_BASE + index as u64)
            .unwrap();
        assert!(toggle.rect.x + toggle.rect.w <= edit.rect.x);
        assert!(!toggle.rect.contains(edit.rect.x + 1.0, edit.rect.y + 1.0));
        assert_eq!(
            frame
                .semantics()
                .iter()
                .find(|n| n.action == Some(EDIT_BASE + index as u64))
                .unwrap()
                .name,
            config.tasks[index].title
        );
    }
    let mut canvas = HeadlessCanvas::default();
    frame.paint(&mut canvas).unwrap();
    assert!(canvas.is_balanced());
}
fn read_config(json: &str) -> Result<TodoConfig> {
    parse(&PanelConfig {
        version: 1,
        bytes: json.as_bytes().to_vec().into(),
    })
}

#[test]
fn legacy_tasks_receive_unique_persistable_ids_without_changing_titles() {
    let config =
        read_config(r#"{"tasks":[{"title":"同名","done":false},{"title":"同名","done":true}]}"#)
            .unwrap();
    assert_eq!(
        config.tasks.iter().map(|task| task.id).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(config.next_id, 3);
    assert_eq!(
        read_config(&serde_json::to_string(&config).unwrap()).unwrap(),
        config
    );
    assert!(
        read_config(
            r#"{"tasks":[{"id":1,"title":"A","done":false},{"id":1,"title":"B","done":false}]}"#
        )
        .is_err()
    );
    assert!(
        read_config(&format!(
            r#"{{"tasks":[{{"id":{},"title":"A","done":false}}]}}"#,
            MAX_TASK_ID + 1
        ))
        .is_err()
    );
}

#[test]
fn clear_undo_and_restart_do_not_reuse_task_identity() {
    let mut config =
        read_config(r#"{"tasks":[{"title":"A","done":true},{"title":"B","done":false}]}"#).unwrap();
    let mut undo = None;
    apply_change(&mut config, &mut undo, TodoConfig::default()).unwrap();
    assert_eq!(config.next_id, 3);
    let mut added = config.clone();
    added.tasks.push(TodoTask {
        id: 0,
        title: "C".into(),
        done: false,
    });
    apply_change(&mut config, &mut undo, added).unwrap();
    assert_eq!(config.tasks[0].id, 3);
    let restore = undo.clone().unwrap();
    apply_change(&mut config, &mut undo, restore).unwrap();
    assert!(config.tasks.is_empty());
    assert_eq!(config.next_id, 4);
    let mut restarted = read_config(&serde_json::to_string(&config).unwrap()).unwrap();
    let mut added = restarted.clone();
    added.tasks.push(TodoTask {
        id: 0,
        title: "D".into(),
        done: false,
    });
    apply_change(&mut restarted, &mut None, added).unwrap();
    assert_eq!(restarted.tasks[0].id, 4);
}

fn scene_for(
    config: &TodoConfig,
    page: usize,
    capacity: usize,
    undo: bool,
) -> pecofence_plugin_api::scene::Scene {
    let input = FrameInput {
        viewport: RectDip {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 330.0,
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
    let mut frame = crate::test_frame(1, 1, input);
    build_todo(
        &mut frame,
        config,
        page,
        capacity,
        undo,
        Colors::from_theme(None),
        false,
        None,
    );
    frame.finish(&mut design::LayoutTracker::default()).unwrap()
}

#[test]
fn task_controls_keep_identity_and_parent_across_clear_paging_and_footer_changes() {
    let mut config = read_config(r#"{"tasks":[{"title":"Remove","done":true},{"title":"Keep","done":false},{"title":"Later","done":false}]}"#).unwrap();
    let before = scene_for(&config, 0, 5, false);
    let original = before
        .semantics()
        .iter()
        .find(|n| n.name == "Keep")
        .unwrap();
    let original_id = original.id;
    let original_parent = original.parent;
    let original_action = original.action;
    config.tasks.retain(|task| !task.done);
    let after = scene_for(&config, 0, 5, true);
    let kept = after.semantics().iter().find(|n| n.name == "Keep").unwrap();
    assert_eq!(kept.id, original_id);
    assert_eq!(kept.parent, original_parent);
    assert_ne!(kept.action, original_action); // the existing layout revision still guards index-based commands
    let toggle = after
        .semantics()
        .iter()
        .find(|n| n.role == "checkbox" && n.name.ends_with("Keep"))
        .unwrap();
    assert_eq!(toggle.parent, original_parent);
    assert_ne!(toggle.id, kept.id);
    let page = scene_for(&config, 1, 1, true);
    let later_paged = page.semantics().iter().find(|n| n.name == "Later").unwrap();
    let later_all = after
        .semantics()
        .iter()
        .find(|n| n.name == "Later")
        .unwrap();
    assert_eq!(later_paged.id, later_all.id);
    assert_eq!(later_paged.parent, later_all.parent);
    assert!(!after.semantics().iter().any(|n| n.name == "Remove"));
    assert_eq!(task_node(MAX_TASK_ID, 2) >> 63, 1);
}

#[test]
fn completed_tasks_sink_below_pending_ones_but_keep_their_actions() {
    let config = read_config(
        r#"{"tasks":[{"title":"Done first","done":true},{"title":"Open","done":false}]}"#,
    )
    .unwrap();
    let scene = scene_for(&config, 0, 5, true);
    let open = scene.semantics().iter().find(|n| n.name == "Open").unwrap();
    let done = scene
        .semantics()
        .iter()
        .find(|n| n.name == "Done first")
        .unwrap();
    assert!(open.rect.y < done.rect.y);
    assert_eq!(open.action, Some(EDIT_BASE + 1));
    assert_eq!(done.action, Some(EDIT_BASE));
    assert!(
        scene
            .semantics()
            .iter()
            .any(|n| n.role == "progressbar" && n.name == "1 of 2 done")
    );
}

#[test]
fn todo_controls_fit_at_every_text_scale() {
    let config = TodoConfig {
        next_id: 21,
        tasks: (0..20)
            .map(|n| TodoTask {
                id: n + 1,
                title: format!("Task {n}"),
                done: n % 3 == 0,
            })
            .collect(),
    };
    for scale in [1.0, 1.25, 1.5, 2.0, 2.25] {
        for chinese in [false, true] {
            let input = FrameInput {
                viewport: RectDip {
                    x: 0.0,
                    y: 0.0,
                    w: 420.0,
                    h: 370.0,
                },
                locale: if chinese { "zh-CN" } else { "en" },
                presentation: Presentation::Compact,
                grouping: Grouping::Single,
                exposure: Exposure::Desktop,
                active: true,
                text_scale: scale,
                theme_epoch: 1,
                device_epoch: 1,
            };
            let logical = design::ContentScale::new(input.viewport, scale).logical_viewport();
            let capacity = page_capacity(logical.h);
            let mut frame = crate::test_frame(1, 1, input);
            build_todo(
                &mut frame,
                &config,
                1,
                capacity,
                true,
                Colors::from_theme(None),
                chinese,
                None,
            );
            let scene = frame.finish(&mut design::LayoutTracker::default()).unwrap();
            crate::assert_controls_fit(&scene);
        }
    }
}

#[test]
fn toggled_row_glides_to_its_new_slot_and_its_checkbox_pops() {
    let config =
        read_config(r#"{"tasks":[{"title":"A","done":true},{"title":"B","done":false}]}"#).unwrap();
    // "A" was just completed: it was in slot 0 and now sorts below "B".
    let motion = ListMotion {
        tween: Tween::start(motion::NORMAL, Curve::PointToPoint, true).unwrap(),
        from_slots: HashMap::from([(1, 0.0), (2, 1.0)]),
        from_ratio: 0.0,
        emphasis: Emphasis::Toggled(1),
    };
    let row_y = |t: f32| {
        let input = FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w: 420.0,
                h: 330.0,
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
        let mut frame = crate::test_frame(1, 1, input);
        build_todo(
            &mut frame,
            &config,
            0,
            5,
            false,
            Colors::from_theme(None),
            false,
            Some((&motion, t)),
        );
        let scene = frame.finish(&mut design::LayoutTracker::default()).unwrap();
        let row = scene
            .nodes()
            .iter()
            .find(|n| n.id == task_node(1, 0))
            .unwrap();
        let check = scene
            .nodes()
            .iter()
            .find(|n| n.id == task_node(1, 1))
            .unwrap();
        let bar = scene.nodes().iter().find(|n| n.id == 11).map(|n| n.rect.w);
        (row.rect.y, check.style.size, bar)
    };
    let (start_y, start_size, start_bar) = row_y(0.0);
    let (mid_y, mid_size, _) = row_y(0.5);
    let (end_y, end_size, end_bar) = row_y(1.0);
    assert_eq!(start_y, LIST_TOP);
    assert_eq!(end_y, LIST_TOP + ROW_PITCH);
    assert!(start_y < mid_y && mid_y < end_y);
    assert!(mid_size > start_size && (end_size - start_size).abs() < 0.01);
    assert_eq!(start_bar, None);
    assert!(end_bar.unwrap() > 0.0);
}

#[test]
fn todo_add_and_edit_fields_use_readable_resolved_surfaces() {
    use pecofence_plugin_api::{PaperEnvironment, PaperStyle, ThemeSnapshot};
    let config = read_config(r#"{"tasks":[{"title":"测试 task","done":false}]}"#).unwrap();
    for style in [
        PaperStyle::Adaptive,
        PaperStyle::Light,
        PaperStyle::Soft,
        PaperStyle::Dark,
    ] {
        for brightness in [0.6, 0.8, 1.0] {
            for light in [0.0, 0.34, 0.35, 0.64, 0.65, 1.0] {
                for high_contrast in [false, true] {
                    let mut theme = ThemeSnapshot::dark();
                    theme.high_contrast = high_contrast;
                    theme.paper = PaperEnvironment {
                        style,
                        brightness,
                        wallpaper_luminance: Some(light),
                    };
                    let colors = Colors::paper(Some(&theme));
                    for height in [60.0, 348.0] {
                        let viewport = RectDip {
                            x: 0.0,
                            y: 0.0,
                            w: 400.0,
                            h: height,
                        };
                        let layout = FieldLayout {
                            scale: design::ContentScale::new(viewport, 1.0),
                            viewport,
                            colors,
                            chinese: true,
                            page: 0,
                            capacity: page_capacity(height),
                        };
                        for field in [Field::Add, Field::Edit(0)] {
                            let input = field_style(&config, layout, field).unwrap();
                            if high_contrast {
                                assert_eq!(input.foreground, theme.text_primary);
                                assert_eq!(input.background, theme.surface_subtle);
                            } else {
                                assert!(
                                    crate::paper_theme::contrast(
                                        input.foreground,
                                        input.background
                                    ) >= 4.5,
                                    "{style:?} brightness={brightness} wallpaper={light} height={height}"
                                );
                                if style == PaperStyle::Dark {
                                    assert!(input.background[0] < 0.4, "dark field must stay dark");
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn todo_fields_open_on_the_row_they_edit_or_the_next_empty_row() {
    let config =
        read_config(r#"{"tasks":[{"title":"Done","done":true},{"title":"Open","done":false}]}"#)
            .unwrap();
    let viewport = RectDip {
        x: 0.0,
        y: 0.0,
        w: 400.0,
        h: 348.0,
    };
    let widget_fields = FieldLayout {
        scale: design::ContentScale::new(viewport, 1.0),
        viewport,
        colors: Colors::paper(None),
        chinese: true,
        page: 0,
        capacity: page_capacity(viewport.h),
    };
    let style = |field| field_style(&config, widget_fields, field).unwrap();
    // "Open" is pending, so it is drawn first; its field covers row 0 and the
    // text starts where the title is drawn, after the checkbox.
    let scene = scene_for(&config, 0, 5, false);
    let title = scene.nodes().iter().find(|n| n.name == "Open").unwrap();
    let edit = style(Field::Edit(1));
    assert_eq!(edit.bounds.y, title.rect.y + 4.0);
    assert_eq!(edit.bounds.x + edit.padding[0], title.rect.x);
    // The checkbox stays visible beside the field.
    let checkbox = scene
        .nodes()
        .iter()
        .find(|n| n.role == "checkbox" && n.name.ends_with("Open"))
        .unwrap();
    let glyph_right = checkbox.rect.x + (checkbox.rect.w + checkbox.style.size) / 2.0;
    assert!(glyph_right <= edit.bounds.x);
    assert_eq!(edit.background, crate::paper::SHAPE);
    assert_eq!(edit.accent, Some(crate::paper::TERRACOTTA));
    // A new task gets the empty third row, with a hint.
    let add = style(Field::Add);
    assert_eq!(add.bounds.y, LIST_TOP + 2.0 * ROW_PITCH);
    assert_eq!(add.placeholder, Some("新任务…"));
}
