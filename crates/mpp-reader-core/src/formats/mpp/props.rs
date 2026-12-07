#[cfg(test)]
mod tests;

use super::generated::{property_key, PROPERTY_KEYS};
use super::scalars;
use crate::diagnostic::Diagnostics;
use crate::domain::{
    Calendar, Extended, FieldKey, ProjectProperties, ScheduleFrom, TaskType, Value, Weekday,
};
use crate::{Diagnostic, DiagnosticCode, EntityRef, FormatId, Severity};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct PropValue {
    bytes: Vec<u8>,
    offset: usize,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Props(BTreeMap<u32, PropValue>);

impl Props {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 16 {
            return Err("property bag header is truncated".into());
        }
        let mut offset = 16usize;
        let mut values = BTreeMap::new();
        while offset < bytes.len() {
            if bytes.len() - offset < 12 {
                break;
            }
            let length = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let key = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
            if length == 0 {
                break;
            }
            let start = offset.checked_add(12).ok_or("property offset overflow")?;
            let end = start
                .checked_add(length)
                .ok_or("property length overflow")?;
            if end > bytes.len() {
                break;
            }
            values.insert(
                key,
                PropValue {
                    bytes: bytes[start..end].to_vec(),
                    offset: start,
                },
            );
            offset = end + (length & 1);
        }
        Ok(Self(values))
    }

    pub(crate) fn get(&self, key: u32) -> Option<&[u8]> {
        self.0.get(&key).map(|value| value.bytes.as_slice())
    }
    pub(crate) fn offset(&self, key: u32) -> Option<usize> {
        self.0.get(&key).map(|value| value.offset)
    }
    pub(crate) fn get_i16(&self, key: u32) -> Option<i16> {
        Some(i16::from_le_bytes(
            self.get(key)?.get(..2)?.try_into().ok()?,
        ))
    }
    fn get_i32(&self, key: u32) -> Option<i32> {
        Some(i32::from_le_bytes(
            self.get(key)?.get(..4)?.try_into().ok()?,
        ))
    }
}

pub(crate) fn populate_project(
    props: &Props,
    target: &mut ProjectProperties,
    preserve_unknown_fields: bool,
    diagnostics: &mut Diagnostics,
) {
    let key = |name| property_key(name).expect("generated project property key");
    target.guid = props.get(key("GUID")).and_then(scalars::guid);
    target.start = props
        .get(key("PROJECT_START_DATE"))
        .and_then(scalars::compact_timestamp);
    target.finish = props
        .get(key("PROJECT_FINISH_DATE"))
        .and_then(scalars::compact_timestamp);
    target.minutes_per_day = props.get_i32(key("MINUTES_PER_DAY")).map(f64::from);
    target.minutes_per_week = props.get_i32(key("MINUTES_PER_WEEK")).map(f64::from);
    target.days_per_month = props.get_i16(key("DAYS_PER_MONTH")).map(f64::from);
    target.title = text(props, key("TITLE"));
    target.subject = text(props, key("SUBJECT"));
    target.author = text(props, key("AUTHOR"));
    target.manager = text(props, key("MANAGER"));
    target.company = text(props, key("COMPANY"));
    let week_start_key = key("WEEK_START_DAY");
    let week_start = props.get_i16(week_start_key);
    target.week_start = week_start
        .and_then(|value| usize::try_from(value).ok())
        .and_then(|index| Weekday::WEEK.get(index).copied());
    if week_start.is_some() && target.week_start.is_none() {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: DiagnosticCode::UnknownValue,
            stream: Some(STREAM.into()),
            offset: None,
            entity: Some(EntityRef::Project),
            field: Some(native(week_start_key)),
            occurrences: 1,
            message: "week start day is outside Sunday through Saturday".into(),
        });
    }

    // §6: schedule-from is `1 - raw` (raw 1 schedules from the start) and
    // honor-constraints is the inverse of its stored Boolean.
    let schedule_from_key = key("SCHEDULE_FROM");
    target.schedule_from = props.get_i16(schedule_from_key).map(|raw| match raw {
        1 => ScheduleFrom::Start,
        0 => ScheduleFrom::Finish,
        value => {
            unknown_value(
                schedule_from_key,
                "schedule-from code retained as a raw value",
                diagnostics,
            );
            ScheduleFrom::Unknown(i64::from(value))
        }
    });
    target.honor_constraints = props.get_i16(key("HONOR_CONSTRAINTS")).map(|raw| raw == 0);
    let task_type_key = key("DEFAULT_TASK_TYPE");
    target.default_task_type = props.get_i16(task_type_key).map(|raw| match raw {
        0 => TaskType::FixedUnits,
        1 => TaskType::FixedDuration,
        2 => TaskType::FixedWork,
        value => {
            unknown_value(
                task_type_key,
                "default task type code retained as a raw value",
                diagnostics,
            );
            TaskType::Unknown(i64::from(value))
        }
    });

    // Preserve currently unmodeled project properties in stable numeric order.
    // The project calendar name (key 37748750) is consumed only once it
    // resolves to a calendar, in `resolve_project_calendar`.
    let consumed = [
        "GUID",
        "PROJECT_START_DATE",
        "PROJECT_FINISH_DATE",
        "MINUTES_PER_DAY",
        "MINUTES_PER_WEEK",
        "DAYS_PER_MONTH",
        "TITLE",
        "SUBJECT",
        "AUTHOR",
        "MANAGER",
        "COMPANY",
        "TASK_FIELD_MAP",
        "TASK_FIELD_MAP2",
        "ASSIGNMENT_FIELD_MAP",
        "ASSIGNMENT_FIELD_MAP2",
    ];
    let mut consumed: Vec<u32> = consumed.into_iter().map(key).collect();
    if target.week_start.is_some() {
        consumed.push(week_start_key);
    }
    for (name, decoded) in [
        ("SCHEDULE_FROM", target.schedule_from.is_some()),
        ("HONOR_CONSTRAINTS", target.honor_constraints.is_some()),
        ("DEFAULT_TASK_TYPE", target.default_task_type.is_some()),
    ] {
        if decoded {
            consumed.push(key(name));
        }
    }
    let mut extended = Extended::default();
    for (&key, value) in &props.0 {
        if consumed.contains(&key) {
            continue;
        }
        let known = PROPERTY_KEYS.iter().any(|entry| entry.key == key);
        if !preserve_unknown_fields {
            continue;
        }
        let field = native(key);
        extended.insert(field.clone(), Value::Binary(value.bytes.clone()));
        if !known {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnknownField,
                stream: Some(STREAM.into()),
                offset: None,
                entity: Some(EntityRef::Project),
                field: Some(field),
                occurrences: 1,
                message: "unknown project property retained as binary content".into(),
            });
        }
    }
    target.extended = extended;
}

/// Sets `ProjectProperties::calendar` from the stored project calendar name
/// (§6 key 37748750), which must name exactly one base calendar (no base and
/// no resource). A resolved name leaves `extended`; an unresolved one stays
/// there with a warning.
pub(crate) fn resolve_project_calendar(
    props: &Props,
    calendars: &[Calendar],
    target: &mut ProjectProperties,
    diagnostics: &mut Diagnostics,
) {
    let key = property_key("DEFAULT_CALENDAR_NAME").expect("generated project property key");
    let Some(name) = text(props, key) else {
        return;
    };
    let mut matches = calendars.iter().filter(|calendar| {
        calendar.base.is_none()
            && calendar.resource.is_none()
            && calendar.name.as_deref() == Some(&name)
    });
    let (first, second) = (matches.next(), matches.next());
    if let (Some(calendar), None) = (first, second) {
        target.calendar = Some(calendar.id);
        target.extended.remove(&native(key));
        return;
    }
    diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        code: DiagnosticCode::UnknownValue,
        stream: Some(STREAM.into()),
        offset: None,
        entity: Some(EntityRef::Project),
        field: Some(native(key)),
        occurrences: 1,
        message: if first.is_none() {
            "project calendar name matches no base calendar".into()
        } else {
            "project calendar name matches several base calendars".into()
        },
    });
}

const STREAM: &str = "   114/Props";

fn unknown_value(key: u32, message: &str, diagnostics: &mut Diagnostics) {
    diagnostics.push(Diagnostic {
        severity: Severity::Warning,
        code: DiagnosticCode::UnknownValue,
        stream: Some(STREAM.into()),
        offset: None,
        entity: Some(EntityRef::Project),
        field: Some(native(key)),
        occurrences: 1,
        message: message.into(),
    });
}

fn native(id: u32) -> FieldKey {
    FieldKey::Native {
        format: FormatId::Mpp14,
        id,
    }
}

fn text(props: &Props, key: u32) -> Option<String> {
    props
        .get(key)
        .map(scalars::utf16)
        .filter(|value| !value.is_empty())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PropsBlock(pub(crate) BTreeMap<u32, Vec<u8>>);

impl PropsBlock {
    #[allow(dead_code)]
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 8 {
            return Err("property block header is truncated".into());
        }
        let size = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        if size > bytes.len() || count > (bytes.len() - 8) / 8 {
            return Err("property block bounds are invalid".into());
        }
        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let at = 8 + index * 8;
            entries.push((
                u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
                u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize,
            ));
        }
        entries.sort_by_key(|entry| entry.1);
        let mut result = BTreeMap::new();
        for (index, &(key, start)) in entries.iter().enumerate() {
            let end = entries.get(index + 1).map(|entry| entry.1).unwrap_or(size);
            if start > end || end > size {
                return Err("property block item is outside its data area".into());
            }
            result.insert(key, bytes[start..end].to_vec());
        }
        Ok(Self(result))
    }
}
