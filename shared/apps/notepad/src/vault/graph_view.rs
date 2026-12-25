use super::Graph;
use std::collections::HashMap;
use std::f64::consts::PI;

pub const DEFAULT_NODE_RADIUS: f64 = 22.0;
const EDGE_PADDING: f64 = 40.0;

#[derive(Debug, Clone, PartialEq)]
pub struct PositionedNode {
    pub rel_path: String,
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionedEdge {
    pub from: usize,
    pub to: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphLayout {
    pub width: f64,
    pub height: f64,
    pub nodes: Vec<PositionedNode>,
    pub edges: Vec<PositionedEdge>,
}

impl GraphLayout {
    pub fn hit_test(&self, x: f64, y: f64) -> Option<usize> {
        self.nodes
            .iter()
            .enumerate()
            .rev()
            .find(|(_, node)| {
                let dx = x - node.x;
                let dy = y - node.y;
                dx * dx + dy * dy <= node.radius * node.radius
            })
            .map(|(index, _)| index)
    }
}

pub fn layout_graph(graph: &Graph, width: f64, height: f64) -> GraphLayout {
    let width = width.max(1.0);
    let height = height.max(1.0);
    let count = graph.nodes.len();
    let center_x = width / 2.0;
    let center_y = height / 2.0;
    let ring_radius = (width.min(height) / 2.0 - EDGE_PADDING - DEFAULT_NODE_RADIUS).max(0.0);
    let desired_radius = if count <= 1 {
        DEFAULT_NODE_RADIUS
    } else {
        (PI * ring_radius / count as f64).clamp(4.0, DEFAULT_NODE_RADIUS)
    };
    let node_radius = desired_radius.min(width.min(height) / 2.0);
    let nodes = graph
        .nodes
        .iter()
        .enumerate()
        .map(|(index, node)| {
            let angle = if count <= 1 {
                0.0
            } else {
                -PI / 2.0 + 2.0 * PI * index as f64 / count as f64
            };
            let (x, y) = if count <= 1 {
                (center_x, center_y)
            } else {
                (
                    center_x + ring_radius * angle.cos(),
                    center_y + ring_radius * angle.sin(),
                )
            };
            PositionedNode {
                rel_path: node.rel_path.clone(),
                title: node.title.clone(),
                x,
                y,
                radius: node_radius,
            }
        })
        .collect::<Vec<_>>();
    let indices = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.rel_path.as_str(), index))
        .collect::<HashMap<_, _>>();
    let edges = graph
        .links
        .iter()
        .filter_map(|link| {
            Some(PositionedEdge {
                from: *indices.get(link.from.as_str())?,
                to: *indices.get(link.to.as_str())?,
            })
        })
        .collect();
    GraphLayout {
        width,
        height,
        nodes,
        edges,
    }
}
