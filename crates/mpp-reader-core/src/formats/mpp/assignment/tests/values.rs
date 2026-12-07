//! Typed values: non-finite numbers and variable payloads no descriptor
//! addresses.

use super::*;

/// The fallback (Appendix D.3) primary offsets of the binary64 fields.
const NUMERIC: [(&str, usize); 7] = [
    ("ASSIGNMENT_UNITS", 46),
    ("WORK", 54),
    ("ACTUAL_WORK", 62),
    ("REMAINING_WORK", 78),
    ("COST", 86),
    ("ACTUAL_COST", 94),
    ("REMAINING_COST", 102),
];
/// The fallback VarMeta key of `OVERTIME_WORK`.
const OVERTIME_WORK_KEY: u16 = 9;

fn unknown_values(diagnostics: &[Diagnostic]) -> Vec<Option<FieldKey>> {
    diagnostics
        .iter()
        .filter(|item| item.code == DiagnosticCode::UnknownValue)
        .map(|item| item.field.clone())
        .collect()
}

fn native(name: &str) -> Option<FieldKey> {
    FieldMap::for_entity(&Props::default(), Entity::Assignment)
        .get(name)
        .map(|field| field.key())
}

#[test]
fn every_non_finite_typed_number_is_retained_and_reported() {
    // A zero-filled record already reports its leveling-delay unit.
    let (_, diagnostics) = run(&mut container(&[row(1, 1, 1)], true));
    let baseline = unknown_values(&diagnostics);
    let check = |name: &str, diagnostics: &[Diagnostic]| {
        let reported = unknown_values(diagnostics);
        assert_eq!(reported.len(), baseline.len() + 1, "{name}");
        assert!(reported.contains(&native(name)), "{name}");
    };
    for (name, offset) in NUMERIC {
        let mut streams = container(&[row(1, 1, 1)], true);
        let primary = streams.0.get_mut(&path("FixedData")).unwrap();
        primary[offset..offset + 8].copy_from_slice(&f64::NAN.to_le_bytes());
        let (assignments, diagnostics) = run(&mut streams);
        assert_eq!(ids(&assignments), vec![1], "{name}");
        check(name, &diagnostics);
    }
    let mut streams = container(&[row(1, 1, 1)], true);
    add_variable(
        &mut streams,
        1,
        OVERTIME_WORK_KEY,
        &f64::INFINITY.to_le_bytes(),
    );
    let (assignments, diagnostics) = run(&mut streams);
    assert_eq!(assignments[0].overtime_work.unwrap().raw, f64::INFINITY);
    check("OVERTIME_WORK", &diagnostics);
}

#[test]
fn a_variable_payload_no_descriptor_addresses_is_reported() {
    let rows = with_slots(vec![row(1, 1, 1), row(2, 2, 2)]);
    let mut streams = container(&rows, true);
    // Appendix C's runtime key of Cost1 on both, an unknown key on one; the
    // fallback map keeps Cost1 at its own key 119.
    add_variable(&mut streams, 1, 16_414, &[0; 8]);
    add_variable(&mut streams, 2, 16_414, &[0; 8]);
    add_variable(&mut streams, 2, 60_000, &[0; 4]);
    let (assignments, diagnostics) = run(&mut streams);
    assert_eq!(ids(&assignments), vec![1, 2]);
    let reported: Vec<_> = diagnostics
        .iter()
        .filter(|item| item.code == DiagnosticCode::OpaqueContent)
        .map(|item| (item.message.as_str(), item.occurrences))
        .collect();
    assert_eq!(reported.len(), 2, "{reported:?}");
    assert!(reported[0]
        .0
        .contains("key 16414 (Appendix C runtime key of Cost1)"));
    assert_eq!(reported[0].1, 2);
    assert!(reported[1].0.contains("key 60000 has no"));
    assert_eq!(reported[1].1, 1);

    // Addressed keys alone report nothing.
    let (_, diagnostics) = run(&mut container(&rows, true));
    assert!(diagnostics
        .iter()
        .all(|item| item.code != DiagnosticCode::OpaqueContent));
}
