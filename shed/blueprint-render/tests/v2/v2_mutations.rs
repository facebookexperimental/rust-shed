/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use blueprint_render::ValidatedDocument;
use blueprint_render::diagnostics::DiagnosticCode;
use blueprint_render::document::Identifier;
use blueprint_render::document::Spacing;
use blueprint_render::mutations::DocumentMutation;

const DOCUMENT: &str = r#"{
  "$schema": "blueprint/v2.0.0",
  "id": "mutations",
  "title": "Mutations",
  "nodes": {
    "first": {"type": "service", "label": "First"},
    "second": {"type": "service", "label": "Second"},
    "existing": {
      "type": "container",
      "label": "Existing",
      "children": ["first"]
    }
  },
  "relationships": {}
}"#;

#[test]
fn rust_owns_container_creation_movement_and_removal() {
    let document = ValidatedDocument::from_json(DOCUMENT).unwrap();
    let created = document
        .apply_mutation(DocumentMutation::CreateContainer {
            children: vec![
                Identifier::new("first").unwrap(),
                Identifier::new("second").unwrap(),
            ],
        })
        .unwrap();
    assert!(created.changed());
    let json = serde_json::to_value(created.document()).unwrap();
    assert_eq!(json["nodes"]["existing"]["children"], serde_json::json!([]));
    assert_eq!(
        json["nodes"]["group2"]["children"],
        serde_json::json!(["first", "second"]),
    );

    let moved = ValidatedDocument::from_json(&serde_json::to_string(created.document()).unwrap())
        .unwrap()
        .apply_mutation(DocumentMutation::MoveNodeToContainer {
            node: Identifier::new("first").unwrap(),
            container: Some(Identifier::new("existing").unwrap()),
        })
        .unwrap();
    let json = serde_json::to_value(moved.document()).unwrap();
    assert_eq!(
        json["nodes"]["existing"]["children"],
        serde_json::json!(["first"]),
    );
    assert_eq!(
        json["nodes"]["group2"]["children"],
        serde_json::json!(["second"]),
    );

    let removed = ValidatedDocument::from_json(&serde_json::to_string(moved.document()).unwrap())
        .unwrap()
        .apply_mutation(DocumentMutation::RemoveContainer {
            container: Identifier::new("group2").unwrap(),
        })
        .unwrap();
    assert!(removed.changed());
    let json = serde_json::to_value(removed.document()).unwrap();
    assert!(json["nodes"].get("group2").is_none());
    assert!(json["nodes"].get("second").is_some());
}

#[test]
fn mutation_reports_noops_and_revalidates_cycles() {
    let document = ValidatedDocument::from_json(DOCUMENT).unwrap();
    let no_change = document
        .apply_mutation(DocumentMutation::MoveNodeToContainer {
            node: Identifier::new("first").unwrap(),
            container: Some(Identifier::new("existing").unwrap()),
        })
        .unwrap();
    assert!(!no_change.changed());

    let cycle = document
        .apply_mutation(DocumentMutation::MoveNodeToContainer {
            node: Identifier::new("existing").unwrap(),
            container: Some(Identifier::new("existing").unwrap()),
        })
        .unwrap_err();
    assert_eq!(cycle.diagnostics()[0].code, DiagnosticCode::ContainerCycle);
}

#[test]
fn mutation_changes_document_spacing() {
    let document = ValidatedDocument::from_json(DOCUMENT).unwrap();
    let changed = document
        .apply_mutation(DocumentMutation::SetLayoutSpacing {
            spacing: Spacing::Loose,
        })
        .unwrap();
    assert!(changed.changed());
    assert_eq!(changed.document().layout.spacing, Spacing::Loose);
}

#[test]
fn mutation_rejects_missing_duplicate_and_malformed_inputs() {
    let document = ValidatedDocument::from_json(DOCUMENT).unwrap();
    let missing = document
        .apply_mutation(DocumentMutation::CreateContainer {
            children: vec![
                Identifier::new("first").unwrap(),
                Identifier::new("missing").unwrap(),
            ],
        })
        .unwrap_err();
    assert_eq!(
        missing.diagnostics()[0].code,
        DiagnosticCode::MissingReference
    );
    assert_eq!(missing.diagnostics()[0].path, "mutation.children[1]");

    let duplicate = document
        .apply_mutation(DocumentMutation::CreateContainer {
            children: vec![
                Identifier::new("first").unwrap(),
                Identifier::new("first").unwrap(),
            ],
        })
        .unwrap_err();
    assert_eq!(
        duplicate.diagnostics()[0].code,
        DiagnosticCode::InvalidMember
    );
    assert_eq!(duplicate.diagnostics()[0].path, "mutation.children[1]");

    assert!(serde_json::from_str::<DocumentMutation>(r#"{"operation":"unknown"}"#).is_err());
    assert!(
        serde_json::from_str::<DocumentMutation>(
            r#"{"operation":"setLayoutSpacing","spacing":"normal","extra":true}"#,
        )
        .is_err()
    );
}

#[test]
fn removing_nested_container_promotes_children_and_revalidates_references() {
    let nested = ValidatedDocument::from_json(
        r#"{
          "$schema": "blueprint/v2.0.0",
          "id": "nested-mutation",
          "title": "Nested Mutation",
          "nodes": {
            "first": {"type": "service", "label": "First"},
            "inner": {
              "type": "container",
              "label": "Inner",
              "children": ["first"]
            },
            "outer": {
              "type": "container",
              "label": "Outer",
              "children": ["inner"]
            }
          },
          "relationships": {}
        }"#,
    )
    .unwrap();
    let removed = nested
        .apply_mutation(DocumentMutation::RemoveContainer {
            container: Identifier::new("inner").unwrap(),
        })
        .unwrap();
    let json = serde_json::to_value(removed.document()).unwrap();
    assert_eq!(
        json["nodes"]["outer"]["children"],
        serde_json::json!(["first"]),
    );

    let referenced = ValidatedDocument::from_json(
        r#"{
          "$schema": "blueprint/v2.0.0",
          "id": "referenced-container",
          "title": "Referenced Container",
          "nodes": {
            "source": {"type": "service", "label": "Source"},
            "target": {"type": "container", "label": "Target", "children": []}
          },
          "relationships": {
            "source-target": {"from": "source", "to": "target", "type": "call"}
          }
        }"#,
    )
    .unwrap();
    let error = referenced
        .apply_mutation(DocumentMutation::RemoveContainer {
            container: Identifier::new("target").unwrap(),
        })
        .unwrap_err();
    assert_eq!(
        error.diagnostics()[0].code,
        DiagnosticCode::MissingReference
    );
    assert_eq!(
        error.diagnostics()[0].path,
        "relationships.source-target.to"
    );
}
