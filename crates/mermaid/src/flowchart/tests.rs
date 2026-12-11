use super::super::{Estimate, parse};
use super::layout::{PORT_GAP, RANK_GAP, TRACK_GAP};
use super::*;

fn flow(source: &str) -> Flowchart {
    match parse(source).unwrap().diagram {
        Diagram::Flowchart(chart) => chart,
        other => panic!("expected flowchart, got {other:?}"),
    }
}

fn layout(source: &str) -> (Flowchart, FlowLayout) {
    let chart = flow(source);
    let layout = layout_flowchart(&chart, &Estimate);
    (chart, layout)
}

/// Interiors overlap by more than rounding.
fn overlaps(a: Box2, b: Box2) -> bool {
    a.x + 0.5 < b.x + b.w && b.x + 0.5 < a.x + a.w && a.y + 0.5 < b.y + b.h && b.y + 0.5 < a.y + a.h
}

/// An axis-aligned segment enters the interior of `b`.
fn crosses(p: (f32, f32), q: (f32, f32), b: Box2) -> bool {
    let segment = Box2 {
        x: p.0.min(q.0),
        y: p.1.min(q.1),
        w: (p.0 - q.0).abs(),
        h: (p.1 - q.1).abs(),
    };
    let inner = Box2 {
        x: b.x + 0.5,
        y: b.y + 0.5,
        w: b.w - 1.0,
        h: b.h - 1.0,
    };
    segment.x <= inner.x + inner.w
        && inner.x <= segment.x + segment.w
        && segment.y <= inner.y + inner.h
        && inner.y <= segment.y + segment.h
}

/// Two axis-aligned segments share a line and overlap by more than a touch.
fn collinear(p: &[(f32, f32)], q: &[(f32, f32)]) -> bool {
    let span = |a: f32, b: f32| (a.min(b), a.max(b));
    let run = |(a0, a1): (f32, f32), (b0, b1): (f32, f32)| a1.min(b1) - a0.max(b0) > 0.5;
    let level = |a: f32, b: f32, c: f32, d: f32| {
        (a - b).abs() < 0.01 && (c - d).abs() < 0.01 && (a - c).abs() < 0.01
    };
    (level(p[0].1, p[1].1, q[0].1, q[1].1) && run(span(p[0].0, p[1].0), span(q[0].0, q[1].0)))
        || (level(p[0].0, p[1].0, q[0].0, q[1].0)
            && run(span(p[0].1, p[1].1), span(q[0].1, q[1].1)))
}

/// Distance between two parallel axis-aligned segments whose spans overlap by more
/// than a touch; `None` when they are not parallel or do not overlap.
fn parallel_distance(p: &[(f32, f32)], q: &[(f32, f32)]) -> Option<f32> {
    let overlap = |a0: f32, a1: f32, b0: f32, b1: f32| {
        a0.max(a1).min(b0.max(b1)) - a0.min(a1).max(b0.min(b1)) > 0.5
    };
    let level = |s: &[(f32, f32)]| (s[0].1 - s[1].1).abs() < 0.01;
    let upright = |s: &[(f32, f32)]| (s[0].0 - s[1].0).abs() < 0.01;
    if level(p) && level(q) && overlap(p[0].0, p[1].0, q[0].0, q[1].0) {
        Some((p[0].1 - q[0].1).abs())
    } else if upright(p) && upright(q) && overlap(p[0].1, p[1].1, q[0].1, q[1].1) {
        Some((p[0].0 - q[0].0).abs())
    } else {
        None
    }
}

/// Pele-style layout invariants that every flowchart must satisfy.
fn check_invariants(source: &str) {
    let (chart, layout) = layout(source);
    let boxes = &layout.boxes;
    for (i, a) in boxes.iter().enumerate() {
        for b in &boxes[i + 1..] {
            assert!(!overlaps(*a, *b), "{source}: nodes overlap {a:?} {b:?}");
        }
    }
    for (edge, placed) in chart.edges.iter().zip(&layout.edges) {
        assert!(placed.points.len() >= 2);
        let last = placed.points.len() - 2;
        for (s, pair) in placed.points.windows(2).enumerate() {
            let (p, q) = (pair[0], pair[1]);
            assert!(
                p.0 == q.0 || p.1 == q.1,
                "{source}: diagonal segment {p:?} {q:?}"
            );
            for (v, b) in boxes.iter().enumerate() {
                // Ends on a diamond or circle start inside their own box.
                let own = (s == 0 && v == edge.from) || (s == last && v == edge.to);
                assert!(
                    own || !crosses(p, q, *b),
                    "{source}: {p:?}-{q:?} crosses {b:?}"
                );
            }
        }
        if let (Some((_, label)), false) = (&placed.label, edge.from == edge.to) {
            for b in boxes {
                assert!(
                    !overlaps(*label, *b),
                    "{source}: label {label:?} on node {b:?}"
                );
            }
            let on_line = placed.points.windows(2).any(|pair| {
                let mid = (label.x + label.w / 2.0, label.y + label.h / 2.0);
                crosses(
                    pair[0],
                    pair[1],
                    Box2 {
                        x: mid.0 - 1.0,
                        y: mid.1 - 1.0,
                        w: 2.0,
                        h: 2.0,
                    },
                )
            });
            assert!(on_line, "{source}: label off its link");
        }
        let all = placed
            .points
            .iter()
            .flat_map(|&(x, y)| [x, y])
            .chain(boxes.iter().flat_map(|b| [b.x, b.y]));
        for value in all {
            assert!(
                value.is_finite() && value >= -0.01,
                "{source}: {value} out of bounds"
            );
        }
    }
    for b in boxes {
        assert!(b.x + b.w <= layout.width + 0.01 && b.y + b.h <= layout.height + 0.01);
    }
    // Pele's aims 1 and 4: distinct ends on a node never share a point, and no
    // two links run along each other.
    for v in 0..boxes.len() {
        let ends: Vec<(f32, f32)> = chart
            .edges
            .iter()
            .zip(&layout.edges)
            .flat_map(|(e, p)| {
                let first = (e.from == v).then(|| p.points[0]);
                first
                    .into_iter()
                    .chain((e.to == v).then(|| *p.points.last().unwrap()))
            })
            .collect();
        for (i, a) in ends.iter().enumerate() {
            for b in &ends[i + 1..] {
                let apart = (a.0 - b.0).abs().max((a.1 - b.1).abs());
                assert!(
                    apart >= PORT_GAP - 0.01,
                    "{source}: ends {a:?} {b:?} crowd node {v}"
                );
            }
        }
    }
    for (i, a) in layout.edges.iter().enumerate() {
        for b in &layout.edges[i + 1..] {
            for p in a.points.windows(2) {
                for q in b.points.windows(2) {
                    assert!(!collinear(p, q), "{source}: {p:?} runs along {q:?}");
                }
            }
        }
    }
    // Parallel stretches of different links stay at least half a track apart.
    for (i, a) in layout.edges.iter().enumerate() {
        for b in &layout.edges[i + 1..] {
            for p in a.points.windows(2) {
                for q in b.points.windows(2) {
                    assert!(
                        parallel_distance(p, q).is_none_or(|d| d >= TRACK_GAP / 2.0 - 0.01),
                        "{source}: {p:?} runs close to {q:?}"
                    );
                }
            }
        }
    }
    for (k, border) in layout.clusters.iter().enumerate() {
        let populated = chart.nodes.iter().any(|node| {
            let mut cluster = node.cluster;
            while cluster.is_some_and(|c| c != k) {
                cluster = chart.clusters[cluster.unwrap()].parent;
            }
            cluster.is_some()
        });
        assert_eq!(border.is_some(), populated, "{source}: border {k}");
        let Some(border) = border else { continue };
        for (j, other) in layout.clusters.iter().enumerate() {
            let Some(other) = other else { continue };
            let nested = |inner: usize, outer: usize| {
                let mut c = Some(inner);
                while c.is_some_and(|c| c != outer) {
                    c = chart.clusters[c.unwrap()].parent;
                }
                c.is_some()
            };
            if j != k && !nested(j, k) && !nested(k, j) {
                assert!(
                    !overlaps(*border, *other),
                    "{source}: borders {k} and {j} overlap"
                );
            }
        }
        for (edge, placed) in chart.edges.iter().zip(&layout.edges) {
            let inside = |v: usize| {
                let mut c = chart.nodes[v].cluster;
                while c.is_some_and(|c| c != k) {
                    c = chart.clusters[c.unwrap()].parent;
                }
                c.is_some()
            };
            if let (Some((_, label)), false) = (&placed.label, inside(edge.from) && inside(edge.to))
            {
                assert!(
                    !overlaps(*border, *label),
                    "{source}: border {k} takes in label {label:?}"
                );
            }
        }
        for (node, b) in chart.nodes.iter().zip(boxes) {
            let mut cluster = node.cluster;
            while cluster.is_some_and(|c| c != k) {
                cluster = chart.clusters[cluster.unwrap()].parent;
            }
            if cluster.is_some() {
                assert!(border.x < b.x && b.x + b.w < border.x + border.w);
                assert!(border.y < b.y && b.y + b.h < border.y + border.h);
            } else {
                assert!(!overlaps(*border, *b), "{source}: border takes in {b:?}");
            }
        }
    }
    assert_eq!(
        layout,
        layout_flowchart(&chart, &Estimate),
        "{source}: not deterministic"
    );
}

/// A deterministic pseudo-random graph with long links, cycles and labels.
fn tangle(nodes: usize, edges: usize, seed: u32) -> String {
    let mut state = seed;
    let mut next = |bound: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % bound
    };
    let mut source = String::from("flowchart TD\n");
    for _ in 0..edges {
        let (a, b) = (next(nodes), next(nodes));
        if a == b {
            continue;
        }
        let label = if next(3) == 0 {
            format!("|标签 {a}|")
        } else {
            String::new()
        };
        source += &format!("n{a}[节点 {a}] -->{label} n{b}[Node {b} with a long name]\n");
    }
    source
}

/// `tangle`, with its nodes declared inside a few (sometimes nested) subgraphs.
fn clustered_tangle(nodes: usize, edges: usize, seed: u32, direction: &str) -> String {
    let mut state = seed ^ 0x9e37_79b9;
    let mut next = |bound: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as usize % bound
    };
    let mut source = format!("flowchart {direction}\n");
    let groups = 2 + next(3);
    for g in 0..groups {
        source += &format!("subgraph s{g} [组 {g}]\n");
        for v in (0..nodes).filter(|v| v % (groups + 1) == g) {
            source += &format!("  n{v}[节点 {v}]\n");
        }
        if next(2) == 0 {
            source += &format!("  subgraph s{g}x [内层 {g}]\n");
            let v = (g + groups + 1) % nodes;
            source +=
                &format!("    m{g}[Inner {g}] --> m{g}b[Inner {g}b]\n  end\n  n{v} --> m{g}\n");
        }
        source += "end\n";
    }
    source += &tangle(nodes, edges, seed).replacen("flowchart TD\n", "", 1);
    source
}

#[test]
fn subgraphs_always_keep_their_borders_and_exclude_outsiders() {
    check_invariants(SUBGRAPHS);
    for seed in 1..9 {
        for direction in ["LR", "RL", "TB", "BT"] {
            check_invariants(&clustered_tangle(18, 28, seed, direction));
        }
    }
    // The case that used to lose its border: an outside node whose rank sits inside
    // a subgraph's span is placed beside the container, not within it.
    let source = "flowchart TD\nsubgraph g [组]\n  A --> B --> C\nend\nX --> Y\nA --> Y --> C";
    check_invariants(source);
    let (_, layout) = layout(source);
    assert!(layout.clusters[0].is_some());
}

#[test]
fn ports_and_tracks_grow_with_the_number_of_links() {
    for n in [3, 6, 9, 12, 20] {
        for direction in ["LR", "RL", "TB", "BT"] {
            let mut fan = format!("flowchart {direction}\n");
            for i in 0..n {
                fan += &format!(" A --> B{i}\n C{i} --> D\n");
            }
            check_invariants(&fan);
        }
    }
    // Nine links out of a plain box: the box grows across the flow to fit them.
    let source: String = std::iter::once("flowchart LR\n".to_string())
        .chain((0..9).map(|i| format!(" A --> B{i}\n")))
        .collect();
    let (_, layout) = layout(&source);
    let mut ends: Vec<f32> = layout.edges.iter().map(|e| e.points[0].1).collect();
    ends.sort_by(f32::total_cmp);
    assert!(
        ends.windows(2).all(|w| w[1] - w[0] >= PORT_GAP - 0.01),
        "{ends:?}"
    );
    assert!(layout.boxes[0].h >= 10.0 * PORT_GAP + 12.0);
}

#[test]
fn layouts_keep_nodes_links_and_labels_apart() {
    let mut sources = vec![
            "flowchart LR\nA[需求冻结] --> SYS[SYS 开发] & VND[VND 开发]\nSYS & VND --> I[集成] --> V[验证]".to_string(),
            "graph TD\nA --> B --> C --> D\nA --> D\nA -- skip all --> D\nD -.->|retry| A\nC --> C".to_string(),
            "flowchart LR\nA -->|very long label that needs wrapping to fit| B\nA --> C{决策}\nC -- 是 --> D((End))\nC -- 否 --> B".to_string(),
            "flowchart LR\nA & B & C --> D & E\nE --> A".to_string(),
            SUBGRAPHS.to_string(),
            SUBGRAPHS.replacen("flowchart LR", "flowchart TD", 1),
            DIAMOND.to_string(),
            MERGE.to_string(),
        ];
    for base in [DIAMOND, MERGE] {
        for direction in ["LR", "RL", "TB", "BT"] {
            let header = base.lines().next().unwrap();
            sources.push(base.replacen(header, &format!("flowchart {direction}"), 1));
        }
    }
    for direction in ["LR", "RL", "TB", "BT"] {
        sources.push(sources[1].replacen("graph TD", &format!("flowchart {direction}"), 1));
    }
    for seed in 1..6 {
        sources.push(tangle(24, 40, seed));
    }
    for source in &sources {
        check_invariants(source);
    }
}

/// Shared ends on a diamond's side, with a back link into the same side.
const DIAMOND: &str = "flowchart LR\n A[开始] --> B{检查通过?}\n B -->|是| C[发布 release build]\n B -->|否| D[修复]\n D --> B\n";
/// A short and a long link arriving at the same node from one layer apart.
const MERGE: &str = "flowchart TD\n subgraph 构建\n  A[编译] --> B[单元测试]\n end\n B --> C[打包]\n C -.-> D((完成))\n A ==> C\n";

#[test]
fn shared_sides_get_separate_ports_and_tracks() {
    let (_, l) = layout(MERGE);
    let c = l.boxes[2];
    // B --> C and A ==> C arrive at separate points on C's top.
    let [b_in, a_in] = [1, 3].map(|e| *l.edges[e].points.last().unwrap());
    assert_eq!((b_in.1, a_in.1), (c.y, c.y));
    assert!((b_in.0 - a_in.0).abs() >= 8.0);
    let (_, l) = layout(DIAMOND);
    let b = l.boxes[1];
    // Three ends on the diamond's right vertex sit on its two slanted edges.
    let e = &l.edges;
    let right = [e[1].points[0], e[2].points[0], *e[3].points.last().unwrap()];
    for p in &right {
        let along =
            (p.0 - (b.x + b.w / 2.0)) / (b.w / 2.0) + (p.1 - (b.y + b.h / 2.0)).abs() / (b.h / 2.0);
        assert!((along - 1.0).abs() < 0.01, "{p:?} off the outline of {b:?}");
    }
}

const SUBGRAPHS: &str = "flowchart LR\nS[Start] --> A1\nsubgraph dev [开发]\n  A1[SYS] --> A2[VND]\n  subgraph inner\n    A3[Review]\n  end\n  A2 --> A3\nend\nsubgraph \"Test\"\n  T1 --> T2\nend\nA3 --> T1 --> E[End]\nS --> E";

#[test]
fn subgraphs_nest_and_draw_borders_around_their_members() {
    let (chart, layout) = layout(SUBGRAPHS);
    let titles: Vec<_> = chart
        .clusters
        .iter()
        .map(|c| (c.title.as_str(), c.parent))
        .collect();
    assert_eq!(titles, [("开发", None), ("inner", Some(0)), ("Test", None)]);
    let cluster = |id: &str| chart.nodes.iter().find(|n| n.id == id).unwrap().cluster;
    assert_eq!(
        [cluster("S"), cluster("A1"), cluster("A3"), cluster("T2")],
        [None, Some(0), Some(1), Some(2)]
    );
    let [outer, inner, test] = [0, 1, 2].map(|k| layout.clusters[k].unwrap());
    assert!(outer.x < inner.x && inner.x + inner.w < outer.x + outer.w);
    assert!(outer.y < inner.y && !overlaps(outer, test));
    // `end` closes only the innermost block; a stray one is harmless.
    assert!(parse("flowchart LR\nend\nA --> B").is_ok());
}

#[test]
fn labelled_links_reserve_a_slot_between_ranks() {
    let (_, plain) = layout("flowchart LR\nA --> B");
    let (_, labelled) = layout("flowchart LR\nA -->|a long label| B");
    let gap = |l: &FlowLayout| l.boxes[1].x - (l.boxes[0].x + l.boxes[0].w);
    let (_, label) = labelled.edges[0].label.clone().unwrap();
    assert_eq!(gap(&plain), RANK_GAP);
    assert_eq!(gap(&labelled), RANK_GAP + label.w);
    assert!(label.x > labelled.boxes[0].x + labelled.boxes[0].w);
    assert!(label.x + label.w < labelled.boxes[1].x);
}

#[test]
fn long_links_route_around_intermediate_nodes() {
    let (_, l) = layout("flowchart LR\nA --> B --> C\nA --> C");
    let skip = &l.edges[2];
    assert!(skip.points.len() > 2);
    assert!(skip.points.iter().all(|p| !crosses(*p, *p, l.boxes[1])));
}

#[test]
fn long_labels_wrap_instead_of_clipping() {
    let (chart, l) = layout("flowchart TD\nA[Integration and verification of the vendor build]");
    assert!(l.labels[0].contains('\n'));
    assert!(text_width(&Estimate, &l.labels[0], LABEL_SIZE) + 28.0 <= l.boxes[0].w);
    assert_eq!(chart.nodes[0].label.lines().count(), 1);
    assert!(l.boxes[0].h > 36.0);
}

#[test]
fn fan_out_multiplies_groups_but_stays_within_the_link_cap() {
    let (chart, layout) = layout("flowchart LR\nA & B & C --> D & E");
    assert_eq!(chart.edges.len(), 6);
    assert_eq!(layout.edges.len(), 6);
    let ids: Vec<String> = (0..21).map(|i| format!("a{i}")).collect();
    let targets: Vec<String> = (0..20).map(|i| format!("b{i}")).collect();
    let source = format!(
        "flowchart LR\n{} --> {}",
        ids.join(" & "),
        targets.join(" & ")
    );
    let err = parse(&source).unwrap_err();
    assert_eq!((err.line, err.kind), (2, ErrorKind::TooLarge));
}

#[test]
fn parallel_branches_share_a_rank_and_sit_symmetrically() {
    let (_, layout) = layout("flowchart LR\nA --> S & V\nS & V --> I\nI --> X");
    let [a, s, v, i, x] = [0, 1, 2, 3, 4].map(|k| layout.boxes[k]);
    assert_eq!(s.x, v.x);
    assert!(a.x + a.w < s.x && s.x + s.w < i.x && i.x + i.w < x.x);
    let mid = |b: Box2| b.y + b.h / 2.0;
    assert!((mid(a) - (mid(s) + mid(v)) / 2.0).abs() < 0.5);
    assert!((mid(a) - mid(i)).abs() < 0.5);
    // Links leave the right edge and arrive at the left edge, turning in the gap.
    // A's two ends spread along its right side, the upper one heading up.
    let first = &layout.edges[0];
    assert_eq!(first.points[0].0, a.x + a.w);
    assert!(first.points[0].1 < mid(a) && mid(a) < layout.edges[1].points[0].1);
    assert_eq!(*first.points.last().unwrap(), (s.x, mid(s)));
    assert!(layout.width > 0.0 && layout.height > 0.0);
}

#[test]
fn cycles_and_top_down_layouts_stay_finite() {
    let (_, layout) = layout("graph TD\nA --> B --> C --> A\nC --> C");
    assert!(layout.boxes[0].y < layout.boxes[1].y);
    // The back link C --> A is routed reversed and ends on A's lower edge.
    let back = &layout.edges[2];
    assert!(back.points.len() > 2);
    let a = layout.boxes[0];
    assert_eq!(back.points.last().unwrap().1, a.y + a.h);
}
