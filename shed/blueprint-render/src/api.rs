/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Stable Rust interface for the Blueprint V2 pipeline.

use thiserror::Error;

use crate::diagnostics::Diagnostic;
use crate::document;
use crate::document::ApiDescription;
use crate::document::Document;
use crate::document::ParseOutcome;
use crate::layout;
use crate::layout::PositionedGraph;
use crate::mutations;
use crate::mutations::DocumentMutation;
use crate::mutations::MutationResult;
use crate::scene;
use crate::scene::Scene;
use crate::scene::SceneMetrics;
use crate::svg;
use crate::svg::SvgOptions;

/// Result returned by Blueprint operations that can report document diagnostics.
pub type BlueprintResult<T> = Result<T, BlueprintError>;

/// Structured failure from validation, layout, or scene construction.
#[derive(Clone, Debug, Error)]
#[error("Blueprint operation failed")]
pub struct BlueprintError {
    diagnostics: Vec<Diagnostic>,
}

impl BlueprintError {
    fn new(diagnostics: Vec<Diagnostic>) -> Self {
        Self { diagnostics }
    }

    /// Returns the diagnostics that caused the operation to fail.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Consumes the error and returns its diagnostics.
    pub fn into_diagnostics(self) -> Vec<Diagnostic> {
        self.diagnostics
    }
}

/// A validated and canonical Blueprint V2 document.
#[derive(Clone, Debug)]
pub struct ValidatedDocument {
    document: Document,
    diagnostics: Vec<Diagnostic>,
}

impl ValidatedDocument {
    /// Parses, validates, and canonicalizes a Blueprint V2 JSON document.
    pub fn from_json(input: &str) -> BlueprintResult<Self> {
        let outcome = check_json(input);
        match outcome.document {
            Some(document) => Ok(Self {
                document,
                diagnostics: outcome.diagnostics,
            }),
            None => Err(BlueprintError::new(outcome.diagnostics)),
        }
    }

    /// Returns the canonical document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    /// Consumes this value and returns the canonical document.
    pub fn into_document(self) -> Document {
        self.document
    }

    /// Returns non-fatal diagnostics produced while validating the document.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Applies a typed mutation and revalidates the resulting canonical document.
    pub fn apply_mutation(&self, mutation: DocumentMutation) -> BlueprintResult<MutationResult> {
        let (document, changed) = mutations::apply_document_mutation(&self.document, mutation)
            .map_err(BlueprintError::new)?;
        if !changed {
            return Ok(MutationResult {
                document,
                diagnostics: self.diagnostics.clone(),
                changed,
            });
        }
        let json = serde_json::to_string(&document).map_err(|error| {
            BlueprintError::new(vec![Diagnostic::error(
                crate::diagnostics::DiagnosticCode::SchemaInvalid,
                "",
                format!("Failed to canonicalize mutated document: {error}"),
            )])
        })?;
        let validated = Self::from_json(&json)?;
        Ok(MutationResult {
            document: validated.document,
            diagnostics: validated.diagnostics,
            changed,
        })
    }

    /// Produces deterministic geometry for the canonical document.
    pub fn layout(&self) -> BlueprintResult<PositionedGraph> {
        layout::layout_document(&self.document).map_err(BlueprintError::new)
    }

    /// Produces a render-ready scene for the canonical document.
    pub fn scene(&self) -> BlueprintResult<Scene> {
        let graph = self.layout()?;
        scene::build_scene(&self.document, &graph).map_err(BlueprintError::new)
    }

    /// Measures the geometry and routing of the render-ready scene.
    pub fn metrics(&self) -> BlueprintResult<SceneMetrics> {
        Ok(scene::measure_scene(&self.scene()?))
    }

    /// Renders the canonical document as a standalone SVG document.
    pub fn render_svg(&self, options: &SvgOptions) -> BlueprintResult<String> {
        Ok(svg::render_svg(&self.scene()?, options))
    }
}

/// Checks a JSON document and returns its canonical form and diagnostics.
pub fn check_json(input: &str) -> ParseOutcome {
    document::parse_document_json(input)
}

/// Describes the API version, schema version, defaults, and supported vocabulary.
pub fn description() -> ApiDescription {
    document::describe_api()
}
