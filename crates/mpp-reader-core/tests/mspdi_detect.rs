//! Format dispatch and MSPDI recognition: `detect` and `read` agree on every
//! input, and errors follow the `ReadError` mapping for XML.

use mpp_reader::{
    detect, read, DiagnosticCode, FieldKey, FormatId, Protection, ReadError, Severity, Value,
};
use std::path::PathBuf;

const ROOT: &str = r#"<Project xmlns="http://schemas.microsoft.com/project">"#;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(name);
    std::fs::read(path).unwrap()
}

fn mspdi(body: &str) -> String {
    format!("{ROOT}<SaveVersion>14</SaveVersion>{body}</Project>")
}

fn utf16le(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

/// A title with a raw vertical tab and three references to control characters.
const CONTROLS: &str = "<Title>a\u{0B}b&#x0B;c&#11;d&#x1F;</Title>";

/// Every input of this file, with whether it is MSPDI.
fn inputs() -> Vec<(&'static str, Vec<u8>)> {
    let broken = format!("{ROOT}\n  <Tasks>\n  </Task>\n</Project>");
    vec![
        ("mpp", fixture("01_manual_basic.mpp")),
        ("xml fixture", fixture("10_assignments.xml")),
        ("utf-8", mspdi("").into_bytes()),
        ("utf-8 bom", [b"\xEF\xBB\xBF".as_slice(), mspdi("").as_bytes()].concat()),
        ("utf-16le", utf16le(&mspdi(""))),
        (
            "prefixed root",
            br#"<p:Project xmlns:p="http://schemas.microsoft.com/project"><p:Title>x</p:Title></p:Project>"#.to_vec(),
        ),
        (
            "comments first",
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- saved -->\n<?pi?>\n{}", mspdi(""))
                .into_bytes(),
        ),
        ("other xml", b"<root><a/></root>".to_vec()),
        ("no namespace", b"<Project><Name>x</Name></Project>".to_vec()),
        ("doctype", format!("<!DOCTYPE Project>{}", mspdi("")).into_bytes()),
        ("other xml broken", b"<Other><a></b>".to_vec()),
        ("broken before root", b"<!-- never closed".to_vec()),
        ("mspdi broken", broken.clone().into_bytes()),
        ("mspdi broken utf-16", utf16le(&broken)),
        ("control characters", mspdi(CONTROLS).into_bytes()),
        ("us-ascii", format!("<?xml version='1.0' encoding='us-ascii'?>{}", mspdi("")).into_bytes()),
        ("ascii", format!("<?xml version=\"1.0\" encoding=\"ASCII\"?>{}", mspdi("")).into_bytes()),
        (
            "us-ascii not utf-8",
            [format!("<?xml version='1.0' encoding='us-ascii'?>{ROOT}<Title>").as_bytes(), b"\xE9</Title></Project>"].concat(),
        ),
        ("windows-1252", format!("<?xml version='1.0' encoding='windows-1252'?>{}", mspdi("")).into_bytes()),
        ("random", vec![0x13, 0x37, 0x00, 0xFF, 0x42]),
        ("empty", Vec::new()),
    ]
}

#[test]
fn detect_and_read_agree_on_every_input() {
    for (name, bytes) in inputs() {
        let recognized = !matches!(
            read(&bytes),
            Err(ReadError::NotAContainer | ReadError::UnsupportedFormat { .. })
        );
        let detected = detect(&bytes);
        assert_eq!(
            recognized,
            detected.is_some(),
            "{name}: read {:?}, detect {detected:?}",
            read(&bytes).err()
        );
    }
}

#[test]
fn mspdi_inputs_are_detected_and_read() {
    for (name, bytes) in inputs().into_iter().take(7).skip(1) {
        assert_eq!(detect(&bytes), Some(FormatId::Mspdi), "{name}");
        let decoded = read(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(decoded.source.format, FormatId::Mspdi, "{name}");
        assert_eq!(decoded.source.producer, None, "{name}");
        assert_eq!(decoded.source.protection, Protection::None, "{name}");
    }
    assert_eq!(
        detect(&fixture("01_manual_basic.mpp")),
        Some(FormatId::Mpp14)
    );
}

#[test]
fn save_version_stays_an_extended_element() {
    let decoded = read(mspdi("").as_bytes()).unwrap();
    let key = FieldKey::Element {
        format: FormatId::Mspdi,
        name: "SaveVersion".into(),
    };
    assert_eq!(
        decoded.project.properties.extended.get(&key),
        Some(&Value::Text("14".into()))
    );
    let prefixed = read(br#"<p:Project xmlns:p="http://schemas.microsoft.com/project"><p:Title>x</p:Title></p:Project>"#).unwrap();
    assert_eq!(prefixed.project.properties.title.as_deref(), Some("x"));
}

#[test]
fn non_mspdi_xml_is_an_unsupported_format() {
    let error = |name: &str| {
        let (_, bytes) = inputs()
            .into_iter()
            .find(|(input, _)| *input == name)
            .unwrap();
        read(&bytes).unwrap_err()
    };
    let identity = |value: &str| ReadError::UnsupportedFormat {
        identity: Some(value.into()),
    };
    assert_eq!(error("other xml"), identity("root"));
    assert_eq!(error("no namespace"), identity("Project"));
    assert_eq!(error("other xml broken"), identity("Other"));
    assert_eq!(
        error("doctype"),
        ReadError::UnsupportedFormat { identity: None }
    );
    assert_eq!(
        error("broken before root"),
        ReadError::UnsupportedFormat { identity: None }
    );
    assert_eq!(error("windows-1252"), identity("XML encoding windows-1252"));
    assert_eq!(error("random"), ReadError::NotAContainer);
    assert_eq!(error("empty"), ReadError::NotAContainer);
}

/// The line and column `Malformed` names, and the byte offset they denote.
fn located(error: ReadError, text: &str) -> (Option<u64>, usize, usize, usize) {
    let ReadError::Malformed {
        stream: None,
        offset,
        message,
    } = error
    else {
        panic!("expected Malformed, got {error:?}");
    };
    let numbers: Vec<usize> = message
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .take(2)
        .collect();
    assert!(message.contains(&format!("line {}, column {}", numbers[0], numbers[1])));
    let line_start: usize = text
        .split_inclusive('\n')
        .take(numbers[0] - 1)
        .map(str::len)
        .sum();
    (offset, numbers[0], numbers[1], line_start + numbers[1] - 1)
}

#[test]
fn a_syntax_error_after_an_mspdi_root_is_malformed() {
    let text = format!("{ROOT}\n  <Tasks>\n  </Task>\n</Project>");
    let (offset, line, _, expected) = located(read(text.as_bytes()).unwrap_err(), &text);
    assert_eq!(line, 3);
    assert_eq!(offset, Some(expected as u64));
    assert!(text[expected..].starts_with("</Task>") || text[..expected].ends_with("</Task"));

    let with_bom = [b"\xEF\xBB\xBF".as_slice(), text.as_bytes()].concat();
    let (offset, _, _, expected) = located(read(&with_bom).unwrap_err(), &text);
    assert_eq!(offset, Some(expected as u64 + 3));

    let (offset, line, _, _) = located(read(&utf16le(&text)).unwrap_err(), &text);
    assert_eq!((offset, line), (None, 3));
}

#[test]
fn invalid_utf8_after_an_mspdi_root_is_malformed() {
    let mut bytes = mspdi("<Title>").into_bytes();
    let at = bytes.len();
    bytes.extend_from_slice(b"\xFF</Title>");
    let error = read(&bytes).unwrap_err();
    assert!(matches!(
        error,
        ReadError::Malformed { offset: Some(offset), ref message, .. }
            if offset == at as u64 && message.contains("line 1, column")
    ));
}

fn nested(depth: usize) -> String {
    // The root and `Tasks` are two levels.
    let inner = depth - 2;
    mspdi(&format!(
        "<Tasks>{}{}</Tasks>",
        "<a>".repeat(inner),
        "</a>".repeat(inner)
    ))
}

#[test]
fn nesting_deeper_than_the_limit_is_malformed_not_a_crash() {
    assert!(read(nested(256).as_bytes()).is_ok());
    let text = nested(257);
    let error = read(text.as_bytes()).unwrap_err();
    let deepest = text.rfind("<a>").unwrap();
    assert!(matches!(
        error,
        ReadError::Malformed { offset: Some(offset), ref message, .. }
            if offset == deepest as u64 && message.contains("deeper than 256 levels")
    ));
    // Deep enough to overflow the parser's stack if it were reached.
    let text = nested(100_000);
    assert!(matches!(
        read(text.as_bytes()),
        Err(ReadError::Malformed { .. })
    ));
    assert_eq!(detect(text.as_bytes()), Some(FormatId::Mspdi));
}

#[test]
fn the_not_a_container_message_names_both_formats() {
    assert_eq!(
        ReadError::NotAContainer.to_string(),
        "input is neither a Compound File Binary container nor an XML document"
    );
}

#[test]
fn truncated_and_corrupted_documents_never_panic_and_still_agree() {
    let bytes = fixture("12_collapsed_project16.xml");
    let mut inputs: Vec<Vec<u8>> = (0..bytes.len())
        .step_by(37)
        .map(|end| bytes[..end].to_vec())
        .collect();
    for at in (0..bytes.len()).step_by(53) {
        let mut corrupted = bytes.clone();
        corrupted[at] ^= 0xA5;
        inputs.push(corrupted);
    }
    for input in inputs {
        let recognized = !matches!(
            read(&input),
            Err(ReadError::NotAContainer | ReadError::UnsupportedFormat { .. })
        );
        assert_eq!(recognized, detect(&input).is_some());
    }
}

#[test]
fn control_characters_are_replaced_with_one_warning() {
    let text = mspdi(CONTROLS);
    assert_eq!(detect(text.as_bytes()), Some(FormatId::Mspdi));
    let decoded = read(text.as_bytes()).unwrap();
    assert_eq!(
        decoded.project.properties.title.as_deref(),
        Some("a b c d ")
    );
    let warnings: Vec<_> = decoded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity != Severity::Info)
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let warning = warnings[0];
    assert_eq!(warning.severity, Severity::Warning);
    assert_eq!(warning.code, DiagnosticCode::UnknownValue);
    assert_eq!(warning.occurrences, 4);
    assert_eq!(warning.offset, Some(text.find('\u{0B}').unwrap() as u64));

    // The same document in UTF-16 reads the same, without offsets.
    let decoded = read(&utf16le(&text)).unwrap();
    assert_eq!(
        decoded.project.properties.title.as_deref(),
        Some("a b c d ")
    );
}

#[test]
fn offsets_after_a_replaced_reference_point_into_the_input() {
    let text = format!("{ROOT}<Title>&#x0B;&#11;</Title><Tasks></Task></Project>");
    let (offset, line, column, expected) = located(read(text.as_bytes()).unwrap_err(), &text);
    assert_eq!(offset, Some(expected as u64));
    assert_eq!((line, column - 1), (1, text.find("</Task>").unwrap()));

    let text = mspdi("<Title>&#11;</Title><Tasks><Task><UID>1</UID><UID>2</UID></Task></Tasks>");
    let decoded = read(text.as_bytes()).unwrap();
    let duplicate = decoded
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.code == DiagnosticCode::DuplicateKey)
        .expect("repeated UID element");
    assert_eq!(duplicate.offset, Some(text.rfind("<UID>").unwrap() as u64));
}

#[test]
fn ascii_declarations_read_as_utf8() {
    for name in ["us-ascii", "ascii"] {
        let (_, bytes) = inputs()
            .into_iter()
            .find(|(input, _)| *input == name)
            .unwrap();
        assert_eq!(detect(&bytes), Some(FormatId::Mspdi), "{name}");
        assert!(read(&bytes).is_ok(), "{name}");
    }
    let (_, bytes) = inputs()
        .into_iter()
        .find(|(input, _)| *input == "us-ascii not utf-8")
        .unwrap();
    assert!(matches!(
        read(&bytes),
        Err(ReadError::Malformed { message, .. }) if message.contains("not valid UTF-8")
    ));
}
