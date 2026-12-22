/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use std::collections::BTreeMap;

use blueprint_render::api::check_json;
use blueprint_render::document::Identifier;
use blueprint_render::layout::Bounds;
use blueprint_render::layout::PositionedGraph;
use blueprint_render::layout::PositionedNode;
use blueprint_render::layout::layout_document;
use blueprint_render::scene::build_scene;
use blueprint_render::scene::measure_scene;

use crate::test_dir;

fn parse_fixture(path: &str) -> blueprint_render::document::Document {
    let root = test_dir();
    let input = std::fs::read_to_string(format!("{root}/fixtures/v2/{path}")).unwrap();
    check_json(&input).document.unwrap()
}

#[test]
fn scene_routes_relationships_notes_and_self_references() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "scene",
            "title": "Scene",
            "layout": {"mode": "flow", "direction": "LR"},
            "nodes": {
                "schema": {
                    "type": "schema",
                    "variant": "record",
                    "label": "Schema",
                    "fields": {"parent": {"dataType": "Id"}},
                    "notes": ["Recursive records are supported"]
                },
                "api": {"type": "service", "label": "API"}
            },
            "relationships": {
                "api-schema": {"from": "api", "to": "schema", "type": "read"},
                "self": {"from": "schema.parent", "to": "schema", "type": "reference"}
            }
        }"#,
    );
    let document = outcome.document.unwrap();
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();

    assert_eq!(scene.nodes.len(), 2);
    assert_eq!(scene.relationships.len(), 2);
    assert_eq!(scene.notes.len(), 1);
    assert_eq!(scene.notes[0].connector.len(), 4);
    assert!(
        scene.relationships[&Identifier::new("api-schema").unwrap()]
            .label_position
            .is_none()
    );
    assert!(
        scene.relationships[&Identifier::new("self").unwrap()]
            .path
            .len()
            >= 5
    );
    assert!(scene.width >= graph.width);
}

#[test]
fn scene_places_labels_on_relationship_segments() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "label",
            "title": "Label",
            "nodes": {
                "source": {"type": "service", "label": "Source"},
                "target": {"type": "service", "label": "Target"}
            },
            "relationships": {
                "call": {"from": "source", "to": "target", "type": "call", "label": "HTTP"}
            }
        }"#,
    );
    let document = outcome.document.unwrap();
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();

    assert!(
        scene.relationships[&Identifier::new("call").unwrap()]
            .label_position
            .is_some()
    );
}

#[test]
fn scene_routes_around_unrelated_nodes() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "obstacle",
            "title": "Obstacle",
            "nodes": {
                "source": {"type": "service", "label": "Source"},
                "blocker": {"type": "service", "label": "Blocker"},
                "target": {"type": "service", "label": "Target"}
            },
            "relationships": {
                "source-target": {"from": "source", "to": "target", "type": "call"}
            }
        }"#,
    );
    let document = outcome.document.unwrap();
    let positioned = |x| PositionedNode {
        bounds: Bounds {
            x,
            y: 0.0,
            width: 180.0,
            height: 80.0,
        },
        parent: None,
    };
    let graph = PositionedGraph {
        width: 620.0,
        height: 80.0,
        nodes: BTreeMap::from([
            (Identifier::new("source").unwrap(), positioned(0.0)),
            (Identifier::new("blocker").unwrap(), positioned(220.0)),
            (Identifier::new("target").unwrap(), positioned(440.0)),
        ]),
        notes: vec![],
    };
    let scene = build_scene(&document, &graph).unwrap();
    let relationship = &scene.relationships[&Identifier::new("source-target").unwrap()];
    let blocker = scene.nodes[&Identifier::new("blocker").unwrap()].bounds;
    assert!(relationship.path.windows(2).all(|segment| {
        let start = segment[0];
        let end = segment[1];
        if start.x == end.x {
            start.x < blocker.x
                || start.x > blocker.x + blocker.width
                || start.y.max(end.y) < blocker.y
                || start.y.min(end.y) > blocker.y + blocker.height
        } else {
            start.y < blocker.y
                || start.y > blocker.y + blocker.height
                || start.x.max(end.x) < blocker.x
                || start.x.min(end.x) > blocker.x + blocker.width
        }
    }));
}

#[test]
fn scene_offsets_multiple_self_references() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "self-loops",
            "title": "Self Loops",
            "nodes": {
                "node": {"type": "service", "label": "Node"}
            },
            "relationships": {
                "first": {"from": "node", "to": "node", "type": "call"},
                "second": {"from": "node", "to": "node", "type": "reference"}
            }
        }"#,
    );
    let document = outcome.document.unwrap();
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();

    assert_ne!(
        scene.relationships[&Identifier::new("first").unwrap()].path,
        scene.relationships[&Identifier::new("second").unwrap()].path,
    );
}

#[test]
fn scene_separates_parallel_relationships() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "parallel",
            "title": "Parallel",
            "nodes": {
                "source": {"type": "service", "label": "Source"},
                "target": {"type": "service", "label": "Target"}
            },
            "relationships": {
                "call": {"from": "source", "to": "target", "type": "call"},
                "depends": {"from": "source", "to": "target", "type": "depends"}
            }
        }"#,
    );
    let document = outcome.document.unwrap();
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();

    assert_ne!(
        scene.relationships[&Identifier::new("call").unwrap()].path,
        scene.relationships[&Identifier::new("depends").unwrap()].path,
    );
}

fn positioned_scene(document: &str, nodes: &[(&str, f64, f64)]) -> blueprint_render::scene::Scene {
    let document = check_json(document).document.unwrap();
    let graph = PositionedGraph {
        width: 800.0,
        height: 800.0,
        nodes: nodes
            .iter()
            .map(|&(id, x, y)| {
                (
                    Identifier::new(id).unwrap(),
                    PositionedNode {
                        bounds: Bounds {
                            x,
                            y,
                            width: 180.0,
                            height: 80.0,
                        },
                        parent: None,
                    },
                )
            })
            .collect(),
        notes: vec![],
    };
    build_scene(&document, &graph).unwrap()
}

fn services(ids: &[&str], relationships: &[(&str, &str, &str)]) -> String {
    let nodes = ids
        .iter()
        .map(|id| {
            (
                id.to_string(),
                serde_json::json!({"type": "service", "label": id}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let relationships = relationships
        .iter()
        .map(|(id, from, to)| {
            (
                id.to_string(),
                serde_json::json!({"from": from, "to": to, "type": "call"}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    serde_json::json!({
        "$schema": "blueprint/v2.0.0",
        "id": "routing",
        "title": "Routing",
        "nodes": nodes,
        "relationships": relationships,
    })
    .to_string()
}

fn path(scene: &blueprint_render::scene::Scene, id: &str) -> Vec<blueprint_render::scene::Point> {
    scene.relationships[&Identifier::new(id).unwrap()]
        .path
        .clone()
}

#[test]
fn scene_draws_overlapping_sides_as_one_straight_line() {
    let scene = positioned_scene(
        &services(&["source", "target"], &[("link", "source", "target")]),
        &[("source", 0.0, 0.0), ("target", 300.0, 30.0)],
    );

    assert_eq!(
        path(&scene, "link").len(),
        2,
        "rows overlap, so no bend is needed"
    );
}

#[test]
fn scene_connects_diagonal_nodes_with_a_single_bend() {
    let scene = positioned_scene(
        &services(&["source", "target"], &[("link", "source", "target")]),
        &[("source", 0.0, 0.0), ("target", 400.0, 300.0)],
    );

    assert_eq!(
        path(&scene, "link").len(),
        3,
        "one right-angle turn reaches the target"
    );
}

#[test]
fn scene_bundles_relationships_into_a_shared_target_port() {
    let scene = positioned_scene(
        &services(
            &["first", "second", "target"],
            &[
                ("first-target", "first", "target"),
                ("second-target", "second", "target"),
            ],
        ),
        &[
            ("first", 0.0, 0.0),
            ("second", 0.0, 300.0),
            ("target", 400.0, 150.0),
        ],
    );
    let first = path(&scene, "first-target");
    let second = path(&scene, "second-target");

    assert_eq!(
        first.last(),
        second.last(),
        "fan-in arrives at one arrowhead"
    );
    assert_eq!(
        first[first.len() - 2],
        second[second.len() - 2],
        "and shares its final approach"
    );
}

#[test]
fn scene_bundles_relationships_out_of_a_shared_source_port() {
    let scene = positioned_scene(
        &services(
            &["source", "upper", "lower"],
            &[
                ("to-upper", "source", "upper"),
                ("to-lower", "source", "lower"),
            ],
        ),
        &[
            ("source", 0.0, 0.0),
            ("upper", 240.0, 300.0),
            ("lower", 240.0, 500.0),
        ],
    );
    let upper = path(&scene, "to-upper");
    let lower = path(&scene, "to-lower");

    assert_eq!(
        upper[0], lower[0],
        "fan-out heading the same way leaves from one port"
    );
    assert_eq!(upper[1].x, lower[1].x, "and runs down one shared trunk");
}

#[test]
fn scene_balances_a_fan_out_that_splits_both_ways() {
    // The source sits off-center above the gap between two boxes, so the
    // shared trunk would naturally drop from its middle and split unevenly.
    let scene = positioned_scene(
        &services(
            &["source", "left", "right"],
            &[
                ("to-left", "source", "left"),
                ("to-right", "source", "right"),
            ],
        ),
        &[
            ("source", 200.0, 0.0),
            ("left", 0.0, 200.0),
            ("right", 420.0, 200.0),
        ],
    );
    let left = path(&scene, "to-left");
    let right = path(&scene, "to-right");
    let arm = |path: &[blueprint_render::scene::Point]| {
        (path[2].x - path[1].x).abs() + (path[2].y - path[1].y).abs()
    };

    assert_eq!(left.len(), 3, "{left:?}");
    assert_eq!(right.len(), 3, "{right:?}");
    assert_eq!(left[..2], right[..2], "both leave down one trunk");
    assert!(
        (arm(&left) - arm(&right)).abs() < 0.5,
        "the trunk splits midway between the two ends: {left:?} {right:?}"
    );
}

#[test]
fn scene_keeps_differently_styled_edges_on_separate_lines() {
    let mut document: serde_json::Value = serde_json::from_str(&services(
        &["first", "second", "target"],
        &[
            ("first-target", "first", "target"),
            ("second-target", "second", "target"),
        ],
    ))
    .unwrap();
    document["relationships"]["second-target"]["type"] = serde_json::json!("depends");
    let scene = positioned_scene(
        &document.to_string(),
        &[
            ("first", 0.0, 0.0),
            ("second", 0.0, 300.0),
            ("target", 400.0, 150.0),
        ],
    );
    let first = path(&scene, "first-target");
    let second = path(&scene, "second-target");

    assert_ne!(
        first.last(),
        second.last(),
        "a solid and a dashed edge sharing an arrowhead would draw a line that belongs to neither: {first:?} {second:?}"
    );
}

#[test]
fn scene_brings_alike_edges_into_one_arrowhead() {
    // Read and write are different relationships drawn the same way. The
    // worker could reach the store in a straight line, so meeting the API's
    // arrowhead costs it an extra turn.
    let mut document: serde_json::Value = serde_json::from_str(&services(
        &["api", "worker", "store"],
        &[("read", "api", "store"), ("write", "worker", "store")],
    ))
    .unwrap();
    document["relationships"]["read"]["type"] = serde_json::json!("read");
    document["relationships"]["write"]["type"] = serde_json::json!("write");
    let scene = positioned_scene(
        &document.to_string(),
        &[
            ("api", 0.0, 100.0),
            ("worker", 240.0, 100.0),
            ("store", 480.0, 60.0),
        ],
    );
    let read = path(&scene, "read");
    let write = path(&scene, "write");

    assert_eq!(
        read.last(),
        write.last(),
        "two identical arrowheads on one node read as noise: {read:?} {write:?}"
    );
}

#[test]
fn scene_draws_edges_apart_when_they_would_share_only_a_short_stretch() {
    // Sharing a line would mean one short drop below the source splitting into
    // two long arms, which reads worse than two separate turns.
    let scene = positioned_scene(
        &services(
            &["source", "left", "right"],
            &[
                ("to-left", "source", "left"),
                ("to-right", "source", "right"),
            ],
        ),
        &[
            ("source", 300.0, 0.0),
            ("left", 0.0, 120.0),
            ("right", 600.0, 120.0),
        ],
    );
    let left = path(&scene, "to-left");
    let right = path(&scene, "to-right");

    assert_ne!(left[0], right[0], "{left:?} {right:?}");
}

#[test]
fn scene_draws_labeled_edges_apart_when_a_shared_line_leaves_no_room() {
    let mut document: serde_json::Value = serde_json::from_str(&services(
        &["source", "upper", "lower"],
        &[
            ("to-upper", "source", "upper"),
            ("to-lower", "source", "lower"),
        ],
    ))
    .unwrap();
    for id in ["to-upper", "to-lower"] {
        document["relationships"][id]["label"] =
            serde_json::json!("a fairly long relationship label");
    }
    // The same layout bundles these edges when they carry no labels.
    let scene = positioned_scene(
        &document.to_string(),
        &[
            ("source", 0.0, 0.0),
            ("upper", 240.0, 300.0),
            ("lower", 240.0, 500.0),
        ],
    );
    let upper = path(&scene, "to-upper");
    let lower = path(&scene, "to-lower");

    assert_ne!(
        upper[0], lower[0],
        "each label needs a stretch of its own edge: {upper:?} {lower:?}"
    );
}

#[test]
fn scene_draws_edges_apart_rather_than_share_a_line_into_corners() {
    // A shared line would split into the two hexagons' side tips; apart, each
    // edge drops onto a flat top.
    let scene = positioned_scene(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "corners",
            "title": "Corners",
            "nodes": {
                "source": {"type": "artifact", "label": "Source"},
                "left": {"type": "operation", "label": "Left"},
                "right": {"type": "operation", "label": "Right"}
            },
            "relationships": {
                "to-left": {"from": "source", "to": "left", "type": "call"},
                "to-right": {"from": "source", "to": "right", "type": "call"}
            }
        }"#,
        &[
            ("source", 140.0, 0.0),
            ("left", 0.0, 128.0),
            ("right", 300.0, 128.0),
        ],
    );
    let left = path(&scene, "to-left");
    let right = path(&scene, "to-right");

    assert_eq!(left.last().unwrap().y, 128.0, "{left:?}");
    assert_eq!(right.last().unwrap().y, 128.0, "{right:?}");
}

#[test]
fn scene_keeps_two_way_relationships_out_of_fan_out_bundles() {
    let mut document: serde_json::Value = serde_json::from_str(&services(
        &["source", "upper", "lower"],
        &[
            ("to-upper", "source", "upper"),
            ("to-lower", "source", "lower"),
        ],
    ))
    .unwrap();
    document["relationships"]["to-upper"]["bidirectional"] = serde_json::json!(true);
    let scene = positioned_scene(
        &document.to_string(),
        &[
            ("source", 0.0, 0.0),
            ("upper", 400.0, 250.0),
            ("lower", 400.0, 450.0),
        ],
    );

    assert_ne!(
        path(&scene, "to-upper")[0],
        path(&scene, "to-lower")[0],
        "the two-way arrowhead at the source would make the fan-out read as pointing back"
    );
}

#[test]
fn scene_never_shares_a_port_between_arriving_and_leaving_relationships() {
    let scene = positioned_scene(
        &services(
            &["client", "hub", "store"],
            &[("request", "client", "hub"), ("lookup", "hub", "store")],
        ),
        &[
            ("client", 0.0, 0.0),
            ("hub", 300.0, 0.0),
            ("store", 300.0, 200.0),
        ],
    );
    let arriving = *path(&scene, "request").last().unwrap();
    let leaving = path(&scene, "lookup")[0];

    assert_ne!(arriving, leaving, "a shared port would point both ways");
}

#[test]
fn scene_attaches_relationships_to_decision_corners() {
    let scene = positioned_scene(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "corners",
            "title": "Corners",
            "nodes": {
                "decision": {"type": "decision", "label": "Decide"},
                "service": {"type": "service", "label": "Service"}
            },
            "relationships": {
                "link": {"from": "decision", "to": "service", "type": "call"}
            }
        }"#,
        &[("decision", 0.0, 0.0), ("service", 60.0, 300.0)],
    );
    let start = path(&scene, "link")[0];

    assert_eq!(
        start.x, 90.0,
        "edges leave a diamond from its bottom corner"
    );
    assert_eq!(start.y, 80.0);
}

#[test]
fn scene_never_attaches_relationships_to_hexagon_chamfers() {
    // The two nodes only overlap above the hexagon's top-left chamfer, so a
    // straight drop would meet a slanted edge.
    let scene = positioned_scene(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "chamfer",
            "title": "Chamfer",
            "nodes": {
                "source": {"type": "service", "label": "Source"},
                "operation": {"type": "operation", "label": "Operation"}
            },
            "relationships": {
                "link": {"from": "source", "to": "operation", "type": "call"}
            }
        }"#,
        &[("source", 0.0, 0.0), ("operation", 140.0, 300.0)],
    );
    let end = *path(&scene, "link").last().unwrap();
    let on_flat_top = end.y == 300.0 && (164.0..=296.0).contains(&end.x);
    let on_flat_bottom = end.y == 380.0 && (164.0..=296.0).contains(&end.x);
    let on_tip = end.y == 340.0 && (end.x == 140.0 || end.x == 320.0);

    assert!(
        on_flat_top || on_flat_bottom || on_tip,
        "the edge must meet a flat face or a tip, not a chamfer: {end:?}"
    );
}

#[test]
fn scene_attaches_relationships_to_tapered_node_outlines() {
    let document = parse_fixture("valid/architecture.blueprint");
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();
    let gateway = scene.nodes[&Identifier::new("gateway").unwrap()].bounds;
    let attachment = scene.relationships[&Identifier::new("gateway-api").unwrap()].path[0];
    let offset = (attachment.y - (gateway.y + gateway.height / 2.0)).abs();
    let expected_x = gateway.x + gateway.width - 24.0 * offset / (gateway.height / 2.0);

    assert!(attachment.x <= gateway.x + gateway.width);
    assert!((attachment.x - expected_x).abs() < 0.001);
}

#[test]
fn relationship_ids_do_not_control_parallel_lane_assignment() {
    let make_scene = |call_id: &str, depends_id: &str| {
        let input = serde_json::json!({
            "$schema": "blueprint/v2.0.0",
            "id": "parallel-id-independence",
            "title": "Parallel ID Independence",
            "layout": {"mode": "grid"},
            "nodes": {
                "source": {"type": "service", "label": "Source"},
                "target": {"type": "service", "label": "Target"}
            },
            "relationships": {
                (call_id): {"from": "source", "to": "target", "type": "call"},
                (depends_id): {"from": "source", "to": "target", "type": "depends"}
            }
        });
        let outcome = check_json(&serde_json::to_string(&input).unwrap());
        let document = outcome.document.unwrap();
        let graph = layout_document(&document).unwrap();
        build_scene(&document, &graph).unwrap()
    };
    let first = make_scene("z-call", "a-depends");
    let second = make_scene("a-call", "z-depends");

    assert_eq!(
        first.relationships[&Identifier::new("z-call").unwrap()].path,
        second.relationships[&Identifier::new("a-call").unwrap()].path,
    );
    assert_eq!(
        first.relationships[&Identifier::new("a-depends").unwrap()].path,
        second.relationships[&Identifier::new("z-depends").unwrap()].path,
    );
}

#[test]
fn scene_routes_cross_container_relationships() {
    let document = parse_fixture("layout/cross-container.blueprint");
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();
    let frontend = scene.nodes[&Identifier::new("frontend").unwrap()].bounds;
    let backend = scene.nodes[&Identifier::new("backend").unwrap()].bounds;
    let web = scene.nodes[&Identifier::new("web").unwrap()].bounds;
    let api = scene.nodes[&Identifier::new("api").unwrap()].bounds;
    let relationship = &scene.relationships[&Identifier::new("web-api").unwrap()];
    let metrics = measure_scene(&scene);
    let backend_title = Bounds {
        x: backend.x + 8.0,
        y: backend.y + 4.0,
        width: 88.0,
        height: 32.0,
    };

    assert!(frontend.contains(&web));
    assert!(backend.contains(&api));
    assert_eq!(
        relationship.path.len(),
        3,
        "one turn crosses both container borders and clears the backend title"
    );
    assert_eq!(metrics.sibling_node_overlaps, 0);
    assert_eq!(metrics.relationship_node_intersections, 0);
    assert_eq!(metrics.relationship_note_intersections, 0);
    assert_eq!(metrics.container_header_intersections, 0);
    assert!(metrics.total_relationship_length > 0.0);
    assert!(relationship.path.windows(2).all(|segment| {
        let start = segment[0];
        let end = segment[1];
        if start.x == end.x {
            start.x < backend_title.x
                || start.x > backend_title.x + backend_title.width
                || start.y.max(end.y) < backend_title.y
                || start.y.min(end.y) > backend_title.y + backend_title.height
        } else {
            start.y < backend_title.y
                || start.y > backend_title.y + backend_title.height
                || start.x.max(end.x) < backend_title.x
                || start.x.min(end.x) > backend_title.x + backend_title.width
        }
    }));
    assert!(path_leaves_node_outward(web, &relationship.path));
    assert!(path_enters_node_inward(api, &relationship.path));
}

fn path_leaves_node_outward(bounds: Bounds, path: &[blueprint_render::scene::Point]) -> bool {
    let [boundary, outside, ..] = path else {
        return false;
    };
    (boundary.x == bounds.x && outside.x <= boundary.x)
        || (boundary.x == bounds.x + bounds.width && outside.x >= boundary.x)
        || (boundary.y == bounds.y && outside.y <= boundary.y)
        || (boundary.y == bounds.y + bounds.height && outside.y >= boundary.y)
}

fn path_enters_node_inward(bounds: Bounds, path: &[blueprint_render::scene::Point]) -> bool {
    let [.., outside, boundary] = path else {
        return false;
    };
    (boundary.x == bounds.x && outside.x <= boundary.x)
        || (boundary.x == bounds.x + bounds.width && outside.x >= boundary.x)
        || (boundary.y == bounds.y && outside.y <= boundary.y)
        || (boundary.y == bounds.y + bounds.height && outside.y >= boundary.y)
}

#[test]
fn successful_layout_fixtures_have_clear_scene_geometry() {
    for path in [
        "valid/architecture.blueprint",
        "layout/compact.blueprint",
        "layout/flow-lr.blueprint",
        "layout/flow-tb.blueprint",
        "layout/flow-cycle.blueprint",
        "layout/tree.blueprint",
        "layout/radial.blueprint",
        "layout/nested.blueprint",
        "layout/cross-container.blueprint",
    ] {
        let document = parse_fixture(path);
        let graph = layout_document(&document).unwrap();
        let scene = build_scene(&document, &graph).unwrap();
        let metrics = measure_scene(&scene);
        assert_eq!(metrics.node_count, scene.nodes.len());
        assert_eq!(metrics.relationship_count, scene.relationships.len());
        assert_eq!(metrics.note_count, scene.notes.len());
        assert_eq!(metrics.sibling_node_overlaps, 0, "node overlap in {path}");
        assert_eq!(
            metrics.relationship_node_intersections, 0,
            "edge intersects node in {path}",
        );
        assert_eq!(
            metrics.relationship_note_intersections, 0,
            "edge intersects note in {path}",
        );
        assert_eq!(
            metrics.container_header_intersections, 0,
            "edge intersects container title in {path}",
        );
        assert!(metrics.total_relationship_length.is_finite());
        assert!(metrics.canvas_aspect_ratio.is_finite());
        for relationship in scene.relationships.values() {
            assert!(
                !path_backtracks(&relationship.path),
                "route backtracks for {} in {path}",
                relationship.id,
            );
        }
        for relationship in scene
            .relationships
            .values()
            .filter(|relationship| relationship.from.node != relationship.to.node)
        {
            let first = relationship.path[0];
            let second = relationship.path[1];
            let penultimate = relationship.path[relationship.path.len() - 2];
            let last = relationship.path[relationship.path.len() - 1];
            assert!(
                manhattan_distance(first, second) >= 24.0,
                "short source stub for {} in {path}",
                relationship.id,
            );
            assert!(
                manhattan_distance(penultimate, last) >= 24.0,
                "short target stub for {} in {path}",
                relationship.id,
            );
        }
    }
}

fn manhattan_distance(
    first: blueprint_render::scene::Point,
    second: blueprint_render::scene::Point,
) -> f64 {
    (second.x - first.x).abs() + (second.y - first.y).abs()
}

fn path_backtracks(path: &[blueprint_render::scene::Point]) -> bool {
    path.windows(3).any(|points| {
        let first_x = points[1].x - points[0].x;
        let first_y = points[1].y - points[0].y;
        let second_x = points[2].x - points[1].x;
        let second_y = points[2].y - points[1].y;
        (first_x == 0.0 && second_x == 0.0 && first_y * second_y < 0.0)
            || (first_y == 0.0 && second_y == 0.0 && first_x * second_x < 0.0)
    })
}

#[test]
fn large_scene_routes_without_geometry_failures() {
    let nodes = (0..128)
        .map(|index| {
            let id = format!("node-{index:03}");
            let mut node = serde_json::json!({
                "type": "service",
                "label": format!("Service {index:03}"),
            });
            if index % 17 == 0 {
                node["notes"] =
                    serde_json::json!([format!("Operational note for service {index:03}")]);
            }
            (id, node)
        })
        .collect::<serde_json::Map<_, _>>();
    let mut relationships = (1..128)
        .map(|index| {
            (
                format!("tree-{index:03}"),
                serde_json::json!({
                    "from": format!("node-{:03}", (index - 1) / 2),
                    "to": format!("node-{index:03}"),
                    "type": "call",
                }),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    for index in (16..128).step_by(16) {
        relationships.insert(
            format!("cross-{index:03}"),
            serde_json::json!({
                "from": format!("node-{index:03}"),
                "to": format!("node-{:03}", (index + 37) % 128),
                "type": "depends",
            }),
        );
    }
    let input = serde_json::json!({
        "$schema": "blueprint/v2.0.0",
        "id": "large-scene",
        "title": "Large Scene",
        "layout": {"mode": "compact"},
        "nodes": nodes,
        "relationships": relationships,
    });
    let outcome = check_json(&serde_json::to_string(&input).unwrap());
    let document = outcome.document.unwrap();
    let graph = layout_document(&document).unwrap();
    let scene = build_scene(&document, &graph).unwrap();
    let metrics = measure_scene(&scene);

    assert_eq!(metrics.node_count, 128);
    assert_eq!(metrics.note_count, 8);
    assert_eq!(metrics.sibling_node_overlaps, 0);
    assert_eq!(metrics.relationship_node_intersections, 0);
    assert_eq!(metrics.relationship_note_intersections, 0);
    assert!(metrics.total_relationship_length.is_finite());
    assert!(metrics.canvas_aspect_ratio.is_finite());
}

#[test]
fn generated_graphs_are_deterministic_across_all_layout_modes() {
    for layout in [
        serde_json::json!({"mode": "compact", "spacing": "normal"}),
        serde_json::json!({"mode": "grid", "spacing": "normal"}),
        serde_json::json!({"mode": "radial", "root": "node-00", "spacing": "normal"}),
        serde_json::json!({"mode": "tree", "root": "node-00", "spacing": "normal"}),
        serde_json::json!({"mode": "flow", "direction": "LR", "spacing": "normal"}),
        serde_json::json!({"mode": "flow", "direction": "TB", "spacing": "normal"}),
    ] {
        let case = layout.to_string();
        let first = generated_tree_document(layout.clone(), false);
        let second = generated_tree_document(layout, true);
        assert_eq!(first, second);

        let first_graph = layout_document(&first).unwrap();
        let second_graph = layout_document(&second).unwrap();
        assert_eq!(first_graph, second_graph);

        let first_scene = build_scene(&first, &first_graph).unwrap();
        let second_scene = build_scene(&second, &second_graph).unwrap();
        assert_eq!(first_scene, second_scene);
        let metrics = measure_scene(&first_scene);
        assert_eq!(metrics.node_count, 31);
        assert_eq!(metrics.relationship_count, 30);
        assert_eq!(metrics.sibling_node_overlaps, 0);
        assert_eq!(
            metrics.relationship_node_intersections, 0,
            "relationship intersects a node in {case}",
        );
        assert_eq!(metrics.relationship_note_intersections, 0);
        assert!(metrics.total_relationship_length.is_finite());
        assert!(metrics.canvas_aspect_ratio.is_finite());
    }
}

fn generated_tree_document(
    layout: serde_json::Value,
    reverse_nodes: bool,
) -> blueprint_render::document::Document {
    let mut indexes: Vec<usize> = (0..31).collect();
    if reverse_nodes {
        indexes.reverse();
    }
    let nodes = indexes
        .into_iter()
        .map(|index| {
            let id = format!("node-{index:02}");
            let mut node = serde_json::json!({
                "type": "service",
                "label": format!("Generated Service {index:02}"),
            });
            if index % 7 == 0 {
                node["notes"] = serde_json::json!([format!("Note {index:02}")]);
            }
            (id, node)
        })
        .collect::<serde_json::Map<_, _>>();
    let relationships = (1..31)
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
        "id": "generated-layout",
        "title": "Generated Layout",
        "layout": layout,
        "nodes": nodes,
        "relationships": relationships,
    });
    check_json(&serde_json::to_string(&input).unwrap())
        .document
        .unwrap()
}
