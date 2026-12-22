//! Custom fields: the project's `ExtendedAttributes` catalog and the
//! `ExtendedAttribute` values of tasks, resources, and assignments.
//!
//! `FieldID` is an MPP field ID (`188743731` = `0x0B400033`, Task Text1), so a
//! value is resolved to a shared slot through the MPP field registry. The
//! registry does not name every custom field: task and resource flags and
//! outline codes are resolved by [`unlisted_slot`], from Microsoft's
//! published `PjField` constants, with or without a definition. An ID
//! neither resolves falls back to the slot the file's own definition names in
//! `FieldName` (`Flag1`, `Outline Code1`); `FieldName` is written in the
//! application's language, so this is the last resort. An ID that resolves to
//! no slot keeps a native key with its text.

use super::element::{child_text, children, kept_as_text};
use super::{scalars, Ctx};
use crate::domain::{
    CustomFieldCatalog, CustomFieldDefinition, CustomKind, CustomSlot, Extended, FieldKey, Value,
};
use crate::formats::mpp::entity::Entity;
use crate::formats::mpp::fieldid;
use crate::formats::mpp::fieldmap::shared_slot;
use crate::{DiagnosticCode, EntityRef, FormatId, ReadOptions, Severity};
use roxmltree::Node;

const DEFINITION_PATH: &str = "Project/ExtendedAttributes/ExtendedAttribute";

struct Definition {
    id: u32,
    /// The slot `FieldName` names, used when the registry has no entry.
    named_slot: Option<CustomSlot>,
    alias: Option<String>,
}

#[derive(Default)]
pub(super) struct CustomFields {
    definitions: Vec<Definition>,
}

pub(super) fn definitions(containers: Vec<Node<'_, '_>>, ctx: &mut Ctx<'_>) -> CustomFields {
    let mut definitions: Vec<Definition> = Vec::new();
    for node in containers
        .iter()
        .flat_map(|container| children(*container, "ExtendedAttribute"))
    {
        let Some(id) = field_id(node) else {
            ctx.skipped(
                node,
                DEFINITION_PATH,
                Some(EntityRef::Project),
                "custom field definition has no readable FieldID",
            );
            continue;
        };
        if definitions.iter().any(|definition| definition.id == id) {
            ctx.report(
                Severity::Warning,
                DiagnosticCode::DuplicateKey,
                node,
                DEFINITION_PATH,
                Some(EntityRef::Project),
                None,
                "repeated custom field definition; the first is kept",
            );
            continue;
        }
        definitions.push(Definition {
            id,
            named_slot: child_text(node, "FieldName")
                .as_deref()
                .and_then(slot_from_name),
            alias: child_text(node, "Alias").map(std::borrow::Cow::into_owned),
        });
    }
    CustomFields { definitions }
}

fn field_id(node: Node<'_, '_>) -> Option<u32> {
    child_text(node, "FieldID")
        .as_deref()
        .and_then(scalars::integer)
        .and_then(|value| u32::try_from(value).ok())
}

/// The slot of a task or resource Flag1–20 or Outline Code1–10 field ID,
/// which the MPP registry does not list. The IDs are Microsoft's `PjField`
/// constants (`pjTaskFlag1` … `pjResourceOutlineCode10`): task flags 1–10
/// and 11–20 are two runs, resource Flag10 precedes Flag1, and outline codes
/// step by two. Assignment flags have no published constant.
fn unlisted_slot(id: u32) -> Option<CustomSlot> {
    let (kind, index) = match id {
        188_743_752..=188_743_761 => (CustomKind::Flag, id - 188_743_751),
        188_743_972..=188_743_981 => (CustomKind::Flag, id - 188_743_961),
        188_744_096..=188_744_114 if id.is_multiple_of(2) => {
            (CustomKind::OutlineCode, (id - 188_744_096) / 2 + 1)
        }
        205_521_022 => (CustomKind::Flag, 10),
        205_521_023..=205_521_031 => (CustomKind::Flag, id - 205_521_022),
        205_521_091..=205_521_100 => (CustomKind::Flag, id - 205_521_080),
        205_521_174..=205_521_192 if id.is_multiple_of(2) => {
            (CustomKind::OutlineCode, (id - 205_521_174) / 2 + 1)
        }
        _ => return None,
    };
    Some(CustomSlot {
        kind,
        index: u16::try_from(index).ok()?,
    })
}

/// `Text1`, `Outline Code1`, `Flag20` → the shared slot of that name.
fn slot_from_name(name: &str) -> Option<CustomSlot> {
    shared_slot(&name.trim().to_ascii_uppercase().replace(' ', "_"))
}

impl CustomFields {
    /// The shared slot of a field ID of `entity`'s class, if any.
    fn slot(&self, id: u32, entity: Entity) -> Option<CustomSlot> {
        if fieldid::class(id) != entity.class() {
            return None;
        }
        entity
            .fallback_fields()
            .iter()
            .find(|field| field.id == id)
            .and_then(|field| shared_slot(field.name))
            .or_else(|| unlisted_slot(id))
            .or_else(|| {
                self.definitions
                    .iter()
                    .find(|definition| definition.id == id)
                    .and_then(|definition| definition.named_slot)
            })
    }

    fn key(&self, id: u32, entity: Entity) -> FieldKey {
        self.slot(id, entity)
            .map(FieldKey::Shared)
            .unwrap_or(FieldKey::Native {
                format: FormatId::Mspdi,
                id,
            })
    }

    /// Adds an entity's `ExtendedAttribute` values to `extended`, typed by
    /// slot kind. A value that does not parse as its kind keeps a native key
    /// with its text and is reported as `UnknownValue`.
    pub(super) fn values(
        &self,
        nodes: Vec<Node<'_, '_>>,
        entity: Entity,
        path: &str,
        reference: &EntityRef,
        extended: &mut Extended,
        ctx: &mut Ctx<'_>,
    ) {
        let path = format!("{path}/ExtendedAttribute");
        for node in nodes {
            let Some(id) = field_id(node) else {
                ctx.skipped(
                    node,
                    &path,
                    Some(reference.clone()),
                    "custom field value has no readable FieldID",
                );
                continue;
            };
            let Some(text) = child_text(node, "Value") else {
                continue;
            };
            let text = text.as_ref();
            let native = FieldKey::Native {
                format: FormatId::Mspdi,
                id,
            };
            let key = self.key(id, entity);
            let value = match &key {
                FieldKey::Shared(slot) => typed(slot.kind, text, node),
                _ => Some(Value::Text(text.to_owned())),
            };
            let (key, value) = match value {
                Some(value) => (key, value),
                None => {
                    ctx.report(
                        Severity::Warning,
                        DiagnosticCode::UnknownValue,
                        node,
                        &path,
                        Some(reference.clone()),
                        Some(key),
                        format!(
                            "custom field value does not match its field type; {}",
                            kept_as_text(ctx.options)
                        ),
                    );
                    (native, Value::Text(text.to_owned()))
                }
            };
            if !retained(&key, ctx.options) {
                continue;
            }
            if extended.get(&key).is_some() {
                ctx.report(
                    Severity::Warning,
                    DiagnosticCode::DuplicateKey,
                    node,
                    &path,
                    Some(reference.clone()),
                    Some(key),
                    "repeated custom field value; the first is kept",
                );
                continue;
            }
            extended.insert(key, value);
        }
    }

    /// The task definitions, with their aliases, in document order. Resource
    /// and assignment definitions are left out: the catalog has no entity
    /// class, and their slots would collide with the task slots.
    pub(super) fn catalog(&self, options: &ReadOptions) -> CustomFieldCatalog {
        let mut definitions: Vec<CustomFieldDefinition> = Vec::new();
        for definition in &self.definitions {
            if fieldid::class(definition.id) != Entity::Task.class() {
                continue;
            }
            let key = self.key(definition.id, Entity::Task);
            if !retained(&key, options) || definitions.iter().any(|item| item.key == key) {
                continue;
            }
            definitions.push(CustomFieldDefinition {
                key,
                name: definition.alias.clone(),
            });
        }
        CustomFieldCatalog { definitions }
    }
}

/// Applies `ReadOptions`: native keys need `preserve_unknown_fields`, flag
/// slots need `include_custom_flags`.
fn retained(key: &FieldKey, options: &ReadOptions) -> bool {
    match key {
        FieldKey::Shared(CustomSlot {
            kind: CustomKind::Flag,
            ..
        }) => options.include_custom_flags,
        FieldKey::Shared(_) => true,
        _ => options.preserve_unknown_fields,
    }
}

/// A value's text as its slot kind: costs in hundredths of a currency unit
/// and durations in tenths of a minute, like the base properties.
fn typed(kind: CustomKind, text: &str, node: Node<'_, '_>) -> Option<Value> {
    match kind {
        CustomKind::Text | CustomKind::OutlineCode => Some(Value::Text(text.to_owned())),
        CustomKind::Number => scalars::number(text).map(Value::Number),
        CustomKind::Cost => scalars::cost(text).map(Value::Cost),
        CustomKind::Duration => {
            let code = child_text(node, "DurationFormat")
                .as_deref()
                .and_then(scalars::code)
                .unwrap_or(scalars::DAYS);
            scalars::duration(text, code).map(Value::Duration)
        }
        CustomKind::Start | CustomKind::Finish | CustomKind::Date => {
            scalars::date_time(text).map(Value::Date)
        }
        CustomKind::Flag => scalars::boolean(text).map(Value::Flag),
    }
}
