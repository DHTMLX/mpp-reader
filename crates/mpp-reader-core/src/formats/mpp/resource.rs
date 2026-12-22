//! Resources (§9).
//!
//! Resources reuse the task reader's field-map machinery. What is specific to
//! them is the row-liveness rule, the metadata-driven work/material/cost
//! distinction, and the calendar association, which comes from the calendar
//! table rather than from a mapped field.

use super::container::Container;
use super::entity::Entity;
use super::fieldmap::{FieldMap, Storage};
use super::fields::{FieldReader, RowBytes, VariableBytes, NON_FINITE};
use super::props::Props;
use super::rate_table;
use super::scalars;
use super::table::{fixed_record, FixedMeta, VarMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::{
    Accrual, BaseUnit, Calendar, CostRateTable, CustomKind, CustomSlot, FieldKey, Notes, Rate,
    RateUnit, Resource, ResourceId, ResourceKind, Unit,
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
    "COST_RATE_A",
    "COST_RATE_B",
    "COST_RATE_C",
    "COST_RATE_D",
    "COST_RATE_E",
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
        // The leading rows carry synthetic negative identities and no data.
        if scalars::i32(primary).unwrap() < 0 {
            continue;
        }
        let id = unique_id(&field_map, primary);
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
        reader.report_non_finite(diagnostics);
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
    for (units_field, rate) in [
        ("STANDARD_RATE_UNITS", resource.standard_rate),
        ("OVERTIME_RATE_UNITS", resource.overtime_rate),
    ] {
        if let Some(message) = rate.and_then(|rate| rate_unit_issue(rate, resource.kind)) {
            unknown_value(&reader, id, units_field, message, diagnostics);
        }
    }
    resource.cost_per_use = reader.cost("COST_PER_USE");
    let damaged_tables = read_rate_tables(&mut resource, &reader, diagnostics);
    resource.accrue_at = reader
        .short("ACCRUE_AT")
        .map(|raw| scalars::accrual(i64::from(raw)));
    if matches!(resource.accrue_at, Some(Accrual::Unknown(_))) {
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
    for field in reader.fields() {
        let name = field.name.as_str();
        if BASE_FIELDS.contains(&name) && !damaged_tables.contains(&name) {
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

/// Reads the stored rate tables and returns the fields of those that could not
/// be read, whose bytes stay in `extended`.
fn read_rate_tables(
    resource: &mut Resource,
    reader: &FieldReader<'_>,
    diagnostics: &mut Diagnostics,
) -> Vec<&'static str> {
    let id = resource.id.0;
    let mut damaged = Vec::new();
    for (name, table) in rate_table::FIELDS {
        let Some(payload) = reader.bytes(name) else {
            continue;
        };
        let Some(rates) = rate_table::rates(payload) else {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::CountMismatch,
                stream: Some(STORAGE.into()),
                offset: None,
                entity: Some(EntityRef::Resource(resource.id)),
                field: reader.field_key(name),
                occurrences: 1,
                message: "cost rate table declares no rows or more than it stores; \
                          the table is not decoded"
                    .into(),
            });
            damaged.push(name);
            continue;
        };
        for row in &rates {
            for rate in [row.standard_rate, row.overtime_rate].into_iter().flatten() {
                if let Some(message) = rate_unit_issue(rate, resource.kind) {
                    unknown_value(reader, id, name, message, diagnostics);
                }
            }
            if row.standard_rate.is_none()
                || row.overtime_rate.is_none()
                || row.cost_per_use.is_none()
            {
                unknown_value(reader, id, name, NON_FINITE, diagnostics);
            }
        }
        resource
            .rate_tables
            .push(CostRateTable { id: table, rates });
    }
    damaged
}

/// What is wrong with a rate's unit, if anything.
fn rate_unit_issue(rate: Rate, kind: Option<ResourceKind>) -> Option<&'static str> {
    match rate.unit {
        RateUnit::Time(Unit {
            base: BaseUnit::Unknown(_),
            ..
        }) => Some("unknown rate unit retained as a raw code"),
        // Project stores code 8 only for material and cost resources.
        RateUnit::Flat if kind == Some(ResourceKind::Work) => {
            Some("work resource stores a flat rate unit")
        }
        _ => None,
    }
}

/// The unique ID, read where the field map places it. Project 2010 stores
/// it first in the record and the display ID second; Project 2013+ stores
/// the two the other way round, and its field map says so. Microsoft Project
/// reads a 2013+ record that way: of two files differing only in this order,
/// it resolved names, calendars and assignments on the one following the map.
/// Falls back to the record's leading int when the map does not place it.
fn unique_id(field_map: &FieldMap, primary: &[u8]) -> i32 {
    let mapped = match field_map.get("UNIQUE_ID").map(|field| field.storage) {
        Some(Storage::Fixed { block: 0, offset }) => primary.get(offset..).and_then(scalars::i32),
        _ => None,
    };
    mapped.unwrap_or_else(|| scalars::i32(primary).unwrap())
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
    use super::super::rate_table::tests::payload;
    use super::super::test_support::single_record;
    use super::*;
    use crate::domain::{CostRateTableId, Value};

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

    /// Decodes a work resource with one payload in the fallback key of table A
    /// and one in that of table B.
    fn with_tables(a: &[u8], b: &[u8]) -> (Resource, Vec<Diagnostic>) {
        let map = FieldMap::for_entity(&Props::default(), Entity::Resource);
        let mut record = vec![0; map.maximum(0)];
        record[..4].copy_from_slice(&1i32.to_le_bytes());
        let mut row = [0; PRIMARY_META_ROW_WIDTH];
        row[9] = 0x02;
        let mut diagnostics = Diagnostics::default();
        let mut resources = read_resources(
            &mut single_record(STORAGE, &[&row], &record, 1, &[(61, a), (62, b)]),
            &Props::default(),
            &[],
            &Producer {
                application: "Microsoft.Project 14.0".into(),
                version: Some(14),
            },
            0,
            &ReadOptions::default(),
            &mut diagnostics,
        )
        .unwrap();
        (resources.remove(0), diagnostics.finish())
    }

    fn table_key(id: u32) -> FieldKey {
        FieldKey::Native {
            format: crate::FormatId::Mpp14,
            id,
        }
    }

    #[test]
    fn a_damaged_rate_table_stays_in_extended_with_one_warning() {
        let good = payload(1, &[(50.0, 0.0, 0.0, 0)]);
        for count in [0, 3] {
            let damaged = payload(count, &[(80.0, 0.0, 0.0, 0)]);
            let (resource, diagnostics) = with_tables(&damaged, &good);
            let ids: Vec<_> = resource.rate_tables.iter().map(|table| table.id).collect();
            assert_eq!(ids, [CostRateTableId::B]);
            let (a, b) = (table_key(0x0C40_003D), table_key(0x0C40_003E));
            assert_eq!(resource.extended.get(&a), Some(&Value::Binary(damaged)));
            assert_eq!(resource.extended.get(&b), None);
            let reported: Vec<_> = diagnostics
                .iter()
                .filter(|item| item.field.as_ref() == Some(&a))
                .map(|item| (item.severity, item.code, item.occurrences))
                .collect();
            let expected = (Severity::Warning, DiagnosticCode::CountMismatch, 1);
            assert_eq!(reported, [expected]);
        }
    }

    #[test]
    fn row_rates_are_checked_like_the_standard_rate() {
        // The helper stores every overtime rate as flat, which a work resource
        // has no use for.
        let a = payload(1, &[(f64::NAN, 0.0, 0.0, 0)]);
        let b = payload(1, &[(50.0, 0.0, 0.0, 0)]);
        let (resource, diagnostics) = with_tables(&a, &b);
        // Only the damaged price is dropped, not its row or table.
        let row = resource.rate_tables[0].rates[0];
        assert_eq!(row.standard_rate, None);
        assert_eq!(row.overtime_rate.unwrap().raw, 0.0);
        assert_eq!(row.cost_per_use.unwrap().raw, 0.0);
        let messages = |id| {
            diagnostics
                .iter()
                .filter(|item| item.field == Some(table_key(id)))
                .map(|item| item.message.as_str())
                .collect::<Vec<_>>()
        };
        let flat = "work resource stores a flat rate unit";
        assert_eq!(messages(0x0C40_003D), [flat, NON_FINITE]);
        assert_eq!(messages(0x0C40_003E), [flat]);
    }
}
