/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is dual-licensed under either the MIT license found in the
 * LICENSE-MIT file in the root directory of this source tree or the Apache
 * License, Version 2.0 found in the LICENSE-APACHE file in the root directory
 * of this source tree. You may select, at your option, one of the
 * above-listed licenses.
 */

//! Blueprint document types, vocabulary, parsing, and canonicalization.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::Serializer;
use serde::de::IntoDeserializer;

use crate::diagnostics::Diagnostic;
use crate::diagnostics::DiagnosticCode;
use crate::diagnostics::DiagnosticSeverity;

mod api_description;
mod identifier;
mod input;

pub use api_description::ApiDefaults;
pub use api_description::ApiDescription;
pub use api_description::describe_api;
pub use identifier::Identifier;
pub use identifier::IdentifierError;
use input::RawDocument;
use input::RawField;
use input::RawLayout;
use input::RawMember;
use input::RawNode;
use input::RawRelationship;

/// Exact document schema version accepted by the parser.
pub const SCHEMA_VERSION: &str = "blueprint/v2.0.0";

/// Version of the machine-readable Rust and WASM API surface.
pub const API_VERSION: &str = "blueprint-core/v2";

/// Canonical Blueprint document produced after successful validation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    #[serde(rename = "$schema")]
    pub schema: SchemaVersion,
    pub id: Identifier,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub color_scheme: ColorScheme,
    pub layout: Layout,
    pub nodes: BTreeMap<Identifier, Node>,
    pub relationships: BTreeMap<Identifier, Relationship>,
}

/// Marker serialized as the exact schema version accepted by this crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchemaVersion;

impl Serialize for SchemaVersion {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(SCHEMA_VERSION)
    }
}

impl<'de> Deserialize<'de> for SchemaVersion {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        if value == SCHEMA_VERSION {
            Ok(Self)
        } else {
            Err(serde::de::Error::custom(format!(
                "unsupported schema version \"{value}\"; expected \"{SCHEMA_VERSION}\""
            )))
        }
    }
}

/// A semantic node with common presentation data and a type-specific payload.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Node {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub multiple: bool,
    pub attributes: Vec<Attribute>,
    pub notes: Vec<String>,
    #[serde(flatten)]
    pub kind: NodeKind,
}

/// Type-specific node data. Variants prevent fields from appearing on invalid node types.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum NodeKind {
    Actor {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<ActorVariant>,
    },
    Service {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<ServiceVariant>,
    },
    Operation {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<OperationVariant>,
    },
    Datastore {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<DatastoreVariant>,
    },
    Queue,
    Gateway {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<GatewayVariant>,
    },
    Artifact {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<ArtifactVariant>,
    },
    Container {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<ContainerVariant>,
        children: Vec<Identifier>,
        layout: Layout,
    },
    Decision,
    Schema {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<SchemaVariant>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        fields: BTreeMap<Identifier, Field>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        values: BTreeMap<Identifier, Member>,
    },
    Interface {
        #[serde(skip_serializing_if = "Option::is_none")]
        variant: Option<InterfaceVariant>,
        operations: BTreeMap<Identifier, Member>,
    },
    Custom {
        shape: CustomShape,
        #[serde(skip_serializing_if = "Option::is_none")]
        icon: Option<Icon>,
    },
}

/// A field exposed by a schema node.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A named enum value or interface operation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Member {
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// A typed relationship between nodes or their exposed members.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Relationship {
    pub from: Endpoint,
    pub to: Endpoint,
    #[serde(rename = "type")]
    pub relationship_type: RelationshipType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub bidirectional: bool,
    pub attributes: Vec<Attribute>,
}

/// A relationship endpoint containing a node and an optional member reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub node: Identifier,
    pub member: Option<Identifier>,
}

impl Endpoint {
    /// Creates an endpoint from validated identifiers.
    pub fn new(node: Identifier, member: Option<Identifier>) -> Self {
        Self { node, member }
    }
}

impl FromStr for Endpoint {
    type Err = IdentifierError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (node, member) = match value.split_once('.') {
            Some((node, member)) => (node, Some(Identifier::new(member)?)),
            None => (value, None),
        };
        Ok(Self {
            node: Identifier::new(node)?,
            member,
        })
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.member {
            Some(member) => write!(formatter, "{}.{}", self.node, member),
            None => self.node.fmt(formatter),
        }
    }
}

impl Serialize for Endpoint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Endpoint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::from_str(&value).map_err(serde::de::Error::custom)
    }
}

/// Layout configuration for a document or container.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub mode: LayoutMode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<FlowDirection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<Identifier>,
    pub spacing: Spacing,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            mode: LayoutMode::Compact,
            direction: None,
            root: None,
            spacing: Spacing::Normal,
        }
    }
}

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $value:literal),+ $(,)? }) => {
        #[doc = concat!("Closed set of values accepted for `", stringify!($name), "`.")]
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
        pub enum $name {
            $(#[serde(rename = $value)] $variant),+
        }

        impl $name {
            /// Every value supported by this enum, in API presentation order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// Returns the serialized Blueprint spelling of this value.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $value),+
                }
            }
        }

        impl FromStr for $name {
            type Err = ParseEnumError;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($value => Ok(Self::$variant),)+
                    _ => Err(ParseEnumError::new(stringify!($name), value)),
                }
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
            where
                D: Deserializer<'de>,
            {
                let value = String::deserialize(deserializer)?;
                Self::from_str(&value).map_err(serde::de::Error::custom)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(self.as_str())
            }
        }
    };
}

/// Error returned when text does not name a value in a Blueprint enum.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("unknown {kind} value \"{value}\"")]
pub struct ParseEnumError {
    kind: &'static str,
    value: String,
}

impl ParseEnumError {
    fn new(kind: &'static str, value: &str) -> Self {
        Self {
            kind,
            value: value.to_string(),
        }
    }
}

string_enum!(NodeType {
    Actor => "actor",
    Service => "service",
    Operation => "operation",
    Datastore => "datastore",
    Queue => "queue",
    Gateway => "gateway",
    Artifact => "artifact",
    Container => "container",
    Decision => "decision",
    Schema => "schema",
    Interface => "interface",
    Custom => "custom",
});
string_enum!(ColorScheme { Light => "light" });
string_enum!(LayoutMode {
    Flow => "flow",
    Compact => "compact",
    Radial => "radial",
    Tree => "tree",
    Grid => "grid",
});
string_enum!(FlowDirection { LeftToRight => "LR", TopToBottom => "TB" });
string_enum!(Spacing { Tight => "tight", Normal => "normal", Loose => "loose" });
string_enum!(Attribute {
    Experimental => "experimental",
    Deprecated => "deprecated",
    Warning => "warning",
    Error => "error",
});
string_enum!(RelationshipType {
    Call => "call",
    Publish => "publish",
    Consume => "consume",
    Read => "read",
    Write => "write",
    Sync => "sync",
    Depends => "depends",
    Implements => "implements",
    Emits => "emits",
    Reference => "reference",
});
string_enum!(ActorVariant {
    Person => "person",
    Team => "team",
    Client => "client",
    External => "external",
});
string_enum!(ServiceVariant {
    Api => "api",
    Worker => "worker",
    Scheduler => "scheduler",
    Function => "function",
});
string_enum!(OperationVariant { Process => "process", Transform => "transform" });
string_enum!(DatastoreVariant {
    Database => "database",
    Cache => "cache",
    ObjectStore => "object-store",
    Index => "index",
});
string_enum!(GatewayVariant {
    LoadBalancer => "load-balancer",
    Proxy => "proxy",
    Router => "router",
});
string_enum!(ArtifactVariant {
    File => "file",
    Package => "package",
    Model => "model",
    Configuration => "configuration",
});
string_enum!(ContainerVariant {
    Domain => "domain",
    System => "system",
    Cluster => "cluster",
    Network => "network",
});
string_enum!(SchemaVariant {
    Record => "record",
    Event => "event",
    Table => "table",
    Enum => "enum",
});
string_enum!(InterfaceVariant { Api => "api", Protocol => "protocol", Trait => "trait" });
string_enum!(CustomShape {
    Rectangle => "rectangle",
    RoundedRectangle => "rounded-rectangle",
    Circle => "circle",
    Diamond => "diamond",
    Hexagon => "hexagon",
    Cylinder => "cylinder",
    Document => "document",
    Parallelogram => "parallelogram",
    Chevron => "chevron",
});
string_enum!(Icon {
    Server => "server",
    User => "user",
    Globe => "globe",
    Smartphone => "smartphone",
    Database => "database",
    Zap => "zap",
    HardDrive => "hard-drive",
    FileText => "file-text",
    ListOrdered => "list-ordered",
    MessageSquare => "message-square",
    Network => "network",
    Shield => "shield",
    Cloud => "cloud",
    Layers => "layers",
    HelpCircle => "help-circle",
    Cog => "cog",
    Settings => "settings",
    Play => "play",
    Terminal => "terminal",
    ArrowRightLeft => "arrow-right-left",
    ExternalLink => "external-link",
    Box => "box",
    Braces => "braces",
    List => "list",
    Code => "code",
    GitBranch => "git-branch",
    Binary => "binary",
    GitMerge => "git-merge",
    Paintbrush => "paintbrush",
    Highlighter => "highlighter",
    FileCode => "file-code",
    Package => "package",
    Workflow => "workflow",
    Cpu => "cpu",
    TreeDeciduous => "tree-deciduous",
});

impl NodeType {
    fn variants(self) -> Vec<&'static str> {
        match self {
            Self::Actor => enum_names(ActorVariant::ALL),
            Self::Service => enum_names(ServiceVariant::ALL),
            Self::Operation => enum_names(OperationVariant::ALL),
            Self::Datastore => enum_names(DatastoreVariant::ALL),
            Self::Gateway => enum_names(GatewayVariant::ALL),
            Self::Artifact => enum_names(ArtifactVariant::ALL),
            Self::Container => enum_names(ContainerVariant::ALL),
            Self::Schema => enum_names(SchemaVariant::ALL),
            Self::Interface => enum_names(InterfaceVariant::ALL),
            Self::Queue | Self::Decision | Self::Custom => vec![],
        }
    }
}

fn enum_names<T: Copy + IntoEnumName>(values: &'static [T]) -> Vec<&'static str> {
    values
        .iter()
        .copied()
        .map(IntoEnumName::enum_name)
        .collect()
}

trait IntoEnumName {
    fn enum_name(self) -> &'static str;
}

macro_rules! impl_enum_name {
    ($($name:ty),+ $(,)?) => {
        $(impl IntoEnumName for $name {
            fn enum_name(self) -> &'static str {
                self.as_str()
            }
        })+
    };
}

impl_enum_name!(
    ActorVariant,
    ServiceVariant,
    OperationVariant,
    DatastoreVariant,
    GatewayVariant,
    ArtifactVariant,
    ContainerVariant,
    SchemaVariant,
    InterfaceVariant,
);

/// Result envelope returned by document checks at JSON boundaries.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ParseOutcome {
    pub api_version: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Document>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Parses, validates, and canonicalizes a Blueprint JSON document.
pub fn parse_document_json(input_json: &str) -> ParseOutcome {
    let value: serde_json::Value = match serde_json::from_str(input_json) {
        Ok(value) => value,
        Err(error) => {
            return failure(Diagnostic::error(
                DiagnosticCode::InvalidJson,
                "",
                format!("Invalid JSON: {error}"),
            ));
        }
    };
    if let Some(diagnostic) = wire_diagnostic(&value) {
        return failure(diagnostic);
    }
    let raw: RawDocument = match serde_path_to_error::deserialize(value.into_deserializer()) {
        Ok(raw) => raw,
        Err(error) => return failure(deserialization_diagnostic(error)),
    };
    let mut diagnostics = Vec::new();
    validate_raw_document(&raw, &mut diagnostics);
    if has_errors(&diagnostics) {
        return outcome(None, diagnostics);
    }

    outcome(Some(canonicalize(raw)), diagnostics)
}

fn deserialization_diagnostic(error: serde_path_to_error::Error<serde_json::Error>) -> Diagnostic {
    let message = error.inner().to_string();
    let path = error.path().to_string();
    let path = if path == "." { String::new() } else { path };
    let code = if path == "$schema" {
        DiagnosticCode::UnsupportedVersion
    } else if path.ends_with(".type") {
        DiagnosticCode::UnknownType
    } else if path.ends_with(".variant") {
        DiagnosticCode::InvalidVariant
    } else if path.contains(".attributes[") {
        DiagnosticCode::UnknownAttribute
    } else if path.ends_with(".shape") {
        DiagnosticCode::UnknownShape
    } else if path.ends_with(".icon") {
        DiagnosticCode::UnknownIcon
    } else {
        DiagnosticCode::SchemaInvalid
    };
    Diagnostic::error(code, path, message)
}

fn wire_diagnostic(value: &serde_json::Value) -> Option<Diagnostic> {
    let Some(document) = value.as_object() else {
        return Some(Diagnostic::error(
            DiagnosticCode::DocumentNotObject,
            "",
            "Blueprint document must be a JSON object",
        ));
    };
    match document.get("$schema") {
        None => {
            return Some(Diagnostic::error(
                DiagnosticCode::SchemaMissing,
                "$schema",
                "Missing required field \"$schema\"",
            ));
        }
        Some(serde_json::Value::String(version)) if version != SCHEMA_VERSION => {
            return Some(Diagnostic::error(
                DiagnosticCode::UnsupportedVersion,
                "$schema",
                format!("Unsupported schema version \"{version}\"; expected \"{SCHEMA_VERSION}\""),
            ));
        }
        _ => {}
    }
    if let Some(serde_json::Value::String(id)) = document.get("id")
        && Identifier::new(id).is_err()
    {
        return Some(Diagnostic::error(
            DiagnosticCode::InvalidIdentifier,
            "id",
            format!("Invalid document identifier \"{id}\""),
        ));
    }
    if invalid_enum::<ColorScheme>(document.get("colorScheme")) {
        return Some(Diagnostic::error(
            DiagnosticCode::SchemaInvalid,
            "colorScheme",
            "Unknown color scheme",
        ));
    }
    if let Some(diagnostic) = document
        .get("layout")
        .and_then(|layout| wire_layout(layout, "layout"))
    {
        return Some(diagnostic);
    }
    if let Some(nodes) = document.get("nodes").and_then(serde_json::Value::as_object) {
        for (node_id, value) in nodes {
            let path = key_path("nodes", node_id);
            if Identifier::new(node_id).is_err() {
                return Some(Diagnostic::error(
                    DiagnosticCode::InvalidIdentifier,
                    path,
                    format!("Invalid node identifier \"{node_id}\""),
                ));
            }
            let Some(node) = value.as_object() else {
                continue;
            };
            let node_type = match node.get("type") {
                Some(serde_json::Value::String(value)) => match value.parse::<NodeType>() {
                    Ok(node_type) => Some(node_type),
                    Err(_) => {
                        return Some(Diagnostic::error(
                            DiagnosticCode::UnknownType,
                            format!("{path}.type"),
                            format!("Unknown node type \"{value}\""),
                        ));
                    }
                },
                _ => None,
            };
            if let (Some(node_type), Some(serde_json::Value::String(variant))) =
                (node_type, node.get("variant"))
                && !variant_is_valid(node_type, variant)
            {
                return Some(Diagnostic::error(
                    DiagnosticCode::InvalidVariant,
                    format!("{path}.variant"),
                    format!("Unknown {} variant \"{variant}\"", node_type.as_str()),
                ));
            }
            if matches!(node_type, Some(NodeType::Custom)) {
                if invalid_enum::<CustomShape>(node.get("shape")) {
                    return Some(Diagnostic::error(
                        DiagnosticCode::UnknownShape,
                        format!("{path}.shape"),
                        "Unknown custom shape",
                    ));
                }
                if invalid_enum::<Icon>(node.get("icon")) {
                    return Some(Diagnostic::error(
                        DiagnosticCode::UnknownIcon,
                        format!("{path}.icon"),
                        "Unknown custom icon",
                    ));
                }
            }
            if let Some(index) = invalid_attribute_index(node.get("attributes")) {
                return Some(Diagnostic::error(
                    DiagnosticCode::UnknownAttribute,
                    format!("{path}.attributes[{index}]"),
                    "Unknown node attribute",
                ));
            }
            if let Some(diagnostic) = node
                .get("layout")
                .and_then(|layout| wire_layout(layout, &format!("{path}.layout")))
            {
                return Some(diagnostic);
            }
        }
    }
    if let Some(relationships) = document
        .get("relationships")
        .and_then(serde_json::Value::as_object)
    {
        for (relationship_id, value) in relationships {
            let path = key_path("relationships", relationship_id);
            if Identifier::new(relationship_id).is_err() {
                return Some(Diagnostic::error(
                    DiagnosticCode::InvalidIdentifier,
                    path,
                    format!("Invalid relationship identifier \"{relationship_id}\""),
                ));
            }
            let Some(relationship) = value.as_object() else {
                continue;
            };
            if invalid_enum::<RelationshipType>(relationship.get("type")) {
                return Some(Diagnostic::error(
                    DiagnosticCode::UnknownType,
                    format!("{path}.type"),
                    "Unknown relationship type",
                ));
            }
            if let Some(index) = invalid_attribute_index(relationship.get("attributes")) {
                return Some(Diagnostic::error(
                    DiagnosticCode::UnknownAttribute,
                    format!("{path}.attributes[{index}]"),
                    "Unknown relationship attribute",
                ));
            }
        }
    }
    None
}

fn invalid_enum<T: FromStr>(value: Option<&serde_json::Value>) -> bool {
    value
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| value.parse::<T>().is_err())
}

fn invalid_attribute_index(value: Option<&serde_json::Value>) -> Option<usize> {
    value?
        .as_array()?
        .iter()
        .position(|attribute| invalid_enum::<Attribute>(Some(attribute)))
}

fn variant_is_valid(node_type: NodeType, value: &str) -> bool {
    match node_type {
        NodeType::Actor => value.parse::<ActorVariant>().is_ok(),
        NodeType::Service => value.parse::<ServiceVariant>().is_ok(),
        NodeType::Operation => value.parse::<OperationVariant>().is_ok(),
        NodeType::Datastore => value.parse::<DatastoreVariant>().is_ok(),
        NodeType::Gateway => value.parse::<GatewayVariant>().is_ok(),
        NodeType::Artifact => value.parse::<ArtifactVariant>().is_ok(),
        NodeType::Container => value.parse::<ContainerVariant>().is_ok(),
        NodeType::Schema => value.parse::<SchemaVariant>().is_ok(),
        NodeType::Interface => value.parse::<InterfaceVariant>().is_ok(),
        NodeType::Queue | NodeType::Decision | NodeType::Custom => true,
    }
}

fn wire_layout(value: &serde_json::Value, path: &str) -> Option<Diagnostic> {
    let layout = value.as_object()?;
    for (field, invalid) in [
        ("mode", invalid_enum::<LayoutMode>(layout.get("mode"))),
        (
            "direction",
            invalid_enum::<FlowDirection>(layout.get("direction")),
        ),
        ("spacing", invalid_enum::<Spacing>(layout.get("spacing"))),
    ] {
        if invalid {
            return Some(Diagnostic::error(
                DiagnosticCode::SchemaInvalid,
                format!("{path}.{field}"),
                format!("Unknown layout {field}"),
            ));
        }
    }
    None
}

fn validate_raw_document(raw: &RawDocument, diagnostics: &mut Vec<Diagnostic>) {
    if raw.title.trim().is_empty() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::SchemaInvalid,
            "title",
            "Document title must not be empty",
        ));
    }

    let node_ids: BTreeSet<&Identifier> = raw.nodes.keys().collect();
    if let Some(layout) = &raw.layout {
        validate_layout(layout, "layout", &node_ids, diagnostics);
    }
    for (node_id, node) in &raw.nodes {
        let path = key_path("nodes", node_id.as_str());
        validate_node_options(node, &path, diagnostics);
        if node.label().trim().is_empty() {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::SchemaInvalid,
                format!("{path}.label"),
                "Node label must not be empty",
            ));
        }
        validate_member_labels(node, &path, diagnostics);
        if let Some(layout) = node.layout() {
            validate_layout(layout, &format!("{path}.layout"), &node_ids, diagnostics);
        }
        for (index, child) in node.children().iter().enumerate() {
            if !raw.nodes.contains_key(child) {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::MissingReference,
                    format!("{path}.children[{index}]"),
                    format!("Unknown child node \"{child}\""),
                ));
            }
        }
    }

    validate_relationship_references(raw, diagnostics);
    validate_container_ownership(raw, diagnostics);
}

fn validate_member_labels(node: &RawNode, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    let mut check = |collection: &str, id: &Identifier, label: Option<&str>| {
        if label.is_some_and(|label| label.trim().is_empty()) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidMemberLabel,
                format!(
                    "{}.label",
                    key_path(&format!("{path}.{collection}"), id.as_str())
                ),
                "Member label must not be empty; omit it to use the member ID",
            ));
        }
    };
    match node {
        RawNode::Schema(node) => {
            for (id, field) in node.details.fields.iter().flatten() {
                check("fields", id, field.label.as_deref());
            }
            for (id, value) in node.details.values.iter().flatten() {
                check("values", id, value.label.as_deref());
            }
        }
        RawNode::Interface(node) => {
            for (id, operation) in &node.details.operations {
                check("operations", id, operation.label.as_deref());
            }
        }
        _ => {}
    }
}

fn validate_node_options(node: &RawNode, path: &str, diagnostics: &mut Vec<Diagnostic>) {
    for field in node.unknown().keys() {
        let code = if is_type_specific_node_field(field) {
            DiagnosticCode::InvalidMember
        } else {
            DiagnosticCode::SchemaUnknownField
        };
        diagnostics.push(Diagnostic::error(
            code,
            format!("{path}.{field}"),
            format!(
                "Unknown field \"{field}\" for node type \"{}\"",
                node.node_type()
            ),
        ));
    }

    if let RawNode::Schema(node) = node {
        if node.details.variant == Some(SchemaVariant::Enum) && node.details.fields.is_some() {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidMember,
                format!("{path}.fields"),
                "Enum schemas use values instead of fields",
            ));
        }
        if node.details.variant != Some(SchemaVariant::Enum) && node.details.values.is_some() {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidMember,
                format!("{path}.values"),
                "Only enum schemas may define values",
            ));
        }
    }
}

fn is_type_specific_node_field(field: &str) -> bool {
    matches!(
        field,
        "variant" | "shape" | "icon" | "children" | "layout" | "fields" | "values" | "operations"
    )
}

fn validate_relationship_references(raw: &RawDocument, diagnostics: &mut Vec<Diagnostic>) {
    for (relationship_id, relationship) in &raw.relationships {
        let path = key_path("relationships", relationship_id.as_str());
        for (field, endpoint) in [("from", &relationship.from), ("to", &relationship.to)] {
            let endpoint_path = format!("{path}.{field}");
            let Some(node) = raw.nodes.get(&endpoint.node) else {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::MissingReference,
                    endpoint_path,
                    format!("Unknown node \"{}\"", endpoint.node),
                ));
                continue;
            };
            if let Some(member) = &endpoint.member {
                let Some(has_member) = node.has_member(member) else {
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::InvalidMemberReference,
                        endpoint_path,
                        format!("Node \"{}\" does not expose members", endpoint.node),
                    ));
                    continue;
                };
                if !has_member {
                    diagnostics.push(Diagnostic::error(
                        DiagnosticCode::MissingMember,
                        endpoint_path,
                        format!("Node \"{}\" has no member \"{member}\"", endpoint.node),
                    ));
                }
            }
        }
    }
}

fn validate_container_ownership(raw: &RawDocument, diagnostics: &mut Vec<Diagnostic>) {
    let mut parents: BTreeMap<&Identifier, &Identifier> = BTreeMap::new();
    for (container_id, node) in &raw.nodes {
        for child in node.children() {
            if let Some(previous) = parents.insert(child, container_id) {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::MultipleContainerParents,
                    key_path("nodes", child.as_str()),
                    format!(
                        "Node \"{child}\" belongs to both \"{previous}\" and \"{container_id}\""
                    ),
                ));
            }
        }
    }

    for (container_id, node) in &raw.nodes {
        for (index, child) in node.children().iter().enumerate() {
            if reaches(raw, child, container_id, &mut BTreeSet::new()) {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::ContainerCycle,
                    format!(
                        "{}.children[{index}]",
                        key_path("nodes", container_id.as_str())
                    ),
                    format!("Adding \"{child}\" creates a containment cycle"),
                ));
            }
        }
    }
}

fn reaches<'a>(
    raw: &'a RawDocument,
    current: &'a Identifier,
    target: &Identifier,
    visited: &mut BTreeSet<&'a Identifier>,
) -> bool {
    if current == target {
        return true;
    }
    if !visited.insert(current) {
        return false;
    }
    raw.nodes.get(current).is_some_and(|node| {
        node.children()
            .iter()
            .any(|child| reaches(raw, child, target, visited))
    })
}

fn validate_layout(
    layout: &RawLayout,
    path: &str,
    node_ids: &BTreeSet<&Identifier>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    if layout.direction.is_some() && layout.mode != LayoutMode::Flow {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::InvalidLayoutOption,
            format!("{path}.direction"),
            "direction is valid only for flow layout",
        ));
    }
    if layout.root.is_some() && !matches!(layout.mode, LayoutMode::Tree | LayoutMode::Radial) {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::InvalidLayoutOption,
            format!("{path}.root"),
            "root is valid only for tree and radial layouts",
        ));
    }
    if let Some(root) = &layout.root {
        if !node_ids.contains(root) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::MissingReference,
                format!("{path}.root"),
                format!("Unknown layout root \"{root}\""),
            ));
        }
    }
}

fn key_path(parent: &str, key: &str) -> String {
    if Identifier::new(key).is_ok() {
        format!("{parent}.{key}")
    } else {
        let encoded = serde_json::to_string(key).unwrap_or_else(|_| "\"?\"".to_string());
        format!("{parent}[{encoded}]")
    }
}

fn canonicalize(raw: RawDocument) -> Document {
    let nodes = raw
        .nodes
        .into_iter()
        .map(|(node_id, node)| (node_id, canonical_node(node)))
        .collect();
    let relationships = raw
        .relationships
        .into_iter()
        .map(|(relationship_id, relationship)| {
            (relationship_id, canonical_relationship(relationship))
        })
        .collect();

    Document {
        schema: raw.schema,
        id: raw.id,
        title: raw.title,
        description: raw.description,
        color_scheme: raw.color_scheme.unwrap_or(ColorScheme::Light),
        layout: canonical_layout(raw.layout),
        nodes,
        relationships,
    }
}

fn canonical_node(raw: RawNode) -> Node {
    match raw {
        RawNode::Actor(node) => node.into_node(|details| NodeKind::Actor {
            variant: details.variant,
        }),
        RawNode::Service(node) => node.into_node(|details| NodeKind::Service {
            variant: details.variant,
        }),
        RawNode::Operation(node) => node.into_node(|details| NodeKind::Operation {
            variant: details.variant,
        }),
        RawNode::Datastore(node) => node.into_node(|details| NodeKind::Datastore {
            variant: details.variant,
        }),
        RawNode::Queue(node) => node.into_node(|_| NodeKind::Queue),
        RawNode::Gateway(node) => node.into_node(|details| NodeKind::Gateway {
            variant: details.variant,
        }),
        RawNode::Artifact(node) => node.into_node(|details| NodeKind::Artifact {
            variant: details.variant,
        }),
        RawNode::Container(node) => node.into_node(|details| NodeKind::Container {
            variant: details.variant,
            children: details.children,
            layout: canonical_layout(details.layout),
        }),
        RawNode::Decision(node) => node.into_node(|_| NodeKind::Decision),
        RawNode::Schema(node) => node.into_node(|details| NodeKind::Schema {
            variant: details.variant,
            fields: canonical_fields(details.fields.unwrap_or_default()),
            values: canonical_members(details.values.unwrap_or_default()),
        }),
        RawNode::Interface(node) => node.into_node(|details| NodeKind::Interface {
            variant: details.variant,
            operations: canonical_members(details.operations),
        }),
        RawNode::Custom(node) => node.into_node(|details| NodeKind::Custom {
            shape: details.shape,
            icon: details.icon,
        }),
    }
}

fn canonical_fields(fields: BTreeMap<Identifier, RawField>) -> BTreeMap<Identifier, Field> {
    fields
        .into_iter()
        .map(|(field_id, field)| {
            let label = field.label.unwrap_or_else(|| field_id.to_string());
            (
                field_id,
                Field {
                    label,
                    data_type: field.data_type,
                    description: field.description,
                },
            )
        })
        .collect()
}

fn canonical_members(members: BTreeMap<Identifier, RawMember>) -> BTreeMap<Identifier, Member> {
    members
        .into_iter()
        .map(|(member_id, member)| {
            let label = member.label.unwrap_or_else(|| member_id.to_string());
            (
                member_id,
                Member {
                    label,
                    description: member.description,
                },
            )
        })
        .collect()
}

fn canonical_relationship(raw: RawRelationship) -> Relationship {
    Relationship {
        from: raw.from,
        to: raw.to,
        relationship_type: raw.relationship_type,
        label: raw.label,
        bidirectional: raw.bidirectional,
        attributes: raw.attributes,
    }
}

fn canonical_layout(raw: Option<RawLayout>) -> Layout {
    let Some(raw) = raw else {
        return Layout::default();
    };
    Layout {
        mode: raw.mode,
        direction: raw.direction,
        root: raw.root,
        spacing: raw.spacing.unwrap_or(Spacing::Normal),
    }
}

fn has_errors(diagnostics: &[Diagnostic]) -> bool {
    diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
}

fn outcome(document: Option<Document>, diagnostics: Vec<Diagnostic>) -> ParseOutcome {
    ParseOutcome {
        api_version: API_VERSION,
        ok: document.is_some() && !has_errors(&diagnostics),
        document,
        diagnostics,
    }
}

fn failure(diagnostic: Diagnostic) -> ParseOutcome {
    outcome(None, vec![diagnostic])
}
