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
use std::fmt;

use serde::Deserialize;
use serde::Deserializer;
use serde::de::IgnoredAny;
use serde::de::SeqAccess;
use serde::de::Visitor;

use super::ActorVariant;
use super::ArtifactVariant;
use super::Attribute;
use super::ColorScheme;
use super::ContainerVariant;
use super::CustomShape;
use super::DatastoreVariant;
use super::Endpoint;
use super::FlowDirection;
use super::GatewayVariant;
use super::Icon;
use super::Identifier;
use super::InterfaceVariant;
use super::LayoutMode;
use super::OperationVariant;
use super::RelationshipType;
use super::SchemaVariant;
use super::ServiceVariant;
use super::Spacing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RawDocument {
    #[serde(rename = "$schema")]
    pub(super) schema: super::SchemaVersion,
    pub(super) id: Identifier,
    pub(super) title: String,
    pub(super) description: Option<String>,
    pub(super) color_scheme: Option<ColorScheme>,
    pub(super) layout: Option<RawLayout>,
    #[serde(default)]
    pub(super) nodes: BTreeMap<Identifier, RawNode>,
    #[serde(default)]
    pub(super) relationships: BTreeMap<Identifier, RawRelationship>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub(super) enum RawNode {
    Actor(BaseNode<ActorNode>),
    Service(BaseNode<ServiceNode>),
    Operation(BaseNode<OperationNode>),
    Datastore(BaseNode<DatastoreNode>),
    Queue(BaseNode<QueueNode>),
    Gateway(BaseNode<GatewayNode>),
    Artifact(BaseNode<ArtifactNode>),
    Container(BaseNode<ContainerNode>),
    Decision(BaseNode<DecisionNode>),
    Schema(BaseNode<SchemaNode>),
    Interface(BaseNode<InterfaceNode>),
    Custom(BaseNode<CustomNode>),
}

impl RawNode {
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Actor(node) => &node.label,
            Self::Service(node) => &node.label,
            Self::Operation(node) => &node.label,
            Self::Datastore(node) => &node.label,
            Self::Queue(node) => &node.label,
            Self::Gateway(node) => &node.label,
            Self::Artifact(node) => &node.label,
            Self::Container(node) => &node.label,
            Self::Decision(node) => &node.label,
            Self::Schema(node) => &node.label,
            Self::Interface(node) => &node.label,
            Self::Custom(node) => &node.label,
        }
    }

    pub(super) fn unknown(&self) -> &BTreeMap<String, IgnoredAny> {
        match self {
            Self::Actor(node) => &node.unknown,
            Self::Service(node) => &node.unknown,
            Self::Operation(node) => &node.unknown,
            Self::Datastore(node) => &node.unknown,
            Self::Queue(node) => &node.unknown,
            Self::Gateway(node) => &node.unknown,
            Self::Artifact(node) => &node.unknown,
            Self::Container(node) => &node.unknown,
            Self::Decision(node) => &node.unknown,
            Self::Schema(node) => &node.unknown,
            Self::Interface(node) => &node.unknown,
            Self::Custom(node) => &node.unknown,
        }
    }

    pub(super) fn node_type(&self) -> super::NodeType {
        match self {
            Self::Actor(_) => super::NodeType::Actor,
            Self::Service(_) => super::NodeType::Service,
            Self::Operation(_) => super::NodeType::Operation,
            Self::Datastore(_) => super::NodeType::Datastore,
            Self::Queue(_) => super::NodeType::Queue,
            Self::Gateway(_) => super::NodeType::Gateway,
            Self::Artifact(_) => super::NodeType::Artifact,
            Self::Container(_) => super::NodeType::Container,
            Self::Decision(_) => super::NodeType::Decision,
            Self::Schema(_) => super::NodeType::Schema,
            Self::Interface(_) => super::NodeType::Interface,
            Self::Custom(_) => super::NodeType::Custom,
        }
    }

    pub(super) fn layout(&self) -> Option<&RawLayout> {
        match self {
            Self::Container(node) => node.details.layout.as_ref(),
            _ => None,
        }
    }

    pub(super) fn children(&self) -> &[Identifier] {
        match self {
            Self::Container(node) => &node.details.children,
            _ => &[],
        }
    }

    pub(super) fn has_member(&self, member: &Identifier) -> Option<bool> {
        match self {
            Self::Schema(node) => Some(
                node.details
                    .fields
                    .as_ref()
                    .is_some_and(|fields| fields.contains_key(member))
                    || node
                        .details
                        .values
                        .as_ref()
                        .is_some_and(|values| values.contains_key(member)),
            ),
            Self::Interface(node) => Some(node.details.operations.contains_key(member)),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct BaseNode<T> {
    pub(super) label: String,
    pub(super) description: Option<String>,
    #[serde(default)]
    pub(super) multiple: bool,
    #[serde(default)]
    pub(super) attributes: RawAttributes,
    #[serde(default)]
    pub(super) notes: Vec<String>,
    #[serde(flatten)]
    pub(super) details: T,
    #[serde(flatten)]
    pub(super) unknown: BTreeMap<String, IgnoredAny>,
}

impl<T> BaseNode<T> {
    pub(super) fn into_node(self, build_kind: impl FnOnce(T) -> super::NodeKind) -> super::Node {
        let kind = build_kind(self.details);
        super::Node {
            label: self.label,
            description: self.description,
            multiple: self.multiple,
            attributes: self.attributes.0,
            notes: self.notes,
            kind,
        }
    }
}

#[derive(Default)]
pub(super) struct RawAttributes(Vec<Attribute>);

impl<'de> Deserialize<'de> for RawAttributes {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct AttributesVisitor;

        impl<'de> Visitor<'de> for AttributesVisitor {
            type Value = RawAttributes;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("an array of Blueprint attributes")
            }

            fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut attributes = Vec::new();
                loop {
                    let index = attributes.len();
                    match sequence.next_element::<Attribute>() {
                        Ok(Some(attribute)) => attributes.push(attribute),
                        Ok(None) => return Ok(RawAttributes(attributes)),
                        Err(error) => {
                            return Err(serde::de::Error::custom(format!(
                                "attribute[{index}]: {error}"
                            )));
                        }
                    }
                }
            }
        }

        deserializer.deserialize_seq(AttributesVisitor)
    }
}

#[derive(Deserialize)]
pub(super) struct ActorNode {
    pub(super) variant: Option<ActorVariant>,
}

#[derive(Deserialize)]
pub(super) struct ServiceNode {
    pub(super) variant: Option<ServiceVariant>,
}

#[derive(Deserialize)]
pub(super) struct OperationNode {
    pub(super) variant: Option<OperationVariant>,
}

#[derive(Deserialize)]
pub(super) struct DatastoreNode {
    pub(super) variant: Option<DatastoreVariant>,
}

#[derive(Deserialize)]
pub(super) struct QueueNode {}

#[derive(Deserialize)]
pub(super) struct GatewayNode {
    pub(super) variant: Option<GatewayVariant>,
}

#[derive(Deserialize)]
pub(super) struct ArtifactNode {
    pub(super) variant: Option<ArtifactVariant>,
}

#[derive(Deserialize)]
pub(super) struct ContainerNode {
    pub(super) variant: Option<ContainerVariant>,
    #[serde(default)]
    pub(super) children: Vec<Identifier>,
    pub(super) layout: Option<RawLayout>,
}

#[derive(Deserialize)]
pub(super) struct DecisionNode {}

#[derive(Deserialize)]
pub(super) struct SchemaNode {
    pub(super) variant: Option<SchemaVariant>,
    pub(super) fields: Option<BTreeMap<Identifier, RawField>>,
    pub(super) values: Option<BTreeMap<Identifier, RawMember>>,
}

#[derive(Deserialize)]
pub(super) struct InterfaceNode {
    pub(super) variant: Option<InterfaceVariant>,
    #[serde(default)]
    pub(super) operations: BTreeMap<Identifier, RawMember>,
}

#[derive(Deserialize)]
pub(super) struct CustomNode {
    pub(super) shape: CustomShape,
    pub(super) icon: Option<Icon>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RawField {
    pub(super) label: Option<String>,
    pub(super) data_type: Option<String>,
    pub(super) description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawMember {
    pub(super) label: Option<String>,
    pub(super) description: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct RawRelationship {
    pub(super) from: Endpoint,
    pub(super) to: Endpoint,
    #[serde(rename = "type")]
    pub(super) relationship_type: RelationshipType,
    pub(super) label: Option<String>,
    #[serde(default)]
    pub(super) bidirectional: bool,
    #[serde(default)]
    pub(super) attributes: Vec<Attribute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawLayout {
    pub(super) mode: LayoutMode,
    pub(super) direction: Option<FlowDirection>,
    pub(super) root: Option<Identifier>,
    pub(super) spacing: Option<Spacing>,
}
