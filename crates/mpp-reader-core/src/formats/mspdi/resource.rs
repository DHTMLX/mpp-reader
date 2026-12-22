//! Resources: `Resources/Resource`.

use super::element::{children, Fields};
use super::extended::CustomFields;
use super::{rate_table, scalars, uid, Ctx};
use crate::domain::{
    Accrual, BaseUnit, Calendar, CalendarId, Notes, Rate, RateUnit, Resource, ResourceId,
    ResourceKind,
};
use crate::formats::mpp::entity::Entity;
use crate::formats::mpp::scalars as mpp;
use crate::EntityRef;
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

const PATH: &str = "Project/Resources/Resource";
/// Rate format code 2, hours: the unit of a rate with no format element.
pub(super) const HOURS: i16 = 2;

/// Reads the resources and sets `Calendar::resource` on the derived calendar
/// each one names first. A base calendar a resource names directly stays a
/// base calendar: it belongs to no resource, and it can
/// still be the project calendar.
pub(super) fn read(
    containers: Vec<Node<'_, '_>>,
    calendars: &mut [Calendar],
    custom: &CustomFields,
    ctx: &mut Ctx<'_>,
) -> Vec<Resource> {
    let mut resources: Vec<Resource> = Vec::new();
    let mut seen = HashSet::new();
    let mut index: HashMap<CalendarId, usize> = HashMap::new();
    for (position, calendar) in calendars.iter().enumerate() {
        index.entry(calendar.id).or_insert(position);
    }
    for node in containers
        .iter()
        .flat_map(|container| children(*container, "Resource"))
    {
        let Some(id) = uid(node, PATH, "resource", ctx) else {
            continue;
        };
        let entity = EntityRef::Resource(ResourceId(id));
        let mut fields = Fields::collect(node, PATH.into(), Some(entity.clone()), ctx);
        let name = fields.string("Name");
        // Project's internal placeholder resource: unique ID zero, no name.
        if id == 0 && name.is_none() {
            continue;
        }
        if !seen.insert(id) {
            ctx.duplicate(node, PATH, entity, "resource");
            continue;
        }
        let mut resource = decode(id, name, &mut fields, &index, ctx);
        resource.rate_tables =
            rate_table::read(fields.nested("Rates"), &entity, resource.kind, ctx);
        let values = fields.nested("ExtendedAttribute");
        resource.extended = fields.finish(ctx);
        custom.values(
            values,
            Entity::Resource,
            PATH,
            &entity,
            &mut resource.extended,
            ctx,
        );
        if let Some(calendar) = resource
            .calendar
            .and_then(|id| index.get(&id))
            .map(|position| &mut calendars[*position])
            .filter(|calendar| calendar.base.is_some())
        {
            calendar.resource.get_or_insert(resource.id);
        }
        resources.push(resource);
    }
    resources
}

fn decode(
    id: i32,
    name: Option<String>,
    fields: &mut Fields<'_, '_>,
    calendars: &HashMap<CalendarId, usize>,
    ctx: &mut Ctx<'_>,
) -> Resource {
    fields.text("UID");
    let mut resource = Resource::new(id);
    resource.name = name;
    resource.display_id = fields.id("ID", ctx);
    resource.initials = fields.string("Initials");
    resource.group = fields.string("Group");
    resource.code = fields.string("Code");
    resource.email = fields.string("EmailAddress");
    resource.material_label = fields.string("MaterialLabel");
    resource.guid = fields.parse("GUID", ctx, scalars::guid);
    resource.kind = kind(fields, ctx);
    resource.calendar = fields
        .id("CalendarUID", ctx)
        .filter(|uid| *uid != -1)
        .map(CalendarId);
    if let Some(calendar) = resource.calendar {
        if !calendars.contains_key(&calendar) {
            fields.unknown(
                "CalendarUID",
                ctx,
                "resource CalendarUID names no calendar; the resource calendar is left absent",
            );
            fields.keep("CalendarUID");
            resource.calendar = None;
        }
    }
    resource.max_units = fields.parse("MaxUnits", ctx, scalars::units);
    resource.peak_units = fields.parse("PeakUnits", ctx, scalars::units);
    resource.standard_rate = rate(
        fields,
        "StandardRate",
        "StandardRateFormat",
        resource.kind,
        ctx,
    );
    resource.overtime_rate = rate(
        fields,
        "OvertimeRate",
        "OvertimeRateFormat",
        resource.kind,
        ctx,
    );
    resource.cost_per_use = fields.parse("CostPerUse", ctx, scalars::cost);
    resource.accrue_at = fields.integer("AccrueAt", ctx).map(mpp::accrual);
    if matches!(resource.accrue_at, Some(Accrual::Unknown(_))) {
        fields.unknown("AccrueAt", ctx, "unknown accrual retained as a raw code");
    }
    resource.available_from = fields.date("AvailableFrom", ctx);
    resource.available_to = fields.date("AvailableTo", ctx);
    resource.work = fields.parse("Work", ctx, scalars::work);
    resource.actual_work = fields.parse("ActualWork", ctx, scalars::work);
    resource.remaining_work = fields.parse("RemainingWork", ctx, scalars::work);
    resource.overtime_work = fields.parse("OvertimeWork", ctx, scalars::work);
    resource.cost = fields.parse("Cost", ctx, scalars::cost);
    resource.actual_cost = fields.parse("ActualCost", ctx, scalars::cost);
    resource.remaining_cost = fields.parse("RemainingCost", ctx, scalars::cost);
    resource.notes = fields.text("Notes").as_deref().map(notes);
    resource
}

/// `IsCostResource` 1 is a cost resource whatever `Type` says (Project
/// writes cost resources as `Type` 0); otherwise `Type` 0 is material, 1
/// work, 2 cost.
fn kind(fields: &mut Fields<'_, '_>, ctx: &mut Ctx<'_>) -> Option<ResourceKind> {
    let cost = fields.boolean("IsCostResource", ctx);
    let raw = fields.integer("Type", ctx);
    if cost == Some(true) {
        return Some(ResourceKind::Cost);
    }
    match raw? {
        0 => Some(ResourceKind::Material),
        1 => Some(ResourceKind::Work),
        2 => Some(ResourceKind::Cost),
        _ => {
            fields.unknown(
                "Type",
                ctx,
                "unknown resource type; the kind is left absent",
            );
            fields.keep("Type");
            None
        }
    }
}

/// A rate and its format code. An unknown unit, or a flat rate on a work
/// resource, is reported as `UnknownValue`, as for MPP.
fn rate(
    fields: &mut Fields<'_, '_>,
    name: &str,
    format: &str,
    kind: Option<ResourceKind>,
    ctx: &mut Ctx<'_>,
) -> Option<Rate> {
    let code = fields.code(format, ctx).unwrap_or(HOURS);
    let rate = fields.parse(name, ctx, |text| scalars::rate(text, code))?;
    if let Some(message) = rate_unit_issue(rate, kind) {
        fields.unknown(name, ctx, message);
    }
    Some(rate)
}

/// What is wrong with a rate's unit, if anything.
pub(super) fn rate_unit_issue(rate: Rate, kind: Option<ResourceKind>) -> Option<&'static str> {
    match rate.unit {
        RateUnit::Time(unit) if matches!(unit.base, BaseUnit::Unknown(_)) => {
            Some("unknown rate unit retained as a raw code")
        }
        RateUnit::Flat if kind == Some(ResourceKind::Work) => Some("flat rate on a work resource"),
        _ => None,
    }
}

/// Plain-text notes; `raw` holds the same text as UTF-8, the source
/// representation for this format.
pub(super) fn notes(text: &str) -> Notes {
    Notes {
        raw: text.as_bytes().to_vec(),
        text: Some(text.to_owned()),
    }
}
