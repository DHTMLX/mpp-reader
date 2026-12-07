//! The row rules of the Contract and how rows pair with their records.

use super::*;

#[test]
fn rows_without_a_live_flag_or_variable_data_are_skipped_silently() {
    let mut rows = with_slots(vec![row(1, 1, 1), row(2, 1, 2), row(3, 2, 1)]);
    rows[1].flags = 0x01;
    rows[2].owned = false;
    let (assignments, skips) = decode(&rows, true);
    assert_eq!(ids(&assignments), vec![1]);
    assert!(skips.is_empty());
    let assignment = &assignments[0];
    assert_eq!(assignment.task, TaskId(1));
    assert_eq!(assignment.resource, ResourceId(1));
    assert_eq!(assignment.notes.as_ref().unwrap().raw, vec![1]);
}

#[test]
fn the_null_resource_and_repeated_unique_ids_are_skipped_silently() {
    let rows = with_slots(vec![
        row(1, 1, 1),
        row(2, 2, NULL_RESOURCE),
        // Stale rows: a repeat of row 1, and a null-resource row repeating it.
        row(1, 1, 1),
        row(1, 3, NULL_RESOURCE),
    ]);
    let (assignments, skips) = decode(&rows, true);
    assert_eq!(ids(&assignments), vec![1]);
    assert!(skips.is_empty());
}

#[test]
fn unresolvable_and_duplicate_pairs_are_skipped_with_a_warning() {
    let rows = with_slots(vec![
        row(1, 1, 1),
        row(2, 9, 1),
        row(3, 1, 9),
        row(4, 1, 1),
        row(5, 2, 1),
    ]);
    let (assignments, skips) = decode(&rows, true);
    assert_eq!(ids(&assignments), vec![1, 5]);
    let skipped: Vec<_> = skips
        .iter()
        .map(|item| (item.severity, item.entity.clone()))
        .collect();
    assert_eq!(
        skipped,
        [2, 3, 4]
            .map(|id| (
                Severity::Warning,
                Some(EntityRef::Assignment(AssignmentId(id)))
            ))
            .to_vec()
    );
    assert!(skips[0].message.contains("task"));
    assert!(skips[1].message.contains("resource"));
    assert!(skips[2].message.contains("earlier assignment"));
}

#[test]
fn a_repeated_unique_id_is_resolved_before_the_pair_rule() {
    // A stale row with the same unique ID and pair is not a second
    // assignment of that pair.
    let rows = with_slots(vec![row(1, 1, 1), row(2, 9, 1), row(2, 9, 1), row(1, 1, 1)]);
    let (assignments, skips) = decode(&rows, true);
    assert_eq!(ids(&assignments), vec![1]);
    assert_eq!(skips.len(), 1);
}

#[test]
fn out_of_order_rows_pair_with_their_own_secondary_record() {
    let mut rows = vec![row(3, 3, 3), row(1, 1, 1), row(2, 2, 2)];
    for (row, slot) in rows.iter_mut().zip([2, 0, 1]) {
        row.slot = slot;
    }
    let (assignments, skips) = decode(&rows, true);
    assert!(skips.is_empty());
    // Metadata row order, not physical record order.
    assert_eq!(ids(&assignments), vec![3, 1, 2]);
    for assignment in &assignments {
        assert_eq!(assignment.task, TaskId(assignment.id.0));
        assert_eq!(
            assignment.guid.map(|guid| guid.0),
            Some([assignment.id.0 as u8; 16])
        );
    }
}

#[test]
fn absent_secondary_streams_keep_every_assignment_without_a_guid() {
    let rows = with_slots(vec![row(1, 1, 1), row(2, 2, 2)]);
    let (assignments, skips) = decode(&rows, false);
    assert_eq!(ids(&assignments), vec![1, 2]);
    assert!(skips.is_empty());
    assert!(assignments.iter().all(|item| item.guid.is_none()));
}
