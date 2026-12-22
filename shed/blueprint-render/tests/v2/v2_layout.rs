/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use std::fs;

use blueprint_render::ValidatedDocument;
use blueprint_render::api::check_json;
use blueprint_render::diagnostics::DiagnosticCode;
use blueprint_render::document::Identifier;
use blueprint_render::document::LayoutMode;
use blueprint_render::layout::PositionedGraph;
use blueprint_render::layout::layout_document;

use crate::test_dir;

fn parse(input: &str) -> blueprint_render::document::Document {
    let outcome = check_json(input);
    assert!(outcome.ok, "validation failed: {:?}", outcome.diagnostics);
    outcome.document.unwrap()
}

fn parse_fixture(path: &str) -> blueprint_render::document::Document {
    let root = test_dir();
    let input = fs::read_to_string(format!("{root}/fixtures/v2/{path}")).unwrap();
    parse(&input)
}

fn assert_no_overlaps(graph: &PositionedGraph) {
    let nodes: Vec<_> = graph.nodes.values().collect();
    for (index, first) in nodes.iter().enumerate() {
        for second in nodes.iter().skip(index + 1) {
            if first.parent == second.parent {
                assert!(
                    !first.bounds.intersects(&second.bounds),
                    "sibling nodes overlap: {:?} and {:?}",
                    first.bounds,
                    second.bounds,
                );
            }
        }
    }
}

fn assert_finite(graph: &PositionedGraph) {
    assert!(graph.width.is_finite());
    assert!(graph.height.is_finite());
    for node in graph.nodes.values() {
        assert!(node.bounds.x.is_finite());
        assert!(node.bounds.y.is_finite());
        assert!(node.bounds.width.is_finite());
        assert!(node.bounds.height.is_finite());
    }
    for note in &graph.notes {
        assert!(note.bounds.x.is_finite());
        assert!(note.bounds.y.is_finite());
    }
}

fn assert_layout_golden(name: &str) {
    let root = test_dir();
    let input = fs::read_to_string(format!("{root}/fixtures/v2/layout/{name}.blueprint")).unwrap();
    let expected = fs::read_to_string(format!("{root}/golden/v2_layout/{name}.json")).unwrap();
    let graph = ValidatedDocument::from_json(&input)
        .expect("fixture should validate")
        .layout()
        .expect("fixture should lay out");
    let actual = serde_json::to_string_pretty(&graph).expect("layout should serialize");
    assert_eq!(actual, expected, "layout golden mismatch for {name}");
}

#[test]
fn compact_layout_is_deterministic_and_balanced() {
    let document = parse_fixture("layout/compact.blueprint");

    assert_eq!(document.layout.mode, LayoutMode::Compact);
    let first = layout_document(&document).unwrap();
    let second = layout_document(&document).unwrap();
    assert_eq!(first, second);
    assert!(first.width / first.height < 2.0);
    assert!(first.height / first.width < 2.0);
    assert_no_overlaps(&first);
}

#[test]
fn compact_layout_places_high_connectivity_nodes_near_the_center() {
    let document = parse_fixture("layout/compact.blueprint");

    let graph = layout_document(&document).unwrap();
    let hub = graph.nodes.get(&Identifier::new("hub").unwrap()).unwrap();
    let hub_center_x = hub.bounds.x + hub.bounds.width / 2.0;
    let hub_center_y = hub.bounds.y + hub.bounds.height / 2.0;
    assert!((hub_center_x - graph.width / 2.0).abs() < 140.0);
    assert!((hub_center_y - graph.height / 2.0).abs() < 100.0);
    assert_no_overlaps(&graph);
}

#[test]
fn grid_layout_places_every_node_without_overlap() {
    let document = parse_fixture("valid/all-node-types.blueprint");

    let graph = layout_document(&document).unwrap();
    assert_eq!(graph.nodes.len(), 12);
    assert_no_overlaps(&graph);
}

#[test]
fn nested_container_bounds_include_their_children() {
    let document = parse_fixture("layout/nested.blueprint");

    let graph = layout_document(&document).unwrap();
    let platform = graph
        .nodes
        .get(&Identifier::new("platform").unwrap())
        .unwrap();
    let region = graph
        .nodes
        .get(&Identifier::new("region").unwrap())
        .unwrap();
    let api = graph.nodes.get(&Identifier::new("api").unwrap()).unwrap();
    let database = graph
        .nodes
        .get(&Identifier::new("database").unwrap())
        .unwrap();
    assert!(platform.bounds.contains(&region.bounds));
    assert!(region.bounds.contains(&api.bounds));
    assert!(region.bounds.contains(&database.bounds));
    assert_no_overlaps(&graph);
}

#[test]
fn flow_layout_honors_both_supported_directions() {
    let bounds = |graph: &PositionedGraph, id| {
        graph
            .nodes
            .get(&Identifier::new(id).unwrap())
            .unwrap()
            .bounds
    };

    let left_to_right = layout_document(&parse_fixture("layout/flow-lr.blueprint")).unwrap();
    assert!(bounds(&left_to_right, "a").x < bounds(&left_to_right, "b").x);
    assert!(bounds(&left_to_right, "b").x < bounds(&left_to_right, "c").x);

    let top_to_bottom = layout_document(&parse_fixture("layout/flow-tb.blueprint")).unwrap();
    assert!(bounds(&top_to_bottom, "a").y < bounds(&top_to_bottom, "b").y);
    assert!(bounds(&top_to_bottom, "b").y < bounds(&top_to_bottom, "c").y);
}

#[test]
fn architecture_fixture_uses_flow_inside_a_compact_container() {
    let document = parse_fixture("valid/architecture.blueprint");
    let graph = layout_document(&document).unwrap();
    let checkout = graph
        .nodes
        .get(&Identifier::new("checkout").unwrap())
        .unwrap();

    assert_eq!(graph.nodes.len(), 7);
    for child in ["gateway", "api", "jobs", "order-events", "orders"] {
        let child = graph.nodes.get(&Identifier::new(child).unwrap()).unwrap();
        assert!(checkout.bounds.contains(&child.bounds));
    }
    assert_eq!(graph.notes.len(), 1);
    assert_eq!(graph.notes[0].owner.as_str(), "api");
    assert!(checkout.bounds.contains(&graph.notes[0].bounds));
    assert_no_overlaps(&graph);
}

#[test]
fn tree_layout_places_children_below_their_parent() {
    let document = parse_fixture("layout/tree.blueprint");

    let graph = layout_document(&document).unwrap();
    let bounds = |id| {
        graph
            .nodes
            .get(&Identifier::new(id).unwrap())
            .unwrap()
            .bounds
    };
    assert!(bounds("left").y > bounds("root").y);
    assert!(bounds("right").y > bounds("root").y);
    assert!(bounds("leaf").y > bounds("left").y);
    assert_no_overlaps(&graph);
}

#[test]
fn tree_layout_rejects_cycles_and_shared_children() {
    let cycle = parse_fixture("layout/tree-cycle.blueprint");
    let diagnostics = layout_document(&cycle).unwrap_err();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::LayoutCycle)
    );

    let shared = parse_fixture("layout/tree-shared-child.blueprint");
    let diagnostics = layout_document(&shared).unwrap_err();
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == DiagnosticCode::LayoutMultipleParents)
    );
}

#[test]
fn radial_layout_places_connected_and_disconnected_nodes() {
    let document = parse_fixture("layout/radial.blueprint");

    let first = layout_document(&document).unwrap();
    let second = layout_document(&document).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.nodes.len(), 5);
    assert_no_overlaps(&first);
}

#[test]
fn empty_document_has_an_empty_layout() {
    let document = parse_fixture("valid/minimal.blueprint");
    let graph = layout_document(&document).unwrap();
    assert_eq!(graph.width, 0.0);
    assert_eq!(graph.height, 0.0);
    assert!(graph.nodes.is_empty());
}

#[test]
fn spacing_presets_change_the_layout_extent() {
    let make_document = |spacing| {
        parse(&format!(
            r#"{{
                "$schema": "blueprint/v2.0.0",
                "id": "spacing",
                "title": "Spacing",
                "layout": {{"mode": "grid", "spacing": "{spacing}"}},
                "nodes": {{
                    "a": {{"type": "service", "label": "A"}},
                    "b": {{"type": "service", "label": "B"}},
                    "c": {{"type": "service", "label": "C"}},
                    "d": {{"type": "service", "label": "D"}}
                }},
                "relationships": {{}}
            }}"#,
        ))
    };

    let tight = layout_document(&make_document("tight")).unwrap();
    let loose = layout_document(&make_document("loose")).unwrap();
    assert!(loose.width > tight.width);
    assert!(loose.height > tight.height);
}

#[test]
fn layout_goldens_are_stable() {
    for name in [
        "compact",
        "flow-lr",
        "flow-tb",
        "flow-cycle",
        "tree",
        "radial",
        "nested",
        "cross-container",
    ] {
        assert_layout_golden(name);
    }
}

#[test]
fn large_compact_layout_is_finite_balanced_and_deterministic() {
    let nodes = (0..64)
        .map(|index| {
            let id = format!("node-{index:02}");
            let mut node = serde_json::json!({
                "type": "service",
                "label": format!("Service {index:02}"),
            });
            if index % 11 == 0 {
                node["notes"] =
                    serde_json::json!([format!("Operational note for service {index:02}")]);
            }
            (id, node)
        })
        .collect::<serde_json::Map<_, _>>();
    let relationships = (1..64)
        .map(|index| {
            (
                format!("edge-{index:02}"),
                serde_json::json!({
                    "from": format!("node-{:02}", (index - 1) / 2),
                    "to": format!("node-{index:02}"),
                    "type": "call",
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let input = serde_json::json!({
        "$schema": "blueprint/v2.0.0",
        "id": "large-compact",
        "title": "Large Compact",
        "layout": {"mode": "compact"},
        "nodes": nodes,
        "relationships": relationships,
    });
    let document = parse(&serde_json::to_string(&input).unwrap());

    let first = layout_document(&document).unwrap();
    let second = layout_document(&document).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.nodes.len(), 64);
    assert_eq!(first.notes.len(), 6);
    assert_finite(&first);
    assert_no_overlaps(&first);
    assert!(first.width / first.height < 2.0);
    assert!(first.height / first.width < 2.0);
}
