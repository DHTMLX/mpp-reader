mod assignment;
pub(crate) mod calendar;
mod compobj;
mod container;
#[cfg(feature = "document-metadata")]
mod document;
pub(crate) mod entity;
pub(crate) mod fieldid;
pub(crate) mod fieldmap;
mod fields;
pub(crate) mod generated;
mod props;
mod rate_table;
pub(crate) mod relation;
mod resource;
pub(crate) mod scalars;
mod table;
mod task;
#[cfg(test)]
mod test_support;

use crate::diagnostic::Diagnostics;
use crate::{
    Decoded, DiagnosticCode, FormatId, Producer, ProjectFile, Protection, ReadError, ReadOptions,
    Severity, SourceInfo,
};
use container::{CfbContainer, Container};

const CFB_SIGNATURE: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

pub fn detect(bytes: &[u8]) -> Option<FormatId> {
    if !bytes.starts_with(CFB_SIGNATURE) {
        return None;
    }
    let mut container = CfbContainer::open(bytes).ok()?;
    let identity = compobj::parse(&container.stream("\u{1}CompObj").ok()??)?;
    identity.format.map(|_| FormatId::Mpp14)
}

pub fn read_with_options(bytes: &[u8], options: &ReadOptions) -> Result<Decoded, ReadError> {
    if !bytes.starts_with(CFB_SIGNATURE) {
        return Err(ReadError::NotAContainer);
    }
    let mut container = CfbContainer::open(bytes).map_err(|message| ReadError::Malformed {
        stream: None,
        offset: None,
        message,
    })?;
    let compobj_bytes = container
        .stream("\u{1}CompObj")
        .map_err(|message| malformed_stream("\u{1}CompObj", message))?
        .ok_or(ReadError::UnsupportedFormat { identity: None })?;
    let identity =
        compobj::parse(&compobj_bytes).ok_or(ReadError::UnsupportedFormat { identity: None })?;
    if identity.format.is_none() {
        return Err(ReadError::UnsupportedFormat {
            identity: identity.format_identity,
        });
    }

    let producer = Producer {
        application: identity.application,
        version: identity.version,
    };
    let root_props = container
        .stream("Props14")
        .map_err(|message| malformed_stream("Props14", message))?
        .map(|bytes| props::Props::parse(&bytes))
        .transpose()
        .map_err(|message| ReadError::Malformed {
            stream: Some("Props14".into()),
            offset: None,
            message,
        })?;
    let (protection, xor_mask) = protection(root_props.as_ref())?;
    let mut diagnostics = Diagnostics::default();
    if xor_mask != 0 {
        diagnostics.simple(
            Severity::Warning,
            DiagnosticCode::UnverifiedLayout,
            Some("   114".to_owned()),
            "legacy stream obfuscation has no fixture coverage and is decoded only on established wrapped streams",
        );
    }
    let project_props_bytes = container
        .stream("   114/Props")
        .map_err(|message| malformed_stream("   114/Props", message))?
        .ok_or_else(|| ReadError::Malformed {
            stream: Some("   114/Props".into()),
            offset: None,
            message: "mandatory project properties stream is absent".into(),
        })?;
    let project_props =
        props::Props::parse(&decode_mask(project_props_bytes, xor_mask)).map_err(|message| {
            ReadError::Malformed {
                stream: Some("   114/Props".into()),
                offset: None,
                message,
            }
        })?;
    let mut project = ProjectFile::default();
    props::populate_project(
        &project_props,
        &mut project.properties,
        options.preserve_unknown_fields,
        &mut diagnostics,
    );
    #[cfg(feature = "document-metadata")]
    read_document_metadata(&mut container, &mut diagnostics)?.apply(&mut project.properties);
    // §17 assembly order: a resource resolves its calendar, a relation is
    // validated against the task set, and an assignment against both the
    // task and resource sets, so each depends on an earlier table.
    project.calendars = calendar::read_calendars(
        &mut container,
        &project_props,
        &producer,
        xor_mask,
        &mut diagnostics,
    )?;
    props::resolve_project_calendar(
        &project_props,
        &project.calendars,
        &mut project.properties,
        &mut diagnostics,
    );
    project.resources = resource::read_resources(
        &mut container,
        &project_props,
        &project.calendars,
        &producer,
        xor_mask,
        options,
        &mut diagnostics,
    )?;
    project.tasks = task::read_tasks(
        &mut container,
        &project_props,
        &producer,
        xor_mask,
        options,
        &mut diagnostics,
    )?;
    project.relations = relation::read_relations(
        &mut container,
        &project.tasks,
        &producer,
        xor_mask,
        &mut diagnostics,
    )?;
    project.assignments = assignment::read_assignments(
        &mut container,
        &project_props,
        &project.tasks,
        &project.resources,
        xor_mask,
        options,
        &mut diagnostics,
    );
    let mut custom_keys = Vec::new();
    for task in &project.tasks {
        for (key, _) in task.extended.iter() {
            if matches!(key, crate::FieldKey::Shared(_)) && !custom_keys.contains(key) {
                custom_keys.push(key.clone());
            }
        }
    }
    project.custom_fields.definitions = custom_keys
        .into_iter()
        .map(|key| crate::CustomFieldDefinition { key, name: None })
        .collect();

    Ok(Decoded {
        source: SourceInfo {
            format: FormatId::Mpp14,
            producer: Some(producer),
            protection,
        },
        project,
        diagnostics: diagnostics.finish(),
    })
}

#[cfg(feature = "document-metadata")]
fn read_document_metadata(
    container: &mut impl Container,
    diagnostics: &mut Diagnostics,
) -> Result<document::DocumentMetadata, ReadError> {
    let mut metadata = document::DocumentMetadata::default();
    for (path, parse) in [
        (
            "\u{5}SummaryInformation",
            document::summary as fn(&[u8]) -> Result<document::DocumentMetadata, String>,
        ),
        (
            "\u{5}DocumentSummaryInformation",
            document::document_summary,
        ),
    ] {
        let Some(bytes) = container
            .stream(path)
            .map_err(|message| malformed_stream(path, message))?
        else {
            continue;
        };
        match parse(&bytes) {
            Ok(value) if path == "\u{5}SummaryInformation" => {
                metadata.title = value.title;
                metadata.subject = value.subject;
                metadata.author = value.author;
            }
            Ok(value) => {
                metadata.manager = value.manager;
                metadata.company = value.company;
            }
            Err(message) => diagnostics.simple(
                Severity::Warning,
                DiagnosticCode::RecordTruncated,
                Some(path.to_owned()),
                format!("standard document metadata was not decoded: {message}"),
            ),
        }
    }
    Ok(metadata)
}

fn malformed_stream(stream: &str, message: String) -> ReadError {
    ReadError::Malformed {
        stream: Some(stream.into()),
        offset: None,
        message,
    }
}

fn protection(props: Option<&props::Props>) -> Result<(Protection, u8), ReadError> {
    let Some(props) = props else {
        return Ok((Protection::None, 0));
    };
    let flags = props.get_i16(893_386_752).unwrap_or(0);
    if flags & 1 != 0
        && props
            .get(893_386_756)
            .is_some_and(|value| !value.is_empty())
    {
        return Err(ReadError::PasswordProtected);
    }
    let code = props.get_i16(893_386_759).unwrap_or(0) as u8;
    let mask = if code == 0 { 0 } else { 0xff - code };
    let protection = if flags & 1 != 0 {
        Protection::ReadProtected
    } else if flags & 2 != 0 {
        Protection::WriteReserved
    } else if mask != 0 {
        Protection::Legacy
    } else {
        Protection::None
    };
    Ok((protection, mask))
}

fn decode_mask(mut bytes: Vec<u8>, mask: u8) -> Vec<u8> {
    if mask != 0 {
        for byte in &mut bytes {
            *byte ^= mask;
        }
    }
    bytes
}
