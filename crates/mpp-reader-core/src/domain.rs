use crate::{DateTime, FormatId, TimeOfDay};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};
use std::fmt;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub i32);
    };
}

id_type!(TaskId);
id_type!(ResourceId);
id_type!(CalendarId);
id_type!(AssignmentId);
id_type!(RelationId);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ProjectFile {
    pub properties: ProjectProperties,
    pub calendars: Vec<Calendar>,
    pub resources: Vec<Resource>,
    pub tasks: Vec<Task>,
    pub assignments: Vec<Assignment>,
    pub relations: Vec<Relation>,
    pub custom_fields: CustomFieldCatalog,
}

impl ProjectFile {
    pub fn task(&self, id: TaskId) -> Option<&Task> {
        self.tasks.iter().find(|item| item.id == id)
    }
    pub fn resource(&self, id: ResourceId) -> Option<&Resource> {
        self.resources.iter().find(|item| item.id == id)
    }
    pub fn calendar(&self, id: CalendarId) -> Option<&Calendar> {
        self.calendars.iter().find(|item| item.id == id)
    }
    pub fn assignment(&self, id: AssignmentId) -> Option<&Assignment> {
        self.assignments.iter().find(|item| item.id == id)
    }
    pub fn relation(&self, id: RelationId) -> Option<&Relation> {
        self.relations.iter().find(|item| item.id == id)
    }
    pub fn children(&self, id: TaskId) -> impl Iterator<Item = &Task> {
        self.tasks
            .iter()
            .filter(move |item| item.parent == Some(id))
    }
    pub fn roots(&self) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(|item| item.parent.is_none())
    }

    pub fn time_conversion(&self) -> TimeConversion {
        TimeConversion {
            minutes_per_day: self.properties.minutes_per_day.unwrap_or(480.0),
            minutes_per_week: self.properties.minutes_per_week.unwrap_or(2400.0),
            days_per_month: self.properties.days_per_month.unwrap_or(20.0),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ProjectProperties {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<Guid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manager: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes_per_day: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minutes_per_week: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_per_month: Option<f64>,
    /// The project calendar: the base calendar applied to tasks without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar: Option<CalendarId>,
    /// The first day of the week ("Week starts on").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub week_start: Option<Weekday>,
    /// Whether the project is scheduled forward from its start or backward
    /// from its finish.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schedule_from: Option<ScheduleFrom>,
    /// "Tasks will always honor their constraint dates".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub honor_constraints: Option<bool>,
    /// The task type given to new tasks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_task_type: Option<TaskType>,
    pub extended: Extended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ScheduleFrom {
    Start,
    Finish,
    Unknown(i64),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Task {
    pub id: TaskId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<TaskId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline_level: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wbs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<Guid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduling: Option<Scheduling>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<Duration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_start: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_finish: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraint: Option<Constraint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    /// The task's own cost, entered on the task and not on a resource;
    /// `cost` includes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_cost_accrual: Option<Accrual>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent_complete: Option<Percentage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percent_work_complete: Option<Percentage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task_type: Option<TaskType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_driven: Option<bool>,
    /// The delay leveling added before the task starts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leveling_delay: Option<Duration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<Priority>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar: Option<CalendarId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub milestone: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
    pub extended: Extended,
}

impl Task {
    pub(crate) fn new(id: i32) -> Self {
        Self {
            id: TaskId(id),
            display_id: None,
            parent: None,
            outline_level: None,
            name: None,
            wbs: None,
            guid: None,
            scheduling: None,
            start: None,
            finish: None,
            duration: None,
            actual_start: None,
            actual_finish: None,
            constraint: None,
            deadline: None,
            work: None,
            cost: None,
            fixed_cost: None,
            fixed_cost_accrual: None,
            percent_complete: None,
            percent_work_complete: None,
            task_type: None,
            effort_driven: None,
            leveling_delay: None,
            priority: None,
            calendar: None,
            milestone: None,
            summary: None,
            open: None,
            active: None,
            notes: None,
            extended: Extended::default(),
        }
    }
}

/// One resource working on one task.
///
/// `task` and `resource` are not optional: a row that names no task, no
/// decoded resource, or the null resource is skipped rather than
/// materialized. Values are as Project stores them; nothing is derived by
/// date or working-time arithmetic.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Assignment {
    pub id: AssignmentId,
    pub task: TaskId,
    pub resource: ResourceId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<Guid>,
    /// Work resources: percent of full time (`as_percent`). Material
    /// resources: the quantity, scaled like a percentage (`as_fraction`);
    /// with a `rate_scale`, the quantity per hour whatever the scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub units: Option<Units>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overtime_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_cost: Option<Cost>,
    /// The delay leveling added to this assignment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leveling_delay: Option<Duration>,
    /// The assignment delay: how long after the task start this resource
    /// starts working.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delay: Option<Duration>,
    /// The resource's rate table this assignment is priced by; absent, it is
    /// table A. A table B–E the resource does not store has a rate of 0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_table: Option<CostRateTableId>,
    /// Set for a material used per time: the unit its rate is displayed in.
    /// `units` stays per hour whatever it is. A file can store a scale on an
    /// assignment of another kind of resource; it means nothing there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate_scale: Option<Unit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
    pub extended: Extended,
}

impl Assignment {
    pub(crate) fn new(id: i32, task: TaskId, resource: ResourceId) -> Self {
        Self {
            id: AssignmentId(id),
            task,
            resource,
            guid: None,
            units: None,
            start: None,
            finish: None,
            work: None,
            actual_work: None,
            remaining_work: None,
            overtime_work: None,
            cost: None,
            actual_cost: None,
            remaining_cost: None,
            leveling_delay: None,
            delay: None,
            rate_table: None,
            rate_scale: None,
            notes: None,
            extended: Extended::default(),
        }
    }
}

/// A dependency between two tasks.
///
/// `from`, `to`, `kind`, and `lag` are not optional: a source row that cannot
/// supply all four is skipped rather than materialized, because a relation
/// missing any of them describes nothing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Relation {
    pub id: RelationId,
    /// The predecessor task.
    pub from: TaskId,
    /// The successor task.
    pub to: TaskId,
    #[serde(rename = "type")]
    pub kind: RelationKind,
    pub lag: Duration,
    pub extended: Extended,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RelationKind {
    FinishToFinish,
    FinishToStart,
    StartToFinish,
    StartToStart,
    Unknown(i64),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Resource {
    pub id: ResourceId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_id: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub initials: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_label: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<Guid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<ResourceKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar: Option<CalendarId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_units: Option<Units>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peak_units: Option<Units>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard_rate: Option<Rate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overtime_rate: Option<Rate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_per_use: Option<Cost>,
    /// The rate tables the file stores, A first; empty when it stores none.
    /// Without a table A its prices are `standard_rate`, `overtime_rate` and
    /// `cost_per_use`; with one, those can be out of date.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rate_tables: Vec<CostRateTable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accrue_at: Option<Accrual>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_from: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_to: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overtime_work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_cost: Option<Cost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
    pub extended: Extended,
}

impl Resource {
    pub(crate) fn new(id: i32) -> Self {
        Self {
            id: ResourceId(id),
            display_id: None,
            name: None,
            initials: None,
            group: None,
            code: None,
            email: None,
            material_label: None,
            guid: None,
            kind: None,
            calendar: None,
            max_units: None,
            peak_units: None,
            standard_rate: None,
            overtime_rate: None,
            cost_per_use: None,
            rate_tables: Vec::new(),
            accrue_at: None,
            available_from: None,
            available_to: None,
            work: None,
            actual_work: None,
            remaining_work: None,
            overtime_work: None,
            cost: None,
            actual_cost: None,
            remaining_cost: None,
            notes: None,
            extended: Extended::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ResourceKind {
    Work,
    Material,
    Cost,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Accrual {
    Start,
    End,
    Prorated,
    Unknown(i64),
}

/// A resource's prices over time.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CostRateTable {
    pub id: CostRateTableId,
    /// In the order the file stores them, which is date order in files
    /// Project writes. Never empty.
    pub rates: Vec<CostRate>,
}

/// One row of a cost-rate table.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CostRate {
    /// In force from this moment until the next row; absent on a first row
    /// with no start of its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<DateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub standard_rate: Option<Rate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overtime_rate: Option<Rate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost_per_use: Option<Cost>,
}

/// One of a resource's five cost-rate tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CostRateTableId {
    A,
    B,
    C,
    D,
    E,
    Unknown(i64),
}

/// A working-time calendar.
///
/// `week` always holds seven days, Sunday first. Day inheritance is resolved:
/// `periods` and `working` describe the effective day, and `inherited` records
/// that the source deferred to the base calendar or, for a base calendar, to
/// the project default week rather than storing the day itself.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Calendar {
    pub id: CalendarId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The calendar this one derives from; absent for a base calendar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<CalendarId>,
    /// The resource this calendar belongs to, when it is a resource calendar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guid: Option<Guid>,
    pub week: Vec<CalendarDay>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exceptions: Vec<CalendarException>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub work_weeks: Vec<WorkWeek>,
    pub extended: Extended,
}

impl Calendar {
    pub fn day(&self, weekday: Weekday) -> Option<&CalendarDay> {
        self.week.iter().find(|day| day.weekday == weekday)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CalendarDay {
    pub weekday: Weekday,
    /// The source stored "use the base calendar or the project default week".
    pub inherited: bool,
    pub working: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<WorkPeriod>,
}

/// One working interval within a day.
///
/// The start time and the stored length are kept rather than a finish time: a
/// 24-hour interval would otherwise finish at the same time it starts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct WorkPeriod {
    pub from: TimeOfDay,
    pub duration: Duration,
}

impl WorkPeriod {
    /// The finish time, wrapping at midnight.
    pub fn to(&self) -> TimeOfDay {
        let tenths = u32::from(self.from.hour) * 600
            + u32::from(self.from.minute) * 10
            + u32::from(self.from.second) / 6;
        TimeOfDay::from_tenths(tenths.saturating_add(self.duration.raw.max(0) as u32))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CalendarException {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub from: DateTime,
    pub to: DateTime,
    pub working: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<WorkPeriod>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<Recurrence>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WorkWeek {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub from: DateTime,
    pub to: DateTime,
    pub week: Vec<CalendarDay>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Recurrence {
    Daily {
        frequency: u32,
    },
    Weekly {
        frequency: u32,
        weekdays: Vec<Weekday>,
    },
    MonthlyDay {
        frequency: u32,
        day: u8,
    },
    MonthlyPosition {
        frequency: u32,
        ordinal: u8,
        weekday: Weekday,
    },
    YearlyDay {
        month: u8,
        day: u8,
    },
    YearlyPosition {
        month: u8,
        ordinal: u8,
        weekday: Weekday,
    },
    Unknown {
        selector: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Weekday {
    Sunday,
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
}

impl Weekday {
    /// The seven weekdays in the Sunday-first order the source files use.
    pub const WEEK: [Weekday; 7] = [
        Weekday::Sunday,
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
    ];

    /// Maps a Sunday-based, one-based weekday number, as stored by MPP
    /// recurrence records.
    pub(crate) fn from_sunday_based(value: i64) -> Option<Self> {
        usize::try_from(value)
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| Self::WEEK.get(index).copied())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CustomFieldCatalog {
    pub definitions: Vec<CustomFieldDefinition>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CustomFieldDefinition {
    pub key: FieldKey,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Scheduling {
    Auto,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Constraint {
    pub kind: ConstraintKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<DateTime>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ConstraintKind {
    AsSoonAsPossible,
    AsLateAsPossible,
    MustStartOn,
    MustFinishOn,
    StartNoEarlierThan,
    StartNoLaterThan,
    FinishNoEarlierThan,
    FinishNoLaterThan,
    StartOn,
    FinishOn,
    Unknown(i64),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TaskType {
    FixedUnits,
    FixedDuration,
    FixedWork,
    Unknown(i64),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Priority {
    pub raw: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Notes {
    pub raw: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Unit {
    pub base: BaseUnit,
    pub elapsed: bool,
}
impl Serialize for Unit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let base = match self.base {
            BaseUnit::Minutes => "minutes",
            BaseUnit::Hours => "hours",
            BaseUnit::Days => "days",
            BaseUnit::Weeks => "weeks",
            BaseUnit::Months => "months",
            BaseUnit::Years => "years",
            BaseUnit::Percent => "percent",
            BaseUnit::ProjectDefault => "project_default",
            BaseUnit::Unknown(raw) => return BaseUnit::Unknown(raw).serialize(serializer),
        };
        serializer.serialize_str(&if self.elapsed {
            format!("elapsed_{base}")
        } else {
            base.to_owned()
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum BaseUnit {
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
    Years,
    Percent,
    ProjectDefault,
    Unknown(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Duration {
    pub raw: i64,
    pub unit: Unit,
    pub estimated: bool,
}
impl Duration {
    pub fn as_minutes(&self) -> f64 {
        self.raw as f64 / 10.0
    }
    pub fn in_unit(&self, unit: Unit, c: &TimeConversion) -> f64 {
        let minutes = self.as_minutes();
        let divisor = match unit.base {
            BaseUnit::Minutes => 1.0,
            BaseUnit::Hours => 60.0,
            BaseUnit::Days if unit.elapsed => 1440.0,
            BaseUnit::Weeks if unit.elapsed => 10_080.0,
            BaseUnit::Months if unit.elapsed => 43_200.0,
            BaseUnit::Years if unit.elapsed => 518_400.0,
            BaseUnit::Days => c.minutes_per_day,
            BaseUnit::Weeks => c.minutes_per_week,
            BaseUnit::Months => c.minutes_per_day * c.days_per_month,
            BaseUnit::Years => c.minutes_per_day * c.days_per_month * 12.0,
            BaseUnit::Percent | BaseUnit::ProjectDefault | BaseUnit::Unknown(_) => 1.0,
        };
        minutes / divisor
    }
}
impl Serialize for Duration {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(4))?;
        map.serialize_entry("raw", &self.raw)?;
        map.serialize_entry("unit", &self.unit)?;
        map.serialize_entry("minutes", &self.as_minutes())?;
        map.serialize_entry("estimated", &self.estimated)?;
        map.end()
    }
}

/// Work as stored: `raw` is thousandths of a minute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Work {
    pub raw: f64,
}
impl Work {
    pub fn as_minutes(&self) -> f64 {
        self.raw / 1_000.0
    }
    pub fn as_hours(&self) -> f64 {
        self.raw / 60_000.0
    }
    pub fn is_finite(&self) -> bool {
        self.raw.is_finite()
    }
}
impl Serialize for Work {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_float(serializer, self.raw, Some(("hours", self.as_hours())))
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    pub raw: f64,
}
impl Cost {
    pub fn as_major_units(&self) -> f64 {
        self.raw / 100.0
    }
    pub fn is_finite(&self) -> bool {
        self.raw.is_finite()
    }
}
impl Serialize for Cost {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_float(
            serializer,
            self.raw,
            Some(("amount", self.as_major_units())),
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    pub raw: f64,
}
impl Units {
    pub fn as_percent(&self) -> f64 {
        self.raw / 100.0
    }
    pub fn as_fraction(&self) -> f64 {
        self.raw / 10_000.0
    }
    pub fn is_finite(&self) -> bool {
        self.raw.is_finite()
    }
}
impl Serialize for Units {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_float(serializer, self.raw, Some(("percent", self.as_percent())))
    }
}
/// The unit a rate is quoted in.
///
/// `Time` is the unit Project displays a time-based rate in; the stored
/// amount stays per hour whatever it is. `Flat` has no time component: a
/// material resource's price per unit of material. Project stores the same
/// code for a cost resource, which has no rate of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RateUnit {
    Time(Unit),
    Flat,
}
impl Serialize for RateUnit {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Time(unit) => unit.serialize(serializer),
            Self::Flat => serializer.serialize_str("flat"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rate {
    pub raw: f64,
    pub unit: RateUnit,
}
impl Rate {
    /// The stored amount in major currency units: per hour for a
    /// `RateUnit::Time` rate (Project converts it only for display), per unit
    /// of material for a `RateUnit::Flat` rate.
    pub fn amount(&self) -> f64 {
        self.raw
    }
    pub fn is_finite(&self) -> bool {
        self.raw.is_finite()
    }
}
impl Serialize for Rate {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        if self.raw.is_finite() {
            map.serialize_entry("raw", &self.raw)?;
        } else {
            map.serialize_entry("raw_bits", &format!("0x{:016X}", self.raw.to_bits()))?;
        }
        map.serialize_entry("unit", &self.unit)?;
        map.end()
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Percentage {
    pub raw: i32,
}
impl Percentage {
    pub fn as_f64(&self) -> f64 {
        f64::from(self.raw)
    }
    pub fn is_in_range(&self) -> bool {
        (0..=100).contains(&self.raw)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Guid(pub [u8; 16]);
impl Serialize for Guid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let b = self.0;
        serializer.serialize_str(&format!("{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}", b[0],b[1],b[2],b[3],b[4],b[5],b[6],b[7],b[8],b[9],b[10],b[11],b[12],b[13],b[14],b[15]))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TimeConversion {
    pub minutes_per_day: f64,
    pub minutes_per_week: f64,
    pub days_per_month: f64,
}

#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Value {
    Flag(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    Date(DateTime),
    Duration(Duration),
    Work(Work),
    Cost(Cost),
    Units(Units),
    Rate(Rate),
    Guid(Guid),
    Binary(Vec<u8>),
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        macro_rules! item {
            ($kind:expr, $raw:expr) => {{
                map.serialize_entry("type", $kind)?;
                map.serialize_entry("raw", $raw)?;
            }};
        }
        match self {
            Self::Flag(v) => item!("flag", v),
            Self::Integer(v) => item!("integer", v),
            Self::Text(v) => item!("text", v),
            Self::Date(v) => item!("date", v),
            Self::Guid(v) => item!("guid", v),
            Self::Binary(v) => item!("binary", v),
            Self::Number(v) => finite_value(&mut map, "number", *v)?,
            Self::Duration(v) => {
                item!("duration", &v.raw);
                map.serialize_entry("unit", &v.unit)?;
                map.serialize_entry("minutes", &v.as_minutes())?;
                map.serialize_entry("estimated", &v.estimated)?;
            }
            Self::Work(v) => {
                finite_value(&mut map, "work", v.raw)?;
                if v.raw.is_finite() {
                    map.serialize_entry("hours", &v.as_hours())?;
                }
            }
            Self::Cost(v) => {
                finite_value(&mut map, "cost", v.raw)?;
                if v.raw.is_finite() {
                    map.serialize_entry("amount", &v.as_major_units())?;
                }
            }
            Self::Units(v) => {
                finite_value(&mut map, "units", v.raw)?;
                if v.raw.is_finite() {
                    map.serialize_entry("percent", &v.as_percent())?;
                }
            }
            Self::Rate(v) => {
                finite_value(&mut map, "rate", v.raw)?;
                map.serialize_entry("unit", &v.unit)?;
            }
        }
        map.end()
    }
}

fn finite_value<M: SerializeMap>(map: &mut M, kind: &str, value: f64) -> Result<(), M::Error> {
    map.serialize_entry("type", kind)?;
    if value.is_finite() {
        map.serialize_entry("raw", &value)
    } else {
        map.serialize_entry("raw_bits", &format!("0x{:016X}", value.to_bits()))
    }
}

fn serialize_float<S: Serializer>(
    serializer: S,
    raw: f64,
    derived: Option<(&str, f64)>,
) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(None)?;
    if raw.is_finite() {
        map.serialize_entry("raw", &raw)?;
        if let Some((name, value)) = derived {
            map.serialize_entry(name, &value)?;
        }
    } else {
        map.serialize_entry("raw_bits", &format!("0x{:016X}", raw.to_bits()))?;
    }
    map.end()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Extended(Vec<(FieldKey, Value)>);
impl Extended {
    pub fn get(&self, key: &FieldKey) -> Option<&Value> {
        self.0
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, value)| value)
    }
    pub fn iter(&self) -> impl Iterator<Item = (&FieldKey, &Value)> {
        self.0.iter().map(|(key, value)| (key, value))
    }
    pub fn slot(&self, slot: CustomSlot) -> Option<&Value> {
        self.get(&FieldKey::Shared(slot))
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn remove(&mut self, key: &FieldKey) {
        self.0.retain(|(candidate, _)| candidate != key);
    }
    pub(crate) fn insert(&mut self, key: FieldKey, value: Value) {
        if let Some((_, current)) = self.0.iter_mut().find(|(candidate, _)| *candidate == key) {
            *current = value;
        } else {
            self.0.push((key, value));
        }
    }
}
impl Serialize for Extended {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(&key.to_string(), value)?;
        }
        map.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FieldKey {
    Shared(CustomSlot),
    Native {
        format: FormatId,
        id: u32,
    },
    /// A source element with no base property, keyed by its element name
    /// (MSPDI). Serialized as `"<format>:<name>"`.
    Element {
        format: FormatId,
        name: String,
    },
}
impl Serialize for FieldKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
impl fmt::Display for FieldKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Shared(slot) => write!(f, "{}{}", slot.kind, slot.index),
            Self::Native { format, id } => write!(f, "{}:0x{id:08X}", format_prefix(*format)),
            Self::Element { format, name } => write!(f, "{}:{name}", format_prefix(*format)),
        }
    }
}

/// The format spelling used in serialized keys; it matches `FormatId`'s
/// serde name.
fn format_prefix(format: FormatId) -> &'static str {
    match format {
        FormatId::Mpp14 => "mpp14",
        FormatId::Mspdi => "mspdi",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub struct CustomSlot {
    pub kind: CustomKind,
    pub index: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CustomKind {
    Text,
    Number,
    Cost,
    Duration,
    Start,
    Finish,
    Date,
    Flag,
    OutlineCode,
}
impl fmt::Display for CustomKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Cost => "cost",
            Self::Duration => "duration",
            Self::Start => "start",
            Self::Finish => "finish",
            Self::Date => "date",
            Self::Flag => "flag",
            Self::OutlineCode => "outline_code",
        };
        f.write_str(name)
    }
}

#[cfg(test)]
mod serialization_tests {
    use super::*;

    #[test]
    fn custom_slot_display_uses_snake_case() {
        let key = FieldKey::Shared(CustomSlot {
            kind: CustomKind::OutlineCode,
            index: 3,
        });
        assert_eq!(key.to_string(), "outline_code3");
    }

    #[test]
    fn native_and_element_keys_carry_their_format() {
        let native = FieldKey::Native {
            format: FormatId::Mpp14,
            id: 0x0B40_00A4,
        };
        assert_eq!(native.to_string(), "mpp14:0x0B4000A4");
        let native = FieldKey::Native {
            format: FormatId::Mspdi,
            id: 0x0B40_0033,
        };
        assert_eq!(native.to_string(), "mspdi:0x0B400033");
        let element = FieldKey::Element {
            format: FormatId::Mspdi,
            name: "FreeSlack".into(),
        };
        assert_eq!(element.to_string(), "mspdi:FreeSlack");
        assert_eq!(
            serde_json::to_string(&element).unwrap(),
            "\"mspdi:FreeSlack\""
        );
    }

    #[test]
    fn elapsed_year_is_twelve_fixed_thirty_day_months() {
        let duration = Duration {
            raw: 5_184_000,
            unit: Unit {
                base: BaseUnit::Years,
                elapsed: true,
            },
            estimated: false,
        };
        let conversion = TimeConversion {
            minutes_per_day: 480.0,
            minutes_per_week: 2_400.0,
            days_per_month: 20.0,
        };
        assert_eq!(duration.in_unit(duration.unit, &conversion), 1.0);
    }

    #[test]
    fn work_raw_is_thousandths_of_a_minute() {
        let work = Work { raw: 2_400_000.0 };
        assert_eq!(work.as_minutes(), 2_400.0);
        assert_eq!(work.as_hours(), 40.0);
    }
}
