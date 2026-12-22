/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use std::collections::BTreeMap;

use serde::Serialize;

use super::API_VERSION;
use super::Attribute;
use super::ColorScheme;
use super::CustomShape;
use super::FlowDirection;
use super::Icon;
use super::Layout;
use super::LayoutMode;
use super::NodeType;
use super::RelationshipType;
use super::SCHEMA_VERSION;
use super::Spacing;
use crate::diagnostics::DiagnosticCode;

/// Machine-readable description of the versions and vocabulary supported by the core API.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiDescription {
    pub api_version: &'static str,
    pub schema_version: &'static str,
    pub diagnostic_codes: BTreeMap<&'static str, u16>,
    pub defaults: ApiDefaults,
    pub node_types: BTreeMap<NodeType, Vec<&'static str>>,
    pub relationship_types: &'static [RelationshipType],
    pub attributes: &'static [Attribute],
    pub color_schemes: &'static [ColorScheme],
    pub layout_modes: &'static [LayoutMode],
    pub flow_directions: &'static [FlowDirection],
    pub spacing_presets: &'static [Spacing],
    pub custom_shapes: &'static [CustomShape],
    pub icons: &'static [Icon],
}

/// Defaults materialized when optional V2 fields are omitted.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiDefaults {
    pub color_scheme: ColorScheme,
    pub layout: Layout,
    pub multiple: bool,
    pub attributes: Vec<Attribute>,
    pub notes: Vec<String>,
}

/// Returns the versioned Blueprint API description.
pub fn describe_api() -> ApiDescription {
    ApiDescription {
        api_version: API_VERSION,
        schema_version: SCHEMA_VERSION,
        diagnostic_codes: DiagnosticCode::ALL
            .iter()
            .copied()
            .map(|code| (code.name(), code.number()))
            .collect(),
        defaults: ApiDefaults {
            color_scheme: ColorScheme::Light,
            layout: Layout::default(),
            multiple: false,
            attributes: vec![],
            notes: vec![],
        },
        node_types: NodeType::ALL
            .iter()
            .copied()
            .map(|node_type| (node_type, node_type.variants()))
            .collect(),
        relationship_types: RelationshipType::ALL,
        attributes: Attribute::ALL,
        color_schemes: ColorScheme::ALL,
        layout_modes: LayoutMode::ALL,
        flow_directions: FlowDirection::ALL,
        spacing_presets: Spacing::ALL,
        custom_shapes: CustomShape::ALL,
        icons: Icon::ALL,
    }
}
