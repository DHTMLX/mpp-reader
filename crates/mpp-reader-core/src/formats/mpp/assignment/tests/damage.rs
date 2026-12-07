//! Absent, unreadable and damaged assignment streams: the table is optional,
//! so none of them fails the read or panics.

use super::*;

const STREAMS: [&str; 6] = [
    "FixedMeta",
    "FixedData",
    "VarMeta",
    "Var2Data",
    "Fixed2Meta",
    "Fixed2Data",
];

/// A container whose `failing` stream cannot be read, as with a broken
/// sector chain or a stream over the size limit.
struct Failing(Memory, String);

impl Container for Failing {
    fn stream(&mut self, path: &str) -> Result<Option<Vec<u8>>, String> {
        if path == self.1 {
            Err("broken sector chain".into())
        } else {
            self.0.stream(path)
        }
    }
}

fn sample() -> Memory {
    container(&with_slots(vec![row(1, 1, 1), row(2, 2, 2)]), true)
}

fn with(diagnostics: &[Diagnostic], code: DiagnosticCode, stream: &str) -> Vec<Diagnostic> {
    diagnostics
        .iter()
        .filter(|item| item.code == code && item.stream.as_deref() == Some(&path(stream)))
        .cloned()
        .collect()
}

#[test]
fn an_unreadable_stream_is_a_diagnostic_not_a_failed_read() {
    for name in STREAMS {
        let (assignments, diagnostics) = run(&mut Failing(sample(), path(name)));
        let reported: Vec<_> = with(&diagnostics, DiagnosticCode::RecordTruncated, name)
            .into_iter()
            .filter(|item| item.message.contains("broken sector chain"))
            .collect();
        assert_eq!(reported.len(), 1, "{name}");
        let secondary = name.starts_with("Fixed2");
        let severity = if secondary {
            Severity::Warning
        } else {
            Severity::Error
        };
        assert_eq!(reported[0].severity, severity, "{name}");
        match name {
            // Only the GUIDs are lost.
            "Fixed2Meta" | "Fixed2Data" => {
                assert_eq!(ids(&assignments), vec![1, 2], "{name}");
                assert!(assignments.iter().all(|item| item.guid.is_none()));
            }
            // Rows are still live; their payloads are not readable.
            "Var2Data" => assert_eq!(ids(&assignments), vec![1, 2]),
            _ => assert!(assignments.is_empty(), "{name}"),
        }
    }
}

#[test]
fn absent_variable_metadata_proves_no_assignment_live_and_says_so() {
    let mut streams = sample();
    streams.0.remove(&path("VarMeta"));
    let (assignments, diagnostics) = run(&mut streams);
    assert!(assignments.is_empty());
    let reported = with(&diagnostics, DiagnosticCode::RecordSkipped, "VarMeta");
    assert_eq!(reported.len(), 1);
    assert!(reported[0].message.contains("2 metadata rows"));
}

#[test]
fn unparseable_metadata_is_reported_per_stream() {
    for (name, severity, decoded) in [
        ("FixedMeta", Severity::Error, vec![]),
        ("VarMeta", Severity::Error, vec![]),
        ("Fixed2Meta", Severity::Warning, vec![1, 2]),
    ] {
        let mut streams = sample();
        // A bad magic for the fixed metadata, a short header for VarMeta.
        streams.0.get_mut(&path(name)).unwrap()[..8].fill(0xFF);
        if name == "VarMeta" {
            streams.0.get_mut(&path(name)).unwrap().truncate(20);
        }
        let (assignments, diagnostics) = run(&mut streams);
        let reported = with(&diagnostics, DiagnosticCode::RecordTruncated, name);
        assert_eq!(reported.len(), 1, "{name}");
        assert_eq!(reported[0].severity, severity, "{name}");
        assert_eq!(ids(&assignments), decoded, "{name}");
    }
}

#[test]
fn a_record_outside_fixed_data_is_skipped_with_an_error() {
    let mut streams = sample();
    streams
        .0
        .get_mut(&path("FixedData"))
        .unwrap()
        .truncate(PRIMARY_RECORD_WIDTH);
    let (assignments, diagnostics) = run(&mut streams);
    assert_eq!(ids(&assignments), vec![1]);
    let reported = with(&diagnostics, DiagnosticCode::RecordSkipped, "FixedData");
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].severity, Severity::Error);
}

#[test]
fn secondary_metadata_of_another_width_is_not_paired() {
    // One stray byte, and a row count that differs from FixedMeta: either
    // would shift every row's secondary offset.
    for damage in [0, 1] {
        let mut streams = sample();
        let meta = streams.0.get_mut(&path("Fixed2Meta")).unwrap();
        if damage == 0 {
            meta.push(0);
        } else {
            meta.truncate(meta.len() - SECONDARY_META_ROW_WIDTH);
        }
        let (assignments, diagnostics) = run(&mut streams);
        assert_eq!(ids(&assignments), vec![1, 2]);
        assert!(assignments.iter().all(|item| item.guid.is_none()));
        let reported = with(&diagnostics, DiagnosticCode::UnverifiedLayout, "Fixed2Meta");
        assert_eq!(reported.len(), 1, "damage {damage}");
    }
    let (assignments, diagnostics) = run(&mut sample());
    assert!(assignments.iter().all(|item| item.guid.is_some()));
    assert!(with(&diagnostics, DiagnosticCode::UnverifiedLayout, "Fixed2Meta").is_empty());
}

/// A regression guard for the defensive branches: the corpus mutation test
/// rarely reaches these streams, so every stream is cut and overwritten here.
#[test]
fn truncated_and_overwritten_streams_never_panic() {
    for name in STREAMS {
        let length = sample().0[&path(name)].len();
        let mut cuts: Vec<usize> = vec![0, 1, 4, 8, 12, 15, 16, 17, 23, 24, 25];
        cuts.extend([length / 2, length.saturating_sub(1)]);
        for cut in cuts.into_iter().filter(|cut| *cut <= length) {
            let mut streams = sample();
            streams.0.get_mut(&path(name)).unwrap().truncate(cut);
            run(&mut streams);
        }
        for fill in [0x00, 0xFF, 0x7F, 0x80] {
            let mut streams = sample();
            streams.0.get_mut(&path(name)).unwrap().fill(fill);
            run(&mut streams);
            // The header kept, every row and record overwritten.
            let mut streams = sample();
            let bytes = streams.0.get_mut(&path(name)).unwrap();
            let keep = 16.min(bytes.len());
            bytes[keep..].fill(fill);
            run(&mut streams);
        }
        let mut streams = sample();
        streams.0.remove(&path(name));
        run(&mut streams);
    }
}
