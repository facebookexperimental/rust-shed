/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Typed mutations over canonical Blueprint documents.

use std::collections::BTreeSet;

use serde::Deserialize;
use serde::Serialize;

use crate::diagnostics::Diagnostic;
use crate::diagnostics::DiagnosticCode;
use crate::document::ContainerVariant;
use crate::document::Document;
use crate::document::Identifier;
use crate::document::Layout;
use crate::document::Node;
use crate::document::NodeKind;
use crate::document::Spacing;

/// Canonical document changes supported by the Rust and WASM interfaces.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "operation", rename_all = "camelCase", deny_unknown_fields)]
pub enum DocumentMutation {
    CreateContainer {
        children: Vec<Identifier>,
    },
    RemoveContainer {
        container: Identifier,
    },
    MoveNodeToContainer {
        node: Identifier,
        container: Option<Identifier>,
    },
    SetLayoutSpacing {
        spacing: Spacing,
    },
}

/// Canonical document returned after applying a mutation.
#[derive(Clone, Debug)]
pub struct MutationResult {
    pub(crate) document: Document,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) changed: bool,
}

impl MutationResult {
    /// Returns the canonical mutated document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Returns non-fatal diagnostics from canonicalizing the result.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Reports whether the operation changed the canonical document.
    pub fn changed(&self) -> bool {
        self.changed
    }
}

pub(crate) fn apply_document_mutation(
    document: &Document,
    mutation: DocumentMutation,
) -> Result<(Document, bool), Vec<Diagnostic>> {
    let mut document = document.clone();
    let changed = match mutation {
        DocumentMutation::CreateContainer { children } => {
            create_container(&mut document, children)?;
            true
        }
        DocumentMutation::RemoveContainer { container } => {
            remove_container(&mut document, &container)?;
            true
        }
        DocumentMutation::MoveNodeToContainer { node, container } => {
            move_node_to_container(&mut document, &node, container.as_ref())?
        }
        DocumentMutation::SetLayoutSpacing { spacing } => {
            if document.layout.spacing == spacing {
                false
            } else {
                document.layout.spacing = spacing;
                true
            }
        }
    };
    Ok((document, changed))
}

fn create_container(
    document: &mut Document,
    children: Vec<Identifier>,
) -> Result<(), Vec<Diagnostic>> {
    if children.len() < 2 {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::InvalidMember,
            "mutation.children",
            "Creating a container requires at least two child nodes",
        )]);
    }
    let mut unique = BTreeSet::new();
    for (index, child) in children.iter().enumerate() {
        if !document.nodes.contains_key(child) {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::MissingReference,
                format!("mutation.children[{index}]"),
                format!("Unknown child node \"{child}\""),
            )]);
        }
        if !unique.insert(child) {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::InvalidMember,
                format!("mutation.children[{index}]"),
                format!("Duplicate child node \"{child}\""),
            )]);
        }
    }

    remove_children_from_containers(document, &children);
    let mut index = document
        .nodes
        .values()
        .filter(|node| matches!(node.kind, NodeKind::Container { .. }))
        .count()
        + 1;
    let container_id = loop {
        let candidate = Identifier::new(format!("group{index}"))
            .expect("generated group identifiers use the valid ASCII grammar");
        if !document.nodes.contains_key(&candidate) {
            break candidate;
        }
        index += 1;
    };
    document.nodes.insert(
        container_id,
        Node {
            label: format!("Group {index}"),
            description: None,
            multiple: false,
            attributes: vec![],
            notes: vec![],
            kind: NodeKind::Container {
                variant: Some(ContainerVariant::Domain),
                children,
                layout: Layout::default(),
            },
        },
    );
    Ok(())
}

fn remove_container(
    document: &mut Document,
    container_id: &Identifier,
) -> Result<(), Vec<Diagnostic>> {
    let Some(container) = document.nodes.get(container_id) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::MissingReference,
            "mutation.container",
            format!("Unknown container \"{container_id}\""),
        )]);
    };
    let NodeKind::Container { children, .. } = &container.kind else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::InvalidMember,
            "mutation.container",
            format!("Node \"{container_id}\" is not a container"),
        )]);
    };
    let children = children.clone();
    for node in document.nodes.values_mut() {
        let NodeKind::Container {
            children: siblings, ..
        } = &mut node.kind
        else {
            continue;
        };
        if !siblings.contains(container_id) {
            continue;
        }
        siblings.retain(|child| child != container_id);
        for child in &children {
            if !siblings.contains(child) {
                siblings.push(child.clone());
            }
        }
    }
    document.nodes.remove(container_id);
    Ok(())
}

fn move_node_to_container(
    document: &mut Document,
    node_id: &Identifier,
    target_container_id: Option<&Identifier>,
) -> Result<bool, Vec<Diagnostic>> {
    if !document.nodes.contains_key(node_id) {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::MissingReference,
            "mutation.node",
            format!("Unknown node \"{node_id}\""),
        )]);
    }
    if let Some(container_id) = target_container_id {
        let Some(target) = document.nodes.get(container_id) else {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::MissingReference,
                "mutation.container",
                format!("Unknown container \"{container_id}\""),
            )]);
        };
        if !matches!(target.kind, NodeKind::Container { .. }) {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::InvalidMember,
                "mutation.container",
                format!("Node \"{container_id}\" is not a container"),
            )]);
        }
    }

    let current_container = document.nodes.iter().find_map(|(id, node)| {
        let NodeKind::Container { children, .. } = &node.kind else {
            return None;
        };
        children.contains(node_id).then_some(id)
    });
    if current_container == target_container_id {
        return Ok(false);
    }

    remove_children_from_containers(document, std::slice::from_ref(node_id));
    if let Some(container_id) = target_container_id
        && let Some(target) = document.nodes.get_mut(container_id)
        && let NodeKind::Container { children, .. } = &mut target.kind
    {
        children.push(node_id.clone());
    }
    Ok(true)
}

fn remove_children_from_containers(document: &mut Document, removed: &[Identifier]) {
    for node in document.nodes.values_mut() {
        if let NodeKind::Container { children, .. } = &mut node.kind {
            children.retain(|child| !removed.contains(child));
        }
    }
}
