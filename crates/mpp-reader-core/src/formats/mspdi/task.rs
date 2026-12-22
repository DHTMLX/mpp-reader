//! Tasks: `Tasks/Task`, in document order.
//!
//! MSPDI stores no parent UID, so `parent` is derived from document order and
//! `OutlineLevel`: a task's parent is the nearest earlier task with a lower
//! level. Task UID 0 (the project summary, level 0) is kept and is never a
//! parent; a task without `OutlineLevel` is never a parent either.

use super::element::{children, Fields};
use super::extended::CustomFields;
use super::resource::notes;
use super::{project, scalars, uid, Ctx};
use crate::domain::{
    Accrual, Calendar, CalendarId, Constraint, ConstraintKind, Percentage, Priority, Scheduling,
    Task, TaskId, TaskType,
};
use crate::formats::mpp::entity::Entity;
use crate::formats::mpp::scalars as mpp;
use crate::{DiagnosticCode, EntityRef, Severity};
use roxmltree::Node;
use std::collections::HashSet;

const PATH: &str = "Project/Tasks/Task";

/// Every `PredecessorLink` element in document order, with the successor it
/// belongs to; `None` when that task was dropped, so relation numbering does
/// not depend on which tasks were kept.
pub(super) type Links<'a, 'input> = Vec<(Option<TaskId>, Node<'a, 'input>)>;

pub(super) fn read<'a, 'input>(
    containers: Vec<Node<'a, 'input>>,
    calendars: &[Calendar],
    custom: &CustomFields,
    ctx: &mut Ctx<'_>,
) -> (Vec<Task>, Links<'a, 'input>) {
    let mut tasks: Vec<Task> = Vec::new();
    let mut nodes = Vec::new();
    let mut links = Vec::new();
    let mut seen = HashSet::new();
    let calendars: HashSet<CalendarId> = calendars.iter().map(|calendar| calendar.id).collect();
    for node in containers
        .iter()
        .flat_map(|container| children(*container, "Task"))
    {
        let Some(id) = uid(node, PATH, "task", ctx) else {
            links.extend(dropped_links(node));
            continue;
        };
        let entity = EntityRef::Task(TaskId(id));
        if !seen.insert(id) {
            ctx.duplicate(node, PATH, entity, "task");
            links.extend(dropped_links(node));
            continue;
        }
        let mut fields = Fields::collect(node, PATH.into(), Some(entity.clone()), ctx);
        let mut task = decode(id, &mut fields, &calendars, ctx);
        links.extend(
            fields
                .nested("PredecessorLink")
                .into_iter()
                .map(|link| (Some(task.id), link)),
        );
        let values = fields.nested("ExtendedAttribute");
        task.extended = fields.finish(ctx);
        custom.values(values, Entity::Task, PATH, &entity, &mut task.extended, ctx);
        tasks.push(task);
        nodes.push(node);
    }
    derive_parents(&mut tasks, &nodes, ctx);
    (tasks, links)
}

/// The links of a dropped task, counted for numbering only. Like
/// [`Fields::nested`], only a `PredecessorLink` with child elements counts.
fn dropped_links<'a, 'input>(
    node: Node<'a, 'input>,
) -> impl Iterator<Item = (Option<TaskId>, Node<'a, 'input>)> {
    children(node, "PredecessorLink")
        .filter(|link| link.children().any(|child| child.is_element()))
        .map(|link| (None, link))
}

fn decode(
    id: i32,
    fields: &mut Fields<'_, '_>,
    calendars: &HashSet<CalendarId>,
    ctx: &mut Ctx<'_>,
) -> Task {
    fields.text("UID");
    let mut task = Task::new(id);
    task.display_id = fields.id("ID", ctx);
    task.name = fields.string("Name");
    task.wbs = fields.string("WBS");
    task.guid = fields.parse("GUID", ctx, scalars::guid);
    task.outline_level = fields.parse("OutlineLevel", ctx, |text| {
        scalars::integer(text).and_then(|value| u16::try_from(value).ok())
    });
    task.scheduling = fields.boolean("Manual", ctx).map(|manual| {
        if manual {
            Scheduling::Manual
        } else {
            Scheduling::Auto
        }
    });
    task.start = fields.date("Start", ctx);
    task.finish = fields.date("Finish", ctx);
    task.duration = fields.duration("Duration", "DurationFormat", scalars::DAYS, ctx);
    task.actual_start = fields.date("ActualStart", ctx);
    task.actual_finish = fields.date("ActualFinish", ctx);
    task.constraint = fields.integer("ConstraintType", ctx).map(|raw| Constraint {
        kind: constraint_kind(raw),
        date: None,
    });
    if let Some(constraint) = &mut task.constraint {
        constraint.date = fields.date("ConstraintDate", ctx);
        if matches!(constraint.kind, ConstraintKind::Unknown(_)) {
            fields.unknown(
                "ConstraintType",
                ctx,
                "unknown constraint type retained as a raw code",
            );
        }
    }
    task.deadline = fields.date("Deadline", ctx);
    task.work = fields.parse("Work", ctx, scalars::work);
    task.cost = fields.parse("Cost", ctx, scalars::cost);
    task.fixed_cost = fields.parse("FixedCost", ctx, scalars::cost);
    task.fixed_cost_accrual = fields.integer("FixedCostAccrual", ctx).map(mpp::accrual);
    if matches!(task.fixed_cost_accrual, Some(Accrual::Unknown(_))) {
        fields.unknown(
            "FixedCostAccrual",
            ctx,
            "unknown accrual retained as a raw code",
        );
    }
    task.percent_complete = percentage(fields, "PercentComplete", ctx);
    task.percent_work_complete = percentage(fields, "PercentWorkComplete", ctx);
    task.task_type = fields.integer("Type", ctx).map(project::task_type);
    if matches!(task.task_type, Some(TaskType::Unknown(_))) {
        fields.unknown("Type", ctx, "unknown task type retained as a raw code");
    }
    task.effort_driven = fields.boolean("EffortDriven", ctx);
    task.leveling_delay = fields.tenths(
        "LevelingDelay",
        Some("LevelingDelayFormat"),
        scalars::DAYS,
        ctx,
    );
    task.priority = fields.id("Priority", ctx).map(|raw| Priority { raw });
    task.calendar = fields
        .id("CalendarUID", ctx)
        .filter(|uid| *uid != -1)
        .map(CalendarId);
    if let Some(calendar) = task.calendar {
        if !calendars.contains(&calendar) {
            fields.unknown(
                "CalendarUID",
                ctx,
                "task CalendarUID names no calendar; the task calendar is left absent",
            );
            fields.keep("CalendarUID");
            task.calendar = None;
        }
    }
    task.milestone = fields.boolean("Milestone", ctx);
    // `summary` is derived from the outline.
    fields.text("Summary");
    task.active = fields.boolean("Active", ctx);
    task.notes = fields.text("Notes").as_deref().map(notes);
    task
}

fn percentage(fields: &mut Fields<'_, '_>, name: &str, ctx: &mut Ctx<'_>) -> Option<Percentage> {
    let value = fields.id(name, ctx).map(|raw| Percentage { raw })?;
    if !value.is_in_range() {
        fields.unknown(name, ctx, "out-of-range percentage retained");
    }
    Some(value)
}

fn constraint_kind(raw: i64) -> ConstraintKind {
    match raw {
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
        raw => ConstraintKind::Unknown(raw),
    }
}

/// Derives `parent` from document order and `OutlineLevel`, then sets
/// `summary` on every derived parent. A level that skips a level attaches to
/// the nearest shallower task and is reported as `UnknownValue`.
fn derive_parents(tasks: &mut [Task], nodes: &[Node<'_, '_>], ctx: &mut Ctx<'_>) {
    let mut stack: Vec<(u16, TaskId)> = Vec::new();
    for (task, node) in tasks.iter_mut().zip(nodes) {
        let Some(level) = task.outline_level else {
            continue;
        };
        while stack.last().is_some_and(|(open, _)| *open >= level) {
            stack.pop();
        }
        if task.id == TaskId(0) || level == 0 {
            stack.clear();
            continue;
        }
        if let Some(&(open, parent)) = stack.last() {
            task.parent = Some(parent);
            if open + 1 < level {
                gap(*node, task.id, ctx);
            }
        } else if level > 1 {
            gap(*node, task.id, ctx);
        }
        stack.push((level, task.id));
    }
    let parents: HashSet<TaskId> = tasks.iter().filter_map(|task| task.parent).collect();
    for task in tasks {
        if parents.contains(&task.id) {
            task.summary = Some(true);
        }
    }
}

fn gap(node: Node<'_, '_>, id: TaskId, ctx: &mut Ctx<'_>) {
    ctx.report(
        Severity::Warning,
        DiagnosticCode::UnknownValue,
        node,
        PATH,
        Some(EntityRef::Task(id)),
        Some(super::element::element_key("OutlineLevel")),
        "outline level skips a level; the task is attached to the nearest shallower task",
    );
}
