/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Layout quality metrics.

use std::collections::BTreeMap;
use std::fs;

use blueprint_render::ValidatedDocument;
use blueprint_render::api::check_json;
use blueprint_render::document::ColorScheme;
use blueprint_render::document::Endpoint;
use blueprint_render::document::Identifier;
use blueprint_render::document::Node;
use blueprint_render::document::RelationshipType;
use blueprint_render::layout::Bounds;
use blueprint_render::scene::Point;
use blueprint_render::scene::Scene;
use blueprint_render::scene::SceneMetrics;
use blueprint_render::scene::SceneNode;
use blueprint_render::scene::SceneRelationship;
use blueprint_render::scene::measure_scene;

use crate::test_dir;

fn id(value: &str) -> Identifier {
    Identifier::new(value).unwrap()
}

/// Nodes of every kind the metric tests place by hand.
fn nodes() -> BTreeMap<Identifier, Node> {
    check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "metrics",
            "title": "Metrics",
            "nodes": {
                "box": {"type": "container", "label": "A container title much wider than its box", "children": []},
                "decision": {"type": "decision", "label": "Authorize method"},
                "service": {"type": "service", "label": "Short"}
            },
            "relationships": {}
        }"#,
    )
    .document
    .unwrap()
    .nodes
}

fn scene_node(node_id: &str, bounds: Bounds) -> SceneNode {
    SceneNode {
        id: id(node_id),
        bounds,
        parent: None,
        node: nodes()[&id(node_id)].clone(),
    }
}

fn relationship(
    relationship_id: &str,
    from: &str,
    to: &str,
    path: &[(f64, f64)],
) -> SceneRelationship {
    SceneRelationship {
        id: id(relationship_id),
        from: Endpoint::new(id(from), None),
        to: Endpoint::new(id(to), None),
        relationship_type: RelationshipType::Call,
        label: None,
        bidirectional: false,
        attributes: vec![],
        path: path.iter().map(|&(x, y)| Point { x, y }).collect(),
        label_position: None,
    }
}

fn labeled(relationship: SceneRelationship, label: &str, x: f64, y: f64) -> SceneRelationship {
    SceneRelationship {
        label: Some(label.to_owned()),
        label_position: Some(Point { x, y }),
        ..relationship
    }
}

fn scene(nodes: Vec<SceneNode>, relationships: Vec<SceneRelationship>) -> Scene {
    Scene {
        title: "Metrics".to_owned(),
        description: None,
        color_scheme: ColorScheme::Light,
        width: 1000.0,
        height: 1000.0,
        nodes: nodes
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect(),
        relationships: relationships
            .into_iter()
            .map(|relationship| (relationship.id.clone(), relationship))
            .collect(),
        notes: vec![],
    }
}

fn bounds(x: f64, y: f64, width: f64, height: f64) -> Bounds {
    Bounds {
        x,
        y,
        width,
        height,
    }
}

const FIXTURES: [&str; 7] = [
    "valid/all-node-types",
    "valid/all-relationships",
    "valid/architecture",
    "valid/light-node-gallery",
    "valid/light-text-stress",
    "valid/nested-containers",
    "valid/recursive-schema",
];

fn fixture_metrics(path: &str) -> SceneMetrics {
    let root = test_dir();
    let input = fs::read_to_string(format!("{root}/fixtures/v2/{path}.blueprint")).unwrap();
    ValidatedDocument::from_json(&input)
        .expect("fixture should validate")
        .metrics()
        .expect("fixture should lay out")
}

#[test]
fn every_fixture_keeps_its_text_inside_the_shapes_drawn_around_it() {
    for path in FIXTURES {
        let metrics = fixture_metrics(path);
        assert_eq!(
            metrics.text_overflows, 0,
            "text overflows its shape in {path}"
        );
    }
}

#[test]
fn every_fixture_keeps_relationship_labels_off_nodes_and_paths() {
    for path in FIXTURES {
        let metrics = fixture_metrics(path);
        assert_eq!(
            metrics.label_node_overlaps, 0,
            "label covers a node in {path}"
        );
        assert_eq!(
            metrics.label_relationship_overlaps, 0,
            "label is crossed by a path in {path}"
        );
    }
}

#[test]
fn every_fixture_keeps_relationships_clear_of_arrowheads() {
    for path in FIXTURES {
        let metrics = fixture_metrics(path);
        assert_eq!(
            metrics.relationship_end_crossings, 0,
            "a relationship runs across another's arrowhead in {path}"
        );
    }
}

#[test]
fn relationships_crossing_another_at_its_arrowhead_are_counted() {
    // The all-relationships scene before end zones: `depends` branches off the
    // shared trunk at `read`'s arrowhead, then drops through `write`'s.
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            relationship(
                "read",
                "api",
                "database",
                &[(358.0, 152.0), (358.0, 128.0), (992.0, 128.0)],
            ),
            relationship(
                "write",
                "worker",
                "database",
                &[(944.0, 195.0), (992.0, 195.0)],
            ),
            relationship(
                "depends",
                "api",
                "event",
                &[
                    (358.0, 152.0),
                    (358.0, 128.0),
                    (978.0, 128.0),
                    (978.0, 272.0),
                    (1002.0, 272.0),
                ],
            ),
            relationship("clear", "a", "b", &[(500.0, 0.0), (500.0, 300.0)]),
        ],
    ));

    assert_eq!(
        metrics.relationship_end_crossings, 2,
        "only `depends` meets an arrowhead; `clear` crosses mid-edge"
    );
}

#[test]
fn perpendicular_paths_cross_unless_they_only_touch_at_an_end() {
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            relationship("horizontal", "a", "b", &[(0.0, 50.0), (100.0, 50.0)]),
            relationship("vertical", "c", "d", &[(50.0, 0.0), (50.0, 100.0)]),
            relationship("touching", "e", "f", &[(0.0, 0.0), (0.0, 50.0)]),
        ],
    ));

    assert_eq!(
        metrics.relationship_crossings, 1,
        "only the vertical path crosses"
    );
}

#[test]
fn parallel_paths_within_two_pixels_overlap() {
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            relationship("base", "a", "b", &[(0.0, 50.0), (100.0, 50.0)]),
            relationship("near", "c", "d", &[(20.0, 52.0), (80.0, 52.0)]),
            relationship("apart", "e", "f", &[(20.0, 60.0), (80.0, 60.0)]),
        ],
    ));

    assert_eq!(
        metrics.relationship_overlaps, 1,
        "only the path 2px away overlaps"
    );
}

#[test]
fn short_interior_segments_count_as_jogs() {
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            relationship(
                "kinked",
                "a",
                "b",
                &[(0.0, 0.0), (50.0, 0.0), (50.0, 8.0), (100.0, 8.0)],
            ),
            relationship(
                "turning",
                "c",
                "d",
                &[(0.0, 100.0), (50.0, 100.0), (50.0, 140.0), (100.0, 140.0)],
            ),
            relationship(
                "collinear",
                "e",
                "f",
                &[(0.0, 200.0), (50.0, 200.0), (50.0, 200.0), (100.0, 200.0)],
            ),
        ],
    ));

    assert_eq!(
        metrics.relationship_bends, 4,
        "the collinear path has no bends"
    );
    assert_eq!(
        metrics.relationship_jogs, 1,
        "only the 8px segment is a jog"
    );
}

#[test]
fn segments_running_along_container_borders_are_counted() {
    let metrics = measure_scene(&scene(
        vec![scene_node("box", bounds(100.0, 100.0, 200.0, 200.0))],
        vec![
            relationship("hugging", "a", "b", &[(120.0, 296.0), (280.0, 296.0)]),
            relationship("entering", "c", "d", &[(200.0, 50.0), (200.0, 150.0)]),
        ],
    ));

    assert_eq!(
        metrics.relationship_border_overlaps, 1,
        "crossing a border is fine"
    );
}

#[test]
fn relationship_ends_closer_than_ten_pixels_are_crowded() {
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            relationship("first", "hub", "a", &[(100.0, 100.0), (100.0, 200.0)]),
            relationship("second", "hub", "b", &[(106.0, 100.0), (106.0, 200.0)]),
            relationship("third", "hub", "c", &[(130.0, 100.0), (130.0, 200.0)]),
        ],
    ));

    assert_eq!(
        metrics.crowded_endpoints, 1,
        "only the ends 6px apart are crowded"
    );
}

#[test]
fn labels_crossed_by_their_own_path_are_counted() {
    let metrics = measure_scene(&scene(
        vec![],
        vec![
            labeled(
                relationship("vertical", "a", "b", &[(100.0, 0.0), (100.0, 200.0)]),
                "Compact args",
                110.0,
                100.0,
            ),
            labeled(
                relationship("horizontal", "c", "d", &[(300.0, 100.0), (500.0, 100.0)]),
                "HTTP",
                400.0,
                90.0,
            ),
        ],
    ));

    assert_eq!(
        metrics.label_relationship_overlaps, 1,
        "only the centered label is struck"
    );
}

#[test]
fn labels_on_nodes_borders_and_each_other_are_counted() {
    let metrics = measure_scene(&scene(
        vec![
            scene_node("box", bounds(0.0, 0.0, 200.0, 200.0)),
            scene_node("service", bounds(300.0, 0.0, 180.0, 96.0)),
        ],
        vec![
            labeled(
                relationship("border", "a", "b", &[(150.0, 400.0), (250.0, 400.0)]),
                "REST",
                200.0,
                100.0,
            ),
            labeled(
                relationship("node", "c", "d", &[(300.0, 400.0), (480.0, 400.0)]),
                "HTTP",
                390.0,
                60.0,
            ),
            labeled(
                relationship("twin", "e", "f", &[(300.0, 500.0), (480.0, 500.0)]),
                "HTTP",
                390.0,
                60.0,
            ),
        ],
    ));

    assert_eq!(metrics.label_border_overlaps, 1);
    assert_eq!(
        metrics.label_node_overlaps, 2,
        "both stacked labels cover the service"
    );
    assert_eq!(metrics.label_label_overlaps, 1);
}

#[test]
fn text_outside_its_shape_overflows() {
    let fits = measure_scene(&scene(
        vec![scene_node("service", bounds(0.0, 0.0, 260.0, 96.0))],
        vec![],
    ));
    let escapes = measure_scene(&scene(
        vec![
            scene_node("decision", bounds(0.0, 0.0, 190.0, 120.0)),
            scene_node("box", bounds(300.0, 0.0, 200.0, 200.0)),
        ],
        vec![],
    ));

    assert_eq!(fits.text_overflows, 0);
    assert_eq!(
        escapes.text_overflows, 2,
        "the diamond label and container title overflow"
    );
}
