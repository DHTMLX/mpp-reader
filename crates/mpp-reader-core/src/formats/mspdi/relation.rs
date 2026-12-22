//! Relations: each task's `PredecessorLink` elements, flattened.
//!
//! MSPDI links have no UID, so relation IDs are synthesized: every
//! `PredecessorLink` is numbered from 1 in document order, including the
//! links of a task dropped for a missing or repeated UID, and a skipped link
//! leaves a gap. A relation's ID therefore does not depend on which records
//! were dropped. Links are checked by the same rules as in
//! the MPP reader. `CrossProject` does not decide anything: Project 2016
//! writes `CrossProject` 1 on local links, and a real cross-project link
//! names a predecessor UID that is not in the file, so it is skipped as an
//! absent task.

use super::element::Fields;
use super::task::Links;
use super::{scalars, Ctx};
use crate::domain::{Relation, RelationId, RelationKind, Task, TaskId};
use crate::formats::mpp::relation::{kind, Ancestry};
use crate::EntityRef;

const PATH: &str = "Project/Tasks/Task/PredecessorLink";

pub(super) fn read(links: &Links<'_, '_>, tasks: &[Task], ctx: &mut Ctx<'_>) -> Vec<Relation> {
    let ancestry = Ancestry::new(tasks);
    let mut relations = Vec::new();
    for (index, (to, node)) in links.iter().enumerate() {
        let id = RelationId(i32::try_from(index + 1).unwrap_or(i32::MAX));
        // The task was dropped and reported; its links only hold their numbers.
        let &Some(to) = to else {
            continue;
        };
        let entity = EntityRef::Relation(id);
        let mut fields = Fields::collect(*node, PATH.into(), Some(entity.clone()), ctx);
        let Some(from) = fields.id("PredecessorUID", ctx) else {
            ctx.skipped(
                *node,
                PATH,
                Some(entity),
                "link has no readable PredecessorUID",
            );
            continue;
        };
        let Some(raw_kind) = fields.integer("Type", ctx) else {
            ctx.skipped(*node, PATH, Some(entity), "link has no readable Type");
            continue;
        };
        let lag = fields
            .tenths("LinkLag", Some("LagFormat"), scalars::DAYS, ctx)
            .unwrap_or_else(|| crate::formats::mpp::scalars::duration_value(0, scalars::DAYS));
        if let Some(reason) = ancestry.rejection(from, to.0) {
            ctx.skipped(*node, PATH, Some(entity), reason);
            continue;
        }
        let kind = match u16::try_from(raw_kind) {
            Ok(raw) => kind(raw),
            Err(_) => RelationKind::Unknown(raw_kind),
        };
        if matches!(kind, RelationKind::Unknown(_)) {
            fields.unknown("Type", ctx, "unknown relation type retained as a raw code");
        }
        relations.push(Relation {
            id,
            from: TaskId(from),
            to,
            kind,
            lag,
            extended: fields.finish(ctx),
        });
    }
    relations
}
