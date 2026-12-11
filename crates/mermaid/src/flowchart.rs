//! Flowcharts: a parser for Mermaid's `flowchart` / `graph` statements and a layered
//! (Sugiyama-style) layout. The layout ideas follow Pele (MIT): virtual vertices so
//! long links and link labels own a slot in the rank structure. No code is shared.

use super::{
    Box2, Diagnostic, Diagram, ErrorKind, MAX_EDGES, MAX_LABEL_CHARS, MAX_NODES, Severity, Source,
    TextMeasure, decode_entities, diagnostic, error, statements, text_width, unquote, wrap,
};
use std::collections::HashMap;

mod layout;
mod parse;
#[cfg(test)]
mod tests;

pub use layout::{CLUSTER_TITLE, EDGE_LABEL_SIZE, FlowLayout, LABEL_SIZE, layout_flowchart};
pub(super) use parse::parse;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    LeftRight,
    RightLeft,
    TopBottom,
    BottomTop,
}

impl Direction {
    pub fn horizontal(self) -> bool {
        matches!(self, Direction::LeftRight | Direction::RightLeft)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Rect,
    Round,
    Stadium,
    Circle,
    Diamond,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stroke {
    Solid,
    Dotted,
    Thick,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub id: String,
    pub label: String,
    pub shape: Shape,
    /// Innermost `subgraph` the node was first mentioned in.
    pub cluster: Option<usize>,
}

/// A `subgraph … end` block; parents come before their children.
#[derive(Clone, Debug, PartialEq)]
pub struct Cluster {
    pub title: String,
    pub parent: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edge {
    pub from: usize,
    pub to: usize,
    pub label: Option<String>,
    pub stroke: Stroke,
    pub arrow: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flowchart {
    pub title: Option<String>,
    pub direction: Direction,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub clusters: Vec<Cluster>,
}
