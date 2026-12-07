use super::*;

/// One work-week record named "Ramp up", starting on stored day `from`.
fn work_week_record(from: u16) -> Vec<u8> {
    let mut record = day_record(0, &[(4_800, 4_800)]);
    record.resize(WEEK_WIDTH, 0);
    let name: Vec<u8> = "Ramp up"
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut trailer = vec![0; 16];
    trailer[0..2].copy_from_slice(&from.to_le_bytes());
    trailer[2..4].copy_from_slice(&15_605u16.to_le_bytes());
    trailer[12..16].copy_from_slice(&(name.len() as u32).to_le_bytes());
    record.extend(trailer);
    record.resize(record.len() + name.len().next_multiple_of(4), 0);
    let at = WEEK_WIDTH + 16;
    record[at..at + name.len()].copy_from_slice(&name);
    record
}

fn work_week_section(count: i32, records: usize) -> Vec<u8> {
    let mut tail = count.to_le_bytes().to_vec();
    for _ in 0..records {
        tail.extend(work_week_record(15_598));
    }
    tail
}

fn decode(tail: &[u8], version: u32) -> (Vec<WorkWeek>, Vec<crate::Diagnostic>) {
    let mut target = Vec::new();
    let mut diagnostics = Diagnostics::default();
    work_weeks(tail, version, &mut target, "stream", &mut diagnostics);
    (target, diagnostics.finish())
}

fn codes(diagnostics: &[crate::Diagnostic]) -> Vec<DiagnosticCode> {
    diagnostics
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

#[test]
fn work_weeks_are_decoded_and_flagged_as_unverified_before_project_2013() {
    for (version, flagged) in [(14, true), (16, false)] {
        let (target, diagnostics) = decode(&work_week_section(2, 2), version);
        assert_eq!(target.len(), 2);
        assert_eq!(target[0].name.as_deref(), Some("Ramp up"));
        assert_eq!(target[0].from.to_string(), "2026-09-14T00:00:00");
        assert_eq!(target[0].to.to_string(), "2026-09-21T00:00:00");
        assert_eq!(target[0].week[0].periods.len(), 1);
        assert_eq!(diagnostics.len(), usize::from(flagged), "version {version}");
        if flagged {
            // Once per section, not once per record.
            assert_eq!(diagnostics[0].severity, Severity::Warning);
            assert_eq!(diagnostics[0].code, DiagnosticCode::UnverifiedLayout);
            assert_eq!(diagnostics[0].occurrences, 1);
        }
    }
}

#[test]
fn an_empty_section_is_silent_for_every_version() {
    for version in [14, 16] {
        let (target, diagnostics) = decode(&work_week_section(0, 0), version);
        assert!(target.is_empty());
        assert!(diagnostics.is_empty(), "version {version}");
    }
}

#[test]
fn records_running_out_before_the_count_are_reported() {
    let (target, diagnostics) = decode(&work_week_section(2, 1), 16);
    assert_eq!(target.len(), 1);
    assert_eq!(codes(&diagnostics), [DiagnosticCode::CountMismatch]);
}

#[test]
fn records_left_after_the_count_are_reported() {
    for count in [0, 1] {
        let (target, diagnostics) = decode(&work_week_section(count, 2), 16);
        assert_eq!(target.len(), count as usize);
        assert_eq!(codes(&diagnostics), [DiagnosticCode::CountMismatch]);
    }
}

#[test]
fn a_negative_count_is_reported() {
    let (target, diagnostics) = decode(&work_week_section(-1, 1), 16);
    assert!(target.is_empty());
    assert_eq!(codes(&diagnostics), [DiagnosticCode::CountMismatch]);
}

#[test]
fn a_record_with_an_unreadable_date_is_skipped_and_the_rest_decoded() {
    let mut tail = 2i32.to_le_bytes().to_vec();
    tail.extend(work_week_record(u16::MAX));
    tail.extend(work_week_record(15_598));
    let (target, diagnostics) = decode(&tail, 16);
    assert_eq!(target.len(), 1);
    assert_eq!(target[0].name.as_deref(), Some("Ramp up"));
    assert_eq!(codes(&diagnostics), [DiagnosticCode::RecordSkipped]);
}
