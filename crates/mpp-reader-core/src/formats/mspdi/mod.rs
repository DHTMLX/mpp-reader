//! MS Project XML (MSPDI), the format of Project's "Save As XML".
//!
//! The reader fills the same domain types as the MPP reader. Elements are
//! matched by local name, so a prefixed root works as well as a default
//! namespace. Assembly follows the MPP reader's order, adjusted for what
//! MSPDI references: properties, calendars, resources (which set
//! `Calendar::resource`), the project calendar (which must not be a resource
//! calendar), tasks, relations, assignments, and the custom-field catalog.

mod assignment;
mod calendar;
mod controls;
mod element;
mod extended;
mod project;
mod prolog;
mod rate_table;
mod relation;
mod resource;
mod scalars;
mod task;

pub(crate) use prolog::is_xml;

use crate::diagnostic::Diagnostics;
use crate::{
    Decoded, Diagnostic, DiagnosticCode, EntityRef, FieldKey, FormatId, ProjectFile, Protection,
    ReadError, ReadOptions, Severity, SourceInfo,
};
use controls::Cleaned;
use element::Fields;
use prolog::Source;
use roxmltree::{Node, ParsingOptions};

/// The deepest element nesting `read` accepts. Project's saves nest about six
/// levels. `roxmltree` recurses once per level, so a document nested
/// thousands of levels deep would overflow the stack and abort the process;
/// 256 levels stay far below that on a 1 MB WebAssembly stack.
pub(crate) const MAX_DEPTH: usize = 256;

pub(crate) fn detect(bytes: &[u8]) -> Option<FormatId> {
    prolog::recognize(&Source::decode(bytes))
        .ok()
        .map(|()| FormatId::Mspdi)
}

pub(crate) fn read_with_options(bytes: &[u8], options: &ReadOptions) -> Result<Decoded, ReadError> {
    let source = Source::decode(bytes);
    prolog::recognize(&source)?;
    if let Some(at) = source.invalid_at {
        return Err(invalid_encoding(&source, at));
    }
    if let Some(at) = too_deep(&source.text, MAX_DEPTH) {
        let (line, column) = position(&source.text, at);
        return Err(ReadError::Malformed {
            stream: None,
            offset: source.bom.map(|bom| (bom + at) as u64),
            message: format!(
                "XML elements nest deeper than {MAX_DEPTH} levels at line {line}, column {column}"
            ),
        });
    }
    let parsing = ParsingOptions {
        allow_dtd: false,
        ..ParsingOptions::default()
    };
    let cleaned = Cleaned::new(&source.text);
    let document = roxmltree::Document::parse_with_options(&cleaned.text, parsing)
        .map_err(|error| syntax_error(&source, &cleaned, &error))?;

    let mut ctx = Ctx {
        options,
        diagnostics: Diagnostics::default(),
        bom: source.bom,
        cleaned: &cleaned,
    };
    if let Some(first) = cleaned.first {
        ctx.diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: DiagnosticCode::UnknownValue,
            stream: None,
            offset: source.bom.map(|bom| (bom + first) as u64),
            entity: None,
            field: None,
            occurrences: u32::try_from(cleaned.replaced).unwrap_or(u32::MAX),
            message: "control character XML 1.0 forbids, raw or as a character \
                      reference, replaced with a space"
                .into(),
        });
    }
    let root = document.root_element();
    let mut fields = Fields::collect(root, "Project".into(), Some(EntityRef::Project), &mut ctx);
    let custom = extended::definitions(fields.nested("ExtendedAttributes"), &mut ctx);
    let (mut properties, calendar_uid) = project::read(&mut fields, &mut ctx);
    let mut calendars = calendar::read(fields.nested("Calendars"), &mut ctx);
    let resources = resource::read(
        fields.nested("Resources"),
        &mut calendars,
        &custom,
        &mut ctx,
    );
    project::resolve_calendar(
        calendar_uid,
        &calendars,
        &mut properties,
        &mut fields,
        &mut ctx,
    );
    let (tasks, links) = task::read(fields.nested("Tasks"), &calendars, &custom, &mut ctx);
    let relations = relation::read(&links, &tasks, &mut ctx);
    let assignments = assignment::read(
        fields.nested("Assignments"),
        &tasks,
        &resources,
        &custom,
        &mut ctx,
    );
    properties.extended = fields.finish(&mut ctx);
    let project = ProjectFile {
        properties,
        calendars,
        resources,
        tasks,
        assignments,
        relations,
        custom_fields: custom.catalog(options),
    };
    Ok(Decoded {
        source: SourceInfo {
            format: FormatId::Mspdi,
            producer: None,
            protection: Protection::None,
        },
        project,
        diagnostics: ctx.diagnostics.finish(),
    })
}

/// Shared decoding state: options, diagnostics, and how node positions map
/// to input offsets.
pub(super) struct Ctx<'o> {
    pub(super) options: &'o ReadOptions,
    diagnostics: Diagnostics,
    /// The UTF-8 byte order mark length; `None` for transcoded UTF-16 input.
    bom: Option<usize>,
    /// The parsed text, which maps node positions back to the source text.
    cleaned: &'o Cleaned<'o>,
}

impl Ctx<'_> {
    pub(super) fn offset(&self, node: Node<'_, '_>) -> Option<u64> {
        self.bom.map(|bom| {
            u64::try_from(bom + self.cleaned.original(node.range().start)).unwrap_or(u64::MAX)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn report(
        &mut self,
        severity: Severity,
        code: DiagnosticCode,
        node: Node<'_, '_>,
        path: &str,
        entity: Option<EntityRef>,
        field: Option<FieldKey>,
        message: impl Into<String>,
    ) {
        let offset = self.offset(node);
        self.diagnostics.push(Diagnostic {
            severity,
            code,
            stream: Some(path.to_owned()),
            offset,
            entity,
            field,
            occurrences: 1,
            message: message.into(),
        });
    }

    /// A record dropped by a validation rule (`Warning` `RecordSkipped`).
    pub(super) fn skipped(
        &mut self,
        node: Node<'_, '_>,
        path: &str,
        entity: Option<EntityRef>,
        message: impl Into<String>,
    ) {
        self.report(
            Severity::Warning,
            DiagnosticCode::RecordSkipped,
            node,
            path,
            entity,
            None,
            message,
        );
    }

    /// A repeated unique ID; the first record is kept.
    pub(super) fn duplicate(
        &mut self,
        node: Node<'_, '_>,
        path: &str,
        entity: EntityRef,
        label: &str,
    ) {
        self.report(
            Severity::Warning,
            DiagnosticCode::DuplicateKey,
            node,
            path,
            Some(entity),
            None,
            format!("repeated {label} UID; the first {label} in document order is kept"),
        );
    }
}

/// Reads a UID element; a record without a readable one is skipped.
pub(super) fn uid(node: Node<'_, '_>, path: &str, label: &str, ctx: &mut Ctx<'_>) -> Option<i32> {
    let uid = element::child_text(node, "UID")
        .as_deref()
        .and_then(scalars::integer)
        .and_then(|value| i32::try_from(value).ok());
    if uid.is_none() {
        ctx.skipped(node, path, None, format!("{label} has no readable UID"));
    }
    uid
}

fn invalid_encoding(source: &Source<'_>, at: usize) -> ReadError {
    let (line, column) = position(&source.text, source.text.len());
    let encoding = if source.is_utf16() { "UTF-16" } else { "UTF-8" };
    ReadError::Malformed {
        stream: None,
        offset: source.bom.map(|_| at as u64),
        message: format!("input is not valid {encoding} at line {line}, column {column}"),
    }
}

/// A `roxmltree` error, located in the source text: `roxmltree`'s row and
/// column refer to the cleaned text.
fn syntax_error(source: &Source<'_>, cleaned: &Cleaned<'_>, error: &roxmltree::Error) -> ReadError {
    let at = match error {
        // These carry no position; the document ended too early.
        roxmltree::Error::NoRootNode | roxmltree::Error::UnclosedRootNode => source.text.len(),
        _ => {
            let pos = error.pos();
            cleaned.original(byte_offset(
                &cleaned.text,
                pos.row as usize,
                pos.col as usize,
            ))
        }
    };
    let (line, column) = position(&source.text, at);
    ReadError::Malformed {
        stream: None,
        offset: source.bom.map(|bom| (bom + at) as u64),
        message: format!("XML syntax error at line {line}, column {column}: {error}"),
    }
}

/// The byte offset of the first start tag nested deeper than `limit`, found by
/// a scan that only tracks tags: comments, CDATA sections, processing
/// instructions, and declarations are skipped, and quoted attribute values may
/// hold `>`. Anything else malformed is left to the parser.
fn too_deep(text: &str, limit: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let after = |from: usize, end: &[u8]| {
        bytes[from..]
            .windows(end.len())
            .position(|window| window == end)
            .map_or(bytes.len(), |index| from + index + end.len())
    };
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(index) = bytes[at..].iter().position(|byte| *byte == b'<') {
        let start = at + index;
        let rest = &bytes[start..];
        at = if rest.starts_with(b"<!--") {
            after(start + 4, b"-->")
        } else if rest.starts_with(b"<![CDATA[") {
            after(start + 9, b"]]>")
        } else if rest.starts_with(b"<?") {
            after(start + 2, b"?>")
        } else if rest.starts_with(b"<!") {
            after(start + 2, b">")
        } else if rest.starts_with(b"</") {
            depth = depth.saturating_sub(1);
            after(start + 2, b">")
        } else {
            let mut quote = None;
            let mut end = start + 1;
            while end < bytes.len() {
                match (quote, bytes[end]) {
                    (Some(open), byte) if byte == open => quote = None,
                    (None, byte @ (b'"' | b'\'')) => quote = Some(byte),
                    (None, b'>') => break,
                    _ => {}
                }
                end += 1;
            }
            if end >= bytes.len() {
                return None;
            }
            if bytes[end - 1] != b'/' {
                depth += 1;
                if depth > limit {
                    return Some(start);
                }
            }
            end + 1
        };
    }
    None
}

/// The 1-based line and character column of byte `offset` in `text`.
fn position(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |index| index + 1);
    (line, before[line_start..].chars().count() + 1)
}

/// The byte offset of a 1-based line and character column in `text`.
fn byte_offset(text: &str, line: usize, column: usize) -> usize {
    let line_start = if line <= 1 {
        0
    } else {
        text.match_indices('\n')
            .nth(line - 2)
            .map_or(text.len(), |(index, _)| index + 1)
    };
    text[line_start..]
        .char_indices()
        .nth(column.saturating_sub(1))
        .map_or(text.len(), |(index, _)| line_start + index)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nesting_scan_counts_only_open_elements() {
        let nested = "<a x='>'><b/><!-- <c><c> --><![CDATA[<d>]]><?p <e>?><f></f></a>";
        assert_eq!(too_deep(nested, 2), None);
        assert_eq!(too_deep("<a><b><c/></b></a>", 1), Some(3));
        assert_eq!(too_deep("<a><b></b><b></b></a>", 2), None);
    }

    #[test]
    fn positions_and_offsets_round_trip() {
        let text = "ab\ncé\nx";
        assert_eq!(position(text, 0), (1, 1));
        assert_eq!(position(text, 3), (2, 1));
        assert_eq!(position(text, 6), (2, 3));
        assert_eq!(byte_offset(text, 2, 3), 6);
        assert_eq!(byte_offset(text, 3, 1), 7);
        assert_eq!(byte_offset(text, 9, 1), text.len());
    }
}
