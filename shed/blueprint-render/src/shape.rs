/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Node silhouettes shared by layout fitting, routing, and metrics.

use crate::document::CustomShape;
use crate::document::Node;
use crate::document::NodeKind;
use crate::layout::Bounds;
use crate::scene::Point;

/// The silhouette a node is drawn with, used for attachment and containment.
pub(crate) enum Outline {
    Rectangle,
    Ellipse,
    Polygon(Vec<Point>),
}

impl Outline {
    pub(crate) fn contains(&self, bounds: Bounds, point: Point) -> bool {
        match self {
            Self::Rectangle => {
                point.x >= bounds.x
                    && point.x <= bounds.x + bounds.width
                    && point.y >= bounds.y
                    && point.y <= bounds.y + bounds.height
            }
            Self::Ellipse => {
                let center = center(bounds);
                ((point.x - center.x) / (bounds.width / 2.0)).powi(2)
                    + ((point.y - center.y) / (bounds.height / 2.0)).powi(2)
                    <= 1.0
            }
            Self::Polygon(vertices) => {
                vertices
                    .iter()
                    .zip(vertices.iter().cycle().skip(1))
                    .filter(|(start, end)| {
                        (start.y > point.y) != (end.y > point.y)
                            && point.x
                                < start.x
                                    + (point.y - start.y) * (end.x - start.x) / (end.y - start.y)
                    })
                    .count()
                    % 2
                    == 1
            }
        }
    }

    pub(crate) fn contains_bounds(&self, bounds: Bounds, inner: Bounds) -> bool {
        corners(inner)
            .into_iter()
            .all(|corner| self.contains(bounds, corner))
    }

    pub(crate) fn intersects(&self, bounds: Bounds, other: Bounds) -> bool {
        if !bounds.intersects(&other) {
            return false;
        }
        let vertices = match self {
            Self::Rectangle => return true,
            Self::Ellipse => (0..24)
                .map(|step| {
                    let angle = f64::from(step) * std::f64::consts::TAU / 24.0;
                    Point {
                        x: bounds.x + bounds.width / 2.0 * (1.0 + angle.cos()),
                        y: bounds.y + bounds.height / 2.0 * (1.0 + angle.sin()),
                    }
                })
                .collect(),
            Self::Polygon(vertices) => vertices.clone(),
        };
        vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .any(|(start, end)| segment_intersects(other, *start, *end))
            || corners(other)
                .into_iter()
                .any(|corner| self.contains(bounds, corner))
    }
}

pub(crate) fn corners(bounds: Bounds) -> [Point; 4] {
    [
        Point {
            x: bounds.x,
            y: bounds.y,
        },
        Point {
            x: bounds.x + bounds.width,
            y: bounds.y,
        },
        Point {
            x: bounds.x,
            y: bounds.y + bounds.height,
        },
        Point {
            x: bounds.x + bounds.width,
            y: bounds.y + bounds.height,
        },
    ]
}

pub(crate) fn outline(node: &Node, bounds: Bounds) -> Outline {
    let x = bounds.x;
    let y = bounds.y;
    let right = x + bounds.width;
    let bottom = y + bounds.height;
    let hexagon = [
        Point { x: x + 24.0, y },
        Point { x: right - 24.0, y },
        Point {
            x: right,
            y: y + bounds.height / 2.0,
        },
        Point {
            x: right - 24.0,
            y: bottom,
        },
        Point {
            x: x + 24.0,
            y: bottom,
        },
        Point {
            x,
            y: y + bounds.height / 2.0,
        },
    ];
    let diamond = [
        Point {
            x: x + bounds.width / 2.0,
            y,
        },
        Point {
            x: right,
            y: y + bounds.height / 2.0,
        },
        Point {
            x: x + bounds.width / 2.0,
            y: bottom,
        },
        Point {
            x,
            y: y + bounds.height / 2.0,
        },
    ];
    match &node.kind {
        NodeKind::Operation { .. } | NodeKind::Gateway { .. } => Outline::Polygon(hexagon.to_vec()),
        NodeKind::Decision => Outline::Polygon(diamond.to_vec()),
        NodeKind::Artifact { .. } => Outline::Polygon(vec![
            Point { x, y },
            Point { x: right - 24.0, y },
            Point {
                x: right,
                y: y + 24.0,
            },
            Point {
                x: right,
                y: bottom,
            },
            Point { x, y: bottom },
        ]),
        NodeKind::Custom { shape, .. } => match shape {
            CustomShape::Circle => Outline::Ellipse,
            CustomShape::Diamond => Outline::Polygon(diamond.to_vec()),
            CustomShape::Hexagon => Outline::Polygon(hexagon.to_vec()),
            CustomShape::Parallelogram => Outline::Polygon(vec![
                Point { x: x + 20.0, y },
                Point { x: right, y },
                Point {
                    x: right - 20.0,
                    y: bottom,
                },
                Point { x, y: bottom },
            ]),
            CustomShape::Chevron => Outline::Polygon(vec![
                Point { x, y },
                Point { x: right - 24.0, y },
                Point {
                    x: right,
                    y: y + bounds.height / 2.0,
                },
                Point {
                    x: right - 24.0,
                    y: bottom,
                },
                Point { x, y: bottom },
                Point {
                    x: x + 24.0,
                    y: y + bounds.height / 2.0,
                },
            ]),
            CustomShape::Document => Outline::Polygon(vec![
                Point { x, y },
                Point { x: right - 24.0, y },
                Point {
                    x: right,
                    y: y + 24.0,
                },
                Point {
                    x: right,
                    y: bottom,
                },
                Point { x, y: bottom },
            ]),
            CustomShape::Cylinder | CustomShape::Rectangle | CustomShape::RoundedRectangle => {
                Outline::Rectangle
            }
        },
        _ => Outline::Rectangle,
    }
}

pub(crate) fn segment_intersects(bounds: Bounds, start: Point, end: Point) -> bool {
    let mut minimum_time: f64 = 0.0;
    let mut maximum_time: f64 = 1.0;
    for (origin, delta, minimum, maximum) in [
        (start.x, end.x - start.x, bounds.x, bounds.x + bounds.width),
        (start.y, end.y - start.y, bounds.y, bounds.y + bounds.height),
    ] {
        if delta.abs() < f64::EPSILON {
            if origin < minimum || origin > maximum {
                return false;
            }
            continue;
        }
        let first = (minimum - origin) / delta;
        let second = (maximum - origin) / delta;
        minimum_time = minimum_time.max(first.min(second));
        maximum_time = maximum_time.min(first.max(second));
        if minimum_time > maximum_time {
            return false;
        }
    }
    true
}

pub(crate) fn center(bounds: Bounds) -> Point {
    Point {
        x: bounds.x + bounds.width / 2.0,
        y: bounds.y + bounds.height / 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::Bounds;
    use super::Point;
    use super::segment_intersects;

    #[test]
    fn diagonal_segments_intersect_bounds() {
        let bounds = Bounds {
            x: 10.0,
            y: 10.0,
            width: 10.0,
            height: 10.0,
        };
        assert!(segment_intersects(
            bounds,
            Point { x: 0.0, y: 0.0 },
            Point { x: 30.0, y: 30.0 },
        ));
        assert!(!segment_intersects(
            bounds,
            Point { x: 0.0, y: 0.0 },
            Point { x: 5.0, y: 5.0 },
        ));
    }
}
