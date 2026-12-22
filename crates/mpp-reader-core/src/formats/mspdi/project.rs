//! Project properties: the simple children of the root `Project` element.

use super::element::Fields;
use super::{scalars, Ctx};
use crate::domain::{Calendar, CalendarId, ProjectProperties, ScheduleFrom, TaskType, Weekday};

/// Reads the base properties. The project calendar is returned as the raw
/// `CalendarUID`, resolved by [`resolve_calendar`] once calendars and
/// resources are known.
pub(super) fn read(
    fields: &mut Fields<'_, '_>,
    ctx: &mut Ctx<'_>,
) -> (ProjectProperties, Option<i32>) {
    let mut properties = ProjectProperties {
        guid: fields.parse("GUID", ctx, scalars::guid),
        title: fields.string("Title"),
        subject: fields.string("Subject"),
        author: fields.string("Author"),
        manager: fields.string("Manager"),
        company: fields.string("Company"),
        start: fields.date("StartDate", ctx),
        finish: fields.date("FinishDate", ctx),
        minutes_per_day: fields.parse("MinutesPerDay", ctx, scalars::number),
        minutes_per_week: fields.parse("MinutesPerWeek", ctx, scalars::number),
        days_per_month: fields.parse("DaysPerMonth", ctx, scalars::number),
        ..ProjectProperties::default()
    };
    properties.week_start = fields.parse("WeekStartDay", ctx, |text| {
        scalars::integer(text)
            .and_then(|value| usize::try_from(value).ok())
            .and_then(|index| Weekday::WEEK.get(index).copied())
    });
    properties.schedule_from = fields
        .integer("ScheduleFromStart", ctx)
        .map(|raw| match raw {
            1 => ScheduleFrom::Start,
            0 => ScheduleFrom::Finish,
            raw => ScheduleFrom::Unknown(raw),
        });
    if matches!(properties.schedule_from, Some(ScheduleFrom::Unknown(_))) {
        fields.unknown(
            "ScheduleFromStart",
            ctx,
            "unknown schedule-from value retained as a raw code",
        );
    }
    // Project writes 0 when constraint dates are honored and reads 0 back as
    // honored, so the element is read inverted.
    properties.honor_constraints = fields.parse("HonorConstraints", ctx, |text| {
        scalars::boolean(text).map(|value| !value)
    });
    properties.default_task_type = fields.integer("DefaultTaskType", ctx).map(task_type);
    if matches!(properties.default_task_type, Some(TaskType::Unknown(_))) {
        fields.unknown(
            "DefaultTaskType",
            ctx,
            "unknown task type retained as a raw code",
        );
    }
    let calendar = fields.id("CalendarUID", ctx);
    (properties, calendar)
}

/// Sets the project calendar when `CalendarUID` names a base calendar.
/// `-1` means none. A UID that names no calendar, or a resource or derived
/// calendar, leaves `calendar` absent with an `UnknownValue` `Warning`, and
/// the raw UID stays in `extended`.
pub(super) fn resolve_calendar(
    uid: Option<i32>,
    calendars: &[Calendar],
    properties: &mut ProjectProperties,
    fields: &mut Fields<'_, '_>,
    ctx: &mut Ctx<'_>,
) {
    let Some(uid) = uid.filter(|uid| *uid != -1) else {
        return;
    };
    let base = calendars.iter().find(|calendar| {
        calendar.id == CalendarId(uid) && calendar.base.is_none() && calendar.resource.is_none()
    });
    if base.is_some() {
        properties.calendar = Some(CalendarId(uid));
    } else {
        fields.unknown(
            "CalendarUID",
            ctx,
            "project CalendarUID names no base calendar; the project calendar is left absent",
        );
        fields.keep("CalendarUID");
    }
}

pub(super) fn task_type(raw: i64) -> TaskType {
    match raw {
        0 => TaskType::FixedUnits,
        1 => TaskType::FixedDuration,
        2 => TaskType::FixedWork,
        raw => TaskType::Unknown(raw),
    }
}
