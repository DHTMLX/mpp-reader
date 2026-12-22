//! Calendars (§7).
//!
//! `TBkndCal` pairs a 12-byte identity tuple in `FixedData` with two variable
//! payloads: type 1 is the calendar name and type 8 is the calendar definition —
//! seven day records, then exceptions (§7.2), then work weeks (§7.3).
//!
//! Day inheritance is resolved here rather than left to the caller. A JSON
//! consumer cannot apply the §7.1 fallback itself, and every fixture's
//! `Standard` calendar stores all seven days as "inherit", so an unresolved
//! week would carry no working time at all. The stored flag is kept in
//! `CalendarDay::inherited` so the resolution stays visible. The root of every
//! chain is the project's default week (project property 37753736)

#[cfg(test)]
mod tests;

use super::container::Container;
use super::generated::property_key;
use super::props::Props;
use super::scalars;
use super::table::{fixed_record, FixedMeta, VarMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::{
    BaseUnit, Calendar, CalendarDay, CalendarException, CalendarId, Duration, Extended, Recurrence,
    ResourceId, Unit, Weekday, WorkPeriod, WorkWeek,
};
use crate::{
    Diagnostic, DiagnosticCode, EntityRef, FieldKey, FormatId, Producer, ReadError, Severity,
    TimeOfDay,
};

use std::collections::HashMap;

const STORAGE: &str = "   114/TBkndCal";
const META_ROW_WIDTH: usize = 10;
const SECONDARY_META_ROW_WIDTH: usize = 9;
const TUPLE_WIDTH: usize = 12;
const GUID_RECORD_WIDTH: usize = 48;
const NAME_KEY: u16 = 1;
const DEFINITION_KEY: u16 = 8;

const DAY_RECORD_WIDTH: usize = 60;
const WEEK_WIDTH: usize = DAY_RECORD_WIDTH * 7;
const DAY_PERIOD_STARTS: usize = 8;
const DAY_PERIOD_DURATIONS: usize = 20;
/// Five periods is the widest day a 60-byte record can describe.
const MAX_DAY_PERIODS: usize = 5;

const EXCEPTION_RECORD_WIDTH: usize = 92;
const EXCEPTION_PERIOD_STARTS: usize = 20;
const EXCEPTION_PERIOD_DURATIONS: usize = 32;

const PROPS_STREAM: &str = "   114/Props";

/// The built-in week used when the project default week (§7.1) is absent or
/// unusable: Monday through Friday working 08:00–12:00 and 13:00–17:00, in
/// tenths of a minute.
const DEFAULT_PERIODS: [(u32, i64); 2] = [(4_800, 2_400), (7_800, 2_400)];

pub(crate) fn read_calendars(
    container: &mut impl Container,
    project_props: &Props,
    producer: &Producer,
    xor_mask: u8,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<Calendar>, ReadError> {
    let stream = |name: &str| format!("{STORAGE}/{name}");
    let (Some(meta_bytes), Some(data)) = (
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
    let meta = match FixedMeta::parse(&meta_bytes, META_ROW_WIDTH) {
        Ok(meta) => meta,
        Err(message) => {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(stream("FixedMeta")),
                format!("calendar metadata could not be read: {message}"),
            );
            return Ok(Vec::new());
        }
    };

    let secondary = container
        .stream(&stream("Fixed2Meta"))
        .map_err(|message| malformed(&stream("Fixed2Meta"), message))?;
    let secondary_data = container
        .stream(&stream("Fixed2Data"))
        .map_err(|message| malformed(&stream("Fixed2Data"), message))?
        .map(|bytes| super::decode_mask(bytes, xor_mask));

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
                format!("calendar variable metadata could not be read: {message}"),
            );
            None
        });
    let var_data = container
        .stream(&stream("Var2Data"))
        .map_err(|message| malformed(&stream("Var2Data"), message))?
        .unwrap_or_default();

    let version = producer.version.unwrap_or(14);

    let guid_meta = secondary
        .as_deref()
        .and_then(|bytes| FixedMeta::parse(bytes, SECONDARY_META_ROW_WIDTH).ok());

    let mut calendars = Vec::new();
    for index in 0..meta.rows.len() {
        let Some(record) = fixed_record(&data, &meta, index, TUPLE_WIDTH) else {
            continue;
        };
        if record.len() < TUPLE_WIDTH {
            continue;
        }
        let (id, base, resource) = tuple(record, version);
        // Calendar IDs are positive (§7); the leading rows are administrative.
        if id <= 0 {
            continue;
        }
        let payload = |key| {
            var_meta
                .as_ref()
                .and_then(|meta| meta.payload(&var_data, id, key))
        };
        let guid = guid_meta
            .as_ref()
            .zip(secondary_data.as_deref())
            .and_then(|(meta, data)| fixed_record(data, meta, index, GUID_RECORD_WIDTH))
            .and_then(scalars::guid);

        let mut calendar = Calendar {
            id: CalendarId(id),
            name: payload(NAME_KEY)
                .map(scalars::utf16)
                .filter(|name| !name.is_empty()),
            base: (base > 0 && base != id).then_some(CalendarId(base)),
            // A resource calendar always has a base. A new Project 2013+
            // file stores zero, not -1, in both columns of a base calendar.
            resource: (resource >= 0 && base > 0).then_some(ResourceId(resource)),
            guid,
            week: stored_week(payload(DEFINITION_KEY).unwrap_or_default()),
            exceptions: Vec::new(),
            work_weeks: Vec::new(),
            extended: Extended::default(),
        };
        if discard_invalid_week(&mut calendar.week) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::RecordSkipped,
                stream: Some(stream("Var2Data")),
                offset: None,
                entity: Some(EntityRef::Calendar(calendar.id)),
                field: None,
                occurrences: 1,
                message: "calendar default week has a day whose working times touch or overlap; \
                          MS Project ignores the stored week, so every day is read as from base"
                    .into(),
            });
        }
        if let Some(definition) = payload(DEFINITION_KEY) {
            let tail = definition.get(WEEK_WIDTH..).unwrap_or_default();
            let consumed = exceptions(tail, &mut calendar.exceptions, diagnostics);
            work_weeks(
                tail.get(consumed..).unwrap_or_default(),
                version,
                &mut calendar.work_weeks,
                &stream("Var2Data"),
                diagnostics,
            );
        }
        if let Some(meta) = var_meta.as_ref() {
            report_undecoded_keys(meta, id, &stream("Var2Data"), diagnostics);
        }
        calendars.push(calendar);
    }

    let root = project_default_week(project_props, diagnostics);
    resolve_inheritance(&mut calendars, &root);
    Ok(calendars)
}

/// Reads the three identity ints, whose order changed in Project 2013 (§7).
fn tuple(record: &[u8], version: u32) -> (i32, i32, i32) {
    let value = |offset: usize| scalars::i32(&record[offset..]).unwrap_or(0);
    if version > 14 {
        (value(8), value(0), value(4))
    } else {
        (value(0), value(4), value(8))
    }
}

/// Decodes the seven stored day records without resolving inheritance.
fn stored_week(definition: &[u8]) -> Vec<CalendarDay> {
    Weekday::WEEK
        .iter()
        .enumerate()
        .map(|(index, &weekday)| {
            let Some(record) = definition.get(index * DAY_RECORD_WIDTH..).and_then(|rest| {
                (rest.len() >= DAY_RECORD_WIDTH).then(|| &rest[..DAY_RECORD_WIDTH])
            }) else {
                return CalendarDay {
                    weekday,
                    inherited: true,
                    working: false,
                    periods: Vec::new(),
                };
            };
            let inherited = scalars::u16(record).unwrap_or(1) != 0;
            let periods = day_periods(record);
            CalendarDay {
                weekday,
                inherited,
                working: !inherited && !periods.is_empty(),
                periods: if inherited { Vec::new() } else { periods },
            }
        })
        .collect()
}

/// MS Project rejects working times where a period starts at or before the
/// end of the previous one (its dialog refuses to save them). On load it
/// ignores a default week containing such a day and treats all seven days as
/// from base (§7.1). Applies the same rule; returns whether the week was
/// discarded.
fn discard_invalid_week(week: &mut [CalendarDay]) -> bool {
    let tenths = |time: TimeOfDay| {
        u32::from(time.hour) * 600 + u32::from(time.minute) * 10 + u32::from(time.second) / 6
    };
    let invalid = week.iter().filter(|day| !day.inherited).any(|day| {
        day.periods.windows(2).any(|pair| {
            let end = tenths(pair[0].from) + pair[0].duration.raw.max(0) as u32;
            tenths(pair[1].from) <= end
        })
    });
    if invalid {
        for day in week.iter_mut() {
            day.inherited = true;
            day.working = false;
            day.periods.clear();
        }
    }
    invalid
}

fn day_periods(record: &[u8]) -> Vec<WorkPeriod> {
    let count = usize::from(scalars::u16(&record[2..]).unwrap_or(0)).min(MAX_DAY_PERIODS);
    periods(record, count, DAY_PERIOD_STARTS, DAY_PERIOD_DURATIONS)
}

/// Reads `count` work periods from parallel start-time and duration arrays.
/// Durations occupy four bytes each; only the low short is interpreted (§7.1).
fn periods(record: &[u8], count: usize, starts: usize, durations: usize) -> Vec<WorkPeriod> {
    (0..count)
        .filter_map(|index| {
            let start = scalars::u16(record.get(starts + index * 2..)?)?;
            let duration = scalars::u16(record.get(durations + index * 4..)?)?;
            (duration > 0).then(|| WorkPeriod {
                from: TimeOfDay::from_tenths(u32::from(start)),
                duration: Duration {
                    raw: i64::from(duration),
                    unit: Unit {
                        base: BaseUnit::Minutes,
                        elapsed: false,
                    },
                    estimated: false,
                },
            })
        })
        .collect()
}

/// Decodes the exception section and returns how many bytes it consumed.
fn exceptions(
    tail: &[u8],
    target: &mut Vec<CalendarException>,
    diagnostics: &mut Diagnostics,
) -> usize {
    let Some(count) = scalars::u16(tail) else {
        return tail.len();
    };
    let mut at = 4;
    for _ in 0..count {
        let Some(record) = tail
            .get(at..)
            .filter(|rest| rest.len() >= EXCEPTION_RECORD_WIDTH)
        else {
            diagnostics.simple(
                Severity::Error,
                DiagnosticCode::RecordTruncated,
                Some(format!("{STORAGE}/Var2Data")),
                "calendar exception record runs past its definition payload",
            );
            return tail.len();
        };
        let name_length = scalars::i32(&record[88..])
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(0);
        let name = record
            .get(EXCEPTION_RECORD_WIDTH..EXCEPTION_RECORD_WIDTH + name_length)
            .map(scalars::utf16)
            .filter(|name| !name.is_empty());
        let period_count =
            usize::from(scalars::u16(&record[14..]).unwrap_or(0)).min(MAX_DAY_PERIODS);
        let intervals = periods(
            record,
            period_count,
            EXCEPTION_PERIOD_STARTS,
            EXCEPTION_PERIOD_DURATIONS,
        );
        if let (Some(from), Some(to)) = (scalars::date(record), scalars::date(&record[2..])) {
            target.push(CalendarException {
                name,
                from,
                to,
                working: !intervals.is_empty(),
                periods: intervals,
                occurrences: scalars::u16(&record[4..])
                    .map(u32::from)
                    .filter(|value| *value > 0),
                recurrence: recurrence(record),
            });
        } else {
            diagnostics.simple(
                Severity::Warning,
                DiagnosticCode::RecordSkipped,
                Some(format!("{STORAGE}/Var2Data")),
                "calendar exception has no usable date range",
            );
        }
        at += EXCEPTION_RECORD_WIDTH + name_length.next_multiple_of(4);
    }
    at
}

/// Decodes the §7.2 recurrence selector and its four parameter bytes.
fn recurrence(record: &[u8]) -> Option<Recurrence> {
    let selector = scalars::u16(&record[72..])?;
    let byte = |offset: usize| record.get(offset).copied().unwrap_or(0);
    let frequency = |offset: usize| u32::from(scalars::u16(&record[offset..]).unwrap_or(0));
    let unknown = Recurrence::Unknown {
        selector: i64::from(selector),
    };
    Some(match selector {
        1 => Recurrence::Daily { frequency: 1 },
        7 => Recurrence::Daily {
            frequency: frequency(76),
        },
        6 => Recurrence::Weekly {
            frequency: frequency(78),
            weekdays: weekday_bitmap(byte(76)),
        },
        4 => Recurrence::MonthlyDay {
            frequency: frequency(78),
            day: byte(76),
        },
        5 => match Weekday::from_sunday_based(i64::from(byte(77)) - 2) {
            Some(weekday) => Recurrence::MonthlyPosition {
                frequency: frequency(78),
                ordinal: byte(76).saturating_add(1),
                weekday,
            },
            None => unknown,
        },
        2 => Recurrence::YearlyDay {
            month: byte(76).saturating_add(1),
            day: byte(77),
        },
        3 => match Weekday::from_sunday_based(i64::from(byte(78)) - 2) {
            Some(weekday) => Recurrence::YearlyPosition {
                month: byte(76).saturating_add(1),
                ordinal: byte(77).saturating_add(1),
                weekday,
            },
            None => unknown,
        },
        _ => unknown,
    })
}

fn weekday_bitmap(mask: u8) -> Vec<Weekday> {
    Weekday::WEEK
        .iter()
        .enumerate()
        .filter(|(index, _)| mask & (1 << index) != 0)
        .map(|(_, &weekday)| weekday)
        .collect()
}

/// Decodes the §7.3 work-week section. Its four-byte header is the number of
/// work weeks that follow. A negative count, records that run out before the
/// count, or a full record left after it are reported as `CountMismatch`; a
/// record with an unreadable date is skipped. Only Project 2013+ saves cover
/// the layout, so older producers get one `UnverifiedLayout` warning per
/// non-empty section.
fn work_weeks(
    tail: &[u8],
    version: u32,
    target: &mut Vec<WorkWeek>,
    stream: &str,
    diagnostics: &mut Diagnostics,
) {
    const HEADER: usize = 4;
    const TRAILER: usize = 16;
    let Some(count) = scalars::i32(tail) else {
        return;
    };
    let records = tail.get(HEADER..).unwrap_or_default();
    let warn = |diagnostics: &mut Diagnostics, code, message: &str| {
        diagnostics.simple(Severity::Warning, code, Some(stream.to_owned()), message);
    };
    if version <= 14 && (count != 0 || !records.is_empty()) {
        warn(
            diagnostics,
            DiagnosticCode::UnverifiedLayout,
            "calendar work weeks for this producer version have no fixture coverage and are decoded from the specification",
        );
    }
    let Ok(count) = usize::try_from(count) else {
        warn(
            diagnostics,
            DiagnosticCode::CountMismatch,
            "calendar work-week count is negative; the work-week records are not decoded",
        );
        return;
    };
    let mut at = 0usize;
    for _ in 0..count {
        let Some(record) = records
            .get(at..)
            .filter(|rest| rest.len() >= WEEK_WIDTH + TRAILER)
        else {
            warn(
                diagnostics,
                DiagnosticCode::CountMismatch,
                "calendar work-week records end before the stored work-week count",
            );
            return;
        };
        let trailer = &record[WEEK_WIDTH..];
        let name_length = scalars::i32(&trailer[12..])
            .and_then(|value| usize::try_from(value).ok())
            .unwrap_or(0);
        at = at.saturating_add(WEEK_WIDTH + TRAILER + name_length.next_multiple_of(4));
        let (Some(from), Some(to)) = (scalars::date(trailer), scalars::date(&trailer[2..])) else {
            warn(
                diagnostics,
                DiagnosticCode::RecordSkipped,
                "calendar work week has no usable date range",
            );
            continue;
        };
        target.push(WorkWeek {
            name: record
                .get(WEEK_WIDTH + TRAILER..WEEK_WIDTH + TRAILER + name_length)
                .map(scalars::utf16)
                .filter(|name| !name.is_empty()),
            from,
            to,
            week: stored_week(record),
        });
    }
    if records.len().saturating_sub(at) >= WEEK_WIDTH + TRAILER {
        warn(
            diagnostics,
            DiagnosticCode::CountMismatch,
            "calendar work-week records continue past the stored work-week count",
        );
    }
}

/// Reads the project default week, the root of every calendar's inheritance
/// chain (§7.1): project property 37753736 holds seven day records in the
/// calendar layout. An absent property means the built-in week. A property
/// shorter than seven records, or one with touching or overlapping periods,
/// is replaced by the built-in week; a day stored as default takes the
/// built-in day. Each of those is reported.
fn project_default_week(props: &Props, diagnostics: &mut Diagnostics) -> Vec<CalendarDay> {
    let key = property_key("DEFAULT_CALENDAR_HOURS").expect("generated project property key");
    let Some(bytes) = props.get(key) else {
        return builtin_week();
    };
    let warn = |diagnostics: &mut Diagnostics, code, message: &str| {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code,
            stream: Some(PROPS_STREAM.into()),
            offset: props.offset(key).map(|offset| offset as u64),
            entity: Some(EntityRef::Project),
            field: Some(FieldKey::Native {
                format: FormatId::Mpp14,
                id: key,
            }),
            occurrences: 1,
            message: message.into(),
        });
    };
    if bytes.len() < WEEK_WIDTH {
        warn(
            diagnostics,
            DiagnosticCode::RecordTruncated,
            "project default week is shorter than seven day records; the built-in default week is used",
        );
        return builtin_week();
    }
    let mut week = stored_week(bytes);
    if discard_invalid_week(&mut week) {
        warn(
            diagnostics,
            DiagnosticCode::RecordSkipped,
            "project default week has a day whose working times touch or overlap; the built-in default week is used",
        );
        return builtin_week();
    }
    if week.iter().any(|day| day.inherited) {
        warn(
            diagnostics,
            DiagnosticCode::UnknownValue,
            "project default week stores a day as default; the built-in day is used for it",
        );
        apply(&mut week, &builtin_week());
    }
    week
}

/// Replaces every inherited day with the day it resolves to: the base
/// calendar's day, or the `root` week (the project default week) at the top
/// of the chain.
pub(crate) fn resolve_inheritance(calendars: &mut [Calendar], root: &[CalendarDay]) {
    let resolved = resolved_weeks(calendars, root);
    for (calendar, week) in calendars.iter_mut().zip(resolved) {
        // A work week inherits from its own calendar's resolved week.
        let inherited = week.clone();
        for work_week in &mut calendar.work_weeks {
            apply(&mut work_week.week, &inherited);
        }
        calendar.week = week;
    }
}

/// The resolved week of every calendar. An inherited day takes the first day
/// along the `base` chain that a calendar defines, or the `root` day when the
/// chain ends, names an absent calendar or the calendar itself, or comes back
/// to a calendar already on it (a cycle). Every calendar is resolved once and
/// without recursion, so the cost is linear in the number of calendars
/// however long the chains are: MSPDI input makes long chains cheap to write.
fn resolved_weeks(calendars: &[Calendar], root: &[CalendarDay]) -> Vec<Vec<CalendarDay>> {
    let mut index: HashMap<CalendarId, usize> = HashMap::with_capacity(calendars.len());
    for (position, calendar) in calendars.iter().enumerate() {
        index.entry(calendar.id).or_insert(position);
    }
    let base_of = |position: usize| {
        calendars[position]
            .base
            .and_then(|base| index.get(&base).copied())
            .filter(|base| *base != position)
    };
    let mut resolved: Vec<Option<Vec<CalendarDay>>> = vec![None; calendars.len()];
    let mut on_path = vec![false; calendars.len()];
    for start in 0..calendars.len() {
        if resolved[start].is_some() {
            continue;
        }
        // Walk up to a resolved calendar, the top of the chain, or a cycle.
        let mut path = vec![start];
        on_path[start] = true;
        let cycle = loop {
            let current = path[path.len() - 1];
            match base_of(current) {
                Some(next) if on_path[next] => {
                    break path.iter().position(|position| *position == next);
                }
                Some(next) if resolved[next].is_none() => {
                    on_path[next] = true;
                    path.push(next);
                }
                _ => break None,
            }
        };
        let tail = cycle.unwrap_or(path.len());
        if tail < path.len() {
            resolve_cycle(calendars, &path[tail..], root, &mut resolved);
        }
        for &position in path[..tail].iter().rev() {
            let mut week = calendars[position].week.clone();
            let source = base_of(position)
                .and_then(|base| resolved[base].as_deref())
                .unwrap_or(root);
            apply(&mut week, source);
            resolved[position] = Some(week);
        }
        for &position in &path {
            on_path[position] = false;
        }
    }
    resolved
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect()
}

/// Resolves the calendars of a cycle, given in chain order (each one's base
/// is the next, the last one's base is the first). A member's inherited day
/// is the first defined day after it around the cycle, else the root day.
fn resolve_cycle(
    calendars: &[Calendar],
    members: &[usize],
    root: &[CalendarDay],
    resolved: &mut [Option<Vec<CalendarDay>>],
) {
    let count = members.len();
    let mut sources: Vec<Vec<CalendarDay>> = vec![Vec::new(); count];
    for weekday in Weekday::WEEK {
        let defined = |member: usize| {
            calendars[members[member]]
                .week
                .iter()
                .find(|day| day.weekday == weekday && !day.inherited)
        };
        // Scanning the cycle twice, backwards, leaves in `next` the nearest
        // defined day after each member.
        let mut next = None;
        for step in (0..2 * count).rev() {
            let member = step % count;
            if step < count {
                if let Some(day) = next.or_else(|| root.iter().find(|day| day.weekday == weekday)) {
                    sources[member].push(day.clone());
                }
            }
            if let Some(day) = defined(member) {
                next = Some(day);
            }
        }
    }
    for (member, source) in members.iter().zip(sources) {
        let mut week = calendars[*member].week.clone();
        apply(&mut week, &source);
        resolved[*member] = Some(week);
    }
}

fn apply(week: &mut [CalendarDay], source: &[CalendarDay]) {
    for day in week.iter_mut().filter(|day| day.inherited) {
        if let Some(from) = source.iter().find(|item| item.weekday == day.weekday) {
            day.working = from.working;
            day.periods = from.periods.clone();
        }
    }
}

pub(crate) fn builtin_week() -> Vec<CalendarDay> {
    Weekday::WEEK
        .iter()
        .map(|&weekday| {
            let working = !matches!(weekday, Weekday::Sunday | Weekday::Saturday);
            CalendarDay {
                weekday,
                inherited: false,
                working,
                periods: if working {
                    DEFAULT_PERIODS
                        .iter()
                        .map(|&(start, length)| WorkPeriod {
                            from: TimeOfDay::from_tenths(start),
                            duration: Duration {
                                raw: length,
                                unit: Unit {
                                    base: BaseUnit::Minutes,
                                    elapsed: false,
                                },
                                estimated: false,
                            },
                        })
                        .collect()
                } else {
                    Vec::new()
                },
            }
        })
        .collect()
}

/// Calendars carry no field map, so a variable payload that is neither the name
/// nor the definition has no decodable meaning here and is reported rather than
/// invented into an extended field.
fn report_undecoded_keys(meta: &VarMeta, owner: i32, stream: &str, diagnostics: &mut Diagnostics) {
    for key in meta.keys(owner) {
        if key == NAME_KEY || key == DEFINITION_KEY {
            continue;
        }
        diagnostics.simple(
            Severity::Info,
            DiagnosticCode::OpaqueContent,
            Some(stream.to_owned()),
            format!(
                "calendar variable payload type {key} is not described by the format specification"
            ),
        );
    }
}

fn malformed(stream: &str, message: String) -> ReadError {
    ReadError::Malformed {
        stream: Some(stream.into()),
        offset: None,
        message,
    }
}
