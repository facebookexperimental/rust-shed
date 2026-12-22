/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

use std::fmt;

use serde::Serialize;
use serde::Serializer;

/// Stable numeric codes returned by Blueprint validation and rendering APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u16)]
pub enum DiagnosticCode {
    InvalidJson = 1000,
    DocumentNotObject = 1001,
    SchemaInvalid = 1100,
    SchemaMissing = 1101,
    SchemaUnknownField = 1102,
    UnsupportedVersion = 1103,
    InvalidMember = 1104,
    InvalidMemberLabel = 1105,
    InvalidIdentifier = 1200,
    UnknownType = 1201,
    InvalidVariant = 1202,
    UnknownAttribute = 1203,
    UnknownShape = 1204,
    UnknownIcon = 1205,
    MissingReference = 1300,
    MissingMember = 1301,
    InvalidMemberReference = 1302,
    MultipleContainerParents = 1303,
    ContainerCycle = 1304,
    InvalidLayoutOption = 1400,
    LayoutIncomplete = 1401,
    LayoutFailed = 1402,
    LayoutMultipleParents = 1403,
    LayoutCycle = 1404,
    InvalidLayoutRoot = 1405,
    SceneMissingPosition = 1500,
    SceneRouteFailed = 1501,
}

impl DiagnosticCode {
    pub const ALL: &'static [Self] = &[
        Self::InvalidJson,
        Self::DocumentNotObject,
        Self::SchemaInvalid,
        Self::SchemaMissing,
        Self::SchemaUnknownField,
        Self::UnsupportedVersion,
        Self::InvalidMember,
        Self::InvalidMemberLabel,
        Self::InvalidIdentifier,
        Self::UnknownType,
        Self::InvalidVariant,
        Self::UnknownAttribute,
        Self::UnknownShape,
        Self::UnknownIcon,
        Self::MissingReference,
        Self::MissingMember,
        Self::InvalidMemberReference,
        Self::MultipleContainerParents,
        Self::ContainerCycle,
        Self::InvalidLayoutOption,
        Self::LayoutIncomplete,
        Self::LayoutFailed,
        Self::LayoutMultipleParents,
        Self::LayoutCycle,
        Self::InvalidLayoutRoot,
        Self::SceneMissingPosition,
        Self::SceneRouteFailed,
    ];

    pub const fn number(self) -> u16 {
        self as u16
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::InvalidJson => "parse.invalid_json",
            Self::DocumentNotObject => "document.not_object",
            Self::SchemaInvalid => "schema.invalid",
            Self::SchemaMissing => "schema.missing",
            Self::SchemaUnknownField => "schema.unknown_field",
            Self::UnsupportedVersion => "schema.unsupported_version",
            Self::InvalidMember => "schema.invalid_member",
            Self::InvalidMemberLabel => "schema.invalid_member_label",
            Self::InvalidIdentifier => "id.invalid",
            Self::UnknownType => "type.unknown",
            Self::InvalidVariant => "variant.invalid",
            Self::UnknownAttribute => "attribute.unknown",
            Self::UnknownShape => "shape.unknown",
            Self::UnknownIcon => "icon.unknown",
            Self::MissingReference => "reference.missing",
            Self::MissingMember => "reference.missing_member",
            Self::InvalidMemberReference => "reference.invalid_member",
            Self::MultipleContainerParents => "container.multiple_parents",
            Self::ContainerCycle => "container.cycle",
            Self::InvalidLayoutOption => "layout.invalid_option",
            Self::LayoutIncomplete => "layout.incomplete",
            Self::LayoutFailed => "layout.failed",
            Self::LayoutMultipleParents => "layout.multiple_parents",
            Self::LayoutCycle => "layout.cycle",
            Self::InvalidLayoutRoot => "layout.invalid_root",
            Self::SceneMissingPosition => "scene.missing_position",
            Self::SceneRouteFailed => "scene.route_failed",
        }
    }
}

impl Serialize for DiagnosticCode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u16(self.number())
    }
}

impl fmt::Display for DiagnosticCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.number().fmt(formatter)
    }
}

/// Severity of a structured Blueprint diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiagnosticSeverity {
    Error,
    Warning,
    Info,
}

/// A machine-readable problem tied to a JQ-like document path.
#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub severity: DiagnosticSeverity,
    pub code: DiagnosticCode,
    pub message: String,
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
}

impl Diagnostic {
    /// Creates an error diagnostic that prevents canonicalization.
    pub fn error(
        code: DiagnosticCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(DiagnosticSeverity::Error, code, path, message)
    }

    /// Creates a warning diagnostic for valid but noteworthy input.
    pub fn warning(
        code: DiagnosticCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(DiagnosticSeverity::Warning, code, path, message)
    }

    /// Creates an informational diagnostic that does not reject input.
    pub fn info(code: DiagnosticCode, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(DiagnosticSeverity::Info, code, path, message)
    }

    fn new(
        severity: DiagnosticSeverity,
        code: DiagnosticCode,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity,
            code,
            message: message.into(),
            path: path.into(),
            related: vec![],
        }
    }
}
