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
use std::path::Path;

use blueprint_render::api::check_json;
use blueprint_render::diagnostics::DiagnosticCode;
use blueprint_render::document::ActorVariant;
use blueprint_render::document::ArtifactVariant;
use blueprint_render::document::Attribute;
use blueprint_render::document::ColorScheme;
use blueprint_render::document::ContainerVariant;
use blueprint_render::document::CustomShape;
use blueprint_render::document::DatastoreVariant;
use blueprint_render::document::FlowDirection;
use blueprint_render::document::GatewayVariant;
use blueprint_render::document::Icon;
use blueprint_render::document::Identifier;
use blueprint_render::document::InterfaceVariant;
use blueprint_render::document::LayoutMode;
use blueprint_render::document::NodeType;
use blueprint_render::document::OperationVariant;
use blueprint_render::document::RelationshipType;
use blueprint_render::document::SchemaVariant;
use blueprint_render::document::SchemaVersion;
use blueprint_render::document::ServiceVariant;
use blueprint_render::document::Spacing;
use serde_json::Value;

use crate::test_dir;

fn fixture_dir() -> String {
    format!("{}/fixtures/v2", test_dir())
}

fn read_fixture(relative_path: &str) -> String {
    let path = Path::new(&fixture_dir()).join(relative_path);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
}

fn assert_valid(value: Value, case: &str) {
    let outcome = check_json(&serde_json::to_string(&value).unwrap());
    assert!(outcome.ok, "{case} failed: {:?}", outcome.diagnostics);
}

#[test]
fn valid_contract_fixtures_parse_to_canonical_documents() {
    let manifest: Value = serde_json::from_str(&read_fixture("cases.json")).unwrap();
    for path in manifest["valid"].as_array().unwrap() {
        let path = path.as_str().unwrap();
        let outcome = check_json(&read_fixture(path));
        assert!(outcome.ok, "{path} failed: {:?}", outcome.diagnostics);
        let document = outcome
            .document
            .unwrap_or_else(|| panic!("{path} did not produce a canonical document"));
        assert_eq!(document.schema, SchemaVersion);
    }
}

#[test]
fn invalid_contract_fixtures_report_the_expected_diagnostic() {
    let manifest: Value = serde_json::from_str(&read_fixture("cases.json")).unwrap();
    for case in manifest["invalid"].as_array().unwrap() {
        let path = case["path"].as_str().unwrap();
        let expected_code = case["code"].as_u64().unwrap();
        let expected_path = case["diagnosticPath"].as_str().unwrap();
        let outcome = check_json(&read_fixture(path));
        assert!(!outcome.ok, "{path} unexpectedly passed");
        assert!(outcome.document.is_none(), "{path} returned a document");
        assert!(
            outcome
                .diagnostics
                .iter()
                .any(
                    |diagnostic| diagnostic.code.number() as u64 == expected_code
                        && diagnostic.path == expected_path
                ),
            "{path} did not report {expected_code} at {expected_path}: {:?}",
            outcome.diagnostics,
        );
    }
}

#[test]
fn serde_reports_syntax_and_root_shape_errors() {
    let malformed = check_json("{");
    assert_eq!(malformed.diagnostics[0].code, DiagnosticCode::InvalidJson);

    let trailing = check_json(r#"{"$schema":"blueprint/v2.0.0","id":"one","title":"One"} {}"#);
    assert_eq!(trailing.diagnostics[0].code, DiagnosticCode::InvalidJson);

    let array = check_json("[]");
    assert_eq!(array.diagnostics[0].code, DiagnosticCode::DocumentNotObject);
}

#[test]
fn serde_preserves_attribute_indexes_through_tagged_nodes() {
    let outcome = check_json(
        r#"{
            "$schema": "blueprint/v2.0.0",
            "id": "attributes",
            "title": "Attributes",
            "nodes": {
                "api": {
                    "type": "service",
                    "label": "API",
                    "attributes": ["warning", "healthy"]
                }
            },
            "relationships": {}
        }"#,
    );

    assert_eq!(
        outcome.diagnostics[0].code,
        DiagnosticCode::UnknownAttribute
    );
    assert_eq!(outcome.diagnostics[0].path, "nodes.api.attributes[1]");
    let json = serde_json::to_value(&outcome.diagnostics[0]).unwrap();
    assert_eq!(json["code"], DiagnosticCode::UnknownAttribute.number());
    assert_eq!(json["path"], "nodes.api.attributes[1]");
    assert_eq!(DiagnosticCode::UnknownAttribute.to_string(), "1203");
}

#[test]
fn canonicalization_materializes_v2_defaults() {
    let outcome = check_json(&read_fixture("valid/minimal.blueprint"));
    let document = outcome.document.expect("minimal fixture should parse");
    let json = serde_json::to_value(document).unwrap();

    assert_eq!(json["colorScheme"], "light");
    assert_eq!(json["layout"]["mode"], "compact");
    assert_eq!(json["layout"]["spacing"], "normal");
    assert_eq!(json["nodes"], serde_json::json!({}));
    assert_eq!(json["relationships"], serde_json::json!({}));
}

#[test]
fn identifier_accepts_the_contract_boundaries() {
    assert!(Identifier::new("_worker-2").is_ok());
    assert!(Identifier::new(format!("a{}", "b".repeat(511))).is_ok());
    assert!(Identifier::new("").is_err());
    assert!(Identifier::new("2worker").is_err());
    assert!(Identifier::new("worker.name").is_err());
    assert!(Identifier::new(format!("a{}", "b".repeat(512))).is_err());
}

#[test]
fn vocabulary_enums_round_trip_their_wire_values() {
    macro_rules! assert_round_trips {
        ($($enum_type:ty),+ $(,)?) => {
            $(for value in <$enum_type>::ALL {
                let encoded = value.as_str();
                assert_eq!(encoded.parse::<$enum_type>().unwrap(), *value);
                assert_eq!(value.to_string(), encoded);
            })+
        };
    }

    assert_round_trips!(
        NodeType,
        ColorScheme,
        LayoutMode,
        FlowDirection,
        Spacing,
        Attribute,
        RelationshipType,
        ActorVariant,
        ServiceVariant,
        OperationVariant,
        DatastoreVariant,
        GatewayVariant,
        ArtifactVariant,
        ContainerVariant,
        SchemaVariant,
        InterfaceVariant,
        CustomShape,
        Icon,
    );
}

#[test]
fn canonical_json_is_deterministic() {
    let input = read_fixture("valid/architecture.blueprint");
    let first = check_json(&input).document.unwrap();
    let second = check_json(&input).document.unwrap();
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap(),
    );
}

#[test]
fn api_description_values_are_accepted() {
    let api_description: Value = serde_json::from_str(&read_fixture("api.json")).unwrap();

    for (node_type, variants) in api_description["nodeTypes"].as_object().unwrap() {
        let variants = variants.as_array().unwrap();
        let cases: Vec<Option<&str>> = if variants.is_empty() {
            vec![None]
        } else {
            variants
                .iter()
                .filter_map(|variant| variant.as_str())
                .map(Some)
                .collect()
        };
        for variant in cases {
            let mut node = serde_json::json!({"type": node_type, "label": "Node"});
            if let Some(variant) = variant {
                node["variant"] = variant.into();
            }
            if node_type == "custom" {
                node["shape"] = "rectangle".into();
            }
            assert_valid(
                serde_json::json!({
                    "$schema": "blueprint/v2.0.0",
                    "id": "api_description-node",
                    "title": "API Node",
                    "nodes": {"node": node},
                    "relationships": {},
                }),
                &format!("node type {node_type} variant {variant:?}"),
            );
        }
    }

    for relationship_type in api_description["relationshipTypes"].as_array().unwrap() {
        let relationship_type = relationship_type.as_str().unwrap();
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-relationship",
                "title": "API Relationship",
                "nodes": {
                    "source": {"type": "service", "label": "Source"},
                    "target": {"type": "service", "label": "Target"},
                },
                "relationships": {
                    "relationship": {
                        "from": "source",
                        "to": "target",
                        "type": relationship_type,
                    },
                },
            }),
            &format!("relationship type {relationship_type}"),
        );
    }

    for attribute in api_description["attributes"].as_array().unwrap() {
        let attribute = attribute.as_str().unwrap();
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-attribute",
                "title": "API Attribute",
                "nodes": {
                    "node": {
                        "type": "service",
                        "label": "Node",
                        "attributes": [attribute],
                    },
                },
                "relationships": {},
            }),
            &format!("attribute {attribute}"),
        );
    }

    for shape in api_description["customShapes"].as_array().unwrap() {
        let shape = shape.as_str().unwrap();
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-shape",
                "title": "API Shape",
                "nodes": {"node": {"type": "custom", "label": "Node", "shape": shape}},
                "relationships": {},
            }),
            &format!("shape {shape}"),
        );
    }

    for icon in api_description["icons"].as_array().unwrap() {
        let icon = icon.as_str().unwrap();
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-icon",
                "title": "API Icon",
                "nodes": {
                    "node": {
                        "type": "custom",
                        "label": "Node",
                        "shape": "rectangle",
                        "icon": icon,
                    },
                },
                "relationships": {},
            }),
            &format!("icon {icon}"),
        );
    }
}

#[test]
fn rust_api_description_matches_the_fixture() {
    let expected: Value = serde_json::from_str(&read_fixture("api.json")).unwrap();
    let actual = serde_json::to_value(blueprint_render::api::description()).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn layout_api_description_values_are_accepted() {
    let api_description: Value = serde_json::from_str(&read_fixture("api.json")).unwrap();
    for mode in api_description["layoutModes"].as_array().unwrap() {
        let mode = mode.as_str().unwrap();
        let layout = match mode {
            "flow" => serde_json::json!({"mode": mode, "direction": "LR"}),
            "tree" | "radial" => serde_json::json!({"mode": mode, "root": "node"}),
            _ => serde_json::json!({"mode": mode}),
        };
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-layout",
                "title": "API Layout",
                "layout": layout,
                "nodes": {"node": {"type": "service", "label": "Node"}},
                "relationships": {},
            }),
            &format!("layout mode {mode}"),
        );
    }

    for spacing in api_description["spacingPresets"].as_array().unwrap() {
        let spacing = spacing.as_str().unwrap();
        assert_valid(
            serde_json::json!({
                "$schema": "blueprint/v2.0.0",
                "id": "api_description-spacing",
                "title": "API Spacing",
                "layout": {"mode": "compact", "spacing": spacing},
                "nodes": {},
                "relationships": {},
            }),
            &format!("spacing preset {spacing}"),
        );
    }
}
