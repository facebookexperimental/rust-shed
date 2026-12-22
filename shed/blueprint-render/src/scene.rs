/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Render-ready scene construction and layout-quality analysis.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use crate::diagnostics::Diagnostic;
use crate::diagnostics::DiagnosticCode;
use crate::document::Document;
use crate::document::Endpoint;
use crate::document::Identifier;
use crate::document::Node;
use crate::document::NodeKind;
use crate::document::Relationship;
use crate::document::RelationshipType;
use crate::layout::Bounds;
use crate::layout::PositionedGraph;
use crate::shape::Outline;
use crate::shape::center;
use crate::shape::corners;
use crate::shape::outline;
use crate::shape::segment_intersects;
use crate::svg::LineLook;
use crate::svg::line_look;
use crate::text::RELATIONSHIP_LABEL;
use crate::text::cap_height;
use crate::text::container_title_pill;
use crate::text::node_label_lines;
use crate::text::note_lines;
use crate::text::relationship_label_line;
use crate::text::text_width;

mod routing;
mod types;

pub use types::Point;
pub use types::Scene;
pub use types::SceneMetrics;
pub use types::SceneNode;
pub use types::SceneNote;
pub use types::SceneRelationship;

const ROUTE_CONFLICT_PENALTY: f64 = 750.0;
const ENDPOINT_STUB_LENGTH: f64 = 24.0;
const MULTIPLE_OFFSET: f64 = 12.0;
const GEOMETRY_EPSILON: f64 = 0.5;
const OVERLAP_TOLERANCE: f64 = 2.0;
const JOG_LENGTH: f64 = 16.0;
const SHARED_MIN_LENGTH: f64 = 48.0;
const SHARED_MIN_SHARE: f64 = 0.5;
/// Arrowheads closer than this on one node read as a single doubled arrow.
const ARROWHEAD_SPACING: f64 = 24.0;
/// Separate lines may run a little longer than the shared line they replace,
/// but not detour around the scene.
const SEPARATION_MAX_STRETCH: f64 = 1.1;
const BORDER_TOLERANCE: f64 = 8.0;
const BORDER_MIN_LENGTH: f64 = 16.0;
const CROWDED_ENDPOINT_DISTANCE: f64 = 10.0;
const LABEL_CLEARANCE: f64 = 2.0;
const TEXT_CLEARANCE: f64 = 2.0;
const LABEL_GAP: f64 = 8.0;
const LABEL_STEP: f64 = 8.0;
const LABEL_ROOM: [f64; 3] = [4.0, 8.0, 16.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RoutingSide {
    Left,
    Right,
    Top,
    Bottom,
}

/// Builds a render-ready scene from a canonical document and its layout.
pub fn build_scene(document: &Document, graph: &PositionedGraph) -> Result<Scene, Vec<Diagnostic>> {
    let mut nodes = BTreeMap::new();
    for (id, node) in &document.nodes {
        let Some(positioned) = graph.nodes.get(id) else {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::SceneMissingPosition,
                format!("nodes.{id}"),
                format!("Node \"{id}\" has no layout position"),
            )]);
        };
        nodes.insert(
            id.clone(),
            SceneNode {
                id: id.clone(),
                bounds: positioned.bounds,
                parent: positioned.parent.clone(),
                node: node.clone(),
            },
        );
    }

    let containers: Vec<Bounds> = nodes
        .values()
        .filter(|node| matches!(&node.node.kind, NodeKind::Container { .. }))
        .map(|node| node.bounds)
        .collect();
    let blocked: Vec<Bounds> = nodes
        .values()
        .map(|node| match &node.node.kind {
            NodeKind::Container { .. } => container_header_bounds(node),
            _ => node.bounds,
        })
        .chain(graph.notes.iter().map(|note| note.bounds))
        .collect();
    let context = RoutingContext {
        nodes: &nodes,
        blocked: &blocked,
        containers: &containers,
    };
    let mut relationships = BTreeMap::new();
    let mut self_loops = BTreeMap::<Identifier, usize>::new();
    let mut parallel_routes = BTreeMap::<(Identifier, Identifier), usize>::new();
    let mut route_order: Vec<_> = document.relationships.iter().collect();
    route_order.sort_by(|(first_id, first), (second_id, second)| {
        let first_self_loop = first.from.node == first.to.node;
        let second_self_loop = second.from.node == second.to.node;
        first_self_loop
            .cmp(&second_self_loop)
            .then_with(|| {
                relationship_distance(graph, first).total_cmp(&relationship_distance(graph, second))
            })
            .then_with(|| first.from.node.cmp(&second.from.node))
            .then_with(|| first.to.node.cmp(&second.to.node))
            .then_with(|| {
                relationship_type_rank(first.relationship_type)
                    .cmp(&relationship_type_rank(second.relationship_type))
            })
            .then_with(|| first_id.cmp(second_id))
    });
    let reroute_order: Vec<&Identifier> = route_order.iter().map(|(id, _)| *id).collect();
    for (id, relationship) in route_order {
        let self_loop_index = if relationship.from.node == relationship.to.node {
            let index = *self_loops.get(&relationship.from.node).unwrap_or(&0);
            self_loops.insert(relationship.from.node.clone(), index + 1);
            index
        } else {
            0
        };
        let pair = if relationship.from.node <= relationship.to.node {
            (relationship.from.node.clone(), relationship.to.node.clone())
        } else {
            (relationship.to.node.clone(), relationship.from.node.clone())
        };
        let parallel_index = *parallel_routes.get(&pair).unwrap_or(&0);
        parallel_routes.insert(pair, parallel_index + 1);
        let routed: Vec<routing::Routed<'_>> =
            relationships.values().map(routed_relationship).collect();
        let path = match route_between_nodes(&context, relationship, &routed, &[]) {
            Some(path) => path,
            None => {
                let existing_paths: Vec<&[Point]> =
                    routed.iter().map(|routed| routed.path).collect();
                route_relationship(
                    document,
                    graph,
                    id,
                    relationship,
                    self_loop_index,
                    parallel_index,
                    &existing_paths,
                )?
            }
        };
        relationships.insert(
            id.clone(),
            SceneRelationship {
                id: id.clone(),
                from: relationship.from.clone(),
                to: relationship.to.clone(),
                relationship_type: relationship.relationship_type,
                label: relationship.label.clone(),
                bidirectional: relationship.bidirectional,
                attributes: relationship.attributes.clone(),
                path,
                label_position: None,
            },
        );
    }
    // Routes placed early never saw the ones after them; re-route each against
    // everything else once.
    for id in &reroute_order {
        let Some(relationship) = document.relationships.get(*id) else {
            continue;
        };
        let routed: Vec<routing::Routed<'_>> = relationships
            .values()
            .filter(|other: &&SceneRelationship| &other.id != *id)
            .map(routed_relationship)
            .collect();
        let Some(path) = route_between_nodes(&context, relationship, &routed, &[]) else {
            continue;
        };
        if let Some(scene_relationship) = relationships.get_mut(*id) {
            scene_relationship.path = path;
        }
    }
    separate_weak_bundles(&context, document, &reroute_order, &mut relationships);
    balance_splits(&nodes, &blocked, &mut relationships);
    let mut notes = scene_notes(graph);
    let scene_nodes: Vec<&SceneNode> = nodes.values().collect();
    let mut placed_labels: Vec<Bounds> = Vec::new();
    let mut label_positions: Vec<(Identifier, Point)> = Vec::new();
    for relationship in relationships.values() {
        let Some(label) = relationship.label.as_deref() else {
            continue;
        };
        let others: Vec<&[Point]> = relationships
            .values()
            .filter(|other| other.id != relationship.id)
            .map(|other| other.path.as_slice())
            .collect();
        let position = path_label_position(
            &relationship.path,
            label,
            |bounds| {
                label_node_hits(bounds, &scene_nodes, &notes)
                    + label_border_hits(bounds, &scene_nodes)
                    + label_path_hits(bounds, &others)
                    + placed_labels
                        .iter()
                        .filter(|placed| placed.intersects(&bounds))
                        .count()
            },
            |anchor| others.iter().any(|path| on_path(anchor, path)),
        );
        placed_labels.push(label_bounds(label, position));
        label_positions.push((relationship.id.clone(), position));
    }
    for (id, position) in label_positions {
        if let Some(relationship) = relationships.get_mut(&id) {
            relationship.label_position = Some(position);
        }
    }
    let mut min_x = nodes.values().map(|node| node.bounds.x).fold(0.0, f64::min);
    let mut min_y = nodes.values().map(|node| node.bounds.y).fold(0.0, f64::min);
    for point in relationships
        .values()
        .flat_map(|relationship| &relationship.path)
    {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
    }
    for note in &notes {
        min_x = min_x.min(note.bounds.x);
        min_y = min_y.min(note.bounds.y);
    }
    if min_x < 0.0 || min_y < 0.0 {
        let dx = -min_x;
        let dy = -min_y;
        for node in nodes.values_mut() {
            node.bounds.x += dx;
            node.bounds.y += dy;
        }
        for relationship in relationships.values_mut() {
            for point in &mut relationship.path {
                point.x += dx;
                point.y += dy;
            }
            if let Some(label) = &mut relationship.label_position {
                label.x += dx;
                label.y += dy;
            }
        }
        for note in &mut notes {
            note.bounds.x += dx;
            note.bounds.y += dy;
            for point in &mut note.connector {
                point.x += dx;
                point.y += dy;
            }
        }
    }
    let width = nodes
        .values()
        .map(|node| node.bounds.x + node.bounds.width)
        .chain(
            relationships
                .values()
                .flat_map(|relationship| relationship.path.iter().map(|point| point.x)),
        )
        .chain(notes.iter().map(|note| note.bounds.x + note.bounds.width))
        .fold(0.0, f64::max);
    let height = nodes
        .values()
        .map(|node| node.bounds.y + node.bounds.height)
        .chain(
            relationships
                .values()
                .flat_map(|relationship| relationship.path.iter().map(|point| point.y)),
        )
        .chain(notes.iter().map(|note| note.bounds.y + note.bounds.height))
        .fold(0.0, f64::max);

    Ok(Scene {
        title: document.title.clone(),
        description: document.description.clone(),
        color_scheme: document.color_scheme,
        width,
        height,
        nodes,
        relationships,
        notes,
    })
}

/// What every relationship in a scene is routed against.
struct RoutingContext<'a> {
    nodes: &'a BTreeMap<Identifier, SceneNode>,
    blocked: &'a [Bounds],
    containers: &'a [Bounds],
}

impl RoutingContext<'_> {
    fn end(&self, id: &Identifier) -> Option<routing::RouteEnd<'_>> {
        let node = self.nodes.get(id)?;
        Some(routing::RouteEnd {
            id: &node.id,
            node: &node.node,
            bounds: node.bounds,
        })
    }
}

/// Routes a plain node-to-node relationship with the minimum-bend router;
/// self-references and member endpoints keep their dedicated routes.
fn route_between_nodes(
    context: &RoutingContext<'_>,
    relationship: &Relationship,
    routed: &[routing::Routed<'_>],
    kept_apart: &[&Identifier],
) -> Option<Vec<Point>> {
    let (from, to) = (&relationship.from, &relationship.to);
    if from.node == to.node || from.member.is_some() || to.member.is_some() {
        return None;
    }
    routing::route(
        &context.end(&from.node)?,
        &context.end(&to.node)?,
        line_look(
            relationship.relationship_type,
            &relationship.attributes,
            relationship.bidirectional,
        ),
        &routing::Surroundings {
            blocked: context.blocked,
            containers: context.containers,
            routed,
            kept_apart,
        },
    )
}

/// Edges that look alike are routed onto one shared line, but sharing only
/// reads better than separate lines when the shared stretch is most of the
/// shorter edge, every label keeps a stretch of its own edge, and sharing costs
/// no turn, no crossing, and no flat face to attach to. Any group that fails is
/// re-routed apart.
fn separate_weak_bundles(
    context: &RoutingContext<'_>,
    document: &Document,
    order: &[&Identifier],
    relationships: &mut BTreeMap<Identifier, SceneRelationship>,
) {
    let mut settled: BTreeSet<Identifier> = BTreeSet::new();
    for id in order {
        if settled.contains(*id) {
            continue;
        }
        let Some(relationship) = relationships.get(*id) else {
            continue;
        };
        let group: Vec<&Identifier> = order
            .iter()
            .copied()
            .filter(|other| {
                other == id
                    || relationships.get(*other).is_some_and(|other| {
                        bundled(relationship, other)
                            && shared_length(&relationship.path, &other.path) > GEOMETRY_EPSILON
                    })
            })
            .collect();
        if group.len() < 2 {
            continue;
        }
        settled.extend(group.iter().map(|member| (*member).clone()));

        let together: BTreeMap<&Identifier, &[Point]> = group
            .iter()
            .filter_map(|member| Some((*member, relationships.get(*member)?.path.as_slice())))
            .collect();
        // Whoever is routed first takes the best lane, so try each member first.
        let Some((apart, separate)) = (0..group.len())
            .filter_map(|first| {
                let mut order = group.clone();
                order.rotate_left(first);
                let apart = route_apart(context, document, &order, relationships)?;
                let paths: BTreeMap<&Identifier, &[Point]> = apart
                    .iter()
                    .map(|(member, path)| (*member, path.as_slice()))
                    .collect();
                let cost = group_cost(context, &paths, relationships);
                Some((apart, cost))
            })
            .min_by_key(|(_, cost)| {
                (
                    cost.crossings + cost.overlaps + cost.crowded,
                    cost.off_face,
                    cost.bends,
                )
            })
        else {
            continue;
        };
        let shared = group_cost(context, &together, relationships);
        // An arrowhead saved by meeting at one is worth a turn.
        let saved_arrowheads = separate.arrowheads.saturating_sub(shared.arrowheads);
        let costs_nothing = shared.bends <= separate.bends + saved_arrowheads
            && shared.crossings <= separate.crossings
            && shared.off_face <= separate.off_face;
        // Drawing the group apart must not trade one defect for another.
        let separates_cleanly = separate.crossings <= shared.crossings
            && separate.overlaps <= shared.overlaps
            && separate.crowded <= shared.crowded
            && separate.length <= shared.length * SEPARATION_MAX_STRETCH;
        if (costs_nothing && bundle_reads_well(&together, relationships)) || !separates_cleanly {
            continue;
        }
        for (member, path) in apart {
            if let Some(relationship) = relationships.get_mut(member) {
                relationship.path = path;
            }
        }
    }
}

/// Each member of `group` routed again, kept from sharing a line with the
/// rest of the group. `None` when any member can no longer be routed.
fn route_apart<'a>(
    context: &RoutingContext<'_>,
    document: &Document,
    group: &[&'a Identifier],
    relationships: &BTreeMap<Identifier, SceneRelationship>,
) -> Option<BTreeMap<&'a Identifier, Vec<Point>>> {
    let mut apart: BTreeMap<&Identifier, Vec<Point>> = BTreeMap::new();
    for member in group {
        let relationship = document.relationships.get(*member)?;
        // Group members not yet routed apart are about to move, so they are
        // left out rather than avoided where they currently run.
        let routed: Vec<routing::Routed<'_>> = relationships
            .values()
            .filter(|other| &other.id != *member)
            .filter_map(|other| {
                let path = match apart.get(&other.id) {
                    Some(path) => path.as_slice(),
                    None if group.contains(&&other.id) => return None,
                    None => other.path.as_slice(),
                };
                Some(routing::Routed {
                    path,
                    ..routed_relationship(other)
                })
            })
            .collect();
        let kept_apart: Vec<&Identifier> = group
            .iter()
            .copied()
            .filter(|other| other != member)
            .collect();
        let path = route_between_nodes(context, relationship, &routed, &kept_apart)?;
        apart.insert(*member, path);
    }
    Some(apart)
}

struct GroupCost {
    bends: usize,
    crossings: usize,
    /// Stretches drawn on top of a route the group does not bundle with.
    overlaps: usize,
    /// Ends, and arrowheads in particular, that nearly meet another route's
    /// end on the same node.
    crowded: usize,
    /// Ends attached to a corner or slant instead of a flat face.
    off_face: usize,
    /// Distinct arrowheads the group draws on its targets.
    arrowheads: usize,
    length: f64,
}

/// What a group of routes costs to read: their turns, every crossing and
/// overlap they make with each other and the rest of the scene, ends crowding
/// other ends, and corners they meet.
fn group_cost(
    context: &RoutingContext<'_>,
    paths: &BTreeMap<&Identifier, &[Point]>,
    relationships: &BTreeMap<Identifier, SceneRelationship>,
) -> GroupCost {
    let members: Vec<(&SceneRelationship, Vec<Point>)> = paths
        .iter()
        .filter_map(|(id, path)| Some((relationships.get(*id)?, simplify_path(path))))
        .collect();
    let others: Vec<(&SceneRelationship, Vec<Point>)> = relationships
        .values()
        .filter(|other| !paths.contains_key(&other.id))
        .map(|other| (other, simplify_path(&other.path)))
        .collect();
    let crossings_between =
        |(first, first_path): &(&SceneRelationship, Vec<Point>),
         (second, second_path): &(&SceneRelationship, Vec<Point>)| {
            path_crossings(first_path, second_path)
                + end_crossings((first_path, first), (second_path, second))
                + end_crossings((second_path, second), (first_path, first))
        };
    let overlaps_between =
        |(first, first_path): &(&SceneRelationship, Vec<Point>),
         (second, second_path): &(&SceneRelationship, Vec<Point>)| {
            if bundled(first, second) {
                0
            } else {
                path_overlaps(first_path, second_path)
            }
        };
    let pairs = || {
        members.iter().enumerate().flat_map(|(index, member)| {
            others
                .iter()
                .chain(&members[index + 1..])
                .map(move |other| (member, other))
        })
    };
    let crossings = pairs()
        .map(|(member, other)| crossings_between(member, other))
        .sum();
    let overlaps = pairs()
        .map(|(member, other)| overlaps_between(member, other))
        .sum();
    let routes: Vec<(&SceneRelationship, &[Point])> = members
        .iter()
        .chain(&others)
        .map(|(relationship, path)| (*relationship, path.as_slice()))
        .collect();
    let crowded = crowded_endpoints(&routes) + crowded_arrowheads(&routes);
    let off_face = members
        .iter()
        .flat_map(|(relationship, path)| {
            [
                (&relationship.from.node, path.first()),
                (&relationship.to.node, path.last()),
            ]
        })
        .filter(|(node, point)| {
            context
                .end(node)
                .zip(*point)
                .is_some_and(|(end, point)| !routing::meets_flat_face(&end, *point))
        })
        .count();
    GroupCost {
        bends: members
            .iter()
            .map(|(_, path)| path.len().saturating_sub(2))
            .sum(),
        crossings,
        overlaps,
        crowded,
        off_face,
        arrowheads: members
            .iter()
            .filter_map(|(relationship, path)| {
                let tip = path.last()?;
                Some((&relationship.to.node, tip.x.to_bits(), tip.y.to_bits()))
            })
            .collect::<BTreeSet<_>>()
            .len(),
        length: members.iter().map(|(_, path)| path_length(path)).sum(),
    }
}

/// Counts pairs of arrowheads on one node close enough to read as one doubled
/// arrow. Bundled routes meeting at a single arrowhead do not count.
fn crowded_arrowheads(routes: &[(&SceneRelationship, &[Point])]) -> usize {
    let arrowheads: Vec<(&SceneRelationship, &Identifier, Point)> = routes
        .iter()
        .flat_map(|(relationship, path)| {
            [
                (&relationship.to.node, path.last(), true),
                (
                    &relationship.from.node,
                    path.first(),
                    relationship.bidirectional,
                ),
            ]
            .into_iter()
            .filter_map(|(node, point, drawn)| {
                Some((*relationship, node, *point.filter(|_| drawn)?))
            })
        })
        .collect();
    arrowheads
        .iter()
        .enumerate()
        .flat_map(|(index, first)| {
            arrowheads[index + 1..]
                .iter()
                .map(move |second| (first, second))
        })
        .filter(
            |((first, first_node, first_point), (second, second_node, second_point))| {
                let gap = distance(*first_point, *second_point);
                first.id != second.id
                    && first_node == second_node
                    && gap < ARROWHEAD_SPACING
                    && !(gap < GEOMETRY_EPSILON && bundled(first, second))
            },
        )
        .count()
}

/// Whether a shared line reads better than separate ones: every pair that
/// shares a stretch either meets at one arrowhead or shares most of the shorter
/// edge, and every label still has a stretch of its own edge to sit beside.
fn bundle_reads_well(
    paths: &BTreeMap<&Identifier, &[Point]>,
    relationships: &BTreeMap<Identifier, SceneRelationship>,
) -> bool {
    let members: Vec<(&&Identifier, &&[Point])> = paths.iter().collect();
    let one_arrowhead = |first: &Identifier, second: &Identifier| {
        let (Some(first), Some(second)) = (relationships.get(first), relationships.get(second))
        else {
            return false;
        };
        first.to.node == second.to.node && paths[&first.id].last() == paths[&second.id].last()
    };
    let shares_enough = members
        .iter()
        .enumerate()
        .all(|(index, (first_id, first))| {
            members[index + 1..].iter().all(|(second_id, second)| {
                let shared = shared_length(first, second);
                shared <= GEOMETRY_EPSILON
                    || one_arrowhead(first_id, second_id)
                    || (shared >= SHARED_MIN_LENGTH
                        && shared >= SHARED_MIN_SHARE * path_length(first).min(path_length(second)))
            })
        });
    let labels_have_room = members.iter().all(|(id, path)| {
        let Some(label) = relationships
            .get(**id)
            .and_then(|relationship| relationship.label.as_deref())
        else {
            return true;
        };
        let others: Vec<&[Point]> = members
            .iter()
            .filter(|(other, _)| other != id)
            .map(|(_, other)| **other)
            .collect();
        let size = label_bounds(label, Point { x: 0.0, y: 0.0 });
        let (horizontal, vertical) = longest_own_runs(path, &others);
        horizontal >= size.width + 2.0 * LABEL_GAP || vertical >= size.height + 2.0 * LABEL_GAP
    });
    shares_enough && labels_have_room
}

/// Length along which two paths run on top of each other.
fn shared_length(first: &[Point], second: &[Point]) -> f64 {
    let (first, second) = (simplify_path(first), simplify_path(second));
    first
        .windows(2)
        .flat_map(|first| second.windows(2).map(move |second| (first, second)))
        .map(|(first, second)| parallel_overlap(first, second, GEOMETRY_EPSILON))
        .sum()
}

fn path_length(path: &[Point]) -> f64 {
    path.windows(2)
        .map(|segment| segment_length(segment[0], segment[1]))
        .sum()
}

/// The longest horizontal and vertical stretches of `path` that no other path
/// runs on top of.
fn longest_own_runs(path: &[Point], others: &[&[Point]]) -> (f64, f64) {
    let others: Vec<Vec<Point>> = others.iter().map(|other| simplify_path(other)).collect();
    simplify_path(path)
        .windows(2)
        .filter_map(|segment| {
            let direction = axis(segment)?;
            let (low, high, lane) = match direction {
                Axis::Horizontal => (
                    segment[0].x.min(segment[1].x),
                    segment[0].x.max(segment[1].x),
                    segment[0].y,
                ),
                Axis::Vertical => (
                    segment[0].y.min(segment[1].y),
                    segment[0].y.max(segment[1].y),
                    segment[0].x,
                ),
            };
            let mut covered: Vec<(f64, f64)> = others
                .iter()
                .flat_map(|other| other.windows(2))
                .filter_map(|other| {
                    let (other_low, other_high, other_lane) = match axis(other)? {
                        found if found != direction => return None,
                        Axis::Horizontal => (
                            other[0].x.min(other[1].x),
                            other[0].x.max(other[1].x),
                            other[0].y,
                        ),
                        Axis::Vertical => (
                            other[0].y.min(other[1].y),
                            other[0].y.max(other[1].y),
                            other[0].x,
                        ),
                    };
                    ((other_lane - lane).abs() < GEOMETRY_EPSILON)
                        .then(|| (other_low.max(low), other_high.min(high)))
                        .filter(|(start, end)| end > start)
                })
                .collect();
            covered.sort_by(|first, second| first.0.total_cmp(&second.0));
            let (cursor, longest) = covered
                .iter()
                .fold((low, 0.0_f64), |(cursor, longest), (start, end)| {
                    (cursor.max(*end), longest.max(start - cursor))
                });
            Some((direction, longest.max(high - cursor)))
        })
        .fold(
            (0.0, 0.0),
            |(horizontal, vertical), (direction, run)| match direction {
                Axis::Horizontal => (horizontal.max(run), vertical),
                Axis::Vertical => (horizontal, vertical.max(run)),
            },
        )
}

/// A bundle that splits into opposite arms right outside its shared node looks
/// lopsided unless the arms are equally long. Routes are placed one at a time,
/// so only a pass over the finished pair can even them out.
fn balance_splits(
    nodes: &BTreeMap<Identifier, SceneNode>,
    blocked: &[Bounds],
    relationships: &mut BTreeMap<Identifier, SceneRelationship>,
) {
    let ids: Vec<Identifier> = relationships.keys().cloned().collect();
    for (index, first_id) in ids.iter().enumerate() {
        for second_id in &ids[index + 1..] {
            let (first, second) = (&relationships[first_id], &relationships[second_id]);
            if !bundled(first, second) {
                continue;
            }
            let fan_out = first.from.node == second.from.node;
            let shared = if fan_out {
                &first.from.node
            } else {
                &first.to.node
            };
            let Some(node) = nodes.get(shared) else {
                continue;
            };
            // Both paths run outward from the shared node.
            let outward = |path: &[Point]| -> Vec<Point> {
                if fan_out {
                    path.to_vec()
                } else {
                    path.iter().rev().copied().collect()
                }
            };
            let (first_path, second_path) = (outward(&first.path), outward(&second.path));
            let Some(port) = first_path.first().copied() else {
                continue;
            };
            let routes_at_port = relationships
                .values()
                .filter(|other| {
                    other.path.first() == Some(&port) || other.path.last() == Some(&port)
                })
                .count();
            if routes_at_port != 2 {
                continue;
            }
            let end = routing::RouteEnd {
                id: &node.id,
                node: &node.node,
                bounds: node.bounds,
            };
            let Some(balanced) = routing::balance_split(&end, [&first_path, &second_path], blocked)
            else {
                continue;
            };
            for (id, path) in [first_id, second_id].into_iter().zip(balanced) {
                if let Some(relationship) = relationships.get_mut(id) {
                    relationship.path = outward(&path);
                }
            }
        }
    }
}

fn routed_relationship(relationship: &SceneRelationship) -> routing::Routed<'_> {
    routing::Routed {
        id: &relationship.id,
        from: &relationship.from.node,
        to: &relationship.to.node,
        look: look_of(relationship),
        path: &relationship.path,
    }
}

fn relationship_distance(graph: &PositionedGraph, relationship: &Relationship) -> f64 {
    let Some(source) = graph.nodes.get(&relationship.from.node) else {
        return f64::INFINITY;
    };
    let Some(target) = graph.nodes.get(&relationship.to.node) else {
        return f64::INFINITY;
    };
    segment_length(center(source.bounds), center(target.bounds))
}

fn relationship_type_rank(relationship_type: RelationshipType) -> usize {
    match relationship_type {
        RelationshipType::Call => 0,
        RelationshipType::Publish => 1,
        RelationshipType::Consume => 2,
        RelationshipType::Read => 3,
        RelationshipType::Write => 4,
        RelationshipType::Sync => 5,
        RelationshipType::Depends => 6,
        RelationshipType::Implements => 7,
        RelationshipType::Emits => 8,
        RelationshipType::Reference => 9,
    }
}

/// Measures layout quality, including how rendered text sits in the scene.
pub fn measure_scene(scene: &Scene) -> SceneMetrics {
    let nodes: Vec<&SceneNode> = scene.nodes.values().collect();
    let sibling_node_overlaps = nodes
        .iter()
        .enumerate()
        .flat_map(|(index, first)| {
            nodes
                .iter()
                .skip(index + 1)
                .map(move |second| (*first, *second))
        })
        .filter(|(first, second)| {
            first.parent == second.parent && first.bounds.intersects(&second.bounds)
        })
        .count();
    let mut relationship_node_intersections = 0;
    let mut container_header_intersections = 0;
    let mut relationship_note_intersections = 0;
    let mut total_relationship_length = 0.0;
    for relationship in scene.relationships.values() {
        total_relationship_length += relationship
            .path
            .windows(2)
            .map(|segment| segment_length(segment[0], segment[1]))
            .sum::<f64>();
        for node in scene.nodes.values() {
            if node.id == relationship.from.node || node.id == relationship.to.node {
                continue;
            }
            if matches!(&node.node.kind, NodeKind::Container { .. }) {
                if path_intersects(container_header_bounds(node), &relationship.path) {
                    container_header_intersections += 1;
                }
            } else if path_intersects(node.bounds, &relationship.path) {
                relationship_node_intersections += 1;
            }
        }
        relationship_note_intersections += scene
            .notes
            .iter()
            .filter(|note| path_intersects(note.bounds, &relationship.path))
            .count();
    }

    let relationships: Vec<&SceneRelationship> = scene.relationships.values().collect();
    let paths: Vec<Vec<Point>> = relationships
        .iter()
        .map(|relationship| simplify_path(&relationship.path))
        .collect();
    let path_pairs = || {
        (0..paths.len())
            .flat_map(|first| (first + 1..paths.len()).map(move |second| (first, second)))
    };
    let containers: Vec<&SceneNode> = nodes
        .iter()
        .copied()
        .filter(|node| matches!(&node.node.kind, NodeKind::Container { .. }))
        .collect();
    let leaves: Vec<&SceneNode> = nodes
        .iter()
        .copied()
        .filter(|node| !matches!(&node.node.kind, NodeKind::Container { .. }))
        .collect();
    let labels: Vec<Bounds> = relationships
        .iter()
        .filter_map(|relationship| {
            let label = relationship.label.as_deref()?;
            let position = relationship.label_position?;
            Some(label_bounds(label, position))
        })
        .collect();
    let content_area = leaves
        .iter()
        .map(|node| node.bounds.width * node.bounds.height)
        .chain(
            scene
                .notes
                .iter()
                .map(|note| note.bounds.width * note.bounds.height),
        )
        .sum::<f64>();

    SceneMetrics {
        node_count: scene.nodes.len(),
        relationship_count: scene.relationships.len(),
        note_count: scene.notes.len(),
        sibling_node_overlaps,
        relationship_node_intersections,
        relationship_note_intersections,
        container_header_intersections,
        relationship_crossings: path_pairs()
            .map(|(first, second)| path_crossings(&paths[first], &paths[second]))
            .sum(),
        relationship_end_crossings: path_pairs()
            .map(|(first, second)| {
                end_crossings(
                    (&paths[first], relationships[first]),
                    (&paths[second], relationships[second]),
                ) + end_crossings(
                    (&paths[second], relationships[second]),
                    (&paths[first], relationships[first]),
                )
            })
            .sum(),
        relationship_overlaps: path_pairs()
            .filter(|(first, second)| !bundled(relationships[*first], relationships[*second]))
            .map(|(first, second)| path_overlaps(&paths[first], &paths[second]))
            .sum(),
        relationship_bends: paths.iter().map(|path| path.len().saturating_sub(2)).sum(),
        relationship_jogs: paths.iter().map(|path| path_jogs(path)).sum(),
        relationship_border_overlaps: paths
            .iter()
            .flat_map(|path| containers.iter().map(move |container| (path, container)))
            .map(|(path, container)| border_overlaps(path, container.bounds))
            .sum(),
        crowded_endpoints: crowded_endpoints(
            &relationships
                .iter()
                .map(|relationship| (*relationship, relationship.path.as_slice()))
                .collect::<Vec<_>>(),
        ),
        label_node_overlaps: labels
            .iter()
            .map(|label| label_node_hits(*label, &nodes, &scene.notes))
            .sum(),
        label_border_overlaps: labels
            .iter()
            .map(|label| label_border_hits(*label, &nodes))
            .sum(),
        label_relationship_overlaps: labels
            .iter()
            .map(|label| {
                label_path_hits(*label, &paths.iter().map(Vec::as_slice).collect::<Vec<_>>())
            })
            .sum(),
        label_label_overlaps: labels
            .iter()
            .enumerate()
            .flat_map(|(index, first)| {
                labels
                    .iter()
                    .skip(index + 1)
                    .map(move |second| (first, second))
            })
            .filter(|(first, second)| first.intersects(second))
            .count(),
        text_overflows: nodes
            .iter()
            .map(|node| node_text_overflows(node))
            .sum::<usize>()
            + scene
                .notes
                .iter()
                .flat_map(|note| {
                    note_lines(note.bounds, &note.lines)
                        .into_iter()
                        .map(move |line| (note, line))
                })
                .filter(|(note, line)| {
                    !note
                        .bounds
                        .contains(&inflate(line.bounds(), TEXT_CLEARANCE))
                })
                .count(),
        total_relationship_length,
        canvas_aspect_ratio: if scene.width == 0.0 || scene.height == 0.0 {
            1.0
        } else {
            scene.width.max(scene.height) / scene.width.min(scene.height)
        },
        content_area_ratio: if scene.width == 0.0 || scene.height == 0.0 {
            0.0
        } else {
            content_area / (scene.width * scene.height)
        },
    }
}

/// Drops repeated points and merges collinear segments.
fn simplify_path(path: &[Point]) -> Vec<Point> {
    let mut simplified: Vec<Point> = Vec::with_capacity(path.len());
    for point in path {
        if simplified
            .last()
            .is_some_and(|last| segment_length(*last, *point) < GEOMETRY_EPSILON)
        {
            continue;
        }
        if let [.., before, last] = simplified.as_slice()
            && cross(
                Point {
                    x: last.x - before.x,
                    y: last.y - before.y,
                },
                Point {
                    x: point.x - last.x,
                    y: point.y - last.y,
                },
            )
            .abs()
                < GEOMETRY_EPSILON
        {
            simplified.pop();
        }
        simplified.push(*point);
    }
    simplified
}

/// Counts segments of one path running across the stretch the router keeps
/// clear at either end of `other`. One-way routes sharing that end in the same
/// role are bundled there, so joining is expected.
fn end_crossings(
    (path, relationship): (&[Point], &SceneRelationship),
    (other, other_relationship): (&[Point], &SceneRelationship),
) -> usize {
    let ([first, second, ..], [.., before_last, last]) = (other, other) else {
        return 0;
    };
    let mates = bundled(relationship, other_relationship);
    let shares_source = mates && relationship.from.node == other_relationship.from.node;
    let shares_target = mates && relationship.to.node == other_relationship.to.node;
    [
        (shares_source, *second, *first),
        (shares_target, *before_last, *last),
    ]
    .into_iter()
    .filter(|(shared, ..)| !shared)
    .map(|(_, from, tip)| {
        let zone = routing::end_zone(from, tip, routing::END_ZONE_LENGTH);
        path.windows(2)
            .filter(|segment| {
                axis(segment).is_some()
                    && axis(segment) != axis(&[from, tip])
                    && routing::crosses(zone, segment[0], segment[1])
            })
            .count()
    })
    .sum()
}

/// Counts perpendicular crossings strictly inside segments of both paths.
fn path_crossings(first: &[Point], second: &[Point]) -> usize {
    first
        .windows(2)
        .flat_map(|first| second.windows(2).map(move |second| (first, second)))
        .filter(|(first, second)| {
            let (horizontal, vertical) = match (axis(first), axis(second)) {
                (Some(Axis::Horizontal), Some(Axis::Vertical)) => (first, second),
                (Some(Axis::Vertical), Some(Axis::Horizontal)) => (second, first),
                _ => return false,
            };
            strictly_between(vertical[0].x, horizontal[0].x, horizontal[1].x)
                && strictly_between(horizontal[0].y, vertical[0].y, vertical[1].y)
        })
        .count()
}

/// Counts parallel segment pairs that run on top of each other.
fn path_overlaps(first: &[Point], second: &[Point]) -> usize {
    first
        .windows(2)
        .flat_map(|first| second.windows(2).map(move |second| (first, second)))
        .filter(|(first, second)| {
            parallel_overlap(first, second, OVERLAP_TOLERANCE) > OVERLAP_TOLERANCE
        })
        .count()
}

/// Length along which two parallel segments no further apart than `tolerance` run side by side.
fn parallel_overlap(first: &[Point], second: &[Point], tolerance: f64) -> f64 {
    let (offset, first_span, second_span) = match (axis(first), axis(second)) {
        (Some(Axis::Horizontal), Some(Axis::Horizontal)) => (
            (first[0].y - second[0].y).abs(),
            (first[0].x, first[1].x),
            (second[0].x, second[1].x),
        ),
        (Some(Axis::Vertical), Some(Axis::Vertical)) => (
            (first[0].x - second[0].x).abs(),
            (first[0].y, first[1].y),
            (second[0].y, second[1].y),
        ),
        _ => return 0.0,
    };
    if offset > tolerance {
        return 0.0;
    }
    span_overlap(first_span, second_span)
}

/// Counts short interior segments, which read as kinks rather than turns.
fn path_jogs(path: &[Point]) -> usize {
    let segments = path.len().saturating_sub(1);
    path.windows(2)
        .skip(1)
        .take(segments.saturating_sub(2))
        .filter(|segment| segment_length(segment[0], segment[1]) < JOG_LENGTH)
        .count()
}

/// Counts path segments that run along one of a container's border lines.
fn border_overlaps(path: &[Point], bounds: Bounds) -> usize {
    let [top_left, top_right, bottom_left, bottom_right] = corners(bounds);
    let borders = [
        [top_left, top_right],
        [bottom_left, bottom_right],
        [top_left, bottom_left],
        [top_right, bottom_right],
    ];
    path.windows(2)
        .flat_map(|segment| borders.iter().map(move |border| (segment, border)))
        .filter(|(segment, border)| {
            parallel_overlap(segment, border.as_slice(), BORDER_TOLERANCE) > BORDER_MIN_LENGTH
        })
        .count()
}

fn look_of(relationship: &SceneRelationship) -> LineLook {
    line_look(
        relationship.relationship_type,
        &relationship.attributes,
        relationship.bidirectional,
    )
}

/// Whether two relationships may share a stretch of path: both are one-way and
/// drawn alike, and they leave the same node or enter the same node without
/// connecting the same pair.
fn bundled(first: &SceneRelationship, second: &SceneRelationship) -> bool {
    let same_pair = (first.from.node == second.from.node && first.to.node == second.to.node)
        || (first.from.node == second.to.node && first.to.node == second.from.node);
    look_of(first) == look_of(second)
        && !first.bidirectional
        && !second.bidirectional
        && !same_pair
        && (first.from.node == second.from.node || first.to.node == second.to.node)
}

/// Counts pairs of relationship ends on one node that are close but not
/// together, or together without forming a bundle.
fn crowded_endpoints(routes: &[(&SceneRelationship, &[Point])]) -> usize {
    let endpoints: Vec<(&SceneRelationship, &Identifier, Point)> = routes
        .iter()
        .flat_map(|(relationship, path)| {
            [
                (&relationship.from.node, path.first()),
                (&relationship.to.node, path.last()),
            ]
            .into_iter()
            .filter_map(|(node, point)| Some((*relationship, node, *point?)))
        })
        .collect();
    endpoints
        .iter()
        .enumerate()
        .flat_map(|(index, first)| {
            endpoints
                .iter()
                .skip(index + 1)
                .map(move |second| (first, second))
        })
        .filter(
            |((first, first_node, first_point), (second, second_node, second_point))| {
                let gap = distance(*first_point, *second_point);
                first.id != second.id
                    && first_node == second_node
                    && gap < CROWDED_ENDPOINT_DISTANCE
                    && !(gap < GEOMETRY_EPSILON && bundled(first, second))
            },
        )
        .count()
}

/// Counts label lines that do not fit inside the shape they are drawn in.
fn node_text_overflows(node: &SceneNode) -> usize {
    let mut front = node.bounds;
    if node.node.multiple {
        front.width -= MULTIPLE_OFFSET;
        front.height -= MULTIPLE_OFFSET;
    }
    let lines = node_label_lines(&node.node, front);
    if matches!(&node.node.kind, NodeKind::Container { .. }) {
        let pill = container_title_pill(&node.node, node.bounds);
        return lines
            .iter()
            .filter(|line| !pill.contains(&inflate(line.bounds(), TEXT_CLEARANCE)))
            .count();
    }
    let outline = outline(&node.node, front);
    lines
        .iter()
        .filter(|line| !outline.contains_bounds(front, inflate(line.bounds(), TEXT_CLEARANCE)))
        .count()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

fn axis(segment: &[Point]) -> Option<Axis> {
    if (segment[0].y - segment[1].y).abs() < GEOMETRY_EPSILON {
        Some(Axis::Horizontal)
    } else if (segment[0].x - segment[1].x).abs() < GEOMETRY_EPSILON {
        Some(Axis::Vertical)
    } else {
        None
    }
}

fn strictly_between(value: f64, start: f64, end: f64) -> bool {
    value > start.min(end) + GEOMETRY_EPSILON && value < start.max(end) - GEOMETRY_EPSILON
}

fn span_overlap(first: (f64, f64), second: (f64, f64)) -> f64 {
    (first.0.max(first.1).min(second.0.max(second.1))
        - first.0.min(first.1).max(second.0.min(second.1)))
    .max(0.0)
}

fn distance(first: Point, second: Point) -> f64 {
    ((second.x - first.x).powi(2) + (second.y - first.y).powi(2)).sqrt()
}

fn inflate(bounds: Bounds, amount: f64) -> Bounds {
    Bounds {
        x: bounds.x - amount,
        y: bounds.y - amount,
        width: bounds.width + amount * 2.0,
        height: bounds.height + amount * 2.0,
    }
}

/// Where a centered label reads best: beside a straight run of its path,
/// clear of everything else, with room around it, and as close to the
/// middle of the relationship as that allows.
///
/// `collisions` counts what a label box touches apart from its own path. The
/// room around a label ignores the segment it sits beside, but not the rest of
/// its path, so labels stay clear of their own bends.
///
/// `shared` tells whether a point of the path is also drawn by another
/// relationship; labels avoid such stretches so they name a single branch.
fn path_label_position(
    path: &[Point],
    label: &str,
    collisions: impl Fn(Bounds) -> usize,
    shared: impl Fn(Point) -> bool,
) -> Point {
    let path = simplify_path(path);
    let Some(&first) = path.first() else {
        return Point { x: 0.0, y: 0.0 };
    };
    let total = path
        .windows(2)
        .map(|segment| segment_length(segment[0], segment[1]))
        .sum::<f64>();
    let width = text_width(label, RELATIONSHIP_LABEL);
    let height = label_bounds(label, first).height;
    let mut best: Option<(f64, Point)> = None;
    let mut travelled = 0.0;
    for (index, segment) in path.windows(2).enumerate() {
        let (start, end) = (segment[0], segment[1]);
        let own_hits = |bounds: Bounds, include_segment: bool| {
            path.windows(2)
                .enumerate()
                .filter(|(other, piece)| {
                    (include_segment || *other != index)
                        && segment_intersects(bounds, piece[0], piece[1])
                })
                .count()
        };
        let length = segment_length(start, end);
        let horizontal = axis(segment) == Some(Axis::Horizontal);
        let extent = if horizontal { width } else { height };
        let steps = (length / (LABEL_STEP * 2.0)).ceil().max(1.0) * 2.0;
        for step in 0..=steps as usize {
            let along = length * step as f64 / steps;
            let anchor = Point {
                x: start.x + (end.x - start.x) * along / length.max(GEOMETRY_EPSILON),
                y: start.y + (end.y - start.y) * along / length.max(GEOMETRY_EPSILON),
            };
            let distance = travelled + along;
            let overhang = (extent / 2.0 - along.min(length - along)).max(0.0);
            let on_stub = distance.min(total - distance) < ENDPOINT_STUB_LENGTH;
            let position_cost = overhang * 4.0
                + if on_stub { 200.0 } else { 0.0 }
                + if shared(anchor) { 300.0 } else { 0.0 }
                + (distance - total / 2.0).abs() / 4.0;
            for (preference, position) in label_sides(anchor, horizontal, width)
                .into_iter()
                .enumerate()
            {
                let bounds = label_bounds(label, position);
                let hits = collisions(bounds) + own_hits(bounds, true);
                let crowding = LABEL_ROOM
                    .iter()
                    .map(|room| {
                        let room = inflate(bounds, *room);
                        collisions(room) + own_hits(room, false)
                    })
                    .sum::<usize>();
                let cost = hits as f64 * 1000.0
                    + crowding as f64 * 15.0
                    + position_cost
                    + preference as f64;
                if best.is_none_or(|(best_cost, _)| cost < best_cost) {
                    best = Some((cost, position));
                }
            }
        }
        travelled += length;
    }
    best.map_or(first, |(_, position)| position)
}

/// Label positions on either side of a point on a segment: above then below a
/// horizontal one, right then left of a vertical one.
fn label_sides(anchor: Point, horizontal: bool, width: f64) -> [Point; 2] {
    if horizontal {
        [
            Point {
                x: anchor.x,
                y: anchor.y - 10.0,
            },
            Point {
                x: anchor.x,
                y: anchor.y + LABEL_GAP + cap_height(RELATIONSHIP_LABEL),
            },
        ]
    } else {
        let offset = LABEL_GAP + width / 2.0;
        let y = anchor.y + cap_height(RELATIONSHIP_LABEL) / 2.0;
        [
            Point {
                x: anchor.x + offset,
                y,
            },
            Point {
                x: anchor.x - offset,
                y,
            },
        ]
    }
}

fn on_path(point: Point, path: &[Point]) -> bool {
    path.windows(2).any(|segment| {
        let (start, end) = (segment[0], segment[1]);
        let within = |value: f64, low: f64, high: f64| {
            value >= low.min(high) - GEOMETRY_EPSILON && value <= low.max(high) + GEOMETRY_EPSILON
        };
        within(point.x, start.x, end.x)
            && within(point.y, start.y, end.y)
            && ((start.x - end.x).abs() < GEOMETRY_EPSILON
                || (start.y - end.y).abs() < GEOMETRY_EPSILON)
    })
}

fn label_bounds(label: &str, position: Point) -> Bounds {
    inflate(
        relationship_label_line(label, position).bounds(),
        LABEL_CLEARANCE,
    )
}

/// Leaf nodes, notes, and container titles a label covers.
fn label_node_hits(label: Bounds, nodes: &[&SceneNode], notes: &[SceneNote]) -> usize {
    nodes
        .iter()
        .filter(|node| match &node.node.kind {
            NodeKind::Container { .. } => {
                container_title_pill(&node.node, node.bounds).intersects(&label)
            }
            _ => outline(&node.node, node.bounds).intersects(node.bounds, label),
        })
        .count()
        + notes
            .iter()
            .filter(|note| note.bounds.intersects(&label))
            .count()
}

/// Container borders a label straddles.
fn label_border_hits(label: Bounds, nodes: &[&SceneNode]) -> usize {
    nodes
        .iter()
        .filter(|node| matches!(&node.node.kind, NodeKind::Container { .. }))
        .filter(|container| {
            container.bounds.intersects(&label) && !container.bounds.contains(&label)
        })
        .count()
}

fn label_path_hits(label: Bounds, paths: &[&[Point]]) -> usize {
    paths
        .iter()
        .filter(|path| path_intersects(label, path))
        .count()
}

fn segment_length(start: Point, end: Point) -> f64 {
    (end.x - start.x).abs() + (end.y - start.y).abs()
}

fn route_relationship(
    document: &Document,
    graph: &PositionedGraph,
    relationship_id: &Identifier,
    relationship: &Relationship,
    self_loop_index: usize,
    parallel_index: usize,
    existing_paths: &[&[Point]],
) -> Result<Vec<Point>, Vec<Diagnostic>> {
    let from = &relationship.from;
    let to = &relationship.to;
    let Some(source) = graph.nodes.get(&from.node) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::SceneMissingPosition,
            format!("nodes.{}", from.node),
            "Relationship source has no layout position",
        )]);
    };
    let Some(target) = graph.nodes.get(&to.node) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::SceneMissingPosition,
            format!("nodes.{}", to.node),
            "Relationship target has no layout position",
        )]);
    };

    if from.node == to.node {
        let right = source.bounds.x + source.bounds.width;
        let top = source.bounds.y;
        let offset = 28.0 + self_loop_index as f64 * 18.0;
        return Ok(vec![
            Point {
                x: right,
                y: top + source.bounds.height / 2.0,
            },
            Point {
                x: right + offset,
                y: top + source.bounds.height / 2.0,
            },
            Point {
                x: right + offset,
                y: top - offset,
            },
            Point {
                x: source.bounds.x + source.bounds.width / 2.0,
                y: top - offset,
            },
            Point {
                x: source.bounds.x + source.bounds.width / 2.0,
                y: top,
            },
        ]);
    }

    let obstacles: Vec<Bounds> = document
        .nodes
        .iter()
        .filter(|(id, _)| *id != &from.node && *id != &to.node)
        .filter_map(|(id, node)| {
            let positioned = graph.nodes.get(id)?;
            if matches!(&node.kind, NodeKind::Container { .. }) {
                Some(container_header_bounds(&SceneNode {
                    id: id.clone(),
                    bounds: positioned.bounds,
                    parent: positioned.parent.clone(),
                    node: node.clone(),
                }))
            } else {
                Some(positioned.bounds)
            }
        })
        .chain(graph.notes.iter().map(|note| note.bounds))
        .collect();

    let source_center = center(source.bounds);
    let target_center = center(target.bounds);
    let (source_side, target_side, horizontal) = preferred_routing_sides(
        source_center,
        target_center,
        from.member.is_some() || to.member.is_some(),
    );
    let source_offset =
        connection_offset(document, graph, relationship_id, &from.node, source_side);
    let target_offset = connection_offset(document, graph, relationship_id, &to.node, target_side);
    let lane = lane_offset(parallel_index);
    let margin = 24.0 + lane.abs();
    let top = source.bounds.y.min(target.bounds.y) - margin;
    let bottom = (source.bounds.y + source.bounds.height)
        .max(target.bounds.y + target.bounds.height)
        + margin;
    let left = source.bounds.x.min(target.bounds.x) - margin;
    let right =
        (source.bounds.x + source.bounds.width).max(target.bounds.x + target.bounds.width) + margin;
    let mut candidates = vec![route_direct_horizontal(
        document,
        source.bounds,
        target.bounds,
        from,
        to,
        source_offset,
        target_offset,
        lane,
    )];
    if from.member.is_none() && to.member.is_none() {
        candidates.push(route_direct_vertical(
            document,
            source.bounds,
            target.bounds,
            from,
            to,
            source_offset,
            target_offset,
            lane,
        ));
    }
    let mut horizontal_lanes: Vec<f64> = obstacles
        .iter()
        .flat_map(|obstacle| [obstacle.y - margin, obstacle.y + obstacle.height + margin])
        .chain([top, bottom])
        .collect();
    horizontal_lanes.sort_by(f64::total_cmp);
    horizontal_lanes.dedup_by(|first, second| (*first - *second).abs() < 0.1);
    for route_y in horizontal_lanes {
        candidates.push(route_from_horizontal_ports_via_lane(
            document,
            source.bounds,
            target.bounds,
            from,
            to,
            source_offset,
            target_offset,
            route_y,
        ));
        if from.member.is_none() && to.member.is_none() {
            candidates.push(route_via_horizontal_lane(
                document,
                source.bounds,
                target.bounds,
                from,
                to,
                source_offset,
                target_offset,
                route_y,
            ));
        }
    }
    let mut vertical_lanes: Vec<f64> = obstacles
        .iter()
        .flat_map(|obstacle| [obstacle.x - margin, obstacle.x + obstacle.width + margin])
        .chain([left, right])
        .collect();
    vertical_lanes.sort_by(f64::total_cmp);
    vertical_lanes.dedup_by(|first, second| (*first - *second).abs() < 0.1);
    for route_x in vertical_lanes {
        if from.member.is_none() && to.member.is_none() {
            candidates.push(route_from_vertical_ports_via_lane(
                document,
                source.bounds,
                target.bounds,
                from,
                to,
                source_offset,
                target_offset,
                route_x,
            ));
        }
        candidates.push(route_via_vertical_lane(
            document,
            source.bounds,
            target.bounds,
            from,
            to,
            source_offset,
            target_offset,
            route_x,
        ));
    }
    candidates
        .into_iter()
        .filter(|candidate| !path_backtracks(candidate))
        .min_by(|first, second| {
            route_score(first, &obstacles, existing_paths, horizontal).total_cmp(&route_score(
                second,
                &obstacles,
                existing_paths,
                horizontal,
            ))
        })
        .ok_or_else(|| {
            vec![Diagnostic::error(
                DiagnosticCode::SceneRouteFailed,
                "relationships",
                "No relationship route could be constructed",
            )]
        })
}

fn path_backtracks(path: &[Point]) -> bool {
    path.windows(3).any(|points| {
        let first_x = points[1].x - points[0].x;
        let first_y = points[1].y - points[0].y;
        let second_x = points[2].x - points[1].x;
        let second_y = points[2].y - points[1].y;
        (first_x == 0.0 && second_x == 0.0 && first_y * second_y < 0.0)
            || (first_y == 0.0 && second_y == 0.0 && first_x * second_x < 0.0)
    })
}

fn container_header_bounds(node: &SceneNode) -> Bounds {
    let pill = container_title_pill(&node.node, node.bounds);
    Bounds {
        x: pill.x - 6.0,
        y: pill.y - 4.0,
        width: pill.width + 12.0,
        height: pill.height + 4.0,
    }
}

fn preferred_routing_sides(
    source: Point,
    target: Point,
    require_horizontal: bool,
) -> (RoutingSide, RoutingSide, bool) {
    let horizontal =
        require_horizontal || (target.x - source.x).abs() >= (target.y - source.y).abs();
    if horizontal {
        if target.x >= source.x {
            (RoutingSide::Right, RoutingSide::Left, true)
        } else {
            (RoutingSide::Left, RoutingSide::Right, true)
        }
    } else if target.y >= source.y {
        (RoutingSide::Bottom, RoutingSide::Top, false)
    } else {
        (RoutingSide::Top, RoutingSide::Bottom, false)
    }
}

fn connection_offset(
    document: &Document,
    graph: &PositionedGraph,
    relationship_id: &Identifier,
    node_id: &Identifier,
    side: RoutingSide,
) -> f64 {
    let mut connections: Vec<_> = document
        .relationships
        .iter()
        .filter_map(|(id, relationship)| {
            if relationship.from.node == relationship.to.node {
                return None;
            }
            let source = graph.nodes.get(&relationship.from.node)?;
            let target = graph.nodes.get(&relationship.to.node)?;
            let (source_side, target_side, _) = preferred_routing_sides(
                center(source.bounds),
                center(target.bounds),
                relationship.from.member.is_some() || relationship.to.member.is_some(),
            );
            let matches_side = (&relationship.from.node == node_id && source_side == side)
                || (&relationship.to.node == node_id && target_side == side);
            matches_side.then_some((id, relationship))
        })
        .collect();
    connections.sort_by(|(first_id, first), (second_id, second)| {
        relationship_type_rank(first.relationship_type)
            .cmp(&relationship_type_rank(second.relationship_type))
            .then_with(|| first.from.node.cmp(&second.from.node))
            .then_with(|| first.to.node.cmp(&second.to.node))
            .then_with(|| first_id.cmp(second_id))
    });
    let Some(index) = connections
        .iter()
        .position(|(candidate, _)| *candidate == relationship_id)
    else {
        return 0.0;
    };
    (index as f64 - (connections.len().saturating_sub(1) as f64 / 2.0)) * 14.0
}

fn route_direct_horizontal(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    lane_offset: f64,
) -> Vec<Point> {
    let source_side = if center(target_bounds).x >= center(source_bounds).x {
        RoutingSide::Right
    } else {
        RoutingSide::Left
    };
    let target_side = if source_side == RoutingSide::Right {
        RoutingSide::Left
    } else {
        RoutingSide::Right
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    let route_y = (source.y + target.y) / 2.0 + lane_offset;
    vec![
        source,
        source_stub,
        Point {
            x: source_stub.x,
            y: route_y,
        },
        Point {
            x: target_stub.x,
            y: route_y,
        },
        target_stub,
        target,
    ]
}

fn route_direct_vertical(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    lane_offset: f64,
) -> Vec<Point> {
    let source_side = if center(target_bounds).y >= center(source_bounds).y {
        RoutingSide::Bottom
    } else {
        RoutingSide::Top
    };
    let target_side = if source_side == RoutingSide::Bottom {
        RoutingSide::Top
    } else {
        RoutingSide::Bottom
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    let route_x = (source.x + target.x) / 2.0 + lane_offset;
    vec![
        source,
        source_stub,
        Point {
            x: route_x,
            y: source_stub.y,
        },
        Point {
            x: route_x,
            y: target_stub.y,
        },
        target_stub,
        target,
    ]
}

fn route_via_horizontal_lane(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    route_y: f64,
) -> Vec<Point> {
    let source_side = if route_y < center(source_bounds).y {
        RoutingSide::Top
    } else {
        RoutingSide::Bottom
    };
    let target_side = if route_y < center(target_bounds).y {
        RoutingSide::Top
    } else {
        RoutingSide::Bottom
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    vec![
        source,
        source_stub,
        Point {
            x: source_stub.x,
            y: route_y,
        },
        Point {
            x: target_stub.x,
            y: route_y,
        },
        target_stub,
        target,
    ]
}

fn route_from_horizontal_ports_via_lane(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    route_y: f64,
) -> Vec<Point> {
    let source_side = if center(target_bounds).x >= center(source_bounds).x {
        RoutingSide::Right
    } else {
        RoutingSide::Left
    };
    let target_side = if source_side == RoutingSide::Right {
        RoutingSide::Left
    } else {
        RoutingSide::Right
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    vec![
        source,
        source_stub,
        Point {
            x: source_stub.x,
            y: route_y,
        },
        Point {
            x: target_stub.x,
            y: route_y,
        },
        target_stub,
        target,
    ]
}

fn route_via_vertical_lane(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    route_x: f64,
) -> Vec<Point> {
    let source_side = if route_x < center(source_bounds).x {
        RoutingSide::Left
    } else {
        RoutingSide::Right
    };
    let target_side = if route_x < center(target_bounds).x {
        RoutingSide::Left
    } else {
        RoutingSide::Right
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    vec![
        source,
        source_stub,
        Point {
            x: route_x,
            y: source_stub.y,
        },
        Point {
            x: route_x,
            y: target_stub.y,
        },
        target_stub,
        target,
    ]
}

fn route_from_vertical_ports_via_lane(
    document: &Document,
    source_bounds: Bounds,
    target_bounds: Bounds,
    from: &Endpoint,
    to: &Endpoint,
    source_offset: f64,
    target_offset: f64,
    route_x: f64,
) -> Vec<Point> {
    let source_side = if center(target_bounds).y >= center(source_bounds).y {
        RoutingSide::Bottom
    } else {
        RoutingSide::Top
    };
    let target_side = if source_side == RoutingSide::Bottom {
        RoutingSide::Top
    } else {
        RoutingSide::Bottom
    };
    let source = endpoint_point(document, source_bounds, from, source_side, source_offset);
    let target = endpoint_point(document, target_bounds, to, target_side, target_offset);
    let source_stub = outward_point(source, source_side, ENDPOINT_STUB_LENGTH);
    let target_stub = outward_point(target, target_side, ENDPOINT_STUB_LENGTH);
    vec![
        source,
        source_stub,
        Point {
            x: route_x,
            y: source_stub.y,
        },
        Point {
            x: route_x,
            y: target_stub.y,
        },
        target_stub,
        target,
    ]
}

fn outward_point(point: Point, side: RoutingSide, distance: f64) -> Point {
    match side {
        RoutingSide::Left => Point {
            x: point.x - distance,
            y: point.y,
        },
        RoutingSide::Right => Point {
            x: point.x + distance,
            y: point.y,
        },
        RoutingSide::Top => Point {
            x: point.x,
            y: point.y - distance,
        },
        RoutingSide::Bottom => Point {
            x: point.x,
            y: point.y + distance,
        },
    }
}

fn lane_offset(index: usize) -> f64 {
    if index == 0 {
        return 0.0;
    }
    let distance = index.div_ceil(2) as f64 * 14.0;
    if index % 2 == 1 { distance } else { -distance }
}

fn route_score(
    path: &[Point],
    obstacles: &[Bounds],
    existing_paths: &[&[Point]],
    prefer_horizontal: bool,
) -> f64 {
    let intersections = obstacles
        .iter()
        .filter(|obstacle| path_intersects(**obstacle, path))
        .count();
    let length = path
        .windows(2)
        .map(|segment| (segment[1].x - segment[0].x).abs() + (segment[1].y - segment[0].y).abs())
        .sum::<f64>();
    let first_segment_horizontal = path.get(1).is_some_and(|second| path[0].y == second.y);
    let conflicts = existing_paths
        .iter()
        .map(|existing| path_conflicts(path, existing))
        .sum::<usize>();
    intersections as f64 * 1_000_000.0
        + conflicts as f64 * ROUTE_CONFLICT_PENALTY
        + length
        + if first_segment_horizontal == prefer_horizontal {
            0.0
        } else {
            1.0
        }
}

fn path_conflicts(first: &[Point], second: &[Point]) -> usize {
    first
        .windows(2)
        .flat_map(|first_segment| {
            second
                .windows(2)
                .filter(move |second_segment| segments_conflict(first_segment, second_segment))
        })
        .count()
}

fn segments_conflict(first: &[Point], second: &[Point]) -> bool {
    let (a, b) = (first[0], first[1]);
    let (c, d) = (second[0], second[1]);
    let first_vertical = a.x == b.x;
    let second_vertical = c.x == d.x;
    if first_vertical && second_vertical {
        return a.x == c.x && ranges_overlap(a.y, b.y, c.y, d.y);
    }
    if !first_vertical && !second_vertical {
        return a.y == c.y && ranges_overlap(a.x, b.x, c.x, d.x);
    }
    let (vertical_start, vertical_end, horizontal_start, horizontal_end) = if first_vertical {
        (a, b, c, d)
    } else {
        (c, d, a, b)
    };
    between(vertical_start.x, horizontal_start.x, horizontal_end.x)
        && between(horizontal_start.y, vertical_start.y, vertical_end.y)
}

fn ranges_overlap(first_start: f64, first_end: f64, second_start: f64, second_end: f64) -> bool {
    first_start.min(first_end) <= second_start.max(second_end)
        && second_start.min(second_end) <= first_start.max(first_end)
}

fn between(value: f64, start: f64, end: f64) -> bool {
    value >= start.min(end) && value <= start.max(end)
}

fn endpoint_point(
    document: &Document,
    bounds: Bounds,
    endpoint: &Endpoint,
    side: RoutingSide,
    offset: f64,
) -> Point {
    if let Some(member) = &endpoint.member
        && let Some(node) = document.nodes.get(&endpoint.node)
        && let Some(y) = member_y(node, member, bounds)
    {
        return Point {
            x: if side == RoutingSide::Right {
                bounds.x + bounds.width
            } else {
                bounds.x
            },
            y,
        };
    }

    let point = match side {
        RoutingSide::Left | RoutingSide::Right => Point {
            x: if side == RoutingSide::Right {
                bounds.x + bounds.width
            } else {
                bounds.x
            },
            y: bounds.y
                + (bounds.height / 2.0 + offset).clamp(18.0, (bounds.height - 18.0).max(18.0)),
        },
        RoutingSide::Top | RoutingSide::Bottom => Point {
            x: bounds.x
                + (bounds.width / 2.0 + offset).clamp(18.0, (bounds.width - 18.0).max(18.0)),
            y: if side == RoutingSide::Bottom {
                bounds.y + bounds.height
            } else {
                bounds.y
            },
        },
    };
    document
        .nodes
        .get(&endpoint.node)
        .map_or(point, |node| silhouette_endpoint(node, bounds, point))
}

fn silhouette_endpoint(node: &Node, bounds: Bounds, point: Point) -> Point {
    match outline(node, bounds) {
        Outline::Polygon(vertices) => polygon_endpoint(bounds, point, &vertices),
        Outline::Ellipse => ellipse_endpoint(bounds, point),
        Outline::Rectangle => point,
    }
}

fn polygon_endpoint(bounds: Bounds, point: Point, vertices: &[Point]) -> Point {
    let center = center(bounds);
    let direction = Point {
        x: point.x - center.x,
        y: point.y - center.y,
    };
    vertices
        .iter()
        .copied()
        .zip(vertices.iter().copied().cycle().skip(1))
        .take(vertices.len())
        .filter_map(|(start, end)| ray_segment_intersection(center, direction, start, end))
        .min_by(|(first, _), (second, _)| first.total_cmp(second))
        .map_or(point, |(_, intersection)| intersection)
}

fn ray_segment_intersection(
    origin: Point,
    direction: Point,
    start: Point,
    end: Point,
) -> Option<(f64, Point)> {
    let segment = Point {
        x: end.x - start.x,
        y: end.y - start.y,
    };
    let denominator = cross(direction, segment);
    if denominator.abs() < f64::EPSILON {
        return None;
    }
    let offset = Point {
        x: start.x - origin.x,
        y: start.y - origin.y,
    };
    let ray_distance = cross(offset, segment) / denominator;
    let segment_distance = cross(offset, direction) / denominator;
    if ray_distance < 0.0 || !(0.0..=1.0).contains(&segment_distance) {
        return None;
    }
    Some((
        ray_distance,
        Point {
            x: origin.x + ray_distance * direction.x,
            y: origin.y + ray_distance * direction.y,
        },
    ))
}

fn cross(first: Point, second: Point) -> f64 {
    first.x * second.y - first.y * second.x
}

fn ellipse_endpoint(bounds: Bounds, point: Point) -> Point {
    let center = center(bounds);
    let x = point.x - center.x;
    let y = point.y - center.y;
    let scale =
        1.0 / ((x / (bounds.width / 2.0)).powi(2) + (y / (bounds.height / 2.0)).powi(2)).sqrt();
    Point {
        x: center.x + x * scale,
        y: center.y + y * scale,
    }
}

fn member_y(node: &Node, member: &Identifier, bounds: Bounds) -> Option<f64> {
    let index = match &node.kind {
        NodeKind::Schema { fields, values, .. } => fields
            .keys()
            .chain(values.keys())
            .position(|candidate| candidate == member),
        NodeKind::Interface { operations, .. } => {
            operations.keys().position(|candidate| candidate == member)
        }
        _ => None,
    }?;
    Some(bounds.y + 56.0 + index as f64 * 28.0 + 14.0)
}

fn scene_notes(graph: &PositionedGraph) -> Vec<SceneNote> {
    graph
        .notes
        .iter()
        .filter_map(|note| {
            let owner = graph.nodes.get(&note.owner)?;
            let owner_point = Point {
                x: owner.bounds.x + owner.bounds.width,
                y: owner.bounds.y + owner.bounds.height / 2.0,
            };
            let note_point = Point {
                x: note.bounds.x,
                y: note.bounds.y + note.bounds.height / 2.0,
            };
            let middle_x = (owner_point.x + note_point.x) / 2.0;
            Some(SceneNote {
                owner: note.owner.clone(),
                index: note.index,
                lines: note.lines.clone(),
                bounds: note.bounds,
                connector: vec![
                    owner_point,
                    Point {
                        x: middle_x,
                        y: owner_point.y,
                    },
                    Point {
                        x: middle_x,
                        y: note_point.y,
                    },
                    note_point,
                ],
            })
        })
        .collect()
}

fn path_intersects(bounds: Bounds, path: &[Point]) -> bool {
    path.windows(2)
        .any(|segment| segment_intersects(bounds, segment[0], segment[1]))
}
