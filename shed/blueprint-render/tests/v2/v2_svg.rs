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
use blueprint_render::document::ColorScheme;
use blueprint_render::document::Identifier;
use blueprint_render::svg::SvgOptions;
use blueprint_render::svg::render_svg;

use crate::test_dir;

fn render(input: &str) -> String {
    ValidatedDocument::from_json(input)
        .expect("document should validate")
        .render_svg(&SvgOptions::default())
        .expect("document should render")
}

fn render_fixture(path: &str, scheme: ColorScheme) -> String {
    let root = test_dir();
    let input = fs::read_to_string(format!("{root}/fixtures/v2/valid/{path}.blueprint")).unwrap();
    ValidatedDocument::from_json(&input)
        .expect("fixture should validate")
        .render_svg(&SvgOptions {
            color_scheme_override: Some(scheme),
            ..Default::default()
        })
        .expect("fixture should render")
}

fn assert_render_golden(fixture: &str, scheme: ColorScheme, golden: &str) {
    let root = test_dir();
    let expected = fs::read_to_string(format!("{root}/golden/v2_render/{golden}.svg")).unwrap();
    assert_eq!(render_fixture(fixture, scheme), expected);
}

#[test]
fn svg_contains_accessible_semantic_elements() {
    let svg = render(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "svg",
            "title": "SVG Diagram",
            "nodes": {
                "client": {"type": "actor", "label": "Client"},
                "api": {
                    "type": "service",
                    "label": "API",
                    "notes": ["Runs offline"]
                }
            },
            "relationships": {
                "client-api": {
                    "from": "client",
                    "to": "api",
                    "type": "call",
                    "label": "HTTP"
                }
            }
        }"#,
    );

    assert!(svg.starts_with("<svg"));
    assert!(!svg.contains("width=\"100%\" height=\"100%\""));
    assert!(svg.contains("role=\"img\""));
    assert!(svg.contains("id=\"node-client\""));
    assert!(svg.contains("id=\"relationship-client-api\""));
    assert!(svg.contains("class=\"blueprint-note\""));
    assert!(svg.contains("SVG Diagram"));
    assert!(svg.contains("SERVICE"));
    assert!(svg.contains("fill=\"#f7f5ff\""));
    assert!(svg.contains("filter=\"url(#node-shadow)\""));
}

#[test]
fn svg_escapes_all_user_text() {
    let svg = render(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "escaping",
            "title": "<script>alert('title')</script>",
            "nodes": {
                "node": {
                    "type": "service",
                    "label": "<script>alert('node')</script>",
                    "description": "\"quoted\" & unsafe",
                    "notes": ["<b>not markup</b>"]
                }
            },
            "relationships": {}
        }"#,
    );

    assert!(!svg.contains("<script>"));
    assert!(!svg.contains("<b>not markup</b>"));
    assert!(svg.contains("&lt;script&gt;"));
    assert!(svg.contains("&lt;b&gt;not markup&lt;/b&gt;"));
    assert!(svg.contains("&quot;quoted&quot; &amp; unsafe"));
}

#[test]
fn node_render_goldens_are_stable() {
    assert_render_golden("all-node-types", ColorScheme::Light, "all-node-types-light");
    assert_render_golden(
        "all-relationships",
        ColorScheme::Light,
        "all-relationships-light",
    );
    assert_render_golden(
        "light-node-gallery",
        ColorScheme::Light,
        "light-node-gallery",
    );
    assert_render_golden("light-text-stress", ColorScheme::Light, "light-text-stress");
}

#[test]
fn operation_outlines_are_symmetric_hexagons() {
    let svg = render(
        r#"{
          "$schema": "blueprint/v2.0.0",
          "id": "operation",
          "title": "Operation",
          "nodes": {"operation": {"type": "operation", "label": "Transcode"}},
          "relationships": {}
        }"#,
    );
    let node = &svg[svg.find(r#"data-node-id="operation""#).unwrap()..];
    let points: Vec<(f64, f64)> = node
        .split(r#"points=""#)
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("operation should be drawn as a polygon")
        .split_whitespace()
        .map(|point| {
            let (x, y) = point.split_once(',').unwrap();
            (x.parse().unwrap(), y.parse().unwrap())
        })
        .collect();
    let left = points.iter().map(|(x, _)| *x).fold(f64::INFINITY, f64::min);
    let top = points.iter().map(|(_, y)| *y).fold(f64::INFINITY, f64::min);
    let bottom = points
        .iter()
        .map(|(_, y)| *y)
        .fold(f64::NEG_INFINITY, f64::max);
    let leftmost_at = |row: f64| {
        points
            .iter()
            .filter(|(_, y)| *y == row)
            .map(|(x, _)| *x)
            .fold(f64::INFINITY, f64::min)
    };

    assert_eq!(
        leftmost_at(top) - left,
        24.0,
        "the top-left corner is cut like the bottom-left, matching where edges attach"
    );
    assert_eq!(leftmost_at(bottom) - left, 24.0);
}

#[test]
fn labeled_relationship_without_position_does_not_panic() {
    let document = ValidatedDocument::from_json(
        r#"{
          "$schema": "blueprint/v2.0.0",
          "id": "missing-label-position",
          "title": "Missing Label Position",
          "nodes": {
            "source": {"type": "service", "label": "Source"},
            "target": {"type": "service", "label": "Target"}
          },
          "relationships": {
            "request": {
              "from": "source",
              "to": "target",
              "type": "call",
              "label": "HTTP"
            }
          }
        }"#,
    )
    .unwrap();
    let mut scene = document.scene().unwrap();
    scene
        .relationships
        .get_mut(&Identifier::new("request").unwrap())
        .unwrap()
        .label_position = None;

    let svg = render_svg(&scene, &SvgOptions::default());

    assert!(svg.contains("id=\"relationship-request\""));
    assert!(!svg.contains(">HTTP</text>"));
}
