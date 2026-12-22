/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Minimum-bend orthogonal routing between two nodes.
//!
//! Routes are searched over a sparse grid of candidate lanes: obstacle
//! margins, node centers, lines where two nodes' sides overlap, and the lanes
//! of routes it may bundle with. A turn costs as much as a long detour,
//! so straight and single-turn routes win whenever they are possible. Riding
//! along a route that leaves the same source or enters the same target is
//! cheap, which bundles fan-outs and fan-ins onto one trunk. Sharing a lane
//! with any other route drawn alike costs a little, running just beside one
//! costs more, so near-identical trajectories merge instead of drawing double
//! lines. Routes between the same two nodes, and routes drawn in different
//! styles, are kept apart. Crossing a route right
//! where it meets a node runs into its arrowhead, so it costs far more than
//! crossing mid-way. Routes meet the middle of a face unless moving off it
//! saves a turn or joins a bundle, and prefer a flat face to a corner or tip
//! when either takes as many turns.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::collections::BinaryHeap;

use crate::document::Identifier;
use crate::document::Node;
use crate::layout::Bounds;
use crate::scene::Point;
use crate::shape::Outline;
use crate::shape::outline;
use crate::svg::LineLook;

const STUB: f64 = 24.0;
const CLEARANCE: f64 = 8.0;
const PORT_INSET: f64 = 12.0;
const PARALLEL_LANE: f64 = 14.0;
const LANE_MERGE_DISTANCE: f64 = 4.0;
const SEARCH_MARGIN: f64 = 96.0;
const BEND_COST: f64 = 120.0;
const CROSSING_COST: f64 = 100.0;
pub(super) const END_ZONE_LENGTH: f64 = 32.0;
const END_ZONE_HALF_WIDTH: f64 = 8.0;
const END_CROSSING_COST: f64 = 500.0;
const BUNDLE_FACTOR: f64 = 0.25;
const UNRELATED_OVERLAP_COST: f64 = 2.0;
const PARALLEL_OVERLAP_COST: f64 = 20.0;
const NEAR_COST: f64 = 6.0;
const NEAR_DISTANCE: f64 = 12.0;
const BORDER_COST: f64 = 4.0;
const BORDER_DISTANCE: f64 = 8.0;
const PORT_CENTERING_COST: f64 = 1.1;
const OFF_FACE_COST: f64 = 30.0;
/// Worth a little more than a turn, so alike routes into one node meet at a
/// single arrowhead when that takes at most one extra turn.
const ARROWHEAD_SPLIT_COST: f64 = 150.0;
const EPSILON: f64 = 0.5;

/// A node at one end of the relationship being routed.
pub(super) struct RouteEnd<'a> {
    pub(super) id: &'a Identifier,
    pub(super) node: &'a Node,
    pub(super) bounds: Bounds,
}

/// A relationship that has already been routed.
pub(super) struct Routed<'a> {
    pub(super) id: &'a Identifier,
    pub(super) from: &'a Identifier,
    pub(super) to: &'a Identifier,
    /// Only routes that look alike may share a line; a shared stretch of two
    /// different styles belongs to neither.
    pub(super) look: LineLook,
    pub(super) path: &'a [Point],
}

/// Everything a route must avoid or should stay away from.
pub(super) struct Surroundings<'a> {
    /// Leaf nodes, notes, and container titles; routes never cross these.
    pub(super) blocked: &'a [Bounds],
    /// Containers, whose borders routes may cross but should not follow.
    pub(super) containers: &'a [Bounds],
    pub(super) routed: &'a [Routed<'a>],
    /// Routed relationships this route must not share a line with, even when
    /// they look alike.
    pub(super) kept_apart: &'a [&'a Identifier],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Direction {
    Left,
    Right,
    Up,
    Down,
}

impl Direction {
    fn turns(self) -> [Direction; 2] {
        match self {
            Self::Left | Self::Right => [Self::Up, Self::Down],
            Self::Up | Self::Down => [Self::Left, Self::Right],
        }
    }
}

/// How an existing route relates to the one being routed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Relation {
    /// Looks alike and leaves the same source or enters the same target:
    /// overlapping it bundles the two. Sharing a node in opposite roles does
    /// not count, and neither does a two-way route, since a shared stretch
    /// would point both ways.
    Mate,
    /// Shares both endpoints: overlapping it would hide one of them.
    Parallel,
    /// Drawn in another style, or kept apart on purpose: a shared stretch
    /// would be a line that belongs to neither.
    Unlike,
    Unrelated,
}

struct Segment {
    start: Point,
    end: Point,
    relation: Relation,
    /// The stretches next to the nodes this piece's route connects. A line
    /// crossing there, or branching off there, runs into an arrowhead or
    /// crowds the node face. Bundled routes may join where they share the end.
    end_zones: [Option<Bounds>; 2],
}

/// The routes already in place, as seen by the route being added.
struct Traffic {
    segments: Vec<Segment>,
    /// Where alike routes into the same target already end. Arriving anywhere
    /// else draws a second, identical arrowhead on that node.
    arrivals: Vec<Point>,
}

/// Routes `source` to `target`, or `None` when every lane is blocked.
pub(super) fn route(
    source: &RouteEnd<'_>,
    target: &RouteEnd<'_>,
    look: LineLook,
    surroundings: &Surroundings<'_>,
) -> Option<Vec<Point>> {
    let relation = |routed: &Routed<'_>| {
        let same_pair = (routed.from == source.id && routed.to == target.id)
            || (routed.from == target.id && routed.to == source.id);
        if same_pair {
            Relation::Parallel
        } else if routed.look != look || surroundings.kept_apart.contains(&routed.id) {
            Relation::Unlike
        } else if !look.two_way && (routed.from == source.id || routed.to == target.id) {
            Relation::Mate
        } else {
            Relation::Unrelated
        }
    };
    let arrivals: Vec<Point> = surroundings
        .routed
        .iter()
        .filter(|routed| routed.to == target.id && relation(routed) == Relation::Mate)
        .filter_map(|routed| routed.path.last().copied())
        .collect();
    let segments: Vec<Segment> = surroundings
        .routed
        .iter()
        .flat_map(|routed| {
            let relation = relation(routed);
            let shares_source = relation == Relation::Mate && routed.from == source.id;
            let shares_target = relation == Relation::Mate && routed.to == target.id;
            let last = routed.path.len().saturating_sub(2);
            routed
                .path
                .windows(2)
                .enumerate()
                .map(move |(index, piece)| Segment {
                    start: piece[0],
                    end: piece[1],
                    relation,
                    end_zones: [
                        (index == 0 && !shares_source)
                            .then(|| end_zone(piece[1], piece[0], END_ZONE_LENGTH)),
                        (index == last && !shares_target)
                            .then(|| end_zone(piece[0], piece[1], END_ZONE_LENGTH)),
                    ],
                })
        })
        .collect();
    let traffic = Traffic { segments, arrivals };
    let local = search_region(source, target, surroundings.blocked);
    search(source, target, surroundings, &traffic, local).or_else(|| {
        search(
            source,
            target,
            surroundings,
            &traffic,
            everything(source, target, surroundings.blocked),
        )
    })
}

/// Two routes that leave `end` through one port and split right away into
/// arms pointing opposite ways, with the trunk moved midway between the arms'
/// far ends so both arms are equally long. `None` when the routes have another
/// shape, are already balanced, or the moved trunk would leave the node's flat
/// face or run into something.
pub(super) fn balance_split(
    end: &RouteEnd<'_>,
    [first, second]: [&[Point]; 2],
    blocked: &[Bounds],
) -> Option<[Vec<Point>; 2]> {
    let &[port, split, first_end] = first else {
        return None;
    };
    let &[other_port, other_split, second_end] = second else {
        return None;
    };
    if port != other_port || split != other_split {
        return None;
    }
    let vertical = (port.x - split.x).abs() < EPSILON;
    let along = |point: Point| if vertical { point.x } else { point.y };
    let across = |point: Point| if vertical { point.y } else { point.x };
    let arms_opposite = (across(first_end) - across(split)).abs() < EPSILON
        && (across(second_end) - across(split)).abs() < EPSILON
        && (along(first_end) - along(split)) * (along(second_end) - along(split)) < 0.0;
    let middle = (along(first_end) + along(second_end)) / 2.0;
    if !arms_opposite || (middle - along(split)).abs() < EPSILON {
        return None;
    }

    let outward = match (vertical, across(split) > across(port)) {
        (true, true) => Direction::Down,
        (true, false) => Direction::Up,
        (false, true) => Direction::Right,
        (false, false) => Direction::Left,
    };
    let shape = outline(end.node, end.bounds);
    let (low, high) = flat_span(&shape, end.bounds, outward)?;
    if middle < low + PORT_INSET - EPSILON || middle > high - PORT_INSET + EPSILON {
        return None;
    }
    let port = attach(&shape, end.bounds, outward, middle)?;
    let split = if vertical {
        Point {
            x: middle,
            y: split.y,
        }
    } else {
        Point {
            x: split.x,
            y: middle,
        }
    };
    let pieces = [(port, split), (split, first_end), (split, second_end)];
    if blocked
        .iter()
        .any(|bounds| pieces.iter().any(|(from, to)| crosses(*bounds, *from, *to)))
    {
        return None;
    }
    Some([vec![port, split, first_end], vec![port, split, second_end]])
}

fn search(
    source: &RouteEnd<'_>,
    target: &RouteEnd<'_>,
    surroundings: &Surroundings<'_>,
    traffic: &Traffic,
    region: Bounds,
) -> Option<Vec<Point>> {
    // Obstacles just outside the region still count: the region's own edges
    // are lanes, and they can coincide with a neighbor's boundary.
    let nearby = inflate(region, STUB);
    let blocked: Vec<Bounds> = surroundings
        .blocked
        .iter()
        .filter(|bounds| bounds.intersects(&nearby))
        .map(|bounds| inflate(*bounds, CLEARANCE))
        .collect();
    let segments: Vec<&Segment> = traffic
        .segments
        .iter()
        .filter(|segment| crosses(nearby, segment.start, segment.end))
        .collect();
    let grid = Grid::new(
        source,
        target,
        &blocked,
        surroundings.containers,
        &segments,
        region,
    );
    let starts = ports(&grid, source, true, &segments, surroundings.containers);
    let goals: BTreeMap<(usize, usize, Direction), (Point, f64)> =
        ports(&grid, target, false, &segments, surroundings.containers)
            .into_iter()
            .map(|port| {
                let splits_arrowhead = !traffic.arrivals.is_empty()
                    && !traffic.arrivals.iter().any(|arrival| {
                        (arrival.x - port.attach.x).abs() + (arrival.y - port.attach.y).abs()
                            < EPSILON
                    });
                let cost = port.cost
                    + if splits_arrowhead {
                        ARROWHEAD_SPLIT_COST
                    } else {
                        0.0
                    };
                ((port.x, port.y, port.direction), (port.attach, cost))
            })
            .collect();

    let mut costs: BTreeMap<(usize, usize, Direction), f64> = BTreeMap::new();
    let mut previous: BTreeMap<(usize, usize, Direction), (usize, usize, Direction)> =
        BTreeMap::new();
    let mut queue = BinaryHeap::new();
    for port in &starts {
        let state = (port.x, port.y, port.direction);
        if costs.get(&state).is_none_or(|cost| port.cost < *cost) {
            costs.insert(state, port.cost);
            queue.push(Queued {
                cost: port.cost,
                state,
            });
        }
    }
    let mut best_goal: Option<(f64, (usize, usize, Direction))> = None;
    while let Some(Queued { cost, state }) = queue.pop() {
        if costs.get(&state).is_some_and(|known| cost > *known) {
            continue;
        }
        if best_goal.is_some_and(|(best, _)| cost >= best) {
            break;
        }
        if let Some((_, stub_cost)) = goals.get(&state) {
            let finished = cost + stub_cost;
            if best_goal.is_none_or(|(best, _)| finished < best) {
                best_goal = Some((finished, state));
            }
        }
        let (x, y, direction) = state;
        let mut moves: Vec<((usize, usize, Direction), f64)> = direction
            .turns()
            .into_iter()
            .map(|turn| ((x, y, turn), BEND_COST))
            .collect();
        if let Some((next_x, next_y)) = grid.step(x, y, direction) {
            let from = grid.point(x, y);
            let to = grid.point(next_x, next_y);
            if !blocked.iter().any(|bounds| crosses(*bounds, from, to)) {
                let step_cost = segment_cost(from, to, &segments, surroundings.containers);
                moves.push(((next_x, next_y, direction), step_cost));
            }
        }
        for (next, step_cost) in moves {
            let next_cost = cost + step_cost;
            if costs.get(&next).is_none_or(|known| next_cost < *known) {
                costs.insert(next, next_cost);
                previous.insert(next, state);
                queue.push(Queued {
                    cost: next_cost,
                    state: next,
                });
            }
        }
    }

    let (_, goal) = best_goal?;
    let mut states = vec![goal];
    while let Some(state) = previous.get(states.last()?) {
        states.push(*state);
    }
    states.reverse();
    let first = states.first()?;
    let start = starts
        .iter()
        .find(|port| (port.x, port.y, port.direction) == *first)?;
    let mut path = vec![start.attach];
    path.extend(states.iter().map(|(x, y, _)| grid.point(*x, *y)));
    path.push(goals[&goal].0);
    Some(simplify(&path))
}

#[derive(PartialEq)]
struct Queued {
    cost: f64,
    state: (usize, usize, Direction),
}

impl Eq for Queued {}

impl Ord for Queued {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .cost
            .total_cmp(&self.cost)
            .then_with(|| other.state.cmp(&self.state))
    }
}

impl PartialOrd for Queued {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Candidate lane coordinates on each axis.
struct Grid {
    xs: Vec<f64>,
    ys: Vec<f64>,
}

impl Grid {
    fn new(
        source: &RouteEnd<'_>,
        target: &RouteEnd<'_>,
        blocked: &[Bounds],
        containers: &[Bounds],
        segments: &[&Segment],
        region: Bounds,
    ) -> Self {
        let mut xs = vec![region.x, region.x + region.width];
        let mut ys = vec![region.y, region.y + region.height];
        for bounds in blocked {
            xs.extend([
                bounds.x - STUB + CLEARANCE,
                bounds.x + bounds.width + STUB - CLEARANCE,
            ]);
            ys.extend([
                bounds.y - STUB + CLEARANCE,
                bounds.y + bounds.height + STUB - CLEARANCE,
            ]);
        }
        for bounds in containers {
            xs.extend([bounds.x - STUB, bounds.x + bounds.width + STUB]);
            ys.extend([bounds.y - STUB, bounds.y + bounds.height + STUB]);
        }
        for end in [source, target] {
            let bounds = end.bounds;
            xs.extend([
                bounds.x - STUB,
                bounds.x + bounds.width + STUB,
                bounds.x + bounds.width / 2.0,
            ]);
            ys.extend([
                bounds.y - STUB,
                bounds.y + bounds.height + STUB,
                bounds.y + bounds.height / 2.0,
            ]);
        }
        let source_shape = outline(source.node, source.bounds);
        let target_shape = outline(target.node, target.bounds);
        let straight_lanes = |source_side, target_side| {
            overlap_middle(
                flat_span(&source_shape, source.bounds, source_side)?,
                flat_span(&target_shape, target.bounds, target_side)?,
            )
        };
        xs.extend(
            [
                (Direction::Down, Direction::Up),
                (Direction::Up, Direction::Down),
            ]
            .into_iter()
            .filter_map(|(source_side, target_side)| straight_lanes(source_side, target_side)),
        );
        ys.extend(
            [
                (Direction::Right, Direction::Left),
                (Direction::Left, Direction::Right),
            ]
            .into_iter()
            .filter_map(|(source_side, target_side)| straight_lanes(source_side, target_side)),
        );
        for segment in segments {
            let lanes: &[f64] = match segment.relation {
                Relation::Mate => &[0.0],
                Relation::Parallel => &[-PARALLEL_LANE, PARALLEL_LANE],
                Relation::Unlike | Relation::Unrelated => &[],
            };
            for lane in lanes {
                if (segment.start.x - segment.end.x).abs() < EPSILON {
                    xs.push(segment.start.x + lane);
                }
                if (segment.start.y - segment.end.y).abs() < EPSILON {
                    ys.push(segment.start.y + lane);
                }
            }
        }
        let stubs = |bounds: Bounds, vertical: bool| {
            if vertical {
                [
                    bounds.x - STUB,
                    bounds.x + bounds.width / 2.0,
                    bounds.x + bounds.width + STUB,
                ]
            } else {
                [
                    bounds.y - STUB,
                    bounds.y + bounds.height / 2.0,
                    bounds.y + bounds.height + STUB,
                ]
            }
        };
        let required_xs: Vec<f64> = [source.bounds, target.bounds]
            .into_iter()
            .flat_map(|bounds| stubs(bounds, true))
            .collect();
        let required_ys: Vec<f64> = [source.bounds, target.bounds]
            .into_iter()
            .flat_map(|bounds| stubs(bounds, false))
            .collect();
        Self {
            xs: lanes(xs, &required_xs, region.x, region.x + region.width),
            ys: lanes(ys, &required_ys, region.y, region.y + region.height),
        }
    }

    fn point(&self, x: usize, y: usize) -> Point {
        Point {
            x: self.xs[x],
            y: self.ys[y],
        }
    }

    fn step(&self, x: usize, y: usize, direction: Direction) -> Option<(usize, usize)> {
        match direction {
            Direction::Left => x.checked_sub(1).map(|x| (x, y)),
            Direction::Right => (x + 1 < self.xs.len()).then_some((x + 1, y)),
            Direction::Up => y.checked_sub(1).map(|y| (x, y)),
            Direction::Down => (y + 1 < self.ys.len()).then_some((x, y + 1)),
        }
    }

    fn index(values: &[f64], value: f64) -> Option<usize> {
        values
            .iter()
            .position(|candidate| (candidate - value).abs() < EPSILON)
    }
}

/// Sorted lanes within `low..=high`, merging any closer than
/// `LANE_MERGE_DISTANCE`; `required` lanes, the ends' stubs and centers, always
/// survive exactly, since ports sit on them.
fn lanes(mut values: Vec<f64>, required: &[f64], low: f64, high: f64) -> Vec<f64> {
    values.retain(|value| *value >= low && *value <= high);
    values.sort_by(f64::total_cmp);
    let mut merged: Vec<f64> = required
        .iter()
        .copied()
        .filter(|value| *value >= low && *value <= high)
        .collect();
    for value in values {
        if merged
            .iter()
            .all(|kept| (kept - value).abs() >= LANE_MERGE_DISTANCE)
        {
            merged.push(value);
        }
    }
    merged.sort_by(f64::total_cmp);
    merged
}

struct Port {
    x: usize,
    y: usize,
    direction: Direction,
    attach: Point,
    cost: f64,
}

/// Grid points one stub out from each side of a node, with the direction a
/// route travels there: outward when leaving, inward when arriving. A port's
/// cost covers its stub, so sharing a stub is judged like any other overlap.
fn ports(
    grid: &Grid,
    end: &RouteEnd<'_>,
    leaving: bool,
    segments: &[&Segment],
    containers: &[Bounds],
) -> Vec<Port> {
    let bounds = end.bounds;
    let shape = outline(end.node, bounds);
    let center = Point {
        x: bounds.x + bounds.width / 2.0,
        y: bounds.y + bounds.height / 2.0,
    };
    let mut ports = Vec::new();
    let sides = [
        (Direction::Left, bounds.x - STUB, true),
        (Direction::Right, bounds.x + bounds.width + STUB, true),
        (Direction::Up, bounds.y - STUB, false),
        (Direction::Down, bounds.y + bounds.height + STUB, false),
    ];
    for (outward, stub, vertical_side) in sides {
        let direction = if leaving {
            outward
        } else {
            match outward {
                Direction::Left => Direction::Right,
                Direction::Right => Direction::Left,
                Direction::Up => Direction::Down,
                Direction::Down => Direction::Up,
            }
        };
        let (fixed, along, middle) = if vertical_side {
            (&grid.xs, &grid.ys, center.y)
        } else {
            (&grid.ys, &grid.xs, center.x)
        };
        let Some(fixed_index) = Grid::index(fixed, stub) else {
            continue;
        };
        let face = flat_span(&shape, bounds, outward);
        for (along_index, coordinate) in along.iter().enumerate() {
            // Off the middle, an edge must meet a flat face square on; on a
            // slanted edge or a diamond's side it looks detached.
            let on_face = face.is_some_and(|(low, high)| {
                *coordinate >= low + PORT_INSET - EPSILON
                    && *coordinate <= high - PORT_INSET + EPSILON
            });
            if !on_face && (coordinate - middle).abs() >= EPSILON {
                continue;
            }
            let Some(attach) = attach(&shape, bounds, outward, *coordinate) else {
                continue;
            };
            let (x, y) = if vertical_side {
                (fixed_index, along_index)
            } else {
                (along_index, fixed_index)
            };
            let stub_point = grid.point(x, y);
            ports.push(Port {
                x,
                y,
                direction,
                attach,
                cost: segment_cost(attach, stub_point, segments, containers)
                    + (coordinate - middle).abs() * PORT_CENTERING_COST
                    + if on_face { 0.0 } else { OFF_FACE_COST },
            });
        }
    }
    ports
}

/// Whether a route attached at `point` meets one of `end`'s flat edges, rather
/// than a corner or a slant. Curved outlines have no corners to avoid.
pub(super) fn meets_flat_face(end: &RouteEnd<'_>, point: Point) -> bool {
    let shape = outline(end.node, end.bounds);
    if !matches!(shape, Outline::Polygon(_)) {
        return true;
    }
    let bounds = end.bounds;
    [
        (Direction::Left, bounds.x),
        (Direction::Right, bounds.x + bounds.width),
        (Direction::Up, bounds.y),
        (Direction::Down, bounds.y + bounds.height),
    ]
    .into_iter()
    .any(|(side, line)| {
        let (across, along) = match side {
            Direction::Left | Direction::Right => (point.x, point.y),
            Direction::Up | Direction::Down => (point.y, point.x),
        };
        (across - line).abs() < EPSILON
            && flat_span(&shape, bounds, side).is_some_and(|(low, high)| {
                along >= low + PORT_INSET - EPSILON && along <= high - PORT_INSET + EPSILON
            })
    })
}

/// The extent of the flat edge on a node's `side` that routes can meet square
/// on, or `None` when that side ends in a point or slant.
fn flat_span(shape: &Outline, bounds: Bounds, side: Direction) -> Option<(f64, f64)> {
    let horizontal = matches!(side, Direction::Left | Direction::Right);
    let Outline::Polygon(vertices) = shape else {
        return Some(if horizontal {
            (bounds.y, bounds.y + bounds.height)
        } else {
            (bounds.x, bounds.x + bounds.width)
        });
    };
    let line = match side {
        Direction::Left => bounds.x,
        Direction::Right => bounds.x + bounds.width,
        Direction::Up => bounds.y,
        Direction::Down => bounds.y + bounds.height,
    };
    vertices
        .iter()
        .zip(vertices.iter().cycle().skip(1))
        .find_map(|(start, end)| {
            let (start_across, end_across, start_along, end_along) = if horizontal {
                (start.x, end.x, start.y, end.y)
            } else {
                (start.y, end.y, start.x, end.x)
            };
            ((start_across - line).abs() < EPSILON && (end_across - line).abs() < EPSILON)
                .then(|| (start_along.min(end_along), start_along.max(end_along)))
        })
}

/// Where a straight line at `coordinate`, approaching from the `outward` side,
/// first touches the node's silhouette.
fn attach(shape: &Outline, bounds: Bounds, outward: Direction, coordinate: f64) -> Option<Point> {
    let horizontal = matches!(outward, Direction::Left | Direction::Right);
    let hits: Vec<f64> = match shape {
        Outline::Rectangle => vec![match outward {
            Direction::Left => bounds.x,
            Direction::Right => bounds.x + bounds.width,
            Direction::Up => bounds.y,
            Direction::Down => bounds.y + bounds.height,
        }],
        Outline::Ellipse => {
            let (center, radius, other_center, other_radius) = if horizontal {
                (
                    bounds.y + bounds.height / 2.0,
                    bounds.height / 2.0,
                    bounds.x + bounds.width / 2.0,
                    bounds.width / 2.0,
                )
            } else {
                (
                    bounds.x + bounds.width / 2.0,
                    bounds.width / 2.0,
                    bounds.y + bounds.height / 2.0,
                    bounds.height / 2.0,
                )
            };
            let ratio = (coordinate - center) / radius;
            if ratio.abs() >= 1.0 {
                return None;
            }
            let reach = other_radius * (1.0 - ratio * ratio).sqrt();
            vec![other_center - reach, other_center + reach]
        }
        Outline::Polygon(vertices) => vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .filter_map(|(start, end)| {
                let (a, b, a_other, b_other) = if horizontal {
                    (start.y, end.y, start.x, end.x)
                } else {
                    (start.x, end.x, start.y, end.y)
                };
                if (coordinate < a.min(b))
                    || (coordinate > a.max(b))
                    || (a - b).abs() < f64::EPSILON
                {
                    return None;
                }
                Some(a_other + (coordinate - a) / (b - a) * (b_other - a_other))
            })
            .collect(),
    };
    let edge = match outward {
        Direction::Left | Direction::Up => hits.into_iter().reduce(f64::min),
        Direction::Right | Direction::Down => hits.into_iter().reduce(f64::max),
    }?;
    Some(if horizontal {
        Point {
            x: edge,
            y: coordinate,
        }
    } else {
        Point {
            x: coordinate,
            y: edge,
        }
    })
}

/// Cost of one straight grid step, beyond which turns and blocking are handled
/// by the search itself.
fn segment_cost(from: Point, to: Point, segments: &[&Segment], containers: &[Bounds]) -> f64 {
    let length = (to.x - from.x).abs() + (to.y - from.y).abs();
    let horizontal = (from.y - to.y).abs() < EPSILON;
    let mut bundled: f64 = 0.0;
    let mut penalty = 0.0;
    for segment in segments {
        let segment_horizontal = (segment.start.y - segment.end.y).abs() < EPSILON;
        let segment_vertical = (segment.start.x - segment.end.x).abs() < EPSILON;
        if horizontal && segment_vertical || !horizontal && segment_horizontal {
            if segment
                .end_zones
                .iter()
                .flatten()
                .any(|zone| crosses(*zone, from, to))
            {
                penalty += END_CROSSING_COST;
            } else if crosses_strictly(from, to, segment.start, segment.end) {
                penalty += CROSSING_COST;
            }
            continue;
        }
        if !(segment_horizontal || segment_vertical) {
            continue;
        }
        let (offset, overlap) = if horizontal {
            (
                (from.y - segment.start.y).abs(),
                span_overlap((from.x, to.x), (segment.start.x, segment.end.x)),
            )
        } else {
            (
                (from.x - segment.start.x).abs(),
                span_overlap((from.y, to.y), (segment.start.y, segment.end.y)),
            )
        };
        if overlap <= EPSILON {
            continue;
        }
        if offset < EPSILON {
            match segment.relation {
                Relation::Mate => bundled = bundled.max(overlap),
                Relation::Unrelated => penalty += overlap * UNRELATED_OVERLAP_COST,
                Relation::Parallel | Relation::Unlike => penalty += overlap * PARALLEL_OVERLAP_COST,
            }
        } else if offset <= NEAR_DISTANCE {
            penalty += overlap * NEAR_COST;
        }
    }
    for container in containers {
        let edges = if horizontal {
            [container.y, container.y + container.height]
        } else {
            [container.x, container.x + container.width]
        };
        let (line, span, container_span) = if horizontal {
            (
                from.y,
                (from.x, to.x),
                (container.x, container.x + container.width),
            )
        } else {
            (
                from.x,
                (from.y, to.y),
                (container.y, container.y + container.height),
            )
        };
        for edge in edges {
            if (line - edge).abs() <= BORDER_DISTANCE {
                penalty += span_overlap(span, container_span) * BORDER_COST;
            }
        }
    }
    length - bundled.min(length) * (1.0 - BUNDLE_FACTOR) + penalty
}

/// The neighborhood worth searching: both ends, every obstacle touching the
/// space between them, and a margin to detour through.
fn search_region(source: &RouteEnd<'_>, target: &RouteEnd<'_>, blocked: &[Bounds]) -> Bounds {
    let mut region = inflate(union(source.bounds, target.bounds), SEARCH_MARGIN);
    for _ in 0..3 {
        let grown = blocked
            .iter()
            .filter(|bounds| bounds.intersects(&region))
            .fold(region, |region, bounds| {
                union(region, inflate(*bounds, SEARCH_MARGIN / 2.0))
            });
        if grown == region {
            break;
        }
        region = grown;
    }
    region
}

fn everything(source: &RouteEnd<'_>, target: &RouteEnd<'_>, blocked: &[Bounds]) -> Bounds {
    let all = blocked
        .iter()
        .fold(union(source.bounds, target.bounds), |region, bounds| {
            union(region, *bounds)
        });
    inflate(all, SEARCH_MARGIN)
}

/// The last `zone_length` of a piece before `tip`, about as wide as an
/// arrowhead.
pub(super) fn end_zone(from: Point, tip: Point, zone_length: f64) -> Bounds {
    let length = (tip.x - from.x).abs() + (tip.y - from.y).abs();
    let kept = (zone_length / length).min(1.0);
    let back = Point {
        x: tip.x - (tip.x - from.x) * kept,
        y: tip.y - (tip.y - from.y) * kept,
    };
    let (half_width, half_height) = if (tip.x - from.x).abs() < EPSILON {
        (END_ZONE_HALF_WIDTH, 0.0)
    } else {
        (0.0, END_ZONE_HALF_WIDTH)
    };
    Bounds {
        x: back.x.min(tip.x) - half_width,
        y: back.y.min(tip.y) - half_height,
        width: (tip.x - back.x).abs() + 2.0 * half_width,
        height: (tip.y - back.y).abs() + 2.0 * half_height,
    }
}

fn overlap_middle(first: (f64, f64), second: (f64, f64)) -> Option<f64> {
    let low = first.0.max(second.0);
    let high = first.1.min(second.1);
    (high - low > 2.0 * PORT_INSET).then_some((low + high) / 2.0)
}

pub(super) fn crosses(bounds: Bounds, from: Point, to: Point) -> bool {
    let (low_x, high_x) = (from.x.min(to.x), from.x.max(to.x));
    let (low_y, high_y) = (from.y.min(to.y), from.y.max(to.y));
    low_x < bounds.x + bounds.width
        && high_x > bounds.x
        && low_y < bounds.y + bounds.height
        && high_y > bounds.y
}

fn crosses_strictly(
    first_start: Point,
    first_end: Point,
    second_start: Point,
    second_end: Point,
) -> bool {
    let (horizontal_start, horizontal_end, vertical_start, vertical_end) =
        if (first_start.y - first_end.y).abs() < EPSILON {
            (first_start, first_end, second_start, second_end)
        } else {
            (second_start, second_end, first_start, first_end)
        };
    let x = vertical_start.x;
    let y = horizontal_start.y;
    x > horizontal_start.x.min(horizontal_end.x) + EPSILON
        && x < horizontal_start.x.max(horizontal_end.x) - EPSILON
        && y > vertical_start.y.min(vertical_end.y) + EPSILON
        && y < vertical_start.y.max(vertical_end.y) - EPSILON
}

fn span_overlap(first: (f64, f64), second: (f64, f64)) -> f64 {
    (first.0.max(first.1).min(second.0.max(second.1))
        - first.0.min(first.1).max(second.0.min(second.1)))
    .max(0.0)
}

fn union(first: Bounds, second: Bounds) -> Bounds {
    let x = first.x.min(second.x);
    let y = first.y.min(second.y);
    Bounds {
        x,
        y,
        width: (first.x + first.width).max(second.x + second.width) - x,
        height: (first.y + first.height).max(second.y + second.height) - y,
    }
}

fn inflate(bounds: Bounds, amount: f64) -> Bounds {
    Bounds {
        x: bounds.x - amount,
        y: bounds.y - amount,
        width: bounds.width + amount * 2.0,
        height: bounds.height + amount * 2.0,
    }
}

/// Drops repeated points and merges collinear runs.
fn simplify(path: &[Point]) -> Vec<Point> {
    let mut simplified: Vec<Point> = Vec::with_capacity(path.len());
    for point in path {
        if simplified
            .last()
            .is_some_and(|last| (last.x - point.x).abs() + (last.y - point.y).abs() < EPSILON)
        {
            continue;
        }
        if let [.., before, last] = simplified.as_slice() {
            let collinear = ((before.x - last.x).abs() < EPSILON
                && (last.x - point.x).abs() < EPSILON)
                || ((before.y - last.y).abs() < EPSILON && (last.y - point.y).abs() < EPSILON);
            if collinear {
                simplified.pop();
            }
        }
        simplified.push(*point);
    }
    simplified
}
