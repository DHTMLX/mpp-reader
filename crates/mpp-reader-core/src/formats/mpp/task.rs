#[cfg(test)]
mod tests;

use super::container::Container;
use super::entity::Entity;
use super::fieldmap::FieldMap;
use super::fields::{FieldReader, RowBytes, VariableBytes};
use super::props::Props;
use super::scalars;
use super::table::{fixed_record, FixedMeta, VarMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::*;
use crate::{Diagnostic, DiagnosticCode, EntityRef, Producer, ReadError, ReadOptions, Severity};
use std::collections::HashMap;

const STORAGE: &str = "   114/TBkndTask";
const PRIMARY_META_ROW_WIDTH: usize = 47;
const ADMINISTRATIVE_ROWS: usize = 3;
const MIN_IDENTITY_WIDTH: usize = 8;
const EXACT_NULL_RECORD_WIDTH: usize = 16;
const MIN_SECONDARY_RECORD_WIDTH: usize = 24;
const REQUIRED_RECORD_NUMERATOR: usize = 3;
const REQUIRED_RECORD_DENOMINATOR: usize = 4;
/// Secondary-metadata row widths with fixture coverage: 92 in the Project
/// 2010 and 2013 fixtures, 93 in the Project 16.0 fixtures 09 and 10.
const VERIFIED_SECONDARY_META_WIDTHS: &[usize] = &[92, 93];

pub(crate) fn read_tasks(
    container: &mut impl Container,
    project_props: &Props,
    producer: &Producer,
    xor_mask: u8,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<Task>, ReadError> {
    let stream = |name: &str| format!("{STORAGE}/{name}");
    let fixed_meta_bytes = required(container, &stream("FixedMeta"))?;
    let fixed_data = decode(required(container, &stream("FixedData"))?, xor_mask);
    let meta = FixedMeta::parse(&fixed_meta_bytes, PRIMARY_META_ROW_WIDTH)
        .map_err(|message| malformed(&stream("FixedMeta"), message))?;
    count_diagnostic(&meta, &stream("FixedMeta"), diagnostics);

    let var_meta_bytes = required(container, &stream("VarMeta"))?;
    let var_data = required(container, &stream("Var2Data"))?;
    let var_meta = VarMeta::parse(&var_meta_bytes)
        .map_err(|message| malformed(&stream("VarMeta"), message))?;
    if usize::try_from(var_meta.declared_count).unwrap_or(usize::MAX)
        > (var_meta_bytes.len().saturating_sub(24)) / 12
    {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream("VarMeta")),
            "declared variable-entry count exceeds the physical stream",
        );
    }
    if var_meta.declared_size > var_data.len() {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream("Var2Data")),
            "declared variable-data size exceeds the physical stream",
        );
    }

    let field_map = FieldMap::for_entity(project_props, Entity::Task);
    if field_map.fallback {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::FallbackFieldMap,
            Some("   114/Props".to_owned()),
            "task runtime field map is absent or unusable; the built-in fallback field map is used",
        );
    }
    for &(offset, id) in &field_map.malformed {
        diagnostics.push(Diagnostic {
            severity: Severity::Error,
            code: DiagnosticCode::MalformedDescriptor,
            stream: Some("   114/Props".into()),
            offset: Some(offset as u64),
            entity: None,
            field: Some(FieldKey::Native {
                format: crate::FormatId::Mpp14,
                id,
            }),
            occurrences: 1,
            message: "task field-map descriptor has an unknown storage category".into(),
        });
    }
    if options.preserve_unknown_fields {
        for &id in &field_map.unknown {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnknownField,
                stream: Some("   114/Props".into()),
                offset: None,
                entity: None,
                field: Some(FieldKey::Native {
                    format: crate::FormatId::Mpp14,
                    id,
                }),
                occurrences: 1,
                message: "unknown task field retained as binary content".into(),
            });
        }
    }
    if options.preserve_unknown_fields {
        for &(category, occurrences) in &field_map.opaque_metadata {
            diagnostics.push(Diagnostic {
                severity: Severity::Info,
                code: DiagnosticCode::OpaqueContent,
                stream: Some("   114/Props".into()),
                offset: None,
                entity: None,
                field: None,
                occurrences: u32::try_from(occurrences).unwrap_or(u32::MAX),
                message: format!(
                    "task field-map metadata category 0x{category:02X} is recognized but its descriptor placement rule is not established"
                ),
            });
        }
    }

    let (secondary_meta_bytes, secondary_data) = (
        container
            .stream(&stream("Fixed2Meta"))
            .map_err(|message| malformed(&stream("Fixed2Meta"), message))?,
        container
            .stream(&stream("Fixed2Data"))
            .map_err(|message| malformed(&stream("Fixed2Data"), message))?
            .map(|bytes| decode(bytes, xor_mask)),
    );
    let secondary_meta = secondary_meta_bytes
        .as_deref()
        .and_then(|bytes| choose_secondary_meta(bytes, meta.rows.len()));

    match (
        secondary_meta_bytes.as_ref(),
        secondary_data.as_ref(),
        secondary_meta.as_ref(),
    ) {
        (Some(_), Some(_), None) => diagnostics.simple(
            Severity::Error,
            DiagnosticCode::RecordTruncated,
            Some(stream("Fixed2Meta")),
            "task secondary metadata is present but has no usable row layout",
        ),
        (Some(_), None, _) | (None, Some(_), _) => diagnostics.simple(
            Severity::Error,
            DiagnosticCode::RecordTruncated,
            Some(STORAGE.to_owned()),
            "task secondary metadata and data streams are incomplete",
        ),
        (None, None, _) if field_map.maximum(1) > 0 => diagnostics.simple(
            Severity::Error,
            DiagnosticCode::RecordTruncated,
            Some(STORAGE.to_owned()),
            "task secondary metadata and data streams are absent",
        ),
        _ => {}
    }

    if secondary_meta
        .as_ref()
        .is_some_and(|(width, _)| !VERIFIED_SECONDARY_META_WIDTHS.contains(width))
    {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some(stream("Fixed2Meta")),
            "selected task secondary-metadata row width has no fixture coverage",
        );
    }

    if producer.version.is_some_and(|version| version > 14) {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some(stream("Fixed2Meta")),
            "task metadata layout for this producer version has no fixture coverage",
        );
    }

    let primary_max = field_map.maximum(0).max(EXACT_NULL_RECORD_WIDTH);
    let secondary_max = field_map.maximum(1).max(MIN_SECONDARY_RECORD_WIDTH);
    let mut candidates: HashMap<i32, Candidate> = HashMap::new();
    for index in ADMINISTRATIVE_ROWS..meta.rows.len() {
        let row = meta.rows[index];
        let Some(primary) = fixed_record(&fixed_data, &meta, index, primary_max) else {
            skipped(
                index,
                meta.offset(index),
                None,
                "primary record offset is outside FixedData",
                diagnostics,
            );
            continue;
        };
        if primary.len() < MIN_IDENTITY_WIDTH {
            skipped(
                index,
                meta.offset(index),
                None,
                "primary task record is too short to contain identity",
                diagnostics,
            );
            continue;
        }
        let id = scalars::i32(primary).unwrap();
        let deleted = row.first().is_some_and(|flags| flags & 0x02 != 0);
        let secondary_offset = secondary_meta
            .as_ref()
            .and_then(|(_, value)| value.offset(index));
        let secondary = secondary_meta.as_ref().and_then(|(_, value)| {
            secondary_data
                .as_deref()
                .and_then(|data| fixed_record(data, value, index, secondary_max))
        });
        let secondary_meta_row = secondary_meta
            .as_ref()
            .and_then(|(_, value)| value.rows.get(index).copied());
        let reader = FieldReader::new(
            &field_map,
            Entity::Task,
            RowBytes {
                primary,
                secondary,
                primary_meta: row,
                secondary_meta: secondary_meta_row,
                primary_offset: meta.offset(index),
                secondary_offset,
            },
            VariableBytes {
                meta: &var_meta,
                data: &var_data,
            },
            id,
        );
        let null = primary.len() == EXACT_NULL_RECORD_WIDTH || is_null_placeholder(&reader);
        if !null
            && primary.len() * REQUIRED_RECORD_DENOMINATOR < primary_max * REQUIRED_RECORD_NUMERATOR
        {
            skipped(
                index,
                meta.offset(index),
                Some(id),
                "primary task record is undersized for its field map",
                diagnostics,
            );
            continue;
        }
        if deleted && !var_meta.contains_owner(id) {
            skipped(
                index,
                meta.offset(index),
                Some(id),
                "task is marked deleted and has no live variable data",
                diagnostics,
            );
            continue;
        }

        if !null {
            reader.report_invalid_fields(diagnostics);
        }

        let order = secondary
            .and_then(|record| record.get(16..24))
            .map(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()))
            .unwrap_or(index as u64);
        let task = decode_task(id, reader, producer, options, diagnostics);
        let candidate = Candidate {
            index,
            order,
            task,
            preferred: row.first().is_some_and(|flags| flags & 0x04 != 0),
        };
        if let Some(previous) = candidates.get(&id) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::DuplicateKey,
                stream: Some(stream("FixedData")),
                offset: meta.offset(index).map(|offset| offset as u64),
                entity: Some(EntityRef::Task(TaskId(id))),
                field: None,
                occurrences: 1,
                message: "duplicate task identity resolved by metadata and physical order".into(),
            });
            if previous.preferred && !candidate.preferred {
                continue;
            }
        }
        candidates.insert(id, candidate);
    }

    let ids: std::collections::HashSet<TaskId> = candidates.keys().copied().map(TaskId).collect();
    let mut tasks: Vec<Candidate> = candidates.into_values().collect();
    tasks.sort_by_key(|candidate| (candidate.order, candidate.index));
    for candidate in &mut tasks {
        if candidate
            .task
            .parent
            .is_some_and(|parent| parent == candidate.task.id || !ids.contains(&parent))
        {
            candidate.task.parent = None;
        }
    }
    let mut tasks: Vec<Task> = tasks.into_iter().map(|candidate| candidate.task).collect();
    apply_outline_state(&mut tasks);
    Ok(tasks)
}

struct Candidate {
    index: usize,
    order: u64,
    task: Task,
    preferred: bool,
}

fn apply_outline_state(tasks: &mut [Task]) {
    let summary_ids: std::collections::HashSet<TaskId> =
        tasks.iter().filter_map(|task| task.parent).collect();
    for task in tasks {
        if summary_ids.contains(&task.id) {
            task.summary = Some(true);
        } else {
            task.open = None;
        }
    }
}

fn is_null_placeholder(reader: &FieldReader<'_>) -> bool {
    let fields = [
        "NAME",
        "SCHEDULED_START",
        "SCHEDULED_FINISH",
        "START",
        "FINISH",
        "CREATED",
    ];
    fields.into_iter().all(|name| reader.is_readable(name))
        && reader.text("NAME").is_none_or(|name| name.is_empty())
        && [
            "SCHEDULED_START",
            "SCHEDULED_FINISH",
            "START",
            "FINISH",
            "CREATED",
        ]
        .into_iter()
        .all(|name| reader.date(name).is_none())
}

fn decode_task(
    id: i32,
    reader: FieldReader<'_>,
    producer: &Producer,
    options: &ReadOptions,
    diagnostics: &mut Diagnostics,
) -> Task {
    let mut task = Task::new(id);
    task.display_id = reader.integer("ID");
    task.parent = reader
        .integer("PARENT_TASK_UNIQUE_ID")
        .filter(|value| *value > 0)
        .map(TaskId);
    task.outline_level = reader
        .short("OUTLINE_LEVEL")
        .and_then(|value| u16::try_from(value).ok());
    task.name = reader.text("NAME");
    task.wbs = reader.text("WBS");
    task.guid = reader.bytes("GUID").and_then(scalars::guid);
    task.open = reader
        .primary_meta()
        .get(12)
        .is_some_and(|flags| flags & 0x02 == 0)
        .then_some(true);

    let version = producer.version.unwrap_or(14);
    let manual = reader
        .secondary_meta()
        .and_then(|meta| meta.get(8))
        .map(|flags| {
            if version == 14 {
                flags & 0x08 != 0
            } else {
                flags & 0x80 != 0
            }
        });
    task.scheduling = manual.map(|manual| {
        if manual {
            Scheduling::Manual
        } else {
            Scheduling::Auto
        }
    });
    task.active = reader
        .secondary_meta()
        .and_then(|meta| meta.get(8))
        .map(|flags| {
            if version == 14 {
                flags & 0x04 != 0
            } else {
                flags & 0x40 != 0
            }
        });
    task.milestone = reader
        .primary_meta()
        .get(if version == 14 { 8 } else { 10 })
        .map(|flags| flags & if version == 14 { 0x20 } else { 0x02 } != 0);
    task.effort_driven = effort_driven(reader.primary_meta(), version);

    let scheduled_start = reader.date("SCHEDULED_START");
    let scheduled_finish = reader.date("SCHEDULED_FINISH");
    let manual_start = reader.date("START");
    let manual_finish = reader.date("FINISH");
    task.start = if manual == Some(true) {
        manual_start.or(scheduled_start)
    } else {
        scheduled_start.or(manual_start)
    };
    task.finish = if manual == Some(true) {
        manual_finish.or(scheduled_finish)
    } else {
        scheduled_finish.or(manual_finish)
    };
    let scheduled_duration = reader.duration("SCHEDULED_DURATION");
    let manual_duration = reader.duration("MANUAL_DURATION");
    task.leveling_delay = reader.duration("LEVELING_DELAY");
    for (name, duration) in [
        ("SCHEDULED_DURATION", scheduled_duration),
        ("MANUAL_DURATION", manual_duration),
        ("LEVELING_DELAY", task.leveling_delay),
    ] {
        if duration.is_some_and(|value| matches!(value.unit.base, BaseUnit::Unknown(_))) {
            unknown_value(
                &reader,
                id,
                name,
                "unknown duration unit retained as a raw code",
                diagnostics,
            );
        }
    }
    task.duration = if manual == Some(true) {
        manual_duration.or(scheduled_duration)
    } else {
        scheduled_duration.or(manual_duration)
    };
    task.actual_start = reader.date("ACTUAL_START");
    task.actual_finish = reader.date("ACTUAL_FINISH");
    task.deadline = reader.date("DEADLINE");

    let constraint_raw = reader.short("CONSTRAINT_TYPE");
    let constraint_kind = constraint_raw.map(constraint_kind);
    if constraint_raw.is_some_and(|value| !(0..=9).contains(&value)) {
        unknown_value(
            &reader,
            id,
            "CONSTRAINT_TYPE",
            "unknown constraint type retained as a raw code",
            diagnostics,
        );
    }
    task.constraint = constraint_kind.map(|kind| Constraint {
        kind,
        date: reader.date("CONSTRAINT_DATE"),
    });
    task.work = reader.work("WORK");
    if task.work.is_some_and(|value| !value.is_finite()) {
        unknown_value(
            &reader,
            id,
            "WORK",
            "non-finite work retained by raw bit pattern",
            diagnostics,
        );
    }
    task.cost = reader.cost("COST");
    if task.cost.is_some_and(|value| !value.is_finite()) {
        unknown_value(
            &reader,
            id,
            "COST",
            "non-finite cost retained by raw bit pattern",
            diagnostics,
        );
    }
    task.percent_complete = reader.short("PERCENT_COMPLETE").map(|raw| Percentage {
        raw: i32::from(raw),
    });
    if task
        .percent_complete
        .is_some_and(|value| !value.is_in_range())
    {
        unknown_value(
            &reader,
            id,
            "PERCENT_COMPLETE",
            "out-of-range percentage retained",
            diagnostics,
        );
    }
    task.percent_work_complete = reader.short("PERCENT_WORK_COMPLETE").map(|raw| Percentage {
        raw: i32::from(raw),
    });
    if task
        .percent_work_complete
        .is_some_and(|value| !value.is_in_range())
    {
        unknown_value(
            &reader,
            id,
            "PERCENT_WORK_COMPLETE",
            "out-of-range percentage retained",
            diagnostics,
        );
    }
    task.priority = reader.short("PRIORITY").map(|raw| Priority {
        raw: i32::from(raw),
    });
    let task_type_raw = reader.short("TYPE");
    task.task_type = task_type_raw.map(|raw| match raw {
        0 => TaskType::FixedUnits,
        1 => TaskType::FixedDuration,
        2 => TaskType::FixedWork,
        value => TaskType::Unknown(i64::from(value)),
    });
    if task_type_raw.is_some_and(|value| !(0..=2).contains(&value)) {
        unknown_value(
            &reader,
            id,
            "TYPE",
            "unknown task type retained as a raw code",
            diagnostics,
        );
    }
    task.calendar = reader
        .integer("CALENDAR_UNIQUE_ID")
        .filter(|value| *value > 0)
        .map(CalendarId);
    task.notes = reader.bytes("NOTES").map(|raw| Notes {
        raw: raw.to_vec(),
        text: None,
    });

    let base = [
        "UNIQUE_ID",
        "ID",
        "PARENT_TASK_UNIQUE_ID",
        "OUTLINE_LEVEL",
        "NAME",
        "WBS",
        "GUID",
        "SCHEDULED_START",
        "SCHEDULED_FINISH",
        "SCHEDULED_DURATION",
        "START",
        "FINISH",
        "MANUAL_DURATION",
        "ACTUAL_START",
        "ACTUAL_FINISH",
        "CONSTRAINT_TYPE",
        "CONSTRAINT_DATE",
        "DEADLINE",
        "WORK",
        "COST",
        "PERCENT_COMPLETE",
        "PERCENT_WORK_COMPLETE",
        "PRIORITY",
        "TYPE",
        "LEVELING_DELAY",
        "LEVELING_DELAY_UNITS",
        "CALENDAR_UNIQUE_ID",
        "NOTES",
    ];
    for field in reader.fields() {
        if base.contains(&field.name.as_str()) {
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
        if let Some(message) = extended_unknown_value(field, &value) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnknownValue,
                stream: Some(STORAGE.into()),
                offset: None,
                entity: Some(EntityRef::Task(TaskId(id))),
                field: Some(key.clone()),
                occurrences: 1,
                message: message.into(),
            });
        }
        task.extended.insert(key, value);
    }
    if options.include_custom_flags {
        populate_metadata_flags(&mut task, reader.primary_meta(), version);
    }
    task
}

/// The effort-driven bit in primary metadata: +11 `0x10` for Project 2010, +13
/// `0x08` for Project 2013 and later.
fn effort_driven(primary_meta: &[u8], version: u32) -> Option<bool> {
    let (offset, mask) = if version == 14 {
        (11, 0x10)
    } else {
        (13, 0x08)
    };
    primary_meta.get(offset).map(|flags| flags & mask != 0)
}

fn extended_unknown_value(field: &super::fieldmap::Field, value: &Value) -> Option<&'static str> {
    if matches!(value, Value::Number(raw) if !raw.is_finite())
        || matches!(value, Value::Work(Work { raw }) | Value::Cost(Cost { raw }) | Value::Units(Units { raw }) | Value::Rate(Rate { raw, .. }) if !raw.is_finite())
    {
        return Some("non-finite numeric value retained by raw bit pattern");
    }
    if matches!(
        value,
        Value::Duration(Duration {
            unit: Unit {
                base: BaseUnit::Unknown(_),
                ..
            },
            ..
        })
    ) {
        return Some("unknown duration unit retained as a raw code");
    }
    let Value::Integer(raw) = value else {
        return None;
    };
    let unknown = match field.data_type.as_str() {
        "PERCENTAGE" => !(0..=100).contains(raw),
        "CONSTRAINT" => !(0..=9).contains(raw),
        "TASK_TYPE" => !(0..=2).contains(raw),
        "ACCRUE" => !(1..=3).contains(raw),
        "EARNED_VALUE_METHOD" => !(0..=1).contains(raw),
        "TIME_UNITS" => !known_duration_unit(*raw),
        _ => false,
    };
    unknown.then_some("unknown enumeration value retained as a raw code")
}

fn known_duration_unit(raw: i64) -> bool {
    raw == -1
        || i16::try_from(raw).is_ok_and(|code| matches!((code as u16) & 0x1f, 3..=12 | 19..=21))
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
        entity: Some(EntityRef::Task(TaskId(id))),
        field: reader.field_key(name),
        occurrences: 1,
        message: message.into(),
    });
}

fn populate_metadata_flags(task: &mut Task, metadata: &[u8], version: u32) {
    let flags = |offset: usize| {
        metadata
            .get(offset..offset + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
    };
    if version == 14 {
        if let Some(word) = flags(35) {
            for index in 1..=20 {
                task.extended.insert(
                    FieldKey::Shared(CustomSlot {
                        kind: CustomKind::Flag,
                        index,
                    }),
                    Value::Flag(word & (0x40 << (index - 1)) != 0),
                );
            }
        }
    } else {
        for (start, word) in [(1u16, flags(24)), (11, flags(33))] {
            if let Some(word) = word {
                for delta in 0..10 {
                    task.extended.insert(
                        FieldKey::Shared(CustomSlot {
                            kind: CustomKind::Flag,
                            index: start + delta,
                        }),
                        Value::Flag(word & (0x02 << delta) != 0),
                    );
                }
            }
        }
    }
}

fn constraint_kind(value: i16) -> ConstraintKind {
    match value {
        0 => ConstraintKind::AsSoonAsPossible,
        1 => ConstraintKind::AsLateAsPossible,
        2 => ConstraintKind::MustStartOn,
        3 => ConstraintKind::MustFinishOn,
        4 => ConstraintKind::StartNoEarlierThan,
        5 => ConstraintKind::StartNoLaterThan,
        6 => ConstraintKind::FinishNoEarlierThan,
        7 => ConstraintKind::FinishNoLaterThan,
        8 => ConstraintKind::StartOn,
        9 => ConstraintKind::FinishOn,
        raw => ConstraintKind::Unknown(i64::from(raw)),
    }
}

/// Selects the secondary-metadata row width (§8): the row count nearest the
/// primary row count, and among equally near widths the one whose rows fill
/// the payload exactly. Neighbouring widths can floor to the same row count
/// (19 × 93 bytes also reads as 19 rows of 92), so the count alone is
/// ambiguous. Without an exact fit the narrowest width wins; the remainder
/// size says nothing about which width is right.
fn choose_secondary_meta(bytes: &[u8], expected: usize) -> Option<(usize, FixedMeta<'_>)> {
    let payload = bytes.len().saturating_sub(16);
    (92..=96)
        .filter_map(|width| {
            FixedMeta::parse(bytes, width)
                .ok()
                .map(|meta| (width, meta))
        })
        .min_by_key(|(width, meta)| {
            (
                meta.rows.len().abs_diff(expected),
                !payload.is_multiple_of(*width),
            )
        })
}
fn required(container: &mut impl Container, path: &str) -> Result<Vec<u8>, ReadError> {
    container
        .stream(path)
        .map_err(|message| malformed(path, message))?
        .ok_or_else(|| malformed(path, "mandatory task stream is absent".into()))
}
fn malformed(stream: &str, message: String) -> ReadError {
    ReadError::Malformed {
        stream: Some(stream.into()),
        offset: None,
        message,
    }
}
fn decode(mut bytes: Vec<u8>, mask: u8) -> Vec<u8> {
    if mask != 0 {
        for byte in &mut bytes {
            *byte ^= mask;
        }
    }
    bytes
}
fn count_diagnostic(meta: &FixedMeta<'_>, stream: &str, diagnostics: &mut Diagnostics) {
    if usize::try_from(meta.declared_count).ok() != Some(meta.rows.len()) {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream.to_owned()),
            "declared fixed-record count differs from the physical stream",
        );
    }
}
fn skipped(
    _index: usize,
    offset: Option<usize>,
    id: Option<i32>,
    message: &str,
    diagnostics: &mut Diagnostics,
) {
    diagnostics.push(Diagnostic {
        severity: Severity::Error,
        code: DiagnosticCode::RecordSkipped,
        stream: Some(format!("{STORAGE}/FixedData")),
        offset: offset.map(|value| value as u64),
        entity: id.map(|id| EntityRef::Task(TaskId(id))),
        field: None,
        occurrences: 1,
        message: message.to_owned(),
    });
}
