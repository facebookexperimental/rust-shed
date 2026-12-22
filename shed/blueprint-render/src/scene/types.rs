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

use serde::Serialize;

use crate::document::Attribute;
use crate::document::ColorScheme;
use crate::document::Endpoint;
use crate::document::Identifier;
use crate::document::Node;
use crate::document::RelationshipType;
use crate::layout::Bounds;

/// A point in scene coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A fully positioned semantic node.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneNode {
    pub id: Identifier,
    pub bounds: Bounds,
    pub parent: Option<Identifier>,
    pub node: Node,
}

/// A routed relationship ready for serialization.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRelationship {
    pub id: Identifier,
    pub from: Endpoint,
    pub to: Endpoint,
    #[serde(rename = "type")]
    pub relationship_type: RelationshipType,
    pub label: Option<String>,
    pub bidirectional: bool,
    pub attributes: Vec<Attribute>,
    pub path: Vec<Point>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_position: Option<Point>,
}

/// A positioned plain-text note owned by a node.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneNote {
    pub owner: Identifier,
    pub index: usize,
    pub lines: Vec<String>,
    pub bounds: Bounds,
    pub connector: Vec<Point>,
}

/// Render-ready scene with stable semantic identities.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scene {
    pub title: String,
    pub description: Option<String>,
    pub color_scheme: ColorScheme,
    pub width: f64,
    pub height: f64,
    pub nodes: BTreeMap<Identifier, SceneNode>,
    pub relationships: BTreeMap<Identifier, SceneRelationship>,
    pub notes: Vec<SceneNote>,
}

/// Quantitative geometry checks for a completed scene.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneMetrics {
    pub node_count: usize,
    pub relationship_count: usize,
    pub note_count: usize,
    pub sibling_node_overlaps: usize,
    pub relationship_node_intersections: usize,
    pub relationship_note_intersections: usize,
    pub container_header_intersections: usize,
    /// Perpendicular crossings between two relationships' paths.
    pub relationship_crossings: usize,
    /// Relationship segments running across another relationship's arrowhead,
    /// or its tail, right where it meets a node.
    pub relationship_end_crossings: usize,
    /// Parallel segment pairs drawn on top of each other by relationships that
    /// do not form a bundle (sharing a source or a target).
    pub relationship_overlaps: usize,
    pub relationship_bends: usize,
    /// Interior segments too short to read as an intentional turn.
    pub relationship_jogs: usize,
    /// Relationship segments running along a container border.
    pub relationship_border_overlaps: usize,
    /// Pairs of relationship ends on the same node that nearly meet, or meet
    /// without forming a bundle.
    pub crowded_endpoints: usize,
    /// Relationship labels covering a node, note, or container title.
    pub label_node_overlaps: usize,
    /// Relationship labels straddling a container border.
    pub label_border_overlaps: usize,
    /// Relationship labels crossed by any relationship path, including their own.
    pub label_relationship_overlaps: usize,
    pub label_label_overlaps: usize,
    /// Text lines that do not fit inside the node, title pill, or note drawn around them.
    pub text_overflows: usize,
    pub total_relationship_length: f64,
    pub canvas_aspect_ratio: f64,
    /// Share of the canvas covered by nodes and notes.
    pub content_area_ratio: f64,
}
