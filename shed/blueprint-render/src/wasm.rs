/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! WebAssembly bindings over the canonical Blueprint API.

use std::collections::BTreeMap;

use serde::Serialize;
use wasm_bindgen::prelude::*;

use crate::BlueprintError;
use crate::ValidatedDocument;
use crate::api;
use crate::diagnostics::Diagnostic;
use crate::diagnostics::DiagnosticCode;
use crate::document::API_VERSION;
use crate::document::Document;
use crate::document::Identifier;
use crate::mutations::DocumentMutation;
use crate::scene::Scene;
use crate::svg::SvgOptions;
use crate::svg::SvgRelationshipStyle;
use crate::svg::render_node_svg;
use crate::svg::render_note_svg;
use crate::svg::render_path;
use crate::svg::render_relationship_style;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RenderedSceneResponse<'a> {
    #[serde(flatten)]
    scene: &'a Scene,
    node_svgs: BTreeMap<&'a Identifier, String>,
    relationship_paths: BTreeMap<&'a Identifier, String>,
    relationship_styles: BTreeMap<&'a Identifier, SvgRelationshipStyle>,
    note_svgs: Vec<String>,
    note_connector_paths: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MutationResponse<'a> {
    api_version: &'static str,
    ok: bool,
    changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    document: Option<&'a Document>,
    diagnostics: &'a [Diagnostic],
}

fn serialize_json<T: Serialize>(value: &T) -> Result<String, JsValue> {
    serde_json::to_string(value)
        .map_err(|error| JsValue::from_str(&format!("Failed to serialize response: {error}")))
}

fn diagnostic_error(error: BlueprintError) -> JsValue {
    let serialized = serde_json::to_string(&serde_json::json!({
        "apiVersion": API_VERSION,
        "ok": false,
        "diagnostics": error.diagnostics(),
    }))
    .unwrap_or_else(|serialization_error| serialization_error.to_string());
    JsValue::from_str(&serialized)
}

fn parse_document(document_json: &str) -> Result<ValidatedDocument, JsValue> {
    ValidatedDocument::from_json(document_json).map_err(diagnostic_error)
}

/// Returns the versioned API description and supported Blueprint vocabulary.
#[wasm_bindgen]
pub fn blueprint_api() -> Result<String, JsValue> {
    serialize_json(&api::description())
}

/// Checks and canonicalizes a Blueprint document without laying it out.
#[wasm_bindgen]
pub fn check_blueprint(document_json: &str) -> Result<String, JsValue> {
    serialize_json(&api::check_json(document_json))
}

/// Applies a typed mutation and returns the canonical V2 document.
#[wasm_bindgen]
pub fn mutate_blueprint(document_json: &str, mutation_json: &str) -> Result<String, JsValue> {
    let document = match ValidatedDocument::from_json(document_json) {
        Ok(document) => document,
        Err(error) => {
            return serialize_json(&MutationResponse {
                api_version: API_VERSION,
                ok: false,
                changed: false,
                document: None,
                diagnostics: error.diagnostics(),
            });
        }
    };
    let mutation = match serde_json::from_str::<DocumentMutation>(mutation_json) {
        Ok(mutation) => mutation,
        Err(error) => {
            let diagnostics = vec![Diagnostic::error(
                DiagnosticCode::SchemaInvalid,
                "mutation",
                format!("Invalid Blueprint mutation: {error}"),
            )];
            return serialize_json(&MutationResponse {
                api_version: API_VERSION,
                ok: false,
                changed: false,
                document: None,
                diagnostics: &diagnostics,
            });
        }
    };
    match document.apply_mutation(mutation) {
        Ok(result) => serialize_json(&MutationResponse {
            api_version: API_VERSION,
            ok: true,
            changed: result.changed(),
            document: Some(result.document()),
            diagnostics: result.diagnostics(),
        }),
        Err(error) => serialize_json(&MutationResponse {
            api_version: API_VERSION,
            ok: false,
            changed: false,
            document: None,
            diagnostics: error.diagnostics(),
        }),
    }
}

/// Returns deterministic positioned geometry for a Blueprint document.
#[wasm_bindgen]
pub fn layout_blueprint(document_json: &str) -> Result<String, JsValue> {
    let graph = parse_document(document_json)?
        .layout()
        .map_err(diagnostic_error)?;
    serialize_json(&graph)
}

/// Returns layout and routing quality metrics for a Blueprint document.
#[wasm_bindgen]
pub fn analyze_blueprint_layout(document_json: &str) -> Result<String, JsValue> {
    let metrics = parse_document(document_json)?
        .metrics()
        .map_err(diagnostic_error)?;
    serialize_json(&metrics)
}

/// Returns the render-ready scene for a Blueprint document.
#[wasm_bindgen]
pub fn render_blueprint_scene(document_json: &str) -> Result<String, JsValue> {
    let scene = parse_document(document_json)?
        .scene()
        .map_err(diagnostic_error)?;
    let node_svgs = scene
        .nodes
        .iter()
        .map(|(id, node)| (id, render_node_svg(node, scene.color_scheme)))
        .collect();
    let relationship_paths = scene
        .relationships
        .iter()
        .map(|(id, relationship)| (id, render_path(&relationship.path, 6.0)))
        .collect();
    let relationship_styles = scene
        .relationships
        .iter()
        .map(|(id, relationship)| {
            (
                id,
                render_relationship_style(relationship, scene.color_scheme),
            )
        })
        .collect();
    let note_svgs = scene
        .notes
        .iter()
        .map(|note| render_note_svg(note, scene.color_scheme))
        .collect();
    let note_connector_paths = scene
        .notes
        .iter()
        .map(|note| render_path(&note.connector, 5.0))
        .collect();
    serialize_json(&RenderedSceneResponse {
        scene: &scene,
        node_svgs,
        relationship_paths,
        relationship_styles,
        note_svgs,
        note_connector_paths,
    })
}

/// Renders a Blueprint document as a standalone SVG document.
#[wasm_bindgen]
pub fn render_blueprint_svg(document_json: &str, options_json: &str) -> Result<String, JsValue> {
    let options = if options_json.trim().is_empty() {
        SvgOptions::default()
    } else {
        serde_json::from_str(options_json)
            .map_err(|error| JsValue::from_str(&format!("Invalid SVG options: {error}")))?
    };
    parse_document(document_json)?
        .render_svg(&options)
        .map_err(diagnostic_error)
}
