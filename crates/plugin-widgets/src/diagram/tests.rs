use super::*;
use pecofence_plugin_api::scene::Scene;

fn scene(source: &str, w: f32, h: f32, chinese: bool) -> Scene {
    let mut frame = crate::test_frame(
        1,
        1,
        FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w,
                h,
            },
            locale: if chinese { "zh-CN" } else { "en" },
            presentation: Presentation::Compact,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale: 1.0,
            theme_epoch: 1,
            device_epoch: 1,
        },
    );
    // The widget never parses an empty source; mirror `DiagramWidget::load`.
    let parsed = (!source.trim().is_empty()).then(|| mermaid::parse(source));
    let rendered = parsed
        .as_ref()
        .and_then(|p| p.as_ref().ok())
        .cloned()
        .map(|diagram| Rendered::new(diagram, &Estimate));
    let error = parsed.and_then(|p| p.err());
    build_diagram(
        &mut frame,
        &View {
            empty: source.trim().is_empty(),
            rendered: rendered.as_ref(),
            error: error.as_ref(),
            can_undo: false,
            appear: 1.0,
            today: NaiveDate::from_ymd_opt(2026, 10, 28).unwrap(),
        },
        Colors::paper(None),
        chinese,
    );
    frame.finish(&mut design::LayoutTracker::default()).unwrap()
}

/// Pixel snapshots of whole diagrams (estimated text widths, fixed date), rasterized
/// without Windows. Text is drawn as placeholder bars. `UPDATE_SNAPSHOTS=1` accepts a
/// deliberate change; review the PNGs under `tests/snapshots/` before committing.
#[test]
fn diagram_snapshots_hold_their_layout() {
    let cases = [
        (
            "flowchart-labels",
            "flowchart LR\n A[开始] --> B{检查通过?}\n B -->|是| C[发布 release build]\n B -->|否| D[修复]\n D --> B\n",
        ),
        (
            "flowchart-subgraph",
            "flowchart TD\n subgraph 构建\n  A[编译] --> B[单元测试]\n end\n B --> C[打包]\n C -.-> D((完成))\n A ==> C\n",
        ),
        (
            "gantt",
            "gantt\n title 版本计划\n dateFormat YYYY-MM-DD\n section 开发\n SYS 开发 :sys, 2026-10-19, 18d\n VND 开发 :vnd, 2026-10-19, 3w\n section 发布\n 集成 :crit, int, after sys vnd, 11d\n 发布 :milestone, after int, 0d\n",
        ),
        (
            "gantt-warnings",
            "gantt\n title 版本计划\n excludes weekends\n todayMarker off\n SYS 开发 :sys, 2026-10-19, 10d\n 集成 :crit, int, after sys, 5d\n 发布 :milestone, after int, 0d\n",
        ),
        (
            "flowchart-clipped",
            "flowchart LR\n A[需求] --> B[设计] --> C[开发] --> D[联调] --> E[测试] --> F[验证] --> G[发布] --> H[复盘]\n B -->|返工| A\n",
        ),
    ];
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    for (name, source) in cases {
        let scene = scene(source, 560.0, 400.0, true);
        let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
        scene.paint(&mut canvas).unwrap();
        assert!(canvas.is_balanced());
        let pixmap = pecofence_canvas_test::raster::rasterize(
            canvas.commands(),
            560,
            400,
            [1.0, 1.0, 1.0, 1.0],
        );
        pecofence_canvas_test::raster::assert_snapshot(&pixmap, &dir.join(format!("{name}.png")));
    }
}

#[test]
fn template_flowchart_fits_the_stage_with_labelled_nodes_and_arrows() {
    let scene = scene(diagram_template(true), 560.0, 400.0, true);
    let stage = scene.nodes().iter().find(|n| n.id == STAGE).unwrap().rect;
    let nodes: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| n.id >> 32 == NODE >> 32)
        .collect();
    assert_eq!(nodes.len(), 5);
    assert!(nodes.iter().any(|n| n.name == "集成"));
    for node in &nodes {
        assert!(node.rect.x >= stage.x && node.rect.x + node.rect.w <= stage.x + stage.w);
        assert!(node.rect.y >= stage.y && node.rect.y + node.rect.h <= stage.y + stage.h);
        assert_eq!(node.action, None);
    }
    let arrows = scene
        .nodes()
        .iter()
        .filter(|n| n.id >> 32 == ARROW >> 32)
        .count();
    assert_eq!(arrows, 5);
    assert!(
        scene
            .nodes()
            .iter()
            .filter(|n| n.style.path.is_some())
            .all(|n| n.style.stroke.is_some() && n.action.is_none())
    );
    let meta = scene.nodes().iter().find(|n| n.id == HEADER_META).unwrap();
    assert_eq!(meta.text, "流程图 · 5 个节点");
    // The whole stage edits the source; header controls stay separate.
    assert!(
        scene
            .hit_tree()
            .iter()
            .any(|h| h.id == STAGE && h.action == EDIT)
    );
    let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
    scene.paint(&mut canvas).unwrap();
    assert!(canvas.is_balanced());
    assert!(
        canvas
            .commands()
            .iter()
            .any(|c| matches!(c, pecofence_canvas_test::DrawCommand::StrokePath(_, _)))
    );
}

#[test]
fn gantt_draws_axis_bars_today_and_milestones() {
    let source = "gantt\n title 版本计划\n dateFormat YYYY-MM-DD\n SYS 开发 :sys, 2026-10-19, 18d\n VND 开发 :vnd, 2026-10-19, 3w\n 集成 :crit, int, after sys vnd, 11d\n 发布 :milestone, after int, 0d\n";
    let scene = scene(source, 560.0, 400.0, true);
    let title = scene.nodes().iter().find(|n| n.id == 1).unwrap();
    assert_eq!(title.text, "版本计划");
    let meta = scene.nodes().iter().find(|n| n.id == HEADER_META).unwrap();
    assert_eq!(meta.text, "甘特图 · 10月19日 – 11月19日");
    let bars: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| n.id >> 32 == TASK_BAR >> 32)
        .collect();
    assert_eq!(bars.len(), 4);
    assert_eq!(bars[0].rect.x, bars[1].rect.x);
    assert!(bars[1].rect.w > bars[0].rect.w);
    assert!(bars[2].rect.x >= bars[1].rect.x + bars[1].rect.w - 0.5);
    assert_eq!(bars[2].style.fill, Some(paper::TERRACOTTA));
    assert!(bars[3].style.path.is_some());
    assert!(scene.nodes().iter().any(|n| n.id == TODAY));
    assert!(scene.nodes().iter().any(|n| n.text == "W43"));
}

#[test]
fn gantt_sections_get_their_own_title_rows() {
    let source = "gantt\n title 版本计划\n dateFormat YYYY-MM-DD\n section 开发\n SYS 开发 :sys, 2026-10-19, 18d\n VND 开发 :vnd, 2026-10-19, 3w\n section 发布\n 集成 :crit, int, after sys vnd, 11d\n 发布 :milestone, after int, 0d\n";
    let scene = scene(source, 560.0, 400.0, true);
    let rect = |id: u64| scene.nodes().iter().find(|n| n.id == id).unwrap();
    let (dev, release) = (rect(SECTION), rect(SECTION | 1));
    assert_eq!((dev.text.as_str(), release.text.as_str()), ("开发", "发布"));
    let task = |i: u64| rect(TASK_LABEL | i).rect.y;
    assert!(dev.rect.y < task(0) && task(1) < release.rect.y && release.rect.y < task(2));
}

#[test]
fn errors_show_line_and_text_and_keep_controls_reachable() {
    let scene = scene("flowchart LR\n  A --> B\n  SYS -->\n", 560.0, 400.0, false);
    let banner = scene.nodes().iter().find(|n| n.id == BANNER).unwrap();
    assert_eq!(banner.role, "alert");
    assert_eq!(banner.name, "Line 3: An arrow is missing its target");
    let line = scene.nodes().iter().find(|n| n.id == BANNER_LINE).unwrap();
    assert_eq!(line.text, "3 │ SYS -->");
    assert!(scene.hit_tree().iter().any(|h| h.action == EDIT));
    crate::assert_controls_fit(&scene);
}

#[test]
fn empty_and_capsule_states_invite_editing() {
    let empty = scene("", 560.0, 400.0, true);
    assert!(
        empty
            .nodes()
            .iter()
            .any(|n| n.text == "用 Mermaid 写一张图")
    );
    let capsule = scene(diagram_template(false), 360.0, 48.0, false);
    assert!(
        capsule
            .nodes()
            .iter()
            .any(|n| n.text == "Flowchart · 5 nodes")
    );
    assert_eq!(capsule.hit_tree().len(), 1);
}

#[test]
fn config_round_trips_and_rejects_nul() {
    let config = DiagramConfig {
        source: diagram_template(true).into(),
    };
    let bytes: Arc<[u8]> = serde_json::to_vec(&config).unwrap().into();
    assert_eq!(
        parse_config(&PanelConfig { version: 1, bytes }).unwrap(),
        config
    );
    assert!(validate_source("a\0b").is_err());
    assert!(validate_source(&"x".repeat(MAX_SOURCE_UNITS + 1)).is_err());
}

#[test]
fn straight_links_and_the_today_line_are_painted() {
    // A horizontal link (I --> V) and Gantt's vertical today marker have empty
    // bounds; both must still reach the canvas.
    for (source, id) in [
        (diagram_template(true), EDGE | 4),
        ("gantt\n dateFormat YYYY-MM-DD\n A :2026-10-19, 3w\n", TODAY),
    ] {
        let scene = scene(source, 560.0, 400.0, true);
        let node = scene.nodes().iter().find(|n| n.id == id).unwrap();
        assert!(node.rect.w > 0.0 && node.rect.h > 0.0);
        let path = node.style.path.as_ref().unwrap();
        let mut canvas = pecofence_canvas_test::HeadlessCanvas::default();
        scene.paint(&mut canvas).unwrap();
        assert!(canvas.commands().iter().any(|c| matches!(
            c,
            pecofence_canvas_test::DrawCommand::StrokePath(p, _) if p == path
        )));
    }
}

#[test]
fn subgraph_borders_and_link_labels_reach_the_scene() {
    let source = "flowchart LR\n  A[需求] -->|评审通过| B\n  subgraph dev [开发阶段]\n    B[SYS] --> C[VND]\n  end\n  C --> D[发布]\n";
    let scene = scene(source, 560.0, 400.0, true);
    let find = |id: u64| scene.nodes().iter().find(|n| n.id == id).unwrap();
    let border = find(CLUSTER);
    assert_eq!(
        (border.role.as_str(), border.name.as_str()),
        ("group", "开发阶段")
    );
    assert_eq!(find(CLUSTER_TITLE).text, "开发阶段");
    assert!(find(CLUSTER_OUTLINE).style.path.is_some());
    let label = find(EDGE_LABEL).rect;
    let nodes: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| n.id >> 32 == NODE >> 32)
        .collect();
    for node in &nodes {
        let r = node.rect;
        let apart = label.x + label.w <= r.x
            || r.x + r.w <= label.x
            || label.y + label.h <= r.y
            || r.y + r.h <= label.y;
        assert!(apart, "label {label:?} overlaps {:?}", node.name);
    }
    let inside = |r: RectDip| r.x > border.rect.x && r.x + r.w < border.rect.x + border.rect.w;
    assert_eq!(nodes.iter().filter(|n| inside(n.rect)).count(), 2);
}

const SCALED_SOURCES: [&str; 2] = [
    "flowchart LR\n  A[需求] -->|评审通过| B\n  subgraph dev [开发阶段]\n    B[SYS] --> C[VND 开发与联调]\n  end\n  C --> D{发布?}\n  D -->|否| B\n",
    "flowchart TD\n  A[Freeze scope] --> B[Build] & C[Vendor build] --> D[Integrate]\n  D -- verified --> E((Ship))\n",
];

/// Text and geometry share one scale: at every stage size each label's font size
/// over its box height stays within 5% of the unscaled ratio, and never drops
/// below the readable minimum.
#[test]
fn labels_scale_with_their_boxes_at_every_stage_size() {
    for source in SCALED_SOURCES {
        let Diagram::Flowchart(chart) = mermaid::parse(source).unwrap().diagram else {
            panic!("expected flowchart");
        };
        let layout = mermaid::layout_flowchart(&chart, &Estimate);
        let label_boxes: Vec<_> = layout
            .edges
            .iter()
            .map(|e| e.label.as_ref().map(|(_, b)| b.h))
            .collect();
        let mut checked = 0;
        for w in (240..=960).step_by(60) {
            for h in (180..=720).step_by(60) {
                let scene = scene(source, w as f32, h as f32, true);
                for node in scene.nodes().iter().filter(|n| !n.text.is_empty()) {
                    let (block, index) = (node.id >> 32 << 32, (node.id & 0xffff) as usize);
                    let expected = match block {
                        NODE => mermaid::LABEL_SIZE / layout.boxes[index].h,
                        EDGE_LABEL => mermaid::EDGE_LABEL_SIZE / label_boxes[index].unwrap(),
                        CLUSTER_TITLE => design::CAPTION / mermaid::CLUSTER_TITLE,
                        _ => continue,
                    };
                    let ratio = node.style.size / node.rect.h;
                    assert!(
                        (ratio / expected - 1.0).abs() <= 0.05,
                        "{w}×{h} {:?}: {ratio} vs {expected}",
                        node.text
                    );
                    assert!(node.style.size >= design::CAPTION * MIN_SCALE - 0.01);
                    checked += 1;
                }
            }
        }
        assert!(checked > 100);
    }
}

#[test]
fn charts_too_large_for_the_stage_clip_at_the_minimum_scale() {
    let source: String = std::iter::once("flowchart LR\n".to_string())
        .chain((0..14).map(|i| format!("  N{i}[步骤 {i}] --> N{}[步骤 {}]\n", i + 1, i + 1)))
        .collect();
    let scene = scene(&source, 420.0, 300.0, false);
    let stage = scene.nodes().iter().find(|n| n.id == STAGE).unwrap().rect;
    let badge = scene.nodes().iter().find(|n| n.id == CLIPPED).unwrap();
    assert_eq!(badge.role, "status");
    assert!(badge.text.contains("70%"), "{}", badge.text);
    let within = |x: f32, y: f32| {
        x >= stage.x - 0.01
            && y >= stage.y - 0.01
            && x <= stage.x + stage.w + 0.01
            && y <= stage.y + stage.h + 0.01
    };
    let mut nodes = 0;
    for node in scene.nodes().iter().filter(|n| n.parent == Some(STAGE)) {
        let r = node.rect;
        if let Some(path) = &node.style.path {
            assert!(
                path.points.iter().all(|p| within(p.x, p.y)),
                "{:x}",
                node.id
            );
        } else {
            assert!(
                within(r.x, r.y) && within(r.x + r.w, r.y + r.h),
                "{:x}",
                node.id
            );
        }
        if node.id >> 32 == NODE >> 32 {
            nodes += 1;
            assert!((node.style.size - mermaid::LABEL_SIZE * MIN_SCALE).abs() < 0.01);
        }
    }
    // Some nodes are cut or hidden, but the visible ones keep their names.
    assert!(nodes > 2 && nodes < 15);
    assert!(scene.nodes().iter().any(|n| n.name == "步骤 0"));
    // A chart that fits draws no badge.
    assert!(
        !scene_has(diagram_template(true), CLIPPED),
        "template should fit"
    );
}

fn scene_has(source: &str, id: u64) -> bool {
    scene(source, 560.0, 400.0, true)
        .nodes()
        .iter()
        .any(|n| n.id == id)
}

#[test]
fn warnings_show_in_a_banner_below_the_drawing() {
    let source = "gantt\n dateFormat YYYY-MM-DD\n todayMarker off\n includes 2026-10-24\n axisFormat %m\n A :a, 2026-10-19, 5d\n B :after a, 2d\n";
    let scene = scene(source, 560.0, 400.0, false);
    let banner = scene.nodes().iter().find(|n| n.id == BANNER).unwrap();
    assert_eq!(banner.role, "status");
    assert_eq!(
        banner.name,
        "Line 3: todayMarker is not supported and was ignored; dates may differ from Mermaid (+1 more)"
    );
    let line = scene.nodes().iter().find(|n| n.id == BANNER_LINE).unwrap();
    assert_eq!(line.text, "3 │ todayMarker off");
    // The drawing stays at full strength and clear of the banner.
    let bars: Vec<_> = scene
        .nodes()
        .iter()
        .filter(|n| n.id >> 32 == TASK_BAR >> 32)
        .collect();
    assert_eq!(bars.len(), 2);
    for bar in bars {
        assert!(bar.rect.y + bar.rect.h <= banner.rect.y);
        assert_eq!(bar.style.fill.map(|f| f[3]), Some(paper::BAR[3]));
    }
    let meta = scene.nodes().iter().find(|n| n.id == HEADER_META).unwrap();
    assert!(!meta.text.contains("error"));
    // Info-level notes alone (styling) draw no banner.
    assert!(!scene_has(
        "flowchart LR\n A --> B\n style A fill:#f00\n",
        BANNER
    ));
}

#[test]
fn source_editor_is_a_monospace_page_over_the_stage() {
    let frame = crate::test_frame(
        1,
        1,
        FrameInput {
            viewport: RectDip {
                x: 0.0,
                y: 0.0,
                w: 560.0,
                h: 384.0,
            },
            locale: "en",
            presentation: Presentation::Compact,
            grouping: Grouping::Single,
            exposure: Exposure::Desktop,
            active: true,
            text_scale: 1.0,
            theme_epoch: 1,
            device_epoch: 1,
        },
    );
    let field = source_field(&frame, Colors::paper(None));
    assert_eq!(field.bounds, stage_rect(frame.viewport));
    assert_eq!(field.font, TextInputFont::Mono);
    assert_eq!(field.background, paper::SHAPE);
    assert_eq!(field.padding, [14.0, 12.0, 14.0, 12.0]);
    assert_eq!(field.accent, Some(paper::TERRACOTTA));
}
