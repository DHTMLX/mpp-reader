//! Assignments (§11).
//!
//! Assignments reuse the field-map machinery of tasks and resources. What is
//! specific to them is the ordered set of row rules: stale metadata rows past
//! the declared count repeat earlier rows, the null resource marks a task
//! without resources, and a row is only kept when its task and resource were
//! decoded. Timephased payloads (§12) are not interpreted; they stay in
//! `extended` as binary like any other unmapped field.

#[cfg(test)]
mod tests;

use super::container::Container;
use super::entity::Entity;
use super::fieldmap::{FieldMap, Storage};
use super::fields::{FieldReader, RowBytes, VariableBytes};
use super::generated::VARIABLE_SUBSTITUTIONS;
use super::props::Props;
use super::scalars::{self, RateScale};
use super::table::{fixed_record, FixedMeta, VarMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::{
    Assignment, AssignmentId, BaseUnit, CostRateTableId, CustomKind, CustomSlot, FieldKey, Notes,
    Resource, ResourceId, Task, TaskId,
};
use crate::{Diagnostic, DiagnosticCode, EntityRef, ReadOptions, Severity};
use std::collections::HashSet;

const STORAGE: &str = "   114/TBkndAssn";
const PRIMARY_META_ROW_WIDTH: usize = 34;
const SECONDARY_META_ROW_WIDTH: usize = 53;
const PRIMARY_RECORD_WIDTH: usize = 110;
const SECONDARY_RECORD_WIDTH: usize = 48;
const MIN_IDENTITY_WIDTH: usize = 12;
/// The resource unique ID of a task that has no resource assigned.
const NULL_RESOURCE: i32 = -65_535;

/// Base properties are read into typed fields; everything else the field map
/// yields lands in `extended`.
const BASE_FIELDS: &[&str] = &[
    "UNIQUE_ID",
    "TASK_UNIQUE_ID",
    "RESOURCE_UNIQUE_ID",
    "GUID",
    "ASSIGNMENT_UNITS",
    "START",
    "FINISH",
    "WORK",
    "ACTUAL_WORK",
    "REMAINING_WORK",
    "OVERTIME_WORK",
    "COST",
    "ACTUAL_COST",
    "REMAINING_COST",
    "LEVELING_DELAY",
    "LEVELING_DELAY_UNITS",
    "DELAY",
    "COST_RATE_TABLE",
    "VARIABLE_RATE_UNITS",
    "NOTES",
];

/// Reads `   114/TBkndAssn` in `FixedMeta` row order. Must run after tasks and
/// resources (§17): every assignment is validated against both sets.
///
/// The table is optional and decoded last, so damage to it never fails the
/// read (`Malformed` is reserved for damage that keeps the entity tables
/// out of reach): an unreadable primary stream yields no assignments and an
/// `Error`, an unreadable secondary stream only loses the GUIDs.
pub(crate) fn read_assignments(
    container: &mut impl Container,
    project_props: &Props,
    tasks: &[Task],
    resources: &[Resource],
    xor_mask: u8,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Vec<Assignment> {
    let stream = |name: &str| format!("{STORAGE}/{name}");
    let mut read = |name: &str, severity: Severity, diagnostics: &mut Diagnostics| {
        let path = stream(name);
        container.stream(&path).unwrap_or_else(|message| {
            diagnostics.simple(
                severity,
                DiagnosticCode::RecordTruncated,
                Some(path),
                format!("assignment stream could not be read: {message}"),
            );
            None
        })
    };
    let meta_bytes = read("FixedMeta", Severity::Error, diagnostics);
    let fixed_data = read("FixedData", Severity::Error, diagnostics)
        .map(|bytes| super::decode_mask(bytes, xor_mask));
    let (Some(meta_bytes), Some(fixed_data)) = (meta_bytes, fixed_data) else {
        return Vec::new();
    };
    let meta = match FixedMeta::parse(&meta_bytes, PRIMARY_META_ROW_WIDTH) {
        Ok(meta) => meta,
        Err(message) => {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(stream("FixedMeta")),
                format!("assignment metadata could not be read: {message}"),
            );
            return Vec::new();
        }
    };
    if usize::try_from(meta.declared_count).ok() != Some(meta.rows.len()) {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream("FixedMeta")),
            "declared assignment count differs from the physical stream",
        );
    }

    // Without variable metadata no assignment can be proven live (§11).
    let var_meta = match read("VarMeta", Severity::Error, diagnostics).map(|b| VarMeta::parse(&b)) {
        Some(Ok(var_meta)) => var_meta,
        Some(Err(message)) => {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(stream("VarMeta")),
                format!("assignment variable metadata could not be read: {message}"),
            );
            return Vec::new();
        }
        None => {
            if !meta.rows.is_empty() {
                diagnostics.simple(
                    Severity::Warning,
                    DiagnosticCode::RecordSkipped,
                    Some(stream("VarMeta")),
                    format!(
                        "assignment variable metadata is absent; {} metadata rows not decoded",
                        meta.rows.len()
                    ),
                );
            }
            return Vec::new();
        }
    };
    let var_data = read("Var2Data", Severity::Error, diagnostics).unwrap_or_default();

    let field_map = FieldMap::for_entity(project_props, Entity::Assignment);
    field_map.report(
        Entity::Assignment,
        options.preserve_unknown_fields,
        diagnostics,
    );

    // The secondary streams are optional (§11); without them every
    // assignment is still decoded, only without its GUIDs.
    let secondary_meta_bytes = read("Fixed2Meta", Severity::Warning, diagnostics);
    let secondary_data = read("Fixed2Data", Severity::Warning, diagnostics)
        .map(|bytes| super::decode_mask(bytes, xor_mask));
    let secondary_meta = secondary_meta_bytes.as_deref().and_then(|bytes| {
        let parsed = FixedMeta::parse(bytes, SECONDARY_META_ROW_WIDTH)
            .map_err(|message| {
                diagnostics.simple(
                    Severity::Warning,
                    DiagnosticCode::RecordTruncated,
                    Some(stream("Fixed2Meta")),
                    format!("assignment secondary metadata could not be read: {message}"),
                );
            })
            .ok()?;
        // 53 is the only width the corpus shows. Another width
        // would shift every row's offset, pairing each assignment with a
        // foreign record, so no pairing beats a wrong one.
        let fits = (bytes.len() - 16) % SECONDARY_META_ROW_WIDTH == 0
            && parsed.rows.len() == meta.rows.len();
        if !fits {
            diagnostics.simple(
                Severity::Warning,
                DiagnosticCode::UnverifiedLayout,
                Some(stream("Fixed2Meta")),
                "assignment secondary metadata does not fit the verified 53-byte rows; \
                 assignments are decoded without their secondary records",
            );
        }
        fits.then_some(parsed)
    });

    let primary_max = field_map.maximum(0).max(PRIMARY_RECORD_WIDTH);
    let secondary_max = field_map.maximum(1).max(SECONDARY_RECORD_WIDTH);
    let task_ids: HashSet<TaskId> = tasks.iter().map(|task| task.id).collect();
    let resource_ids: HashSet<ResourceId> = resources.iter().map(|item| item.id).collect();
    let mut seen_ids = HashSet::new();
    let mut seen_pairs = HashSet::new();
    let variable_keys: HashSet<u16> = field_map
        .fields
        .iter()
        .filter_map(|field| match field.storage {
            Storage::Var { key } => Some(key),
            Storage::Fixed { .. } => None,
        })
        .collect();
    let mut assignments = Vec::new();
    for (index, &row) in meta.rows.iter().enumerate() {
        // Rule 1: a non-zero leading byte marks a row that is not live.
        if row.first().is_some_and(|flags| *flags != 0) {
            continue;
        }
        let offset = meta.offset(index);
        let Some(primary) = fixed_record(&fixed_data, &meta, index, primary_max)
            .filter(|record| record.len() >= MIN_IDENTITY_WIDTH)
        else {
            skipped(
                offset,
                None,
                Severity::Error,
                "assignment record is outside FixedData or too short for its identity",
                diagnostics,
            );
            continue;
        };
        let id = scalars::i32(primary).unwrap();
        let task = scalars::i32(&primary[4..]).unwrap();
        let resource = scalars::i32(&primary[8..]).unwrap();
        let rejection = if !var_meta.contains_owner(id) {
            // Rule 2: no variable data, no live assignment.
            continue;
        } else if resource == NULL_RESOURCE {
            // Rule 3: a task without resources.
            continue;
        } else if !seen_ids.insert(id) {
            // Rule 4: a stale row repeating an earlier unique ID.
            continue;
        } else if !task_ids.contains(&TaskId(task)) {
            Some("assignment refers to a task the file does not contain")
        } else if !resource_ids.contains(&ResourceId(resource)) {
            Some("assignment refers to a resource the file does not contain")
        } else if !seen_pairs.insert((task, resource)) {
            Some("assignment repeats the task and resource of an earlier assignment")
        } else {
            None
        };
        if let Some(reason) = rejection {
            skipped(offset, Some(id), Severity::Warning, reason, diagnostics);
            continue;
        }

        let secondary_record = secondary_meta.as_ref().and_then(|value| {
            secondary_data
                .as_deref()
                .and_then(|data| fixed_record(data, value, index, secondary_max))
        });
        let reader = FieldReader::new(
            &field_map,
            Entity::Assignment,
            RowBytes {
                primary,
                secondary: secondary_record,
                primary_meta: row,
                secondary_meta: secondary_meta
                    .as_ref()
                    .and_then(|value| value.rows.get(index).copied()),
                primary_offset: offset,
                secondary_offset: secondary_meta
                    .as_ref()
                    .and_then(|value| value.offset(index)),
            },
            VariableBytes {
                meta: &var_meta,
                data: &var_data,
            },
            id,
        );
        reader.report_invalid_fields(diagnostics);
        reader.report_non_finite(diagnostics);
        assignments.push(decode_assignment(
            Assignment::new(id, TaskId(task), ResourceId(resource)),
            &reader,
            options,
            diagnostics,
        ));
        report_unaddressed_keys(&var_meta, id, &variable_keys, diagnostics);
    }
    assignments
}

fn decode_assignment(
    mut assignment: Assignment,
    reader: &FieldReader<'_>,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Assignment {
    let id = assignment.id.0;
    assignment.guid = reader.bytes("GUID").and_then(scalars::guid);
    assignment.units = reader.units("ASSIGNMENT_UNITS");
    assignment.start = reader.date("START");
    assignment.finish = reader.date("FINISH");
    assignment.work = reader.work("WORK");
    assignment.actual_work = reader.work("ACTUAL_WORK");
    assignment.remaining_work = reader.work("REMAINING_WORK");
    assignment.overtime_work = reader.work("OVERTIME_WORK");
    assignment.cost = reader.cost("COST");
    assignment.actual_cost = reader.cost("ACTUAL_COST");
    assignment.remaining_cost = reader.cost("REMAINING_COST");
    assignment.leveling_delay = reader.duration("LEVELING_DELAY");
    assignment.delay = reader.duration("DELAY");
    assignment.rate_table = reader
        .short("COST_RATE_TABLE")
        .map(|raw| scalars::rate_table_id(i64::from(raw)));
    if matches!(assignment.rate_table, Some(CostRateTableId::Unknown(_))) {
        unknown_value(
            reader,
            id,
            "COST_RATE_TABLE",
            "unknown cost rate table retained as a raw code",
            diagnostics,
        );
    }
    let rate_scale = reader
        .short("VARIABLE_RATE_UNITS")
        .map(|raw| scalars::rate_scale(i64::from(raw)));
    assignment.rate_scale = match rate_scale {
        Some(RateScale::Per(unit)) => Some(unit),
        _ => None,
    };
    let unknown_scale = rate_scale == Some(RateScale::Unknown);
    if unknown_scale {
        unknown_value(
            reader,
            id,
            "VARIABLE_RATE_UNITS",
            "unknown rate scale; the scale is left absent",
            diagnostics,
        );
    }
    assignment.notes = reader.bytes("NOTES").map(|raw| Notes {
        raw: raw.to_vec(),
        text: None,
    });

    for (name, duration) in [
        ("LEVELING_DELAY", assignment.leveling_delay),
        ("DELAY", assignment.delay),
    ] {
        if duration.is_some_and(|value| matches!(value.unit.base, BaseUnit::Unknown(_))) {
            unknown_value(
                reader,
                id,
                name,
                "unknown duration unit retained as a raw code",
                diagnostics,
            );
        }
    }

    for field in reader.fields() {
        // A scale with no meaning has no typed value; its code stays here.
        let kept = unknown_scale && field.name == "VARIABLE_RATE_UNITS";
        if BASE_FIELDS.contains(&field.name.as_str()) && !kept {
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
        assignment.extended.insert(key, value);
    }
    assignment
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
        entity: Some(EntityRef::Assignment(AssignmentId(id))),
        field: reader.field_key(name),
        occurrences: 1,
        message: message.into(),
    });
}

fn skipped(
    offset: Option<usize>,
    id: Option<i32>,
    severity: Severity,
    message: &str,
    diagnostics: &mut Diagnostics,
) {
    diagnostics.push(Diagnostic {
        severity,
        code: DiagnosticCode::RecordSkipped,
        stream: Some(format!("{STORAGE}/FixedData")),
        offset: offset.map(|value| value as u64),
        entity: id.map(|id| EntityRef::Assignment(AssignmentId(id))),
        field: None,
        occurrences: 1,
        message: message.to_owned(),
    });
}

/// A variable payload no descriptor addresses has no key to land under in
/// `extended`; it is reported instead of vanishing. A key from
/// `VARIABLE_SUBSTITUTIONS` is one the field map does not apply yet.
fn report_unaddressed_keys(
    var_meta: &VarMeta,
    id: i32,
    addressed: &HashSet<u16>,
    diagnostics: &mut Diagnostics,
) {
    for key in var_meta.keys(id) {
        if addressed.contains(&key) {
            continue;
        }
        let substitution = VARIABLE_SUBSTITUTIONS
            .iter()
            .find(|entry| entry.entity == "Assignment" && entry.key == key)
            .map(|entry| format!(" (runtime key of {})", entry.field))
            .unwrap_or_default();
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: DiagnosticCode::OpaqueContent,
            stream: Some(format!("{STORAGE}/VarMeta")),
            offset: None,
            // Aggregated over every assignment carrying the key.
            entity: None,
            field: None,
            occurrences: 1,
            message: format!(
                "assignment variable payload key {key}{substitution} has no field-map \
                 descriptor and is not decoded"
            ),
        });
    }
}
