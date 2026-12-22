//! Assignments: `Assignments/Assignment`.
//!
//! These rules apply in order: the null resource
//! (`-65535`, a task without resources) is dropped silently; a repeated UID
//! keeps the first (`DuplicateKey`); a task or resource that was not
//! decoded, or a task/resource pair of an earlier assignment, is skipped with
//! a `Warning` `RecordSkipped`.

use super::element::{child_text, children, Fields};
use super::extended::CustomFields;
use super::resource::notes;
use super::{scalars, uid, Ctx};
use crate::domain::{
    Assignment, AssignmentId, CostRateTableId, Resource, ResourceId, Task, TaskId, Unit,
};
use crate::formats::mpp::entity::Entity;
use crate::formats::mpp::scalars::{self as mpp, RateScale};
use crate::EntityRef;
use roxmltree::Node;
use std::collections::HashSet;

const PATH: &str = "Project/Assignments/Assignment";
const NULL_RESOURCE: i32 = -65_535;

pub(super) fn read(
    containers: Vec<Node<'_, '_>>,
    tasks: &[Task],
    resources: &[Resource],
    custom: &CustomFields,
    ctx: &mut Ctx<'_>,
) -> Vec<Assignment> {
    let task_ids: HashSet<TaskId> = tasks.iter().map(|task| task.id).collect();
    let resource_ids: HashSet<ResourceId> = resources.iter().map(|resource| resource.id).collect();
    let mut seen = HashSet::new();
    let mut pairs = HashSet::new();
    let mut assignments = Vec::new();
    for node in containers
        .iter()
        .flat_map(|container| children(*container, "Assignment"))
    {
        let Some(id) = uid(node, PATH, "assignment", ctx) else {
            continue;
        };
        let entity = EntityRef::Assignment(AssignmentId(id));
        let reference = |name| {
            child_text(node, name)
                .as_deref()
                .and_then(scalars::integer)
                .and_then(|value| i32::try_from(value).ok())
        };
        let (Some(task), Some(resource)) = (reference("TaskUID"), reference("ResourceUID")) else {
            ctx.skipped(
                node,
                PATH,
                Some(entity),
                "assignment has no readable TaskUID or ResourceUID",
            );
            continue;
        };
        if resource == NULL_RESOURCE {
            continue;
        }
        if !seen.insert(id) {
            ctx.duplicate(node, PATH, entity, "assignment");
            continue;
        }
        let (task, resource) = (TaskId(task), ResourceId(resource));
        let rejection = if !task_ids.contains(&task) {
            Some("assignment refers to a task the file does not contain")
        } else if !resource_ids.contains(&resource) {
            Some("assignment refers to a resource the file does not contain")
        } else if !pairs.insert((task, resource)) {
            Some("assignment repeats the task and resource of an earlier assignment")
        } else {
            None
        };
        if let Some(message) = rejection {
            ctx.skipped(node, PATH, Some(entity), message);
            continue;
        }
        let mut fields = Fields::collect(node, PATH.into(), Some(entity.clone()), ctx);
        let mut assignment = decode(id, task, resource, &mut fields, ctx);
        let values = fields.nested("ExtendedAttribute");
        assignment.extended = fields.finish(ctx);
        custom.values(
            values,
            Entity::Assignment,
            PATH,
            &entity,
            &mut assignment.extended,
            ctx,
        );
        assignments.push(assignment);
    }
    assignments
}

fn decode(
    id: i32,
    task: TaskId,
    resource: ResourceId,
    fields: &mut Fields<'_, '_>,
    ctx: &mut Ctx<'_>,
) -> Assignment {
    for name in ["UID", "TaskUID", "ResourceUID"] {
        fields.text(name);
    }
    let mut assignment = Assignment::new(id, task, resource);
    assignment.guid = fields.parse("GUID", ctx, scalars::guid);
    assignment.units = fields.parse("Units", ctx, scalars::units);
    assignment.start = fields.date("Start", ctx);
    assignment.finish = fields.date("Finish", ctx);
    assignment.work = fields.parse("Work", ctx, scalars::work);
    assignment.actual_work = fields.parse("ActualWork", ctx, scalars::work);
    assignment.remaining_work = fields.parse("RemainingWork", ctx, scalars::work);
    assignment.overtime_work = fields.parse("OvertimeWork", ctx, scalars::work);
    assignment.cost = fields.parse("Cost", ctx, scalars::cost);
    assignment.actual_cost = fields.parse("ActualCost", ctx, scalars::cost);
    assignment.remaining_cost = fields.parse("RemainingCost", ctx, scalars::cost);
    assignment.leveling_delay = fields.tenths(
        "LevelingDelay",
        Some("LevelingDelayFormat"),
        scalars::DAYS,
        ctx,
    );
    // `Delay` has no format element; its unit is days, the unit MPP gives an
    // assignment delay too.
    assignment.delay = fields.tenths("Delay", None, scalars::DAYS, ctx);
    assignment.rate_table = fields.integer("CostRateTable", ctx).map(mpp::rate_table_id);
    if matches!(assignment.rate_table, Some(CostRateTableId::Unknown(_))) {
        fields.unknown(
            "CostRateTable",
            ctx,
            "unknown cost rate table retained as a raw code",
        );
    }
    assignment.rate_scale = rate_scale(fields, ctx);
    assignment.notes = fields.text("Notes").as_deref().map(notes);
    assignment
}

/// `HasFixedRateUnits` 1 is a fixed quantity, which Project writes with
/// `RateScale` 0. When the two contradict each other the scale decides, as when
/// Project reads such a file. A code with no meaning gives no scale and stays in
/// `extended`.
fn rate_scale(fields: &mut Fields<'_, '_>, ctx: &mut Ctx<'_>) -> Option<Unit> {
    let fixed = fields.boolean("HasFixedRateUnits", ctx) == Some(true);
    match fields.integer("RateScale", ctx).map(mpp::rate_scale)? {
        RateScale::Fixed => None,
        RateScale::Per(unit) => {
            if fixed {
                fields.unknown(
                    "HasFixedRateUnits",
                    ctx,
                    "fixed quantity contradicts the rate scale; the scale is used",
                );
            }
            Some(unit)
        }
        RateScale::Unknown => {
            fields.unknown(
                "RateScale",
                ctx,
                "unknown rate scale; the scale is left absent",
            );
            fields.keep("RateScale");
            None
        }
    }
}
