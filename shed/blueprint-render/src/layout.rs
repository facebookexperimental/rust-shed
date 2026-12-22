/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Deterministic offline layout for canonical Blueprint documents.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::VecDeque;
use std::panic;

use layout::backends::svg::SVGWriter;
use layout::core::base::Orientation;
use layout::core::geometry::Point;
use layout::core::geometry::Position;
use layout::core::style::StyleAttr;
use layout::std_shapes::shapes::Arrow;
use layout::std_shapes::shapes::Element;
use layout::std_shapes::shapes::ShapeKind as LayoutShapeKind;
use layout::topo::layout::VisualGraph;

use crate::diagnostics::Diagnostic;
use crate::diagnostics::DiagnosticCode;
use crate::document::CustomShape;
use crate::document::Document;
use crate::document::FlowDirection;
use crate::document::Identifier;
use crate::document::Layout;
use crate::document::LayoutMode;
use crate::document::Node;
use crate::document::NodeKind;
use crate::document::Spacing;
use crate::shape::outline;
use crate::text::MEMBER;
use crate::text::NODE_LABEL;
use crate::text::NOTE;
use crate::text::attribute_badge_width;
use crate::text::label_lines;
use crate::text::node_badge;
use crate::text::node_label_lines;
use crate::text::text_width;
use crate::utils::wrap_text;

mod types;

pub use types::Bounds;
pub use types::PositionedGraph;
pub use types::PositionedNode;
pub use types::PositionedNote;

const CONTAINER_PADDING: f64 = 28.0;
const CONTAINER_HEADER_HEIGHT: f64 = 44.0;
const CONTAINER_MIN_WIDTH: f64 = 200.0;
const CONTAINER_MIN_HEIGHT: f64 = 112.0;
const MULTIPLE_OFFSET: f64 = 12.0;
const NOTE_GAP: f64 = 16.0;
const NOTE_PADDING: f64 = 12.0;
const NOTE_LINE_HEIGHT: f64 = 18.0;
const NOTE_MAX_CHARS: usize = 36;
const TEXT_PADDING_X: f64 = 20.0;
const MAX_TAPERED_ASPECT: f64 = 1.6;
const TEXT_PADDING_Y: f64 = 4.0;

struct Subtree {
    width: f64,
    height: f64,
    bounds: BTreeMap<Identifier, Bounds>,
    notes: Vec<PositionedNote>,
}

struct Arrangement {
    width: f64,
    height: f64,
    positions: Vec<(f64, f64)>,
}

struct Level<'a> {
    document: &'a Document,
    ids: &'a [Identifier],
    subtrees: &'a [Subtree],
    layout: &'a Layout,
    path: &'a str,
    parents: &'a BTreeMap<Identifier, Identifier>,
}

struct TreePlacement {
    width: f64,
    height: f64,
    positions: BTreeMap<usize, (f64, f64)>,
}

struct TreeContext<'a> {
    children: &'a [BTreeSet<usize>],
    subtrees: &'a [Subtree],
    gap: f64,
    path: &'a str,
}

/// Positions every node using the document and container layout configuration.
pub fn layout_document(document: &Document) -> Result<PositionedGraph, Vec<Diagnostic>> {
    let parents = parent_map(document);
    let root_ids: Vec<Identifier> = document
        .nodes
        .keys()
        .filter(|id| !parents.contains_key(*id))
        .cloned()
        .collect();

    let mut subtrees = Vec::with_capacity(root_ids.len());
    for id in &root_ids {
        subtrees.push(build_subtree(document, id, &parents)?);
    }
    let root_layout = arrange(Level {
        document,
        ids: &root_ids,
        subtrees: &subtrees,
        layout: &document.layout,
        path: "layout",
        parents: &parents,
    })?;
    let mut bounds = BTreeMap::new();
    let mut notes = Vec::new();
    for (subtree, (x, y)) in subtrees.into_iter().zip(root_layout.positions) {
        merge_offset(&mut bounds, &mut notes, subtree, x, y);
    }

    if bounds.len() != document.nodes.len() {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutIncomplete,
            "nodes",
            "Layout did not position every node",
        )]);
    }

    let nodes = bounds
        .into_iter()
        .map(|(id, bounds)| {
            let parent = parents.get(&id).cloned();
            (id, PositionedNode { bounds, parent })
        })
        .collect();

    Ok(PositionedGraph {
        width: root_layout.width,
        height: root_layout.height,
        nodes,
        notes,
    })
}

fn build_subtree(
    document: &Document,
    id: &Identifier,
    parents: &BTreeMap<Identifier, Identifier>,
) -> Result<Subtree, Vec<Diagnostic>> {
    let Some(node) = document.nodes.get(id) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::MissingReference,
            "nodes",
            format!("Unknown node \"{id}\""),
        )]);
    };

    let NodeKind::Container {
        children, layout, ..
    } = &node.kind
    else {
        let (width, height) = measure_node(node);
        return Ok(attach_notes(
            id,
            node,
            width,
            height,
            BTreeMap::from([(
                id.clone(),
                Bounds {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                },
            )]),
            vec![],
        ));
    };

    let mut child_subtrees = Vec::with_capacity(children.len());
    for child in children {
        child_subtrees.push(build_subtree(document, child, parents)?);
    }
    let path = format!("nodes.{id}.layout");
    let child_layout = arrange(Level {
        document,
        ids: children,
        subtrees: &child_subtrees,
        layout,
        path: &path,
        parents,
    })?;
    let attribute_width = attribute_row_width(node);
    let label_width = text_width(&node.label, NODE_LABEL)
        + CONTAINER_PADDING * 2.0
        + if attribute_width > 0.0 {
            attribute_width + 12.0
        } else {
            0.0
        };
    let width = CONTAINER_MIN_WIDTH
        .max(label_width)
        .max(child_layout.width + CONTAINER_PADDING * 2.0);
    let height =
        CONTAINER_MIN_HEIGHT.max(child_layout.height + CONTAINER_HEADER_HEIGHT + CONTAINER_PADDING);
    let mut bounds = BTreeMap::from([(
        id.clone(),
        Bounds {
            x: 0.0,
            y: 0.0,
            width,
            height,
        },
    )]);
    let mut notes = Vec::new();
    let content_x = (width - child_layout.width) / 2.0;
    for (subtree, (x, y)) in child_subtrees.into_iter().zip(child_layout.positions) {
        merge_offset(
            &mut bounds,
            &mut notes,
            subtree,
            content_x + x,
            CONTAINER_HEADER_HEIGHT + y,
        );
    }

    Ok(attach_notes(id, node, width, height, bounds, notes))
}

fn arrange(level: Level<'_>) -> Result<Arrangement, Vec<Diagnostic>> {
    if level.subtrees.is_empty() {
        return Ok(Arrangement {
            width: 0.0,
            height: 0.0,
            positions: vec![],
        });
    }

    let gap = spacing(level.layout.spacing);
    match level.layout.mode {
        LayoutMode::Grid => Ok(arrange_grid(
            level.subtrees,
            grid_columns(level.subtrees.len()),
            gap,
        )),
        LayoutMode::Compact => Ok(arrange_compact_level(&level, gap)),
        LayoutMode::Flow => arrange_flow(&level, gap),
        LayoutMode::Tree => arrange_tree(&level, gap),
        LayoutMode::Radial => arrange_radial(&level, gap),
    }
}

fn arrange_compact_level(level: &Level<'_>, gap: f64) -> Arrangement {
    let neighbors = level_neighbors(level);
    if neighbors.iter().all(BTreeSet::is_empty) {
        return arrange_compact(level.subtrees, gap);
    }

    let columns = compact_columns(level.subtrees, gap);
    let rows = level.subtrees.len().div_ceil(columns);
    let mut cells: Vec<usize> = (0..level.subtrees.len()).collect();
    cells.sort_by(|first, second| {
        let first_column = *first % columns;
        let first_row = *first / columns;
        let second_column = *second % columns;
        let second_row = *second / columns;
        let first_distance = (first_column as f64 + 0.5 - columns as f64 / 2.0).abs()
            + (first_row as f64 + 0.5 - rows as f64 / 2.0).abs();
        let second_distance = (second_column as f64 + 0.5 - columns as f64 / 2.0).abs()
            + (second_row as f64 + 0.5 - rows as f64 / 2.0).abs();
        first_distance
            .total_cmp(&second_distance)
            .then_with(|| first.cmp(second))
    });
    let order = connectivity_order(&neighbors);
    let mut node_at_cell = vec![None; level.subtrees.len()];
    for (node_index, cell_index) in order.into_iter().zip(cells) {
        node_at_cell[cell_index] = Some(node_index);
    }
    let mut column_widths = vec![0.0_f64; columns];
    let mut row_heights = vec![0.0_f64; rows];
    for (cell_index, node_index) in node_at_cell.iter().enumerate() {
        let Some(node_index) = node_index else {
            continue;
        };
        let column = cell_index % columns;
        let row = cell_index / columns;
        column_widths[column] = column_widths[column].max(level.subtrees[*node_index].width);
        row_heights[row] = row_heights[row].max(level.subtrees[*node_index].height);
    }
    let column_x = offsets(&column_widths, gap);
    let row_y = offsets(&row_heights, gap);
    let mut positions = vec![(0.0, 0.0); level.subtrees.len()];
    for (cell_index, node_index) in node_at_cell.into_iter().enumerate() {
        let Some(node_index) = node_index else {
            continue;
        };
        let column = cell_index % columns;
        let row = cell_index / columns;
        let subtree = &level.subtrees[node_index];
        positions[node_index] = (
            column_x[column] + (column_widths[column] - subtree.width) / 2.0,
            row_y[row] + (row_heights[row] - subtree.height) / 2.0,
        );
    }

    Arrangement {
        width: extent(&column_widths, gap),
        height: extent(&row_heights, gap),
        positions,
    }
}

fn compact_columns(subtrees: &[Subtree], gap: f64) -> usize {
    let mut best_columns = grid_columns(subtrees.len());
    let initial = arrange_grid(subtrees, best_columns, gap);
    let mut best_score = aspect_score(initial.width, initial.height);
    for columns in 1..=subtrees.len() {
        let candidate = arrange_grid(subtrees, columns, gap);
        let score = aspect_score(candidate.width, candidate.height);
        if score + 0.01 < best_score {
            best_columns = columns;
            best_score = score;
        }
    }
    best_columns
}

fn connectivity_order(neighbors: &[BTreeSet<usize>]) -> Vec<usize> {
    let mut remaining: BTreeSet<usize> = (0..neighbors.len()).collect();
    let mut order = Vec::with_capacity(neighbors.len());
    while !remaining.is_empty() {
        let start = remaining
            .iter()
            .copied()
            .max_by_key(|index| (neighbors[*index].len(), std::cmp::Reverse(*index)))
            .expect("remaining nodes are non-empty");
        remaining.remove(&start);
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            order.push(current);
            for neighbor in &neighbors[current] {
                if remaining.remove(neighbor) {
                    queue.push_back(*neighbor);
                }
            }
        }
    }
    order
}

fn level_neighbors(level: &Level<'_>) -> Vec<BTreeSet<usize>> {
    let index_by_id: BTreeMap<&Identifier, usize> = level
        .ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let mut neighbors = vec![BTreeSet::new(); level.ids.len()];
    for relationship in level.document.relationships.values() {
        let source = level_index(&relationship.from.node, &index_by_id, level.parents);
        let target = level_index(&relationship.to.node, &index_by_id, level.parents);
        if let (Some(source), Some(target)) = (source, target)
            && source != target
        {
            neighbors[source].insert(target);
            neighbors[target].insert(source);
        }
    }
    neighbors
}

fn arrange_flow(level: &Level<'_>, gap: f64) -> Result<Arrangement, Vec<Diagnostic>> {
    let direction = level.layout.direction.unwrap_or(FlowDirection::TopToBottom);
    let orientation = match direction {
        FlowDirection::LeftToRight => Orientation::LeftToRight,
        FlowDirection::TopToBottom => Orientation::TopToBottom,
    };
    let index_by_id: BTreeMap<&Identifier, usize> = level
        .ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let mut edges = BTreeSet::new();
    for relationship in level.document.relationships.values() {
        let source = level_index(&relationship.from.node, &index_by_id, level.parents);
        let target = level_index(&relationship.to.node, &index_by_id, level.parents);
        if let (Some(source), Some(target)) = (source, target)
            && source != target
        {
            edges.insert((source, target));
        }
    }
    if edges.is_empty() {
        return Ok(arrange_grid(
            level.subtrees,
            grid_columns(level.subtrees.len()),
            gap,
        ));
    }

    let halo = Point::new(gap, gap);
    let mut graph = VisualGraph::new(orientation);
    let handles: Vec<_> = level
        .ids
        .iter()
        .zip(level.subtrees)
        .map(|(id, subtree)| {
            let size = Point::new(subtree.width, subtree.height);
            let mut element = Element::create(
                LayoutShapeKind::new_box(id.as_str()),
                StyleAttr::simple(),
                orientation,
                size,
            );
            element.pos = Position::new(Point::zero(), size, Point::zero(), halo);
            graph.add_node(element)
        })
        .collect();
    for (source, target) in edges {
        graph.add_edge(Arrow::simple(""), handles[source], handles[target]);
    }

    let layout_result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
        let mut writer = SVGWriter::new();
        graph.do_it(false, false, false, &mut writer);
    }));
    if layout_result.is_err() {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutFailed,
            format!("{}.mode", level.path),
            "The layered layout engine could not position this graph",
        )]);
    }

    let mut raw_positions: Vec<(f64, f64)> = handles
        .iter()
        .map(|handle| {
            let bounds = graph.element(*handle).pos.bbox(false);
            (bounds.0.x, bounds.0.y)
        })
        .collect();
    let min_x = raw_positions
        .iter()
        .map(|position| position.0)
        .fold(f64::INFINITY, f64::min);
    let min_y = raw_positions
        .iter()
        .map(|position| position.1)
        .fold(f64::INFINITY, f64::min);
    for position in &mut raw_positions {
        position.0 -= min_x;
        position.1 -= min_y;
    }
    let width = raw_positions
        .iter()
        .zip(level.subtrees)
        .map(|((x, _), subtree)| x + subtree.width)
        .fold(0.0, f64::max);
    let height = raw_positions
        .iter()
        .zip(level.subtrees)
        .map(|((_, y), subtree)| y + subtree.height)
        .fold(0.0, f64::max);

    Ok(Arrangement {
        width,
        height,
        positions: raw_positions,
    })
}

fn arrange_tree(level: &Level<'_>, gap: f64) -> Result<Arrangement, Vec<Diagnostic>> {
    let index_by_id: BTreeMap<&Identifier, usize> = level
        .ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let mut children = vec![BTreeSet::new(); level.ids.len()];
    let mut incoming = vec![0_usize; level.ids.len()];

    for relationship in level.document.relationships.values() {
        let source = level_index(&relationship.from.node, &index_by_id, level.parents);
        let target = level_index(&relationship.to.node, &index_by_id, level.parents);
        let (Some(source), Some(target)) = (source, target) else {
            continue;
        };
        if source != target && children[source].insert(target) {
            incoming[target] += 1;
        }
    }

    if let Some((index, _)) = incoming.iter().enumerate().find(|(_, count)| **count > 1) {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutMultipleParents,
            format!("{}.mode", level.path),
            format!(
                "Node \"{}\" has more than one parent in tree layout",
                level.ids[index]
            ),
        )]);
    }

    let mut roots: Vec<usize> = incoming
        .iter()
        .enumerate()
        .filter_map(|(index, count)| (*count == 0).then_some(index))
        .collect();
    if roots.is_empty() {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutCycle,
            format!("{}.mode", level.path),
            "Tree layout cannot contain relationship cycles",
        )]);
    }

    if let Some(root) = &level.layout.root {
        let Some(root_index) = level_index(root, &index_by_id, level.parents) else {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::InvalidLayoutRoot,
                format!("{}.root", level.path),
                format!("Node \"{root}\" is not part of this layout level"),
            )]);
        };
        if incoming[root_index] != 0 {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::InvalidLayoutRoot,
                format!("{}.root", level.path),
                format!("Node \"{root}\" has an incoming tree relationship"),
            )]);
        }
        roots.sort_by_key(|index| (*index != root_index, *index));
    }

    if children.iter().all(BTreeSet::is_empty) {
        return Ok(arrange_grid(
            level.subtrees,
            grid_columns(level.subtrees.len()),
            gap,
        ));
    }

    let mut visited = BTreeSet::new();
    let mut forest = Vec::with_capacity(roots.len());
    let context = TreeContext {
        children: &children,
        subtrees: level.subtrees,
        gap,
        path: level.path,
    };
    for root in roots {
        forest.push(build_tree(root, &context, &mut visited)?);
    }
    if visited.len() != level.ids.len() {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutCycle,
            format!("{}.mode", level.path),
            "Tree layout cannot contain relationship cycles",
        )]);
    }

    let width = forest.iter().map(|tree| tree.width).sum::<f64>()
        + gap * forest.len().saturating_sub(1) as f64;
    let height = forest.iter().map(|tree| tree.height).fold(0.0, f64::max);
    let mut positions = vec![(0.0, 0.0); level.ids.len()];
    let mut x = 0.0;
    for tree in forest {
        for (index, (node_x, node_y)) in tree.positions {
            positions[index] = (x + node_x, node_y);
        }
        x += tree.width + gap;
    }

    Ok(Arrangement {
        width,
        height,
        positions,
    })
}

fn arrange_radial(level: &Level<'_>, gap: f64) -> Result<Arrangement, Vec<Diagnostic>> {
    let index_by_id: BTreeMap<&Identifier, usize> = level
        .ids
        .iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let neighbors = level_neighbors(level);
    if neighbors.iter().all(BTreeSet::is_empty) {
        return Ok(arrange_grid(
            level.subtrees,
            grid_columns(level.subtrees.len()),
            gap,
        ));
    }

    let explicit_root = level
        .layout
        .root
        .as_ref()
        .map(|root| {
            level_index(root, &index_by_id, level.parents).ok_or_else(|| {
                vec![Diagnostic::error(
                    DiagnosticCode::InvalidLayoutRoot,
                    format!("{}.root", level.path),
                    format!("Node \"{root}\" is not part of this layout level"),
                )]
            })
        })
        .transpose()?;
    let components = connected_components(&neighbors, explicit_root);
    let component_layouts: Vec<TreePlacement> = components
        .iter()
        .map(|component| {
            let root = explicit_root
                .filter(|root| component.contains(root))
                .unwrap_or_else(|| radial_root(component, &neighbors));
            radial_component(component, root, &neighbors, level.subtrees, gap)
        })
        .collect();
    let component_boxes: Vec<Subtree> = component_layouts
        .iter()
        .map(|component| Subtree {
            width: component.width,
            height: component.height,
            bounds: BTreeMap::new(),
            notes: vec![],
        })
        .collect();
    let component_arrangement = arrange_compact(&component_boxes, gap * 2.0);
    let mut positions = vec![(0.0, 0.0); level.ids.len()];
    for (component, (offset_x, offset_y)) in component_layouts
        .into_iter()
        .zip(component_arrangement.positions)
    {
        for (index, (x, y)) in component.positions {
            positions[index] = (x + offset_x, y + offset_y);
        }
    }

    Ok(Arrangement {
        width: component_arrangement.width,
        height: component_arrangement.height,
        positions,
    })
}

fn connected_components(
    neighbors: &[BTreeSet<usize>],
    preferred: Option<usize>,
) -> Vec<Vec<usize>> {
    let mut remaining: BTreeSet<usize> = (0..neighbors.len()).collect();
    let mut starts = preferred.into_iter().collect::<Vec<_>>();
    starts.extend(0..neighbors.len());
    let mut components = Vec::new();

    for start in starts {
        if !remaining.remove(&start) {
            continue;
        }
        let mut component = vec![start];
        let mut queue = VecDeque::from([start]);
        while let Some(current) = queue.pop_front() {
            for neighbor in &neighbors[current] {
                if remaining.remove(neighbor) {
                    component.push(*neighbor);
                    queue.push_back(*neighbor);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    components
}

fn radial_root(component: &[usize], neighbors: &[BTreeSet<usize>]) -> usize {
    component
        .iter()
        .copied()
        .max_by_key(|index| (neighbors[*index].len(), std::cmp::Reverse(*index)))
        .expect("a connected component always has a node")
}

fn radial_component(
    component: &[usize],
    root: usize,
    neighbors: &[BTreeSet<usize>],
    subtrees: &[Subtree],
    gap: f64,
) -> TreePlacement {
    let component_set: BTreeSet<usize> = component.iter().copied().collect();
    let mut distances = BTreeMap::from([(root, 0_usize)]);
    let mut queue = VecDeque::from([root]);
    while let Some(current) = queue.pop_front() {
        let distance = distances[&current];
        for neighbor in &neighbors[current] {
            if component_set.contains(neighbor) && !distances.contains_key(neighbor) {
                distances.insert(*neighbor, distance + 1);
                queue.push_back(*neighbor);
            }
        }
    }

    let mut rings: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, distance) in distances {
        rings.entry(distance).or_default().push(index);
    }
    let max_dimension = component
        .iter()
        .map(|index| subtrees[*index].width.max(subtrees[*index].height))
        .fold(0.0, f64::max);
    let mut raw_positions = BTreeMap::new();
    for (distance, ring) in rings {
        if distance == 0 {
            let node = ring[0];
            raw_positions.insert(
                node,
                (-subtrees[node].width / 2.0, -subtrees[node].height / 2.0),
            );
            continue;
        }
        let circumference = ring
            .iter()
            .map(|index| subtrees[*index].width + gap)
            .sum::<f64>();
        let radius = (distance as f64 * (max_dimension + gap))
            .max(circumference / (2.0 * std::f64::consts::PI));
        for (offset, index) in ring.iter().enumerate() {
            let angle = -std::f64::consts::FRAC_PI_2
                + 2.0 * std::f64::consts::PI * offset as f64 / ring.len() as f64;
            raw_positions.insert(
                *index,
                (
                    radius * angle.cos() - subtrees[*index].width / 2.0,
                    radius * angle.sin() - subtrees[*index].height / 2.0,
                ),
            );
        }
    }

    let min_x = raw_positions
        .iter()
        .map(|(index, (x, _))| x.min(x + subtrees[*index].width))
        .fold(f64::INFINITY, f64::min);
    let min_y = raw_positions
        .iter()
        .map(|(index, (_, y))| y.min(y + subtrees[*index].height))
        .fold(f64::INFINITY, f64::min);
    let positions: BTreeMap<usize, (f64, f64)> = raw_positions
        .into_iter()
        .map(|(index, (x, y))| (index, (x - min_x, y - min_y)))
        .collect();
    let width = positions
        .iter()
        .map(|(index, (x, _))| x + subtrees[*index].width)
        .fold(0.0, f64::max);
    let height = positions
        .iter()
        .map(|(index, (_, y))| y + subtrees[*index].height)
        .fold(0.0, f64::max);

    TreePlacement {
        width,
        height,
        positions,
    }
}

fn build_tree(
    index: usize,
    context: &TreeContext<'_>,
    visited: &mut BTreeSet<usize>,
) -> Result<TreePlacement, Vec<Diagnostic>> {
    if !visited.insert(index) {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::LayoutCycle,
            format!("{}.mode", context.path),
            "Tree layout cannot contain relationship cycles",
        )]);
    }

    let child_layouts: Vec<TreePlacement> = context.children[index]
        .iter()
        .map(|child| build_tree(*child, context, visited))
        .collect::<Result<_, _>>()?;
    let children_width = child_layouts.iter().map(|child| child.width).sum::<f64>()
        + context.gap * child_layouts.len().saturating_sub(1) as f64;
    let width = context.subtrees[index].width.max(children_width);
    let child_height = child_layouts
        .iter()
        .map(|child| child.height)
        .fold(0.0, f64::max);
    let height = context.subtrees[index].height
        + if child_layouts.is_empty() {
            0.0
        } else {
            context.gap + child_height
        };
    let mut positions =
        BTreeMap::from([(index, ((width - context.subtrees[index].width) / 2.0, 0.0))]);
    let mut x = (width - children_width) / 2.0;
    for child in child_layouts {
        for (child_index, (child_x, child_y)) in child.positions {
            positions.insert(
                child_index,
                (
                    x + child_x,
                    context.subtrees[index].height + context.gap + child_y,
                ),
            );
        }
        x += child.width + context.gap;
    }

    Ok(TreePlacement {
        width,
        height,
        positions,
    })
}

fn level_index(
    node: &Identifier,
    indexes: &BTreeMap<&Identifier, usize>,
    parents: &BTreeMap<Identifier, Identifier>,
) -> Option<usize> {
    let mut current = node;
    loop {
        if let Some(index) = indexes.get(current) {
            return Some(*index);
        }
        current = parents.get(current)?;
    }
}

fn arrange_compact(subtrees: &[Subtree], gap: f64) -> Arrangement {
    let mut best = arrange_grid(subtrees, 1, gap);
    let mut best_score = aspect_score(best.width, best.height);
    let mut best_area = best.width * best.height;

    for columns in 2..=subtrees.len() {
        let candidate = arrange_grid(subtrees, columns, gap);
        let score = aspect_score(candidate.width, candidate.height);
        let area = candidate.width * candidate.height;
        if score < best_score || (score == best_score && area < best_area) {
            best = candidate;
            best_score = score;
            best_area = area;
        }
    }
    best
}

fn arrange_grid(subtrees: &[Subtree], columns: usize, gap: f64) -> Arrangement {
    let columns = columns.max(1).min(subtrees.len());
    let rows = subtrees.len().div_ceil(columns);
    let mut column_widths = vec![0.0_f64; columns];
    let mut row_heights = vec![0.0_f64; rows];

    for (index, subtree) in subtrees.iter().enumerate() {
        let column = index % columns;
        let row = index / columns;
        column_widths[column] = column_widths[column].max(subtree.width);
        row_heights[row] = row_heights[row].max(subtree.height);
    }

    let column_x = offsets(&column_widths, gap);
    let row_y = offsets(&row_heights, gap);
    let positions = subtrees
        .iter()
        .enumerate()
        .map(|(index, subtree)| {
            let column = index % columns;
            let row = index / columns;
            (
                column_x[column] + (column_widths[column] - subtree.width) / 2.0,
                row_y[row] + (row_heights[row] - subtree.height) / 2.0,
            )
        })
        .collect();

    Arrangement {
        width: extent(&column_widths, gap),
        height: extent(&row_heights, gap),
        positions,
    }
}

fn offsets(sizes: &[f64], gap: f64) -> Vec<f64> {
    let mut current = 0.0;
    sizes
        .iter()
        .map(|size| {
            let offset = current;
            current += size + gap;
            offset
        })
        .collect()
}

fn extent(sizes: &[f64], gap: f64) -> f64 {
    sizes.iter().sum::<f64>() + gap * sizes.len().saturating_sub(1) as f64
}

fn aspect_score(width: f64, height: f64) -> f64 {
    if width == 0.0 || height == 0.0 {
        return 0.0;
    }
    ((width / height) / (4.0 / 3.0)).ln().abs()
}

fn grid_columns(count: usize) -> usize {
    (count as f64).sqrt().ceil() as usize
}

fn spacing(spacing: Spacing) -> f64 {
    match spacing {
        Spacing::Tight => 24.0,
        Spacing::Normal => 48.0,
        Spacing::Loose => 80.0,
    }
}

fn measure_node(node: &Node) -> (f64, f64) {
    let attribute_height = if node.attributes.is_empty() {
        0.0
    } else {
        30.0
    };
    let extra_lines = label_lines(node).len().saturating_sub(1) as f64 * 18.0;
    let (min_width, height) = match &node.kind {
        NodeKind::Actor { .. } => (164.0, 128.0 + extra_lines),
        NodeKind::Service { .. } | NodeKind::Queue => (180.0, 96.0 + extra_lines),
        NodeKind::Operation { .. } | NodeKind::Gateway { .. } => (190.0, 104.0 + extra_lines),
        NodeKind::Datastore { .. } => (190.0, 112.0 + extra_lines),
        NodeKind::Artifact { .. } => (170.0, 104.0 + extra_lines),
        NodeKind::Decision => (160.0, 120.0 + extra_lines),
        NodeKind::Schema { fields, values, .. } => {
            let member_width = fields
                .iter()
                .map(|(id, field)| {
                    text_width(id.as_str(), MEMBER).max(text_width(&field.label, MEMBER))
                        + field
                            .data_type
                            .as_deref()
                            .map_or(0.0, |data_type| text_width(data_type, MEMBER) + 40.0)
                })
                .chain(
                    values
                        .values()
                        .map(|member| text_width(&member.label, MEMBER)),
                )
                .fold(0.0_f64, f64::max);
            (
                220.0_f64.max(member_width + 48.0),
                56.0 + (fields.len() + values.len()).max(1) as f64 * 28.0,
            )
        }
        NodeKind::Interface { operations, .. } => {
            let member_width = operations
                .values()
                .map(|operation| text_width(&operation.label, MEMBER))
                .fold(0.0_f64, f64::max);
            (
                220.0_f64.max(member_width + 48.0),
                56.0 + operations.len().max(1) as f64 * 28.0,
            )
        }
        NodeKind::Custom { shape, .. } => match shape {
            CustomShape::Circle | CustomShape::Diamond | CustomShape::Hexagon => {
                (140.0, 140.0 + extra_lines)
            }
            CustomShape::Document | CustomShape::Cylinder => (180.0, 108.0 + extra_lines),
            CustomShape::Rectangle
            | CustomShape::RoundedRectangle
            | CustomShape::Parallelogram
            | CustomShape::Chevron => (190.0, 104.0 + extra_lines),
        },
        NodeKind::Container { .. } => unreachable!(),
    };
    let min_width = min_width.max(attribute_row_width(node));
    let mut height = height + attribute_height;
    let mut width = fit_width(node, min_width, height);
    // Shapes that narrow toward the top and bottom fit text far better taller
    // than wider, so trade width for height instead of stretching them flat.
    if matches!(
        &node.kind,
        NodeKind::Decision
            | NodeKind::Custom {
                shape: CustomShape::Diamond | CustomShape::Circle,
                ..
            }
    ) {
        let base_height = height;
        while width / height > MAX_TAPERED_ASPECT && height < base_height * 2.0 {
            height += 8.0;
            width = fit_width(node, min_width, height);
        }
    }
    if node.multiple {
        width += MULTIPLE_OFFSET;
        height += MULTIPLE_OFFSET;
    }
    (width, height)
}

/// The narrowest width, from `min_width` up, at which every line of text the
/// node draws stays clear of its outline.
fn fit_width(node: &Node, min_width: f64, height: f64) -> f64 {
    let fits = |width: f64| {
        let bounds = Bounds {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let outline = outline(node, bounds);
        node_label_lines(node, bounds)
            .iter()
            .map(|line| line.bounds())
            .chain(node_badge(node, bounds).map(|badge| badge.bounds()))
            .all(|text| {
                // Start-anchored text sits at a fixed inset from the left edge, so
                // padding only constrains its far side; centered text is symmetric.
                let left = (text.x - TEXT_PADDING_X).max(bounds.x);
                outline.contains_bounds(
                    bounds,
                    Bounds {
                        x: left,
                        y: text.y - TEXT_PADDING_Y,
                        width: text.x + text.width + TEXT_PADDING_X - left,
                        height: text.height + TEXT_PADDING_Y * 2.0,
                    },
                )
            })
    };
    if fits(min_width) {
        return min_width;
    }
    let mut low = min_width;
    let mut high = min_width * 2.0;
    while !fits(high) {
        if high >= min_width * 16.0 {
            return high;
        }
        low = high;
        high *= 2.0;
    }
    while high - low > 0.5 {
        let middle = (low + high) / 2.0;
        if fits(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high.ceil()
}

fn attribute_row_width(node: &Node) -> f64 {
    if node.attributes.is_empty() {
        return 0.0;
    }
    node.attributes
        .iter()
        .map(attribute_badge_width)
        .sum::<f64>()
        + node.attributes.len().saturating_sub(1) as f64 * 6.0
        + 24.0
}

fn attach_notes(
    owner: &Identifier,
    node: &Node,
    node_width: f64,
    node_height: f64,
    bounds: BTreeMap<Identifier, Bounds>,
    mut notes: Vec<PositionedNote>,
) -> Subtree {
    let mut y = 0.0;
    let mut note_width = 0.0_f64;
    for (index, text) in node.notes.iter().enumerate() {
        let lines = wrap_text(text, NOTE_MAX_CHARS);
        let width = lines
            .iter()
            .map(|line| text_width(line, NOTE))
            .fold(0.0, f64::max)
            + NOTE_PADDING * 2.0;
        let height = lines.len() as f64 * NOTE_LINE_HEIGHT + NOTE_PADDING * 2.0;
        note_width = note_width.max(width);
        notes.push(PositionedNote {
            owner: owner.clone(),
            index,
            lines,
            bounds: Bounds {
                x: node_width + NOTE_GAP,
                y,
                width,
                height,
            },
        });
        y += height + NOTE_GAP;
    }
    let notes_height = (y - NOTE_GAP).max(0.0);
    Subtree {
        width: node_width
            + if note_width > 0.0 {
                NOTE_GAP + note_width
            } else {
                0.0
            },
        height: node_height.max(notes_height),
        bounds,
        notes,
    }
}

fn merge_offset(
    destination: &mut BTreeMap<Identifier, Bounds>,
    destination_notes: &mut Vec<PositionedNote>,
    source: Subtree,
    dx: f64,
    dy: f64,
) {
    destination.extend(source.bounds.into_iter().map(|(id, bounds)| {
        (
            id,
            Bounds {
                x: bounds.x + dx,
                y: bounds.y + dy,
                ..bounds
            },
        )
    }));
    destination_notes.extend(source.notes.into_iter().map(|mut note| {
        note.bounds.x += dx;
        note.bounds.y += dy;
        note
    }));
}

fn parent_map(document: &Document) -> BTreeMap<Identifier, Identifier> {
    let mut parents = BTreeMap::new();
    for (parent, node) in &document.nodes {
        if let NodeKind::Container { children, .. } = &node.kind {
            for child in children {
                parents.insert(child.clone(), parent.clone());
            }
        }
    }
    parents
}
