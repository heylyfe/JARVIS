mod common;

use common::abs;
use notepad::editor::{App, Config};
use notepad::fake::FakeFs;
use notepad::vault::graph_view::{layout_graph, DEFAULT_NODE_RADIUS};
use notepad::vault::{Graph, GraphLink, GraphNode};
use std::sync::Arc;

fn graph(count: usize) -> Graph {
    let nodes = (0..count)
        .map(|index| GraphNode {
            rel_path: format!("Note{index}.md"),
            title: format!("Note {index}"),
            tags: Vec::new(),
        })
        .collect::<Vec<_>>();
    let links = (0..count.saturating_sub(1))
        .map(|index| GraphLink {
            from: format!("Note{index}.md"),
            to: format!("Note{}.md", index + 1),
        })
        .collect();
    Graph { nodes, links }
}

#[test]
fn layout_is_deterministic_and_stays_inside_the_window() {
    let graph = graph(6);
    let first = layout_graph(&graph, 800.0, 600.0);
    let second = layout_graph(&graph, 800.0, 600.0);
    assert_eq!(first, second);
    assert_eq!(first.nodes.len(), 6);
    assert_eq!(first.edges.len(), 5);
    for node in &first.nodes {
        assert!(node.x - node.radius >= 0.0);
        assert!(node.y - node.radius >= 0.0);
        assert!(node.x + node.radius <= first.width);
        assert!(node.y + node.radius <= first.height);
        assert!(node.x.is_finite() && node.y.is_finite());
    }
    for edge in &first.edges {
        assert!(edge.from < first.nodes.len());
        assert!(edge.to < first.nodes.len());
        assert_ne!(edge.from, edge.to);
    }
}

#[test]
fn layout_nodes_do_not_overlap_at_the_default_size() {
    let layout = layout_graph(&graph(6), 800.0, 600.0);
    for (index, node) in layout.nodes.iter().enumerate() {
        assert_eq!(node.radius, DEFAULT_NODE_RADIUS);
        for other in layout.nodes.iter().skip(index + 1) {
            let distance = ((node.x - other.x).powi(2) + (node.y - other.y).powi(2)).sqrt();
            assert!(distance > node.radius + other.radius);
        }
    }
}

#[test]
fn hit_test_opens_the_node_under_the_pointer() {
    let layout = layout_graph(&graph(4), 800.0, 600.0);
    for (index, node) in layout.nodes.iter().enumerate() {
        assert_eq!(layout.hit_test(node.x, node.y), Some(index));
    }
    assert_eq!(layout.hit_test(-100.0, -100.0), None);
    assert_eq!(layout.hit_test(799.0, 599.0), None);
}

#[test]
fn empty_and_single_node_layouts_are_well_defined() {
    let empty = layout_graph(&graph(0), 800.0, 600.0);
    assert!(empty.nodes.is_empty());
    assert!(empty.edges.is_empty());
    assert_eq!(empty.hit_test(400.0, 300.0), None);

    let single = layout_graph(&graph(1), 800.0, 600.0);
    assert_eq!(single.nodes.len(), 1);
    assert_eq!((single.nodes[0].x, single.nodes[0].y), (400.0, 300.0));
    assert_eq!(single.hit_test(400.0, 300.0), Some(0));

    let tiny = layout_graph(&graph(6), 1.0, 1.0);
    for node in &tiny.nodes {
        assert!(node.x - node.radius >= 0.0);
        assert!(node.y - node.radius >= 0.0);
        assert!(node.x + node.radius <= tiny.width);
        assert!(node.y + node.radius <= tiny.height);
    }
}

#[test]
fn edges_use_the_existing_graph_model_without_duplicate_layout_state() {
    let mut graph = graph(3);
    graph.links.push(GraphLink {
        from: "missing.md".to_string(),
        to: "Note0.md".to_string(),
    });
    let layout = layout_graph(&graph, 640.0, 480.0);
    assert_eq!(layout.edges.len(), 2);
    assert_eq!(layout.nodes[0].rel_path, "Note0.md");
    assert_eq!(layout.nodes[0].title, "Note 0");
}

#[test]
fn hit_tested_note_opens_through_the_app_and_paths_stay_in_the_vault() {
    let fs = Arc::new(FakeFs::new());
    let root = &abs("/vault");
    fs.put_file_direct(&root.join("A.md"), b"# A\n\n[[B]]");
    fs.put_file_direct(&root.join("B.md"), b"# B");
    fs.put_file_direct(abs("/outside.md").as_path(), b"outside");
    let mut app = App::new(fs, Config::for_data_dir(abs("/data")));
    app.open_vault(root).unwrap();
    let graph = app.vault.as_ref().unwrap().graph();
    let layout = layout_graph(&graph, 800.0, 600.0);
    let index = layout
        .nodes
        .iter()
        .position(|node| node.rel_path == "B.md")
        .unwrap();
    let node = &layout.nodes[index];
    let hit = layout.hit_test(node.x, node.y).unwrap();
    let rel_path = layout.nodes[hit].rel_path.clone();
    let id = app.open_vault_note(&rel_path).unwrap();
    assert_eq!(
        app.tab(id).unwrap().path.as_deref(),
        Some(abs("/vault/B.md").as_path())
    );
    assert!(app.open_vault_note("../outside.md").is_err());
}
