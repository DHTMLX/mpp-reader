use crate::domain::{AssignmentId, CalendarId, FieldKey, RelationId, ResourceId, TaskId};
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: DiagnosticCode,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity: Option<EntityRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<FieldKey>,
    pub occurrences: u32,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum DiagnosticCode {
    RecordSkipped,
    RecordTruncated,
    CountMismatch,
    DuplicateKey,
    UnknownValue,
    UnknownField,
    MalformedDescriptor,
    FallbackFieldMap,
    UnverifiedLayout,
    OpaqueContent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntityRef {
    Project,
    Calendar(CalendarId),
    Resource(ResourceId),
    Task(TaskId),
    Assignment(AssignmentId),
    Relation(RelationId),
}

#[derive(Default)]
pub(crate) struct Diagnostics(Vec<Diagnostic>);

impl Diagnostics {
    pub(crate) fn push(&mut self, diagnostic: Diagnostic) {
        if let Some(existing) = self.0.iter_mut().find(|item| {
            item.code == diagnostic.code
                && item.stream == diagnostic.stream
                && item.field == diagnostic.field
                && item.message == diagnostic.message
        }) {
            existing.occurrences = existing.occurrences.saturating_add(diagnostic.occurrences);
        } else {
            self.0.push(diagnostic);
        }
    }

    pub(crate) fn simple(
        &mut self,
        severity: Severity,
        code: DiagnosticCode,
        stream: impl Into<Option<String>>,
        message: impl Into<String>,
    ) {
        self.push(Diagnostic {
            severity,
            code,
            stream: stream.into(),
            offset: None,
            entity: None,
            field: None,
            occurrences: 1,
            message: message.into(),
        });
    }

    pub(crate) fn finish(self) -> Vec<Diagnostic> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skipped(message: &str) -> Diagnostic {
        Diagnostic {
            severity: Severity::Error,
            code: DiagnosticCode::RecordSkipped,
            stream: Some("tasks/FixedData".into()),
            offset: None,
            entity: None,
            field: None,
            occurrences: 1,
            message: message.into(),
        }
    }

    #[test]
    fn separate_skip_causes_do_not_collapse() {
        let mut diagnostics = Diagnostics::default();
        diagnostics.push(skipped("record is undersized"));
        diagnostics.push(skipped("record is deleted"));
        diagnostics.push(skipped("record is undersized"));
        let diagnostics = diagnostics.finish();
        assert_eq!(diagnostics.len(), 2);
        assert_eq!(diagnostics[0].occurrences, 2);
        assert_eq!(diagnostics[1].occurrences, 1);
    }
}
