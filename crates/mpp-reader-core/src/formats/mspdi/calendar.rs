//! Calendars: `Calendars/Calendar` with `WeekDays`, `Exceptions`, and
//! `WorkWeeks`.
//!
//! A base calendar lists the days it defines; a derived calendar lists only
//! the days it overrides. Missing days are `inherited` and resolved
//! with the MPP reader's rules: a derived calendar's
//! day from its base, a base calendar's day from the built-in week (MSPDI has
//! no project default week), a work week's day from its own calendar.
//!
//! `WeekDay` entries with `DayType` 0 are the older exception form. They are
//! read only when the calendar has no `Exceptions` element, because Project
//! writes both for the same exceptions.
//!
//! A `BaseCalendarUID` that names the calendar itself or no calendar is read
//! as a base calendar, as the MPP reader reads a self-reference, and is
//! reported. A working time, exception, or work week that cannot be read is
//! skipped with a `RecordSkipped` diagnostic.

use super::element::{child_text, children, Fields};
use super::{scalars, uid, Ctx};
use crate::domain::{
    BaseUnit, Calendar, CalendarDay, CalendarException, CalendarId, Duration, Recurrence, Unit,
    Weekday, WorkPeriod, WorkWeek,
};
use crate::formats::mpp::calendar::{builtin_week, resolve_inheritance};
use crate::{DateTime, EntityRef, TimeOfDay};
use roxmltree::Node;
use std::borrow::Cow;
use std::collections::HashSet;

const PATH: &str = "Project/Calendars/Calendar";
const MINUTES_PER_DAY_TENTHS: u32 = 14_400;

pub(super) fn read(containers: Vec<Node<'_, '_>>, ctx: &mut Ctx<'_>) -> Vec<Calendar> {
    let nodes: Vec<Node<'_, '_>> = containers
        .iter()
        .flat_map(|container| children(*container, "Calendar"))
        .collect();
    let known: HashSet<i32> = nodes
        .iter()
        .filter_map(|node| {
            child_text(*node, "UID")
                .as_deref()
                .and_then(scalars::integer)
                .and_then(|value| i32::try_from(value).ok())
        })
        .collect();
    let mut calendars: Vec<Calendar> = Vec::new();
    let mut seen = HashSet::new();
    for node in nodes {
        let Some(id) = uid(node, PATH, "calendar", ctx) else {
            continue;
        };
        let entity = EntityRef::Calendar(CalendarId(id));
        if !seen.insert(id) {
            ctx.duplicate(node, PATH, entity, "calendar");
            continue;
        }
        calendars.push(read_calendar(node, id, &known, ctx));
    }
    resolve_inheritance(&mut calendars, &builtin_week());
    calendars
}

fn read_calendar(node: Node<'_, '_>, id: i32, known: &HashSet<i32>, ctx: &mut Ctx<'_>) -> Calendar {
    let entity = EntityRef::Calendar(CalendarId(id));
    let mut fields = Fields::collect(node, PATH.into(), Some(entity.clone()), ctx);
    fields.text("UID");
    let name = fields.string("Name");
    let guid = fields.parse("GUID", ctx, scalars::guid);
    let base = match fields.id("BaseCalendarUID", ctx) {
        None | Some(-1) => None,
        Some(uid) if uid != id && known.contains(&uid) => Some(CalendarId(uid)),
        Some(_) => {
            fields.unknown(
                "BaseCalendarUID",
                ctx,
                "BaseCalendarUID names no other calendar; the calendar is read as a base calendar",
            );
            fields.keep("BaseCalendarUID");
            None
        }
    };

    let week_days: Vec<Node<'_, '_>> = fields
        .nested("WeekDays")
        .into_iter()
        .flat_map(|container| children(container, "WeekDay").collect::<Vec<_>>())
        .collect();
    let day_path = format!("{PATH}/WeekDays/WeekDay");
    let week = week(
        &week_days,
        |day| weekday(day).is_some(),
        &day_path,
        &entity,
        ctx,
    );
    let exception_nodes = fields.nested("Exceptions");
    let exceptions = if exception_nodes.is_empty() {
        week_days
            .iter()
            .filter(|day| {
                child_text(**day, "DayType")
                    .as_deref()
                    .and_then(scalars::integer)
                    == Some(0)
            })
            .filter_map(|day| legacy_exception(*day, &day_path, &entity, ctx))
            .collect()
    } else {
        exception_nodes
            .iter()
            .flat_map(|container| children(*container, "Exception").collect::<Vec<_>>())
            .filter_map(|exception| read_exception(exception, &entity, ctx))
            .collect()
    };
    let work_weeks = fields
        .nested("WorkWeeks")
        .iter()
        .flat_map(|container| children(*container, "WorkWeek").collect::<Vec<_>>())
        .filter_map(|work_week| read_work_week(work_week, &entity, ctx))
        .collect();
    let extended = fields.finish(ctx);
    Calendar {
        id: CalendarId(id),
        name,
        base,
        resource: None,
        guid,
        week,
        exceptions,
        work_weeks,
        extended,
    }
}

/// The seven days, Sunday first. A day the source does not list is
/// `inherited`, with no working time until resolution fills it in.
fn week(
    days: &[Node<'_, '_>],
    include: impl Fn(Node<'_, '_>) -> bool,
    path: &str,
    entity: &EntityRef,
    ctx: &mut Ctx<'_>,
) -> Vec<CalendarDay> {
    Weekday::WEEK
        .iter()
        .map(|&weekday_| {
            match days
                .iter()
                .find(|day| include(**day) && weekday(**day) == Some(weekday_))
            {
                Some(day) => {
                    let periods = periods(*day, path, entity, ctx);
                    CalendarDay {
                        weekday: weekday_,
                        inherited: false,
                        working: !periods.is_empty(),
                        periods,
                    }
                }
                None => CalendarDay {
                    weekday: weekday_,
                    inherited: true,
                    working: false,
                    periods: Vec::new(),
                },
            }
        })
        .collect()
}

/// `DayType` 1–7 is Sunday–Saturday.
fn weekday(day: Node<'_, '_>) -> Option<Weekday> {
    let index = child_text(day, "DayType")
        .as_deref()
        .and_then(scalars::integer)?;
    Weekday::WEEK
        .get(usize::try_from(index.checked_sub(1)?).ok()?)
        .copied()
}

/// The working periods of a day or exception. A `DayWorking` other than `1`
/// has none. A `ToTime` at or before its `FromTime` ends on the next day. A
/// `WorkingTime` whose times cannot be read is skipped and reported.
fn periods(
    node: Node<'_, '_>,
    path: &str,
    entity: &EntityRef,
    ctx: &mut Ctx<'_>,
) -> Vec<WorkPeriod> {
    if child_text(node, "DayWorking")
        .as_deref()
        .and_then(scalars::boolean)
        != Some(true)
    {
        return Vec::new();
    }
    let time_of = |time, name| {
        child_text(time, name)
            .as_deref()
            .and_then(scalars::time_tenths)
    };
    children(node, "WorkingTimes")
        .flat_map(|times| children(times, "WorkingTime"))
        .filter_map(|time| {
            let (Some(from), Some(to)) = (time_of(time, "FromTime"), time_of(time, "ToTime"))
            else {
                ctx.skipped(
                    time,
                    &format!("{path}/WorkingTimes/WorkingTime"),
                    Some(entity.clone()),
                    "working time has no readable FromTime or ToTime",
                );
                return None;
            };
            let length = if to > from {
                to - from
            } else {
                to + MINUTES_PER_DAY_TENTHS - from
            };
            Some(WorkPeriod {
                from: TimeOfDay::from_tenths(from),
                duration: Duration {
                    raw: i64::from(length),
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

/// `TimePeriod/FromDate` and `ToDate`, as dates at midnight.
fn time_period(node: Node<'_, '_>) -> Option<(DateTime, DateTime)> {
    let period = children(node, "TimePeriod").next()?;
    let midnight = |name| {
        scalars::date_time(&child_text(period, name)?)
            .map(|date| DateTime::new(date.year, date.month, date.day, 0, 0, 0))
    };
    Some((midnight("FromDate")?, midnight("ToDate")?))
}

fn read_exception(
    node: Node<'_, '_>,
    entity: &EntityRef,
    ctx: &mut Ctx<'_>,
) -> Option<CalendarException> {
    let path = format!("{PATH}/Exceptions/Exception");
    let Some((from, to)) = time_period(node) else {
        ctx.skipped(
            node,
            &path,
            Some(entity.clone()),
            "calendar exception has no readable TimePeriod",
        );
        return None;
    };
    let periods = periods(node, &path, entity, ctx);
    let recurrence = recurrence(node);
    if matches!(recurrence, Some(Recurrence::Unknown { .. })) {
        ctx.report(
            crate::Severity::Warning,
            crate::DiagnosticCode::UnknownValue,
            node,
            &path,
            Some(entity.clone()),
            None,
            "calendar exception recurrence pattern is not recognized; its Type is kept as the selector",
        );
    }
    Some(CalendarException {
        name: child_text(node, "Name").map(Cow::into_owned),
        from,
        to,
        working: !periods.is_empty(),
        periods,
        occurrences: child_text(node, "Occurrences")
            .as_deref()
            .and_then(scalars::integer)
            .and_then(|value| u32::try_from(value).ok()),
        recurrence,
    })
}

/// The recurrence from the exception `Type` and its pattern elements:
///
/// | `Type` | Recurrence | Pattern |
/// | --- | --- | --- |
/// | 1 | `Daily { 1 }` | none |
/// | 7 | `Daily` | `Period` |
/// | 6 | `Weekly` | `Period`, `DaysOfWeek` (bit mask, Sunday = 1) |
/// | 4 | `MonthlyDay` | `Period`, `MonthDay` |
/// | 5 | `MonthlyPosition` | `Period`, `MonthPosition`, `MonthItem` |
/// | 2 | `YearlyDay` | `Month`, `MonthDay` |
/// | 3 | `YearlyPosition` | `Month`, `MonthPosition`, `MonthItem` |
///
/// `Month` is 0-based, `MonthPosition` 0–4 is ordinal 1–5 (5 = last), and
/// `MonthItem` 3–9 is Sunday–Saturday.
fn recurrence(node: Node<'_, '_>) -> Option<Recurrence> {
    let selector = child_text(node, "Type")
        .as_deref()
        .and_then(scalars::integer)?;
    let number = |name| child_text(node, name).as_deref().and_then(scalars::integer);
    let frequency = || {
        number("Period")
            .map_or(Some(1), |value| u32::try_from(value).ok())
            .filter(|value| *value > 0)
    };
    let small = |name, range: std::ops::RangeInclusive<i64>| {
        number(name)
            .filter(|value| range.contains(value))
            .map(|value| value as u8)
    };
    let month = || small("Month", 0..=11).map(|month| month + 1);
    let ordinal = || small("MonthPosition", 0..=4).map(|position| position + 1);
    let item = || small("MonthItem", 3..=9).map(|item| Weekday::WEEK[usize::from(item - 3)]);
    let decoded = match selector {
        1 => Some(Recurrence::Daily { frequency: 1 }),
        7 => frequency().map(|frequency| Recurrence::Daily { frequency }),
        6 => {
            let mask = number("DaysOfWeek").filter(|mask| (1..=0x7F).contains(mask));
            frequency()
                .zip(mask)
                .map(|(frequency, mask)| Recurrence::Weekly {
                    frequency,
                    weekdays: Weekday::WEEK
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| mask & (1 << index) != 0)
                        .map(|(_, weekday)| *weekday)
                        .collect(),
                })
        }
        4 => frequency()
            .zip(small("MonthDay", 1..=31))
            .map(|(frequency, day)| Recurrence::MonthlyDay { frequency, day }),
        5 => frequency()
            .zip(ordinal())
            .zip(item())
            .map(
                |((frequency, ordinal), weekday)| Recurrence::MonthlyPosition {
                    frequency,
                    ordinal,
                    weekday,
                },
            ),
        2 => month()
            .zip(small("MonthDay", 1..=31))
            .map(|(month, day)| Recurrence::YearlyDay { month, day }),
        3 => month()
            .zip(ordinal())
            .zip(item())
            .map(|((month, ordinal), weekday)| Recurrence::YearlyPosition {
                month,
                ordinal,
                weekday,
            }),
        _ => None,
    };
    Some(decoded.unwrap_or(Recurrence::Unknown { selector }))
}

/// A `WeekDay` with `DayType` 0: a plain exception over its `TimePeriod`,
/// with one occurrence per day.
fn legacy_exception(
    day: Node<'_, '_>,
    path: &str,
    entity: &EntityRef,
    ctx: &mut Ctx<'_>,
) -> Option<CalendarException> {
    let Some((from, to)) = time_period(day) else {
        ctx.skipped(
            day,
            path,
            Some(entity.clone()),
            "calendar exception (WeekDay with DayType 0) has no readable TimePeriod",
        );
        return None;
    };
    let days = crate::datetime::days_from_civil(to.year, to.month, to.day)
        - crate::datetime::days_from_civil(from.year, from.month, from.day)
        + 1;
    let periods = periods(day, path, entity, ctx);
    Some(CalendarException {
        name: None,
        from,
        to,
        working: !periods.is_empty(),
        periods,
        occurrences: u32::try_from(days).ok().filter(|days| *days > 0),
        recurrence: Some(Recurrence::Daily { frequency: 1 }),
    })
}

fn read_work_week(node: Node<'_, '_>, entity: &EntityRef, ctx: &mut Ctx<'_>) -> Option<WorkWeek> {
    let path = format!("{PATH}/WorkWeeks/WorkWeek");
    let Some((from, to)) = time_period(node) else {
        ctx.skipped(
            node,
            &path,
            Some(entity.clone()),
            "work week has no readable TimePeriod",
        );
        return None;
    };
    let days: Vec<Node<'_, '_>> = children(node, "WeekDays")
        .flat_map(|container| children(container, "WeekDay"))
        .collect();
    Some(WorkWeek {
        name: child_text(node, "Name").map(Cow::into_owned),
        from,
        to,
        week: week(
            &days,
            |_| true,
            &format!("{path}/WeekDays/WeekDay"),
            entity,
            ctx,
        ),
    })
}
