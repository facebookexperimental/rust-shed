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
use blueprint_render::api;
use blueprint_render::diagnostics::DiagnosticCode;
use blueprint_render::document::API_VERSION;
use blueprint_render::document::SCHEMA_VERSION;
use blueprint_render::svg::SvgOptions;

const MINIMAL_DOCUMENT: &str = r#"{
  "$schema": "blueprint/v2.0.0",
  "id": "new-diagram",
  "title": "New Diagram",
  "nodes": {},
  "relationships": {}
}"#;

#[test]
fn validated_document_runs_the_complete_pipeline() {
    let document = ValidatedDocument::from_json(MINIMAL_DOCUMENT).unwrap();

    assert_eq!(document.document().id.as_str(), "new-diagram");
    assert!(document.diagnostics().is_empty());
    assert_eq!(document.layout().unwrap().nodes.len(), 0);
    assert_eq!(document.scene().unwrap().nodes.len(), 0);
    assert!(
        document
            .render_svg(&SvgOptions::default())
            .unwrap()
            .contains("<svg")
    );
}

#[test]
fn invalid_documents_return_structured_diagnostics() {
    let error = ValidatedDocument::from_json("{}").unwrap_err();
    let diagnostics = error.diagnostics();

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::SchemaMissing);
    assert_eq!(diagnostics[0].path, "$schema");
}

#[test]
fn api_description_versions_the_schema_and_interface() {
    let description = api::description();

    assert_eq!(description.api_version, API_VERSION);
    assert_eq!(description.schema_version, SCHEMA_VERSION);
}
