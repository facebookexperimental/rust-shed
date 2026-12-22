/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Standalone SVG rendering for Blueprint scenes.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde::Deserialize;
use serde::Serialize;

use crate::document::ActorVariant;
use crate::document::ArtifactVariant;
use crate::document::Attribute;
use crate::document::ColorScheme;
use crate::document::CustomShape;
use crate::document::DatastoreVariant;
use crate::document::GatewayVariant;
use crate::document::Icon;
use crate::document::Node;
use crate::document::NodeKind;
use crate::document::OperationVariant;
use crate::document::RelationshipType;
use crate::document::SchemaVariant;
use crate::document::ServiceVariant;
use crate::layout::Bounds;
use crate::scene::Point;
use crate::scene::Scene;
use crate::scene::SceneNode;
use crate::scene::SceneNote;
use crate::scene::SceneRelationship;
use crate::text::Badge;
use crate::text::TextAnchor;
use crate::text::TextLine;
use crate::text::attribute_badge_width;
use crate::text::container_title_pill;
use crate::text::node_badge;
use crate::text::node_label_lines;
use crate::text::note_lines;
use crate::text::relationship_label_line;
use crate::utils::escape_xml;

/// SVG serialization options that do not mutate the Blueprint document.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct SvgOptions {
    pub color_scheme_override: Option<ColorScheme>,
    pub padding: f64,
}

/// Browser-consumable presentation for one routed relationship.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SvgRelationshipStyle {
    pub stroke: String,
    pub stroke_width: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke_dasharray: Option<String>,
    pub marker_start: bool,
    pub hollow_marker: bool,
}

impl Default for SvgOptions {
    fn default() -> Self {
        Self {
            color_scheme_override: None,
            padding: 32.0,
        }
    }
}

struct Palette {
    canvas: &'static str,
    text: &'static str,
    muted: &'static str,
    border: &'static str,
    accent: &'static str,
    warning: &'static str,
    error: &'static str,
    note: &'static str,
}

struct NodeColors {
    fill: &'static str,
    header: &'static str,
    stroke: &'static str,
    text: &'static str,
}

/// Serializes a V2 scene as a standalone accessible SVG document.
pub fn render_svg(scene: &Scene, options: &SvgOptions) -> String {
    let palette = palette(options.color_scheme_override.unwrap_or(scene.color_scheme));
    let width = scene.width + options.padding * 2.0;
    let height = scene.height + options.padding * 2.0;
    let title = escape_xml(&scene.title);
    let description = escape_xml(scene.description.as_deref().unwrap_or("Blueprint diagram"));
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-labelledby="blueprint-title blueprint-description"><title id="blueprint-title">{title}</title><desc id="blueprint-description">{description}</desc><defs><filter id="node-shadow" x="-15%" y="-15%" width="130%" height="145%"><feDropShadow dx="0" dy="2" stdDeviation="3" flood-color="#000000" flood-opacity="0.12"/></filter><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M 1 1 L 9 5 L 1 9" fill="none" stroke="context-stroke" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></marker><marker id="hollow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M 1 1 L 9 5 L 1 9 z" fill="{}" stroke="context-stroke"/></marker></defs><g transform="translate({} {})">"##,
        palette.canvas, options.padding, options.padding,
    );

    let mut containers: Vec<&SceneNode> = scene
        .nodes
        .values()
        .filter(|node| matches!(&node.node.kind, NodeKind::Container { .. }))
        .collect();
    containers.sort_by_key(|node| container_depth(node, scene));
    for node in containers {
        svg.push_str(&render_node(node, &palette));
    }
    for node in scene
        .nodes
        .values()
        .filter(|node| !matches!(&node.node.kind, NodeKind::Container { .. }))
    {
        svg.push_str(&render_node(node, &palette));
    }
    for relationship in scene.relationships.values() {
        svg.push_str(&render_relationship(relationship, &palette));
    }
    for note in &scene.notes {
        let id = format!("note-{}-{}", note.owner, note.index);
        let escaped_id = escape_xml(&id);
        let Bounds {
            x,
            y,
            width,
            height,
        } = note.bounds;
        let connector = render_path(&note.connector, 5.0);
        let _ = write!(
            svg,
            r#"<g id="{escaped_id}" class="blueprint-note" data-owner="{}"><path d="{connector}" fill="none" stroke="{}" stroke-width="1.5" stroke-dasharray="3 3"/><rect x="{x}" y="{y}" width="{width}" height="{height}" rx="8" fill="{}" stroke="{}"/>"#,
            escape_xml(note.owner.as_str()),
            palette.muted,
            palette.note,
            palette.border,
        );
        for line in note_lines(note.bounds, &note.lines) {
            write_text(&mut svg, &line, palette.text);
        }
        svg.push_str("</g>");
    }
    svg.push_str("</g></svg>");
    svg
}

/// Renders one positioned node as a transparent standalone SVG.
pub fn render_node_svg(scene_node: &SceneNode, color_scheme: ColorScheme) -> String {
    let mut node = scene_node.clone();
    node.bounds.x = 0.0;
    node.bounds.y = 0.0;
    node.parent = None;
    let bounds = node.bounds;
    let scene = Scene {
        title: node.node.label.clone(),
        description: node.node.description.clone(),
        color_scheme,
        width: bounds.width,
        height: bounds.height,
        nodes: BTreeMap::from([(node.id.clone(), node)]),
        relationships: BTreeMap::new(),
        notes: Vec::new(),
    };
    render_svg(
        &scene,
        &SvgOptions {
            color_scheme_override: Some(color_scheme),
            padding: 8.0,
        },
    )
}

/// Renders one positioned note as a transparent standalone SVG.
pub fn render_note_svg(note: &SceneNote, color_scheme: ColorScheme) -> String {
    let palette = palette(color_scheme);
    let padding = 8.0;
    let width = note.bounds.width + padding * 2.0;
    let height = note.bounds.height + padding * 2.0;
    let title = escape_xml(&format!("Note for {}", note.owner));
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}" viewBox="0 0 {width} {height}" role="img" aria-labelledby="note-title"><title id="note-title">{title}</title><g transform="translate({padding} {padding})"><rect width="{}" height="{}" rx="8" fill="{}" stroke="{}"/>"#,
        note.bounds.width, note.bounds.height, palette.note, palette.border,
    );
    let origin = Bounds {
        x: 0.0,
        y: 0.0,
        ..note.bounds
    };
    for line in note_lines(origin, &note.lines) {
        write_text(&mut svg, &line, palette.text);
    }
    svg.push_str("</g></svg>");
    svg
}

/// Resolves semantic relationship styling through the SVG palette.
pub fn render_relationship_style(
    relationship: &SceneRelationship,
    color_scheme: ColorScheme,
) -> SvgRelationshipStyle {
    let palette = palette(color_scheme);
    let (stroke, stroke_width, stroke_dasharray, hollow_marker) = resolved_relationship_style(
        relationship.relationship_type,
        &relationship.attributes,
        &palette,
    );
    SvgRelationshipStyle {
        stroke: stroke.to_owned(),
        stroke_width,
        stroke_dasharray: stroke_dasharray.map(str::to_owned),
        marker_start: relationship.bidirectional,
        hollow_marker,
    }
}

fn render_node(scene_node: &SceneNode, palette: &Palette) -> String {
    let id = escape_xml(scene_node.id.as_str());
    let node = &scene_node.node;
    let attributes = node
        .attributes
        .iter()
        .map(attribute_name)
        .collect::<Vec<_>>()
        .join(" ");
    let colors = node_colors(node, palette);
    let stroke = colors.stroke;
    let mut output = format!(
        r#"<g id="node-{id}" class="blueprint-node" data-node-id="{id}" data-attributes="{attributes}">"#,
    );
    if let Some(description) = &node.description {
        let _ = write!(output, "<title>{}</title>", escape_xml(description));
    }
    let mut front = scene_node.bounds;
    if node.multiple {
        front.width -= 12.0;
        front.height -= 12.0;
        let back = Bounds {
            x: front.x + 12.0,
            y: front.y + 12.0,
            ..front
        };
        output.push_str(&shape(node, back, colors.fill, colors.header, stroke, 0.72));
    }
    output.push_str(&shape(node, front, colors.fill, colors.header, stroke, 1.0));
    output.push_str(&header_accent(node, front, &colors));
    output.push_str(&node_content(node, front, &colors));
    output.push_str(&attribute_badges(node, front, palette));
    output.push_str("</g>");
    output
}

fn shape(
    node: &Node,
    bounds: Bounds,
    fill: &str,
    header: &str,
    stroke: &str,
    opacity: f64,
) -> String {
    let Bounds {
        x,
        y,
        width,
        height,
    } = bounds;
    let filter = if opacity == 1.0 {
        r#" filter="url(#node-shadow)""#
    } else {
        ""
    };
    let common = format!(
        r#"fill="{fill}" stroke="{stroke}" stroke-width="1.75" opacity="{opacity}"{filter}"#
    );
    match &node.kind {
        NodeKind::Actor { .. } => {
            format!(r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="28" {common}/>"#,)
        }
        NodeKind::Datastore { .. } => {
            let right = x + width;
            let top = y + 10.0;
            let bottom = y + height - 10.0;
            let center = x + width / 2.0;
            let radius = width / 2.0;
            format!(
                r#"<path d="M {x} {top} V {bottom} A {radius} 10 0 0 0 {right} {bottom} V {top}" {common}/><ellipse cx="{center}" cy="{top}" rx="{radius}" ry="10" fill="{header}" stroke="{stroke}" stroke-width="1.75" opacity="{opacity}"/><path d="M {x} {bottom} A {radius} 10 0 0 0 {right} {bottom}" fill="none" stroke="{stroke}" stroke-width="1.75"/>"#,
            )
        }
        NodeKind::Operation { .. } | NodeKind::Gateway { .. } => polygon(
            &[
                (x + 24.0, y),
                (x + width - 24.0, y),
                (x + width, y + height / 2.0),
                (x + width - 24.0, y + height),
                (x + 24.0, y + height),
                (x, y + height / 2.0),
            ],
            &common,
        ),
        NodeKind::Artifact { .. } => format!(
            r#"<path d="M {x} {y} H {} L {} {} V {} H {x} Z" {common}/><path d="M {} {y} V {} H {}" fill="none" stroke="{stroke}" stroke-width="2"/>"#,
            x + width - 24.0,
            x + width,
            y + 24.0,
            y + height,
            x + width - 24.0,
            y + 24.0,
            x + width,
        ),
        NodeKind::Container { .. } => format!(
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="12" {common} fill-opacity="0.35" stroke-dasharray="7 5"/>"#,
        ),
        NodeKind::Decision => polygon(
            &[
                (x + width / 2.0, y),
                (x + width, y + height / 2.0),
                (x + width / 2.0, y + height),
                (x, y + height / 2.0),
            ],
            &common,
        ),
        NodeKind::Schema { .. } | NodeKind::Interface { .. } => format!(
            r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="8" {common}/><line x1="{x}" y1="{}" x2="{}" y2="{}" stroke="{stroke}"/>"#,
            y + 48.0,
            x + width,
            y + 48.0,
        ),
        NodeKind::Custom { shape, .. } => custom_shape(*shape, bounds, &common),
        NodeKind::Service { .. } | NodeKind::Queue => {
            format!(r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="12" {common}/>"#,)
        }
    }
}

fn custom_shape(shape: CustomShape, bounds: Bounds, common: &str) -> String {
    let Bounds {
        x,
        y,
        width,
        height,
    } = bounds;
    match shape {
        CustomShape::Circle => format!(
            r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}" {common}/>"#,
            x + width / 2.0,
            y + height / 2.0,
            width / 2.0,
            height / 2.0,
        ),
        CustomShape::Diamond => polygon(
            &[
                (x + width / 2.0, y),
                (x + width, y + height / 2.0),
                (x + width / 2.0, y + height),
                (x, y + height / 2.0),
            ],
            common,
        ),
        CustomShape::Hexagon => polygon(
            &[
                (x + 24.0, y),
                (x + width - 24.0, y),
                (x + width, y + height / 2.0),
                (x + width - 24.0, y + height),
                (x + 24.0, y + height),
                (x, y + height / 2.0),
            ],
            common,
        ),
        CustomShape::Parallelogram => polygon(
            &[
                (x + 20.0, y),
                (x + width, y),
                (x + width - 20.0, y + height),
                (x, y + height),
            ],
            common,
        ),
        CustomShape::Chevron => polygon(
            &[
                (x, y),
                (x + width - 24.0, y),
                (x + width, y + height / 2.0),
                (x + width - 24.0, y + height),
                (x, y + height),
                (x + 24.0, y + height / 2.0),
            ],
            common,
        ),
        CustomShape::Cylinder => format!(
            r#"<rect x="{x}" y="{}" width="{width}" height="{}" {common}/><ellipse cx="{}" cy="{}" rx="{}" ry="10" {common}/>"#,
            y + 10.0,
            height - 20.0,
            x + width / 2.0,
            y + 10.0,
            width / 2.0,
        ),
        CustomShape::Document => format!(
            r#"<path d="M {x} {y} H {} L {} {} V {} H {x} Z" {common}/>"#,
            x + width - 24.0,
            x + width,
            y + 24.0,
            y + height,
        ),
        CustomShape::Rectangle => {
            format!(r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" {common}/>"#,)
        }
        CustomShape::RoundedRectangle => {
            format!(r#"<rect x="{x}" y="{y}" width="{width}" height="{height}" rx="12" {common}/>"#,)
        }
    }
}

fn header_accent(node: &Node, bounds: Bounds, colors: &NodeColors) -> String {
    let x = bounds.x;
    let y = bounds.y;
    let right = x + bounds.width;
    match &node.kind {
        NodeKind::Actor { .. } => format!(
            r#"<path d="M {} {} Q {} {} {} {} H {} Q {} {} {} {} V {} H {} Z" fill="{}" opacity="0.78"/>"#,
            x + 1.0,
            y + 29.0,
            x + 1.0,
            y + 1.0,
            x + 29.0,
            y + 1.0,
            right - 29.0,
            right - 1.0,
            y + 1.0,
            right - 1.0,
            y + 29.0,
            y + 43.0,
            x + 1.0,
            colors.header,
        ),
        NodeKind::Service { .. } | NodeKind::Queue => format!(
            r#"<path d="M {} {} H {} Q {} {} {} {} V {} H {} V {} Q {} {} {} {} Z" fill="{}" opacity="0.8"/><line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="1" opacity="0.65"/>"#,
            x + 12.0,
            y + 1.0,
            right - 12.0,
            right - 1.0,
            y + 1.0,
            right - 1.0,
            y + 12.0,
            y + 36.0,
            x + 1.0,
            y + 12.0,
            x + 1.0,
            y + 1.0,
            x + 12.0,
            y + 1.0,
            colors.header,
            x + 1.0,
            y + 36.0,
            right - 1.0,
            y + 36.0,
            colors.stroke,
        ),
        NodeKind::Artifact { .. } => format!(
            r#"<path d="M {} {} H {} L {} {} V {} H {} Z" fill="{}" opacity="0.72"/><line x1="{x}" y1="{}" x2="{right}" y2="{}" stroke="{}" stroke-width="1" opacity="0.6"/>"#,
            x + 1.0,
            y + 1.0,
            right - 24.0,
            right - 1.0,
            y + 24.0,
            y + 36.0,
            x + 1.0,
            colors.header,
            y + 36.0,
            y + 36.0,
            colors.stroke,
        ),
        NodeKind::Schema { .. } | NodeKind::Interface { .. } => format!(
            r#"<rect x="{}" y="{}" width="{}" height="47" rx="7" fill="{}" opacity="0.78"/><line x1="{x}" y1="{}" x2="{right}" y2="{}" stroke="{}" stroke-width="1"/>"#,
            x + 1.0,
            y + 1.0,
            bounds.width - 2.0,
            colors.header,
            y + 48.0,
            y + 48.0,
            colors.stroke,
        ),
        NodeKind::Container { .. } => {
            let pill = container_title_pill(node, bounds);
            format!(
                r#"<rect x="{}" y="{}" width="{}" height="{}" rx="14" fill="{}" stroke="{}" stroke-width="1"/>"#,
                pill.x, pill.y, pill.width, pill.height, colors.header, colors.stroke,
            )
        }
        _ => String::new(),
    }
}

fn node_content(node: &Node, bounds: Bounds, colors: &NodeColors) -> String {
    let mut output = String::new();
    let lines = node_label_lines(node, bounds);
    match &node.kind {
        NodeKind::Container { .. } => {
            for line in &lines {
                write_text(&mut output, line, colors.text);
            }
        }
        NodeKind::Schema {
            variant,
            fields,
            values,
        } => {
            let empty_label = if matches!(variant, Some(SchemaVariant::Enum)) {
                "No values"
            } else {
                "No fields"
            };
            render_compound(
                &mut output,
                &lines,
                fields
                    .iter()
                    .map(|(id, field)| {
                        let suffix = field.data_type.as_deref().unwrap_or("");
                        (id.as_str(), field.label.as_str(), suffix)
                    })
                    .chain(
                        values
                            .iter()
                            .map(|(id, value)| (id.as_str(), value.label.as_str(), "")),
                    ),
                bounds,
                colors,
                Icon::Braces,
                empty_label,
            );
        }
        NodeKind::Interface { operations, .. } => {
            render_compound(
                &mut output,
                &lines,
                operations
                    .iter()
                    .map(|(id, operation)| (id.as_str(), operation.label.as_str(), "")),
                bounds,
                colors,
                Icon::Code,
                "No operations",
            );
        }
        NodeKind::Actor { .. } => {
            render_actor_content(&mut output, node, &lines, bounds, colors);
        }
        NodeKind::Datastore { .. }
        | NodeKind::Custom {
            shape: CustomShape::Cylinder,
            ..
        } => {
            write_badge(&mut output, node, bounds, colors.stroke);
            for line in &lines {
                write_text(&mut output, line, colors.text);
            }
        }
        _ => {
            write_badge(&mut output, node, bounds, colors.text);
            for line in &lines {
                write_text(&mut output, line, colors.text);
            }
        }
    }
    output
}

fn render_actor_content(
    output: &mut String,
    node: &Node,
    lines: &[TextLine],
    bounds: Bounds,
    colors: &NodeColors,
) {
    let center_x = bounds.x + bounds.width / 2.0;
    let medallion_y = bounds.y + 42.0;
    let _ = write!(
        output,
        r##"<circle cx="{center_x}" cy="{medallion_y}" r="24" fill="#ffffff" stroke="{}" stroke-width="1.75"/>"##,
        colors.stroke,
    );
    if let Some(icon) = node_icon(node) {
        output.push_str(&icon.render(center_x - 10.0, medallion_y - 10.0, 20.0, colors.stroke));
    }
    write_badge(output, node, bounds, colors.stroke);
    for line in lines {
        write_text(output, line, colors.text);
    }
}

fn render_compound<'a>(
    output: &mut String,
    title: &[TextLine],
    members: impl Iterator<Item = (&'a str, &'a str, &'a str)>,
    bounds: Bounds,
    colors: &NodeColors,
    icon: Icon,
    empty_label: &str,
) {
    output.push_str(&icon.render(bounds.x + 12.0, bounds.y + 9.0, 16.0, colors.text));
    for line in title {
        write_text(output, line, colors.text);
    }
    let mut member_count = 0;
    for (index, (id, member_label, suffix)) in members.enumerate() {
        member_count += 1;
        if index % 2 == 1 {
            let _ = write!(
                output,
                r#"<rect x="{}" y="{}" width="{}" height="28" fill="{}" opacity="0.12"/>"#,
                bounds.x + 1.0,
                bounds.y + 49.0 + index as f64 * 28.0,
                bounds.width - 2.0,
                colors.header,
            );
        }
        let y = bounds.y + 68.0 + index as f64 * 28.0;
        let _ = write!(
            output,
            r#"<text x="{}" y="{y}" fill="{}" font-family="Inter, sans-serif" font-size="12" font-weight="500" data-member-id="{}">{}</text>"#,
            bounds.x + 14.0,
            colors.text,
            escape_xml(id),
            escape_xml(member_label),
        );
        if !suffix.is_empty() {
            let _ = write!(
                output,
                r#"<text x="{}" y="{y}" text-anchor="end" fill="{}" font-family="Inter, sans-serif" font-size="11" font-style="italic" opacity="0.72">{}</text>"#,
                bounds.x + bounds.width - 14.0,
                colors.text,
                escape_xml(suffix),
            );
        }
    }
    if member_count == 0 {
        let _ = write!(
            output,
            r#"<text x="{}" y="{}" text-anchor="middle" fill="{}" font-family="Inter, sans-serif" font-size="11" font-style="italic" opacity="0.62">{empty_label}</text>"#,
            bounds.x + bounds.width / 2.0,
            bounds.y + 68.0,
            colors.text,
        );
    }
}

fn write_badge(output: &mut String, node: &Node, bounds: Bounds, fill: &str) {
    let Some(Badge { icon, line }) = node_badge(node, bounds) else {
        return;
    };
    if let (Some(slot), Some(icon)) = (icon, node_icon(node)) {
        output.push_str(&icon.render(slot.x, slot.y, slot.width, fill));
    }
    write_text(output, &line, fill);
}

fn write_text(output: &mut String, line: &TextLine, fill: &str) {
    write_styled_text(output, line, fill, "");
}

fn write_styled_text(output: &mut String, line: &TextLine, fill: &str, extra: &str) {
    let anchor = match line.anchor {
        TextAnchor::Start => "",
        TextAnchor::Middle => r#" text-anchor="middle""#,
    };
    let weight = line
        .style
        .weight
        .svg_value()
        .map(|weight| format!(r#" font-weight="{weight}""#))
        .unwrap_or_default();
    let spacing = if line.style.letter_spacing == 0.0 {
        String::new()
    } else {
        format!(r#" letter-spacing="{}""#, line.style.letter_spacing)
    };
    let _ = write!(
        output,
        r#"<text x="{}" y="{}"{anchor} fill="{fill}" font-family="Inter, sans-serif" font-size="{}"{weight}{spacing}{extra}>{}</text>"#,
        line.x,
        line.baseline,
        line.style.size,
        escape_xml(&line.text),
    );
}

fn render_relationship(relationship: &SceneRelationship, palette: &Palette) -> String {
    let path = render_path(&relationship.path, 6.0);
    let (stroke, width, dash, hollow) = resolved_relationship_style(
        relationship.relationship_type,
        &relationship.attributes,
        palette,
    );
    let dash = dash
        .map(|value| format!(r#" stroke-dasharray="{value}""#))
        .unwrap_or_default();
    let start = if relationship.bidirectional {
        r#" marker-start="url(#arrow)""#
    } else {
        ""
    };
    let marker = if hollow { "hollow" } else { "arrow" };
    let id = escape_xml(relationship.id.as_str());
    let attributes = relationship
        .attributes
        .iter()
        .map(attribute_name)
        .collect::<Vec<_>>()
        .join(" ");
    let mut output = format!(
        r#"<g id="relationship-{id}" class="blueprint-relationship" data-relationship-id="{id}" data-attributes="{attributes}"><path d="{path}" fill="none" stroke="{stroke}" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"{dash}{start} marker-end="url(#{marker})"/>"#,
    );
    if let (Some(label), Some(position)) = (&relationship.label, relationship.label_position) {
        let halo = format!(
            r#" stroke="{}" stroke-width="4" stroke-linejoin="round" paint-order="stroke""#,
            palette.canvas,
        );
        write_styled_text(
            &mut output,
            &relationship_label_line(label, position),
            palette.text,
            &halo,
        );
    }
    output.push_str("</g>");
    output
}

/// Converts routed scene points into an SVG path with rounded corners.
pub fn render_path(points: &[Point], radius: f64) -> String {
    let mut points = points.to_vec();
    points.dedup();
    let Some(first) = points.first() else {
        return String::new();
    };
    let mut path = format!("M {} {}", first.x, first.y);
    for index in 1..points.len().saturating_sub(1) {
        let previous = points[index - 1];
        let corner = points[index];
        let next = points[index + 1];
        let before = toward(
            corner,
            previous,
            radius.min(distance(corner, previous) / 2.0),
        );
        let after = toward(corner, next, radius.min(distance(corner, next) / 2.0));
        let _ = write!(
            path,
            " L {} {} Q {} {} {} {}",
            before.x, before.y, corner.x, corner.y, after.x, after.y,
        );
    }
    if let Some(last) = points.last()
        && points.len() > 1
    {
        let _ = write!(path, " L {} {}", last.x, last.y);
    }
    path
}

fn toward(from: Point, to: Point, distance: f64) -> Point {
    let length = self::distance(from, to);
    if length == 0.0 {
        return from;
    }
    Point {
        x: from.x + (to.x - from.x) * distance / length,
        y: from.y + (to.y - from.y) * distance / length,
    }
}

fn distance(first: Point, second: Point) -> f64 {
    ((second.x - first.x).powi(2) + (second.y - first.y).powi(2)).sqrt()
}

fn attribute_badges(node: &Node, bounds: Bounds, palette: &Palette) -> String {
    let mut output = String::new();
    let widths = node
        .attributes
        .iter()
        .map(attribute_badge_width)
        .collect::<Vec<_>>();
    let total_width = widths.iter().sum::<f64>() + widths.len().saturating_sub(1) as f64 * 6.0;
    let is_container = matches!(&node.kind, NodeKind::Container { .. });
    let mut x = if is_container {
        bounds.x + bounds.width - total_width - 14.0
    } else {
        bounds.x + (bounds.width - total_width) / 2.0
    };
    let y = if is_container {
        bounds.y + 13.0
    } else {
        bounds.y + bounds.height - 24.0
    };
    for (attribute, width) in node.attributes.iter().zip(widths) {
        let (fill, stroke, text) = match attribute {
            Attribute::Error => ("#fee2e2", palette.error, "#991b1b"),
            Attribute::Warning => ("#fef3c7", palette.warning, "#854d0e"),
            Attribute::Deprecated => ("#e2e8f0", palette.muted, "#475569"),
            Attribute::Experimental => ("#ede9fe", palette.accent, "#4c1d95"),
        };
        let _ = write!(
            output,
            r#"<rect x="{x}" y="{y}" width="{width}" height="18" rx="9" fill="{fill}" stroke="{stroke}" stroke-width="1"/><text x="{}" y="{}" text-anchor="middle" fill="{text}" font-family="Inter, sans-serif" font-size="9" font-weight="600">{}</text>"#,
            x + width / 2.0,
            y + 12.5,
            attribute_name(attribute),
        );
        x += width + 6.0;
    }
    output
}

fn attribute_name(attribute: &Attribute) -> &'static str {
    match attribute {
        Attribute::Experimental => "experimental",
        Attribute::Deprecated => "deprecated",
        Attribute::Warning => "warning",
        Attribute::Error => "error",
    }
}

fn polygon(points: &[(f64, f64)], common: &str) -> String {
    let points = points
        .iter()
        .map(|(x, y)| format!("{x},{y}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(r#"<polygon points="{points}" {common}/>"#)
}

fn node_colors<'a>(node: &Node, palette: &'a Palette) -> NodeColors {
    let (fill, header, stroke) = match &node.kind {
        NodeKind::Actor { .. } => ("#f4f9ff", "#dceeff", "#2d7dd2"),
        NodeKind::Service { .. } | NodeKind::Operation { .. } => ("#f7f5ff", "#d9d0ff", "#7257dd"),
        NodeKind::Datastore { .. } => ("#f1fbf5", "#c9f2d8", "#249d5b"),
        NodeKind::Queue => ("#fff9ee", "#ffe2b8", "#e67b22"),
        NodeKind::Gateway { .. } => ("#fff5fd", "#f1d7ef", "#b144af"),
        NodeKind::Artifact { .. } | NodeKind::Decision => ("#fffbed", "#fff0c7", "#e4a11a"),
        NodeKind::Container { .. } => ("#f6f8fc", "#ffffff", "#8995aa"),
        NodeKind::Schema { .. } => ("#f8fbff", "#cfe7fb", "#347fc5"),
        NodeKind::Interface { .. } => ("#f7f5ff", "#d9d0ff", "#7257dd"),
        NodeKind::Custom { .. } => ("#f7f8fb", "#e8ecf3", "#7a8498"),
    };
    NodeColors {
        fill,
        header,
        stroke,
        text: palette.text,
    }
}

/// How a relationship's line and arrowheads are drawn, wherever it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LineLook {
    stroke: &'static str,
    stroke_width: f64,
    stroke_dasharray: Option<&'static str>,
    hollow_marker: bool,
    pub(crate) two_way: bool,
}

/// Color schemes only recolor the relationship styles, so whether two
/// relationships look alike does not depend on the scheme.
pub(crate) fn line_look(
    relationship_type: RelationshipType,
    attributes: &[Attribute],
    two_way: bool,
) -> LineLook {
    let (stroke, stroke_width, stroke_dasharray, hollow_marker) =
        resolved_relationship_style(relationship_type, attributes, &palette(ColorScheme::Light));
    LineLook {
        stroke,
        stroke_width,
        stroke_dasharray,
        hollow_marker,
        two_way,
    }
}

/// A relationship's style, recolored when it carries an error or warning.
fn resolved_relationship_style(
    relationship_type: RelationshipType,
    attributes: &[Attribute],
    palette: &Palette,
) -> (&'static str, f64, Option<&'static str>, bool) {
    let (stroke, width, dash, hollow) = relationship_style(relationship_type, palette);
    let stroke = if attributes.contains(&Attribute::Error) {
        palette.error
    } else if attributes.contains(&Attribute::Warning) {
        palette.warning
    } else {
        stroke
    };
    (stroke, width, dash, hollow)
}

fn relationship_style(
    relationship_type: RelationshipType,
    palette: &Palette,
) -> (&'static str, f64, Option<&'static str>, bool) {
    match relationship_type {
        RelationshipType::Publish | RelationshipType::Consume => {
            (palette.accent, 2.0, Some("8 5"), false)
        }
        RelationshipType::Depends => (palette.muted, 1.5, Some("8 5"), false),
        RelationshipType::Implements => (palette.accent, 1.5, Some("8 5"), true),
        RelationshipType::Emits => (palette.accent, 2.0, Some("2 5"), false),
        RelationshipType::Reference => (palette.muted, 1.25, None, false),
        RelationshipType::Read | RelationshipType::Write => ("#16a34a", 2.5, None, false),
        RelationshipType::Call | RelationshipType::Sync => (palette.border, 2.0, None, false),
    }
}

fn node_icon(node: &Node) -> Option<Icon> {
    if let NodeKind::Custom { icon, .. } = &node.kind {
        return *icon;
    }
    Some(match &node.kind {
        NodeKind::Actor { variant } => match variant {
            Some(ActorVariant::Team) => Icon::Layers,
            Some(ActorVariant::Client) => Icon::Smartphone,
            Some(ActorVariant::External) => Icon::Cloud,
            _ => Icon::User,
        },
        NodeKind::Service { variant } => match variant {
            Some(ServiceVariant::Api) => Icon::Globe,
            Some(ServiceVariant::Worker) => Icon::GitBranch,
            Some(ServiceVariant::Scheduler) => Icon::Workflow,
            Some(ServiceVariant::Function) => Icon::Cpu,
            None => Icon::Server,
        },
        NodeKind::Operation { variant } => match variant {
            Some(OperationVariant::Transform) => Icon::ArrowRightLeft,
            _ => Icon::Cog,
        },
        NodeKind::Datastore { variant } => match variant {
            Some(DatastoreVariant::Cache) => Icon::Zap,
            Some(DatastoreVariant::ObjectStore) => Icon::HardDrive,
            Some(DatastoreVariant::Index) => Icon::List,
            _ => Icon::Database,
        },
        NodeKind::Queue => Icon::ListOrdered,
        NodeKind::Gateway { variant } => match variant {
            Some(GatewayVariant::LoadBalancer) => Icon::Layers,
            Some(GatewayVariant::Proxy) => Icon::Shield,
            _ => Icon::Network,
        },
        NodeKind::Artifact { variant } => match variant {
            Some(ArtifactVariant::Package) => Icon::Package,
            Some(ArtifactVariant::Model) => Icon::Braces,
            Some(ArtifactVariant::Configuration) => Icon::FileCode,
            _ => Icon::FileText,
        },
        NodeKind::Container { .. } => Icon::Layers,
        NodeKind::Decision => Icon::HelpCircle,
        NodeKind::Schema { variant, .. } => match variant {
            Some(SchemaVariant::Enum) => Icon::List,
            _ => Icon::Braces,
        },
        NodeKind::Interface { .. } => Icon::Code,
        NodeKind::Custom { .. } => unreachable!(),
    })
}

fn container_depth(node: &SceneNode, scene: &Scene) -> usize {
    let mut depth = 0;
    let mut parent = node.parent.as_ref();
    while let Some(parent_id) = parent {
        depth += 1;
        parent = scene
            .nodes
            .get(parent_id)
            .and_then(|node| node.parent.as_ref());
    }
    depth
}

fn palette(scheme: ColorScheme) -> Palette {
    match scheme {
        ColorScheme::Light => Palette {
            canvas: "#ffffff",
            text: "#0f172a",
            muted: "#64748b",
            border: "#475569",
            accent: "#4f46e5",
            warning: "#d97706",
            error: "#dc2626",
            note: "#fef3c7",
        },
    }
}
