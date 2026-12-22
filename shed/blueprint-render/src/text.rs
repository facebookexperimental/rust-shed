/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Text placement shared by SVG rendering and layout metrics, measured with
//! the advances of the Inter typeface.

use crate::document::Attribute;
use crate::document::CustomShape;
use crate::document::Node;
use crate::document::NodeKind;
use crate::layout::Bounds;
use crate::scene::Point;
use crate::utils::wrap_text;

mod font_metrics;

use font_metrics::FACES;

pub(crate) struct FontFace {
    weight: u16,
    units_per_em: u16,
    cap_height: i16,
    descender: i16,
    default_advance: u16,
    advances: &'static [(char, u16)],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FontWeight {
    Regular,
    Medium,
    SemiBold,
    Bold,
}

impl FontWeight {
    fn value(self) -> u16 {
        match self {
            Self::Regular => 400,
            Self::Medium => 500,
            Self::SemiBold => 600,
            Self::Bold => 700,
        }
    }

    /// The SVG `font-weight` value, or `None` for the default weight.
    pub(crate) fn svg_value(self) -> Option<u16> {
        match self {
            Self::Regular => None,
            weight => Some(weight.value()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextStyle {
    pub(crate) size: f64,
    pub(crate) weight: FontWeight,
    pub(crate) letter_spacing: f64,
}

pub(crate) const NODE_LABEL: TextStyle = TextStyle {
    size: 14.0,
    weight: FontWeight::SemiBold,
    letter_spacing: 0.0,
};
pub(crate) const RELATIONSHIP_LABEL: TextStyle = TextStyle {
    size: 12.0,
    weight: FontWeight::Medium,
    letter_spacing: 0.0,
};
pub(crate) const MEMBER: TextStyle = RELATIONSHIP_LABEL;
pub(crate) const NOTE: TextStyle = TextStyle {
    size: 12.0,
    weight: FontWeight::Regular,
    letter_spacing: 0.0,
};
const TYPE_BADGE: TextStyle = TextStyle {
    size: 10.0,
    weight: FontWeight::Bold,
    letter_spacing: 0.7,
};
const ACTOR_BADGE: TextStyle = TextStyle {
    letter_spacing: 0.8,
    ..TYPE_BADGE
};
const ATTRIBUTE: TextStyle = TextStyle {
    size: 9.0,
    weight: FontWeight::SemiBold,
    letter_spacing: 0.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextAnchor {
    Start,
    Middle,
}

/// One rendered line of text, positioned by its anchor and baseline.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextLine {
    pub(crate) text: String,
    pub(crate) x: f64,
    pub(crate) baseline: f64,
    pub(crate) anchor: TextAnchor,
    pub(crate) style: TextStyle,
}

impl TextLine {
    /// The inked extent of the line, from cap height to descender.
    pub(crate) fn bounds(&self) -> Bounds {
        let face = face(self.style.weight);
        let scale = self.style.size / f64::from(face.units_per_em);
        let width = text_width(&self.text, self.style);
        let left = match self.anchor {
            TextAnchor::Start => self.x,
            TextAnchor::Middle => self.x - width / 2.0,
        };
        let top = self.baseline - cap_height(self.style);
        Bounds {
            x: left,
            y: top,
            width,
            height: self.baseline - f64::from(face.descender) * scale - top,
        }
    }
}

/// Height of capital letters above the baseline.
pub(crate) fn cap_height(style: TextStyle) -> f64 {
    let face = face(style.weight);
    f64::from(face.cap_height) * style.size / f64::from(face.units_per_em)
}

/// Measures the advance width of a single line of text.
pub(crate) fn text_width(text: &str, style: TextStyle) -> f64 {
    let face = face(style.weight);
    let units: u32 = text
        .chars()
        .map(|character| {
            face.advances
                .binary_search_by_key(&character, |(candidate, _)| *candidate)
                .map_or(face.default_advance, |index| face.advances[index].1)
        })
        .map(u32::from)
        .sum();
    f64::from(units) * style.size / f64::from(face.units_per_em)
        + style.letter_spacing * text.chars().count() as f64
}

/// Selects a face the way CSS font matching does for the available weights.
fn face(weight: FontWeight) -> &'static FontFace {
    let desired = weight.value();
    let at_least = |limit: u16| {
        FACES
            .iter()
            .filter(|face| face.weight >= desired && face.weight <= limit)
            .min_by_key(|face| face.weight)
    };
    let lighter = FACES
        .iter()
        .filter(|face| face.weight < desired)
        .max_by_key(|face| face.weight);
    let heavier = FACES
        .iter()
        .filter(|face| face.weight > desired)
        .min_by_key(|face| face.weight);
    let selected = if desired <= 500 {
        at_least(500).or(lighter).or(heavier)
    } else {
        at_least(u16::MAX).or(lighter)
    };
    selected.expect("font metrics should define at least one face")
}

/// How a node's label wraps; layout sizes nodes for exactly these lines.
pub(crate) fn label_lines(node: &Node) -> Vec<String> {
    match &node.kind {
        NodeKind::Container { .. } | NodeKind::Schema { .. } | NodeKind::Interface { .. } => {
            vec![node.label.clone()]
        }
        NodeKind::Datastore { .. }
        | NodeKind::Service { .. }
        | NodeKind::Queue
        | NodeKind::Artifact { .. }
        | NodeKind::Custom {
            shape:
                CustomShape::Cylinder
                | CustomShape::Document
                | CustomShape::Rectangle
                | CustomShape::RoundedRectangle,
            ..
        } => wrap_text(&node.label, 24),
        _ => wrap_text(&node.label, 18),
    }
}

/// Lines of a node's primary label, or of a container's title.
pub(crate) fn node_label_lines(node: &Node, bounds: Bounds) -> Vec<TextLine> {
    let lines = label_lines(node);
    match &node.kind {
        NodeKind::Container { .. } => vec![TextLine {
            text: node.label.clone(),
            x: bounds.x + 28.0,
            baseline: bounds.y + 28.0,
            anchor: TextAnchor::Start,
            style: NODE_LABEL,
        }],
        NodeKind::Schema { .. } | NodeKind::Interface { .. } => vec![TextLine {
            text: node.label.clone(),
            x: bounds.x + 34.0,
            baseline: bounds.y + 29.0,
            anchor: TextAnchor::Start,
            style: NODE_LABEL,
        }],
        NodeKind::Actor { .. } => {
            let center_x = bounds.x + bounds.width / 2.0;
            lines
                .into_iter()
                .enumerate()
                .map(|(index, text)| TextLine {
                    text,
                    x: center_x,
                    baseline: bounds.y + 108.0 + index as f64 * 18.0,
                    anchor: TextAnchor::Middle,
                    style: NODE_LABEL,
                })
                .collect()
        }
        NodeKind::Operation { .. }
        | NodeKind::Gateway { .. }
        | NodeKind::Decision
        | NodeKind::Custom {
            shape:
                CustomShape::Circle
                | CustomShape::Diamond
                | CustomShape::Hexagon
                | CustomShape::Parallelogram
                | CustomShape::Chevron,
            ..
        } => {
            let center_y = bounds.y + bounds.height / 2.0;
            let first_baseline = center_y - lines.len().saturating_sub(1) as f64 * 9.0 + 18.0;
            centered_lines(lines, bounds, first_baseline)
        }
        NodeKind::Datastore { .. }
        | NodeKind::Custom {
            shape: CustomShape::Cylinder,
            ..
        } => body_label_lines(node, lines, bounds, 54.0),
        _ => body_label_lines(node, lines, bounds, 40.0),
    }
}

fn body_label_lines(
    node: &Node,
    lines: Vec<String>,
    bounds: Bounds,
    body_top: f64,
) -> Vec<TextLine> {
    let footer = if node.attributes.is_empty() {
        0.0
    } else {
        30.0
    };
    let body_height = (bounds.height - body_top - footer).max(18.0);
    let center_y = bounds.y + body_top + body_height / 2.0;
    let first_baseline = center_y - (lines.len().saturating_sub(1) as f64 * 9.0) + 5.0;
    centered_lines(lines, bounds, first_baseline)
}

fn centered_lines(lines: Vec<String>, bounds: Bounds, first_baseline: f64) -> Vec<TextLine> {
    lines
        .into_iter()
        .enumerate()
        .map(|(index, text)| TextLine {
            text,
            x: bounds.x + bounds.width / 2.0,
            baseline: first_baseline + index as f64 * 18.0,
            anchor: TextAnchor::Middle,
            style: NODE_LABEL,
        })
        .collect()
}

/// The pill drawn behind a container title.
pub(crate) fn container_title_pill(node: &Node, bounds: Bounds) -> Bounds {
    Bounds {
        x: bounds.x + 14.0,
        y: bounds.y + 8.0,
        width: (text_width(&node.label, NODE_LABEL) + 28.0).min(bounds.width - 28.0),
        height: 28.0,
    }
}

/// The uppercase node type shown above a label.
pub(crate) fn node_type_label(node: &Node) -> &'static str {
    match &node.kind {
        NodeKind::Actor { .. } => "ACTOR",
        NodeKind::Service { .. } => "SERVICE",
        NodeKind::Operation { .. } => "OPERATION",
        NodeKind::Datastore { .. } => "DATASTORE",
        NodeKind::Queue => "QUEUE",
        NodeKind::Gateway { .. } => "GATEWAY",
        NodeKind::Artifact { .. } => "ARTIFACT",
        NodeKind::Container { .. } => "CONTAINER",
        NodeKind::Decision => "DECISION",
        NodeKind::Schema { .. } => "SCHEMA",
        NodeKind::Interface { .. } => "INTERFACE",
        NodeKind::Custom { .. } => "CUSTOM",
    }
}

/// A node's type badge: an optional icon slot followed by the type label.
pub(crate) struct Badge {
    pub(crate) icon: Option<Bounds>,
    pub(crate) line: TextLine,
}

impl Badge {
    pub(crate) fn bounds(&self) -> Bounds {
        let line = self.line.bounds();
        let Some(icon) = self.icon else {
            return line;
        };
        let x = icon.x.min(line.x);
        let y = icon.y.min(line.y);
        Bounds {
            x,
            y,
            width: (icon.x + icon.width).max(line.x + line.width) - x,
            height: (icon.y + icon.height).max(line.y + line.height) - y,
        }
    }
}

pub(crate) fn node_badge(node: &Node, bounds: Bounds) -> Option<Badge> {
    let type_label = node_type_label(node);
    let centered = |icon_size: f64, gap: f64, icon_y: f64, baseline: f64| {
        let total = icon_size + gap + text_width(type_label, TYPE_BADGE);
        let start_x = bounds.x + (bounds.width - total) / 2.0;
        Badge {
            icon: Some(Bounds {
                x: start_x,
                y: icon_y,
                width: icon_size,
                height: icon_size,
            }),
            line: TextLine {
                text: type_label.to_owned(),
                x: start_x + icon_size + gap,
                baseline,
                anchor: TextAnchor::Start,
                style: TYPE_BADGE,
            },
        }
    };
    match &node.kind {
        NodeKind::Container { .. } | NodeKind::Schema { .. } | NodeKind::Interface { .. } => None,
        NodeKind::Actor { variant } => Some(Badge {
            icon: None,
            line: TextLine {
                text: match variant {
                    Some(variant) => format!("ACTOR · {}", variant.as_str().to_ascii_uppercase()),
                    None => "ACTOR".to_owned(),
                },
                x: bounds.x + bounds.width / 2.0,
                baseline: bounds.y + 82.0,
                anchor: TextAnchor::Middle,
                style: ACTOR_BADGE,
            },
        }),
        NodeKind::Operation { .. }
        | NodeKind::Gateway { .. }
        | NodeKind::Decision
        | NodeKind::Custom {
            shape:
                CustomShape::Circle
                | CustomShape::Diamond
                | CustomShape::Hexagon
                | CustomShape::Parallelogram
                | CustomShape::Chevron,
            ..
        } => {
            let center_y = bounds.y + bounds.height / 2.0;
            let header_y = center_y - label_lines(node).len() as f64 * 9.0 - 12.0;
            Some(centered(16.0, 6.0, header_y - 13.0, header_y))
        }
        NodeKind::Datastore { .. }
        | NodeKind::Custom {
            shape: CustomShape::Cylinder,
            ..
        } => Some(centered(14.0, 5.0, bounds.y + 34.0, bounds.y + 46.0)),
        _ => Some(Badge {
            icon: Some(Bounds {
                x: bounds.x + 14.0,
                y: bounds.y + 11.0,
                width: 16.0,
                height: 16.0,
            }),
            line: TextLine {
                text: type_label.to_owned(),
                x: bounds.x + 36.0,
                baseline: bounds.y + 23.0,
                anchor: TextAnchor::Start,
                style: TYPE_BADGE,
            },
        }),
    }
}

/// Width of the pill drawn for one attribute badge.
pub(crate) fn attribute_badge_width(attribute: &Attribute) -> f64 {
    text_width(attribute.as_str(), ATTRIBUTE) + 18.0
}

pub(crate) fn note_lines(bounds: Bounds, lines: &[String]) -> Vec<TextLine> {
    lines
        .iter()
        .enumerate()
        .map(|(index, text)| TextLine {
            text: text.clone(),
            x: bounds.x + 12.0,
            baseline: bounds.y + 17.0 + index as f64 * 18.0,
            anchor: TextAnchor::Start,
            style: NOTE,
        })
        .collect()
}

pub(crate) fn relationship_label_line(label: &str, position: Point) -> TextLine {
    TextLine {
        text: label.to_owned(),
        x: position.x,
        baseline: position.y,
        anchor: TextAnchor::Middle,
        style: RELATIONSHIP_LABEL,
    }
}
