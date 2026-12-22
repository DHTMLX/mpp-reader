use super::entity::Entity;
use super::fieldid;
use super::generated::{property_key, GeneratedStorage};
use super::props::Props;
use crate::diagnostic::Diagnostics;
use crate::domain::{CustomKind, CustomSlot, FieldKey};
use crate::{Diagnostic, DiagnosticCode, FormatId, Severity};
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub(crate) struct FieldMap {
    pub(crate) fields: Vec<Field>,
    pub(crate) fallback: bool,
    pub(crate) malformed: Vec<(usize, u32)>,
    pub(crate) unknown: Vec<u32>,
    pub(crate) opaque_metadata: Vec<(u16, usize)>,
    /// Position of each descriptor in the stored map, by field ID. A field's
    /// metadata bit is at its position (§8.3). Empty for the fallback map.
    positions: HashMap<u32, usize>,
    names: HashMap<String, usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub(crate) name: String,
    pub(crate) data_type: String,
    pub(crate) units_field: Option<String>,
    pub(crate) id: u32,
    pub(crate) storage: Storage,
    pub(crate) width: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Storage {
    Fixed { block: u8, offset: usize },
    Var { key: u16 },
}

impl FieldMap {
    pub(crate) fn for_entity(props: &Props, entity: Entity) -> Self {
        let keys: Vec<u32> = entity
            .field_map_keys()
            .iter()
            .map(|name| property_key(name).expect("generated field-map property key"))
            .collect();
        let Some((map_key, bytes)) = keys
            .iter()
            .find_map(|&key| props.get(key).map(|bytes| (key, bytes)))
        else {
            return Self::fallback(entity, Vec::new(), Vec::new());
        };
        let payload_offset = props.offset(map_key).unwrap_or(0);
        if bytes.len() < 28 || bytes.len() % 28 != 0 {
            return Self::fallback(entity, Vec::new(), Vec::new());
        }
        let mut fields = Vec::with_capacity(bytes.len() / 28);
        let mut block = 0u8;
        let mut previous_offset = None;
        let mut malformed = Vec::new();
        let mut unknown = Vec::new();
        let mut opaque_metadata = Vec::<(u16, usize)>::new();
        let mut positions = HashMap::new();
        for (index, descriptor) in bytes.as_chunks::<28>().0.iter().enumerate() {
            let offset = u16::from_le_bytes(descriptor[4..6].try_into().unwrap());
            let id = u32::from_le_bytes(descriptor[12..16].try_into().unwrap());
            positions.entry(id).or_insert(index);
            if fieldid::class(id) != entity.class() {
                continue;
            }
            let category = u16::from_le_bytes(descriptor[20..22].try_into().unwrap());
            let known_category = matches!(
                category,
                0x02 | 0x03 | 0x05 | 0x08 | 0x0b | 0x13 | 0x1d | 0x48 | 0x64 | 0x65 | 0x66
            );
            if !known_category {
                malformed.push((payload_offset.saturating_add(index * 28), id));
                continue;
            }
            if matches!(category, 0x0b | 0x64) {
                if let Some((_, count)) = opaque_metadata
                    .iter_mut()
                    .find(|(candidate, _)| *candidate == category)
                {
                    *count += 1;
                } else {
                    opaque_metadata.push((category, 1));
                }
                continue;
            }
            let known = entity.fallback_fields().iter().find(|field| field.id == id);
            if known.is_none() {
                unknown.push(id);
            }
            let size_hint = usize::from(u16::from_le_bytes(descriptor[22..24].try_into().unwrap()));
            let storage = if offset == u16::MAX {
                Storage::Var { key: id as u16 }
            } else {
                if previous_offset.is_some_and(|previous| offset < previous) {
                    block = 1;
                }
                previous_offset = Some(offset);
                Storage::Fixed {
                    block,
                    offset: usize::from(offset),
                }
            };
            fields.push(Field {
                name: known
                    .map(|field| field.name.to_owned())
                    .unwrap_or_else(|| format!("UNKNOWN_{id:08X}")),
                data_type: known
                    .map(|field| field.data_type.to_owned())
                    .unwrap_or_else(|| "BINARY".into()),
                units_field: known.and_then(|field| field.units_field.map(str::to_owned)),
                id,
                storage,
                width: if size_hint > 0 {
                    size_hint
                } else {
                    known.map_or(1, |field| width(field.data_type))
                },
            });
        }
        let mut map = if fields.is_empty() {
            Self::fallback(entity, malformed, opaque_metadata)
        } else {
            Self::new(fields, false, malformed, unknown, opaque_metadata)
        };
        map.positions = positions;
        map
    }

    /// The position of field `id` among the stored descriptors, which is the
    /// index of its bit in a metadata row's bitmap.
    pub(crate) fn position(&self, id: u32) -> Option<usize> {
        self.positions.get(&id).copied()
    }

    pub(crate) fn get(&self, name: &str) -> Option<&Field> {
        self.names
            .get(name)
            .and_then(|index| self.fields.get(*index))
    }

    pub(crate) fn maximum(&self, block: u8) -> usize {
        self.fields
            .iter()
            .filter_map(|field| match field.storage {
                Storage::Fixed {
                    block: candidate,
                    offset,
                } if candidate == block => offset.checked_add(field.width),
                _ => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Reports how the map was built: the fallback, malformed descriptors,
    /// and, when unknown fields are preserved, the unknown fields and the
    /// metadata categories that carry no placement rule.
    pub(crate) fn report(
        &self,
        entity: Entity,
        preserve_unknown_fields: bool,
        diagnostics: &mut Diagnostics,
    ) {
        let label = entity.label();
        if self.fallback {
            diagnostics.simple(
                Severity::Warning,
                DiagnosticCode::FallbackFieldMap,
                Some(PROPS_STREAM.to_owned()),
                format!("{label} runtime field map is absent or unusable; the built-in fallback field map is used"),
            );
        }
        for &(offset, id) in &self.malformed {
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: DiagnosticCode::MalformedDescriptor,
                stream: Some(PROPS_STREAM.into()),
                offset: Some(offset as u64),
                entity: None,
                field: Some(native(id)),
                occurrences: 1,
                message: format!("{label} field-map descriptor has an unknown storage category"),
            });
        }
        if !preserve_unknown_fields {
            return;
        }
        for &id in &self.unknown {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnknownField,
                stream: Some(PROPS_STREAM.into()),
                offset: None,
                entity: None,
                field: Some(native(id)),
                occurrences: 1,
                message: format!("unknown {label} field retained as binary content"),
            });
        }
        for &(category, occurrences) in &self.opaque_metadata {
            diagnostics.push(Diagnostic {
                severity: Severity::Info,
                code: DiagnosticCode::OpaqueContent,
                stream: Some(PROPS_STREAM.into()),
                offset: None,
                entity: None,
                field: None,
                occurrences: u32::try_from(occurrences).unwrap_or(u32::MAX),
                message: format!(
                    "{label} field-map metadata category 0x{category:02X} is recognized but its descriptor placement rule is not established"
                ),
            });
        }
    }

    fn fallback(
        entity: Entity,
        malformed: Vec<(usize, u32)>,
        opaque_metadata: Vec<(u16, usize)>,
    ) -> Self {
        Self::new(
            compiled_fallback(entity),
            true,
            malformed,
            Vec::new(),
            opaque_metadata,
        )
    }

    fn new(
        fields: Vec<Field>,
        fallback: bool,
        malformed: Vec<(usize, u32)>,
        unknown: Vec<u32>,
        opaque_metadata: Vec<(u16, usize)>,
    ) -> Self {
        let names = fields
            .iter()
            .enumerate()
            .map(|(index, field)| (field.name.clone(), index))
            .collect();
        Self {
            fields,
            fallback,
            malformed,
            unknown,
            opaque_metadata,
            positions: HashMap::new(),
            names,
        }
    }
}

impl Field {
    pub(crate) fn key(&self) -> FieldKey {
        shared_slot(&self.name)
            .map(FieldKey::Shared)
            .unwrap_or(native(self.id))
    }
}

const PROPS_STREAM: &str = "   114/Props";

fn native(id: u32) -> FieldKey {
    FieldKey::Native {
        format: FormatId::Mpp14,
        id,
    }
}

fn compiled_fallback(entity: Entity) -> Vec<Field> {
    entity
        .fallback_fields()
        .iter()
        .map(|entry| Field {
            name: entry.name.to_owned(),
            data_type: entry.data_type.to_owned(),
            units_field: entry.units_field.map(str::to_owned),
            id: entry.id,
            storage: match entry.storage {
                GeneratedStorage::Fixed { block, offset } => Storage::Fixed { block, offset },
                GeneratedStorage::Var { key } => Storage::Var { key },
            },
            width: width(entry.data_type),
        })
        .collect()
}

pub(crate) fn width(data_type: &str) -> usize {
    match data_type {
        "SHORT"
        | "BOOLEAN"
        | "CONSTRAINT"
        | "PERCENTAGE"
        | "PRIORITY"
        | "TASK_TYPE"
        | "TIME_UNITS"
        | "ACCRUE"
        | "EARNED_VALUE_METHOD"
        | "RATE_UNITS"
        | "WORK_UNITS"
        | "WORKGROUP"
        | "BOOKING_TYPE"
        | "RESOURCE_REQUEST_TYPE" => 2,
        "INTEGER" | "DATE" | "DURATION" => 4,
        "NUMERIC" | "WORK" | "CURRENCY" | "RATE" | "UNITS" => 8,
        "GUID" => 16,
        _ => 1,
    }
}

pub(crate) fn shared_slot(name: &str) -> Option<CustomSlot> {
    for (prefix, kind) in [
        ("OUTLINE_CODE", CustomKind::OutlineCode),
        ("DURATION", CustomKind::Duration),
        ("FINISH", CustomKind::Finish),
        ("NUMBER", CustomKind::Number),
        ("START", CustomKind::Start),
        ("TEXT", CustomKind::Text),
        ("COST", CustomKind::Cost),
        ("DATE", CustomKind::Date),
        ("FLAG", CustomKind::Flag),
    ] {
        if let Some(index) = name
            .strip_prefix(prefix)
            .and_then(|value| value.parse::<u16>().ok())
        {
            if index > 0 {
                return Some(CustomSlot { kind, index });
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_descriptor_offset_is_relative_to_props_stream() {
        let key = property_key("TASK_FIELD_MAP").unwrap();
        let mut bytes = vec![0; 16 + 12 + 28];
        bytes[16..20].copy_from_slice(&28u32.to_le_bytes());
        bytes[20..24].copy_from_slice(&key.to_le_bytes());
        let descriptor = &mut bytes[28..56];
        descriptor[12..16].copy_from_slice(&0x0B40_0001u32.to_le_bytes());
        descriptor[20..22].copy_from_slice(&0xffffu16.to_le_bytes());

        let props = Props::parse(&bytes).unwrap();
        let map = FieldMap::for_entity(&props, Entity::Task);
        assert_eq!(map.malformed, vec![(28, 0x0B40_0001)]);
    }

    #[test]
    fn entity_selection_keeps_each_class_in_its_own_map() {
        let props = Props::default();
        let tasks = FieldMap::for_entity(&props, Entity::Task);
        let resources = FieldMap::for_entity(&props, Entity::Resource);
        assert!(tasks.fallback && resources.fallback);
        assert!(tasks.get("PARENT_TASK_UNIQUE_ID").is_some());
        assert!(resources.get("PARENT_TASK_UNIQUE_ID").is_none());
        assert!(resources.get("MATERIAL_LABEL").is_some());
    }

    #[test]
    fn the_fallback_assignment_map_keeps_its_own_variable_keys() {
        let map = FieldMap::for_entity(&Props::default(), Entity::Assignment);
        assert!(map.fallback);
        // Only a runtime map would move Cost1 to key 16414.
        assert!(matches!(
            map.get("COST1").map(|field| field.storage),
            Some(Storage::Var { key: 119 })
        ));
        assert!(matches!(
            map.get("DELAY").map(|field| field.storage),
            Some(Storage::Fixed {
                block: 0,
                offset: 24
            })
        ));
        assert!(map.get("PARENT_TASK_UNIQUE_ID").is_none());
    }

    #[test]
    fn a_primary_record_decodes_through_the_fallback_offsets() {
        use super::super::fields::{FieldReader, RowBytes, VariableBytes};
        use super::super::table::VarMeta;

        let map = FieldMap::for_entity(&Props::default(), Entity::Assignment);
        let mut primary = vec![0; 110];
        primary[0..4].copy_from_slice(&7i32.to_le_bytes());
        primary[4..8].copy_from_slice(&3i32.to_le_bytes());
        primary[8..12].copy_from_slice(&2i32.to_le_bytes());
        // A compact timestamp: tenths of a minute (08:00), then a day number.
        primary[12..14].copy_from_slice(&4_800u16.to_le_bytes());
        primary[14..16].copy_from_slice(&10_000u16.to_le_bytes());
        primary[46..54].copy_from_slice(&5_000f64.to_le_bytes());
        primary[54..62].copy_from_slice(&2_400_000f64.to_le_bytes());
        let variable = VarMeta::parse(&[0; 24]).unwrap();
        let reader = FieldReader::new(
            &map,
            Entity::Assignment,
            RowBytes {
                primary: &primary,
                secondary: None,
                primary_meta: &[0; 34],
                secondary_meta: None,
                primary_offset: Some(0),
                secondary_offset: None,
            },
            VariableBytes {
                meta: &variable,
                data: &[],
            },
            7,
        );
        assert_eq!(reader.integer("UNIQUE_ID"), Some(7));
        assert_eq!(reader.integer("TASK_UNIQUE_ID"), Some(3));
        assert_eq!(reader.integer("RESOURCE_UNIQUE_ID"), Some(2));
        assert!(reader
            .date("START")
            .is_some_and(|date| date.to_string().ends_with("T08:00:00")));
        assert_eq!(reader.units("ASSIGNMENT_UNITS").unwrap().as_percent(), 50.0);
        assert_eq!(reader.work("WORK").unwrap().as_hours(), 40.0);
    }
}
