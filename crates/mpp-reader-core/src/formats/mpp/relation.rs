//! Task relations, `mpp-14.md` §10.
//!
//! Relations have no field map: `TBkndCons` stores fixed 20-byte records
//! addressed by 10-byte metadata rows, and only the lag placement is
//! version-dependent.

use super::container::Container;
use super::scalars;
use super::table::{fixed_record, FixedMeta};
use crate::diagnostic::Diagnostics;
use crate::domain::{Extended, Relation, RelationId, RelationKind, Task, TaskId};
use crate::{Diagnostic, DiagnosticCode, EntityRef, Producer, ReadError, Severity};
use std::collections::HashMap;

const STORAGE: &str = "   114/TBkndCons";
const META_ROW_WIDTH: usize = 10;
const RECORD_WIDTH: usize = 20;

pub(crate) fn read_relations(
    container: &mut impl Container,
    tasks: &[Task],
    producer: &Producer,
    xor_mask: u8,
    diagnostics: &mut Diagnostics,
) -> Result<Vec<Relation>, ReadError> {
    let stream = |name: &str| format!("{STORAGE}/{name}");
    // The storage is optional: a file with no dependencies simply omits it.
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
                format!("relation metadata could not be read: {message}"),
            );
            return Ok(Vec::new());
        }
    };
    if usize::try_from(meta.declared_count).ok() != Some(meta.rows.len()) {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::CountMismatch,
            Some(stream("FixedMeta")),
            "declared relation count differs from the physical stream",
        );
    }

    let version = producer.version.unwrap_or(14);
    if version > 14 {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some(stream("FixedData")),
            "relation lag placement for this producer version has no fixture coverage",
        );
    }

    let ancestry = Ancestry::new(tasks);
    let mut order: Vec<i32> = Vec::new();
    let mut relations: HashMap<i32, Relation> = HashMap::new();
    for index in 0..meta.rows.len() {
        // A non-zero leading short marks a row Project no longer considers live.
        if meta.rows[index].first().is_some_and(|flags| *flags != 0) {
            continue;
        }
        let Some(record) = fixed_record(&data, &meta, index, RECORD_WIDTH) else {
            skipped(
                meta.offset(index),
                None,
                Severity::Error,
                "relation record offset is outside FixedData",
                diagnostics,
            );
            continue;
        };
        if record.len() < RECORD_WIDTH {
            skipped(
                meta.offset(index),
                scalars::i32(record),
                Severity::Error,
                "relation record is shorter than its fixed layout",
                diagnostics,
            );
            continue;
        }
        let id = scalars::i32(record).unwrap();
        let from = scalars::i32(&record[4..]).unwrap();
        let to = scalars::i32(&record[8..]).unwrap();
        let kind = kind(scalars::u16(&record[12..]).unwrap());
        let lag = if version == 14 {
            scalars::duration_value(
                i64::from(scalars::i32(&record[16..]).unwrap()),
                scalars::i16(&record[14..]).unwrap(),
            )
        } else {
            scalars::duration_value(
                i64::from(scalars::i32(&record[14..]).unwrap()),
                scalars::i16(&record[18..]).unwrap(),
            )
        };

        if let Some(reason) = ancestry.rejection(from, to) {
            skipped(
                meta.offset(index),
                Some(id),
                Severity::Warning,
                reason,
                diagnostics,
            );
            continue;
        }
        if matches!(kind, RelationKind::Unknown(_)) {
            diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: DiagnosticCode::UnknownValue,
                stream: Some(stream("FixedData")),
                offset: meta.offset(index).map(|offset| offset as u64),
                entity: Some(EntityRef::Relation(RelationId(id))),
                field: None,
                occurrences: 1,
                message: "unknown relation type retained as a raw code".into(),
            });
        }
        let relation = Relation {
            id: RelationId(id),
            from: TaskId(from),
            to: TaskId(to),
            kind,
            lag,
            extended: Extended::default(),
        };
        // Duplicate physical rows exist; the later row is the live one.
        if relations.insert(id, relation).is_none() {
            order.push(id);
        }
    }

    Ok(order
        .into_iter()
        .filter_map(|id| relations.remove(&id))
        .collect())
}

/// Resolved task parentage, used to reject the structurally invalid links
/// `mpp-14.md` §10 lists.
struct Ancestry(HashMap<i32, Option<i32>>);

impl Ancestry {
    fn new(tasks: &[Task]) -> Self {
        Self(
            tasks
                .iter()
                .map(|task| (task.id.0, task.parent.map(|parent| parent.0)))
                .collect(),
        )
    }

    fn rejection(&self, from: i32, to: i32) -> Option<&'static str> {
        if from == 0 || to == 0 {
            return Some("relation refers to task unique ID zero");
        }
        if from == to {
            return Some("relation links a task to itself");
        }
        if !self.0.contains_key(&from) || !self.0.contains_key(&to) {
            return Some("relation refers to a task the file does not contain");
        }
        if self.is_ancestor(to, from) || self.is_ancestor(from, to) {
            return Some("relation links a task to one of its own ancestors");
        }
        None
    }

    fn is_ancestor(&self, candidate: i32, descendant: i32) -> bool {
        let mut current = descendant;
        // The task reader already breaks self-parentage; the depth cap covers a
        // longer cycle in a damaged file.
        for _ in 0..self.0.len() {
            match self.0.get(&current).copied().flatten() {
                Some(parent) if parent == candidate => return true,
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }
}

fn kind(raw: u16) -> RelationKind {
    match raw {
        0 => RelationKind::FinishToFinish,
        1 => RelationKind::FinishToStart,
        2 => RelationKind::StartToFinish,
        3 => RelationKind::StartToStart,
        value => RelationKind::Unknown(i64::from(value)),
    }
}

fn skipped(
    offset: Option<usize>,
    id: Option<i32>,
    severity: Severity,
    message: &str,
    diagnostics: &mut Diagnostics,
) {
    diagnostics.push(Diagnostic {
        severity,
        code: DiagnosticCode::RecordSkipped,
        stream: Some(format!("{STORAGE}/FixedData")),
        offset: offset.map(|value| value as u64),
        entity: id.map(|id| EntityRef::Relation(RelationId(id))),
        field: None,
        occurrences: 1,
        message: message.to_owned(),
    });
}

fn malformed(stream: &str, message: String) -> ReadError {
    ReadError::Malformed {
        stream: Some(stream.into()),
        offset: None,
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{BaseUnit, Task};

    fn task(id: i32, parent: Option<i32>) -> Task {
        let mut task = Task::new(id);
        task.parent = parent.map(TaskId);
        task
    }

    #[test]
    fn ancestor_links_are_rejected_in_both_directions() {
        let tasks = [
            task(1, None),
            task(2, Some(1)),
            task(3, Some(2)),
            task(4, None),
        ];
        let ancestry = Ancestry::new(&tasks);
        assert!(ancestry.rejection(3, 1).is_some());
        assert!(ancestry.rejection(1, 3).is_some());
        assert!(ancestry.rejection(3, 4).is_none());
        assert!(ancestry.rejection(4, 9).is_some());
        assert!(ancestry.rejection(0, 4).is_some());
        assert!(ancestry.rejection(4, 4).is_some());
    }

    #[test]
    fn parent_cycles_terminate() {
        let tasks = [task(1, Some(2)), task(2, Some(1))];
        let ancestry = Ancestry::new(&tasks);
        assert!(ancestry.rejection(1, 2).is_some());
    }

    #[test]
    fn negative_lag_keeps_its_sign_and_unit() {
        let lag = scalars::duration_value(-4_800, 7);
        assert_eq!(lag.raw, -4_800);
        assert_eq!(lag.unit.base, BaseUnit::Days);
        assert_eq!(lag.as_minutes(), -480.0);
    }
}
