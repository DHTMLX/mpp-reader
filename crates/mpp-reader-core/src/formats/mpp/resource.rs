//! Resources, `mpp-14.md` §9.
//!
//! Resources reuse the task reader's field-map machinery. What is specific to
//! them is the row-liveness rule, the metadata-driven work/material/cost
//! distinction, and the calendar association, which comes from the calendar
//! table rather than from a mapped field.

use super::container::Container;
use super::entity::Entity;
use super::fieldmap::FieldMap;
use super::fields::{FieldReader, RowBytes, VariableBytes};
use super::props::Props;
use super::scalars;
use super::table::{fixed_record, FixedMeta, VarMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::{
    Accrual, Calendar, CustomKind, CustomSlot, FieldKey, Notes, Resource, ResourceId, ResourceKind,
};
use crate::{Diagnostic, DiagnosticCode, EntityRef, Producer, ReadError, ReadOptions, Severity};

const STORAGE: &str = "   114/TBkndRsc";
const PRIMARY_META_ROW_WIDTH: usize = 37;
const MIN_IDENTITY_WIDTH: usize = 8;
const MIN_SECONDARY_RECORD_WIDTH: usize = 24;
const VERIFIED_SECONDARY_META_WIDTH: usize = 50;

/// Base properties are read into typed fields; everything else the field map
/// yields lands in `extended`.
const BASE_FIELDS: &[&str] = &[
    "UNIQUE_ID",
    "ID",
    "NAME",
    "INITIALS",
    "GROUP",
    "CODE",
    "EMAIL_ADDRESS",
    "MATERIAL_LABEL",
    "GUID",
    "MAX_UNITS",
    "PEAK",
    "STANDARD_RATE",
    "OVERTIME_RATE",
    "COST_PER_USE",
    "ACCRUE_AT",
    "AVAILABLE_FROM",
    "AVAILABLE_TO",
    "WORK",
    "ACTUAL_WORK",
    "REMAINING_WORK",
    "OVERTIME_WORK",
    "COST",
    "ACTUAL_COST",
    "REMAINING_COST",
    "NOTES",
];

pub(crate) fn read_resources(
    container: &mut impl Container,
    project_props: &Props,
    calendars: &[Calendar],
    producer: &Producer,
    xor_mask: u8,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<Resource>, ReadError> {
    let stream = |name: &str| format!("{STORAGE}/{name}");
    let (Some(meta_bytes), Some(fixed_data)) = (
        container
            .stream(&stream("FixedMeta"))
            .map_err(|message| malformed(&stream("FixedMeta"), message))?,
        container
            .stream(&stream("FixedData"))
            .map_err(|message| malformed(&stream("FixedData"), message))?
            .map(|bytes| super::decode_mask(bytes, xor_mask)),
    ) else {
        return Ok(Vec::new());
    };
    let meta = match FixedMeta::parse(&meta_bytes, PRIMARY_META_ROW_WIDTH) {
        Ok(meta) => meta,
        Err(message) => {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(stream("FixedMeta")),
                format!("resource metadata could not be read: {message}"),
            );
            return Ok(Vec::new());
        }
    };
    if usize::try_from(meta.declared_count).ok() != Some(meta.rows.len()) {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream("FixedMeta")),
            "declared resource count differs from the physical stream",
        );
    }

    let var_meta = container
        .stream(&stream("VarMeta"))
        .map_err(|message| malformed(&stream("VarMeta"), message))?
        .map(|bytes| VarMeta::parse(&bytes))
        .transpose()
        .unwrap_or_else(|message| {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(stream("VarMeta")),
                format!("resource variable metadata could not be read: {message}"),
            );
            None
        });
    let (Some(var_meta), var_data) = (
        var_meta,
        container
            .stream(&stream("Var2Data"))
            .map_err(|message| malformed(&stream("Var2Data"), message))?
            .unwrap_or_default(),
    ) else {
        // Without variable metadata no resource can be proven live (§9).
        return Ok(Vec::new());
    };

    let field_map = FieldMap::for_entity(project_props, Entity::Resource);
    field_map.report(
        Entity::Resource,
        options.preserve_unknown_fields,
        diagnostics,
    );

    let secondary_meta_bytes = container
        .stream(&stream("Fixed2Meta"))
        .map_err(|message| malformed(&stream("Fixed2Meta"), message))?;
    let secondary_data = container
        .stream(&stream("Fixed2Data"))
        .map_err(|message| malformed(&stream("Fixed2Data"), message))?
        .map(|bytes| super::decode_mask(bytes, xor_mask));
    let secondary_meta = secondary_meta_bytes
        .as_deref()
        .and_then(|bytes| choose_secondary_meta(bytes, meta.rows.len()));
    if secondary_meta
        .as_ref()
        .is_some_and(|(width, _)| *width != VERIFIED_SECONDARY_META_WIDTH)
    {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some(stream("Fixed2Meta")),
            "selected resource secondary-metadata row width has no fixture coverage",
        );
    }

    let version = producer.version.unwrap_or(14);
    if version > 14 {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some(stream("FixedMeta")),
            "resource type metadata layout for this producer version has no fixture coverage",
        );
    }

    let primary_max = field_map.maximum(0).max(MIN_IDENTITY_WIDTH);
    let secondary_max = field_map.maximum(1).max(MIN_SECONDARY_RECORD_WIDTH);
    let mut resources = Vec::new();
    for index in 0..meta.rows.len() {
        let row = meta.rows[index];
        let Some(primary) = fixed_record(&fixed_data, &meta, index, primary_max) else {
            skipped(
                meta.offset(index),
                None,
                "resource record offset is outside FixedData",
                diagnostics,
            );
            continue;
        };
        if primary.len() < MIN_IDENTITY_WIDTH {
            continue;
        }
        let id = scalars::i32(primary).unwrap();
        // The leading rows carry synthetic negative identities and no data.
        if id < 0 {
            continue;
        }
        if row.first().is_some_and(|flags| flags & 0x02 != 0) && !var_meta.contains_owner(id) {
            skipped(
                meta.offset(index),
                Some(id),
                "resource is marked deleted and has no live variable data",
                diagnostics,
            );
            continue;
        }
        let secondary = secondary_meta.as_ref().and_then(|(_, value)| {
            secondary_data
                .as_deref()
                .and_then(|data| fixed_record(data, value, index, secondary_max))
        });
        let reader = FieldReader::new(
            &field_map,
            Entity::Resource,
            RowBytes {
                primary,
                secondary,
                primary_meta: row,
                secondary_meta: secondary_meta
                    .as_ref()
                    .and_then(|(_, value)| value.rows.get(index).copied()),
                primary_offset: meta.offset(index),
                secondary_offset: secondary_meta
                    .as_ref()
                    .and_then(|(_, value)| value.offset(index)),
            },
            VariableBytes {
                meta: &var_meta,
                data: &var_data,
            },
            id,
        );
        let name = reader.text("NAME").filter(|name| !name.is_empty());
        // Every fixture, including files with no resources at all, carries an
        // internal placeholder row at unique ID zero with no name.
        if id == 0 && name.is_none() {
            continue;
        }
        reader.report_invalid_fields(diagnostics);
        resources.push(decode_resource(
            id,
            name,
            reader,
            calendars,
            version,
            options,
            diagnostics,
        ));
    }
    Ok(resources)
}

fn decode_resource(
    id: i32,
    name: Option<String>,
    reader: FieldReader<'_>,
    calendars: &[Calendar],
    version: u32,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Resource {
    let mut resource = Resource::new(id);
    resource.display_id = reader.integer("ID");
    resource.name = name;
    resource.initials = reader.text("INITIALS").filter(|value| !value.is_empty());
    resource.group = reader.text("GROUP").filter(|value| !value.is_empty());
    resource.code = reader.text("CODE").filter(|value| !value.is_empty());
    resource.email = reader
        .text("EMAIL_ADDRESS")
        .filter(|value| !value.is_empty());
    resource.material_label = reader
        .text("MATERIAL_LABEL")
        .filter(|value| !value.is_empty());
    resource.guid = reader.bytes("GUID").and_then(scalars::guid);
    resource.kind = Some(kind(
        reader.primary_meta(),
        reader.secondary_meta(),
        version,
    ));
    resource.calendar = calendars
        .iter()
        .find(|calendar| calendar.resource == Some(ResourceId(id)))
        .map(|calendar| calendar.id);

    resource.max_units = reader.units("MAX_UNITS");
    resource.peak_units = reader.units("PEAK");
    resource.standard_rate = reader.rate("STANDARD_RATE");
    resource.overtime_rate = reader.rate("OVERTIME_RATE");
    resource.cost_per_use = reader.cost("COST_PER_USE");
    let accrue_raw = reader.short("ACCRUE_AT");
    resource.accrue_at = accrue_raw.map(|raw| match raw {
        1 => Accrual::Start,
        2 => Accrual::End,
        3 => Accrual::Prorated,
        value => Accrual::Unknown(i64::from(value)),
    });
    if accrue_raw.is_some_and(|value| !(1..=3).contains(&value)) {
        unknown_value(
            &reader,
            id,
            "ACCRUE_AT",
            "unknown cost accrual retained as a raw code",
            diagnostics,
        );
    }
    resource.available_from = reader.date("AVAILABLE_FROM");
    resource.available_to = reader.date("AVAILABLE_TO");
    resource.work = reader.work("WORK");
    resource.actual_work = reader.work("ACTUAL_WORK");
    resource.remaining_work = reader.work("REMAINING_WORK");
    resource.overtime_work = reader.work("OVERTIME_WORK");
    resource.cost = reader.cost("COST");
    resource.actual_cost = reader.cost("ACTUAL_COST");
    resource.remaining_cost = reader.cost("REMAINING_COST");
    resource.notes = reader.bytes("NOTES").map(|raw| Notes {
        raw: raw.to_vec(),
        text: None,
    });
    for (name, finite) in [
        ("WORK", resource.work.map(|value| value.is_finite())),
        ("COST", resource.cost.map(|value| value.is_finite())),
        (
            "MAX_UNITS",
            resource.max_units.map(|value| value.is_finite()),
        ),
        (
            "STANDARD_RATE",
            resource.standard_rate.map(|value| value.is_finite()),
        ),
    ] {
        if finite == Some(false) {
            unknown_value(
                &reader,
                id,
                name,
                "non-finite numeric value retained by raw bit pattern",
                diagnostics,
            );
        }
    }

    for field in reader.fields() {
        if BASE_FIELDS.contains(&field.name.as_str()) {
            continue;
        }
        let key = field.key();
        if !options.preserve_unknown_fields && matches!(key, FieldKey::Native { .. }) {
            continue;
        }
        if !options.include_custom_flags
            && matches!(
                key,
                FieldKey::Shared(CustomSlot {
                    kind: CustomKind::Flag,
                    ..
                })
            )
        {
            continue;
        }
        let Some(value) = reader.value(field) else {
            continue;
        };
        resource.extended.insert(key, value);
    }
    resource
}

/// Resource type comes from metadata bits rather than a mapped scalar (§9).
/// The work test moved between producer generations; the cost/material bit in
/// the secondary row did not.
fn kind(primary_meta: &[u8], secondary_meta: Option<&[u8]>, version: u32) -> ResourceKind {
    let work = if version == 14 {
        primary_meta.get(9).is_some_and(|flags| flags & 0x02 != 0)
    } else {
        primary_meta.get(12).is_some_and(|flags| flags & 0x10 != 0)
    };
    if work {
        return ResourceKind::Work;
    }
    let cost = secondary_meta
        .and_then(|meta| meta.get(8))
        .is_some_and(|flags| flags & 0x10 != 0);
    if cost {
        ResourceKind::Cost
    } else {
        ResourceKind::Material
    }
}

fn choose_secondary_meta(bytes: &[u8], expected: usize) -> Option<(usize, FixedMeta<'_>)> {
    (50..=51)
        .filter_map(|width| {
            FixedMeta::parse(bytes, width)
                .ok()
                .map(|meta| (width, meta))
        })
        .min_by_key(|(_, meta)| meta.rows.len().abs_diff(expected))
}

fn unknown_value(
    reader: &FieldReader<'_>,
    id: i32,
    name: &str,
    message: &str,
    diagnostics: &mut Diagnostics,
) {
    diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        code: DiagnosticCode::UnknownValue,
        stream: Some(STORAGE.into()),
        offset: None,
        entity: Some(EntityRef::Resource(ResourceId(id))),
        field: reader.field_key(name),
        occurrences: 1,
        message: message.into(),
    });
}

fn skipped(offset: Option<usize>, id: Option<i32>, message: &str, diagnostics: &mut Diagnostics) {
    diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: DiagnosticCode::RecordSkipped,
        stream: Some(format!("{STORAGE}/FixedData")),
        offset: offset.map(|value| value as u64),
        entity: id.map(|id| EntityRef::Resource(ResourceId(id))),
        field: None,
        occurrences: 1,
        message: message.to_owned(),
    });
}

fn malformed(stream: &str, message: String) -> ReadError {
    ReadError::Malformed {
        stream: Some(stream.into()),
        offset: None,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_work_test_moves_between_producer_generations() {
        let mut primary = vec![0; PRIMARY_META_ROW_WIDTH];
        primary[9] = 0x02;
        assert_eq!(kind(&primary, None, 14), ResourceKind::Work);
        // The 2010 bit means nothing to a 2013+ reader, and the reverse.
        assert_eq!(kind(&primary, None, 15), ResourceKind::Material);
        primary[12] = 0x10;
        assert_eq!(kind(&primary, None, 15), ResourceKind::Work);
    }

    #[test]
    fn a_non_work_resource_is_cost_only_when_the_secondary_bit_is_set() {
        let primary = vec![0; PRIMARY_META_ROW_WIDTH];
        let mut secondary = vec![0; VERIFIED_SECONDARY_META_WIDTH];
        assert_eq!(kind(&primary, Some(&secondary), 14), ResourceKind::Material);
        secondary[8] = 0x10;
        assert_eq!(kind(&primary, Some(&secondary), 14), ResourceKind::Cost);
        // The same bit is read for both generations.
        assert_eq!(kind(&primary, Some(&secondary), 15), ResourceKind::Cost);
    }
}
