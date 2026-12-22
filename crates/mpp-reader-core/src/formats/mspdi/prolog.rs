//! Input decoding and MSPDI recognition.
//!
//! `detect` and `read` share [`recognize`], which looks only at the start of
//! the document: the byte order mark, the declared encoding, the prolog, and
//! the root start tag. It runs before the tree is built, so a document that is
//! not MSPDI is `UnsupportedFormat` however broken it is further on, and a
//! syntax error is `Malformed` only once the root is known to be MSPDI.

use crate::ReadError;
use std::borrow::Cow;

/// The MSPDI namespace, declared on the root `Project` element.
pub(super) const NAMESPACE: &str = "http://schemas.microsoft.com/project";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16 { big_endian: bool },
}

/// The input decoded to text.
pub(super) struct Source<'a> {
    /// The document after its byte order mark, up to the first byte that does
    /// not decode.
    pub(super) text: Cow<'a, str>,
    /// The byte order mark length for UTF-8 input, so that a text position
    /// maps back to an input offset. `None` for UTF-16 input, whose text is a
    /// transcoded copy.
    pub(super) bom: Option<usize>,
    /// Where decoding stopped: the input byte offset for UTF-8 input, or any
    /// value for UTF-16 input. `None` when the whole input decoded.
    pub(super) invalid_at: Option<usize>,
}

/// The XML predicate of the dispatch: after an optional byte order mark and
/// whitespace, the input starts with `<`.
pub(crate) fn is_xml(bytes: &[u8]) -> bool {
    let (encoding, body) = split_bom(bytes);
    match encoding {
        Encoding::Utf8 => body
            .iter()
            .find(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            .is_some_and(|byte| *byte == b'<'),
        Encoding::Utf16 { big_endian } => body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| unit(pair, big_endian))
            .find(|unit| !matches!(unit, 0x20 | 0x09 | 0x0D | 0x0A))
            .is_some_and(|unit| unit == u16::from(b'<')),
    }
}

impl<'a> Source<'a> {
    pub(super) fn decode(bytes: &'a [u8]) -> Self {
        let (encoding, body) = split_bom(bytes);
        let bom = bytes.len() - body.len();
        match encoding {
            Encoding::Utf8 => match std::str::from_utf8(body) {
                Ok(text) => Self {
                    text: Cow::Borrowed(text),
                    bom: Some(bom),
                    invalid_at: None,
                },
                Err(error) => {
                    let valid = &body[..error.valid_up_to()];
                    Self {
                        // The prefix is valid by construction.
                        text: Cow::Borrowed(std::str::from_utf8(valid).unwrap_or_default()),
                        bom: Some(bom),
                        invalid_at: Some(bom + error.valid_up_to()),
                    }
                }
            },
            Encoding::Utf16 { big_endian } => {
                let units = body
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| unit(pair, big_endian));
                let mut text = String::with_capacity(body.len() / 2);
                let mut invalid_at = (body.len() % 2 != 0).then_some(bytes.len() - 1);
                for decoded in char::decode_utf16(units) {
                    match decoded {
                        Ok(character) => text.push(character),
                        Err(_) => {
                            invalid_at = Some(bom + text.len());
                            break;
                        }
                    }
                }
                Self {
                    text: Cow::Owned(text),
                    bom: None,
                    invalid_at,
                }
            }
        }
    }

    pub(super) fn is_utf16(&self) -> bool {
        self.bom.is_none()
    }
}

fn split_bom(bytes: &[u8]) -> (Encoding, &[u8]) {
    if let Some(body) = bytes.strip_prefix(b"\xEF\xBB\xBF") {
        (Encoding::Utf8, body)
    } else if let Some(body) = bytes.strip_prefix(b"\xFF\xFE") {
        (Encoding::Utf16 { big_endian: false }, body)
    } else if let Some(body) = bytes.strip_prefix(b"\xFE\xFF") {
        (Encoding::Utf16 { big_endian: true }, body)
    } else {
        (Encoding::Utf8, bytes)
    }
}

fn unit(pair: &[u8; 2], big_endian: bool) -> u16 {
    if big_endian {
        u16::from_be_bytes(*pair)
    } else {
        u16::from_le_bytes(*pair)
    }
}

/// Recognizes an MSPDI document from its start.
///
/// - A prolog or root start tag that cannot be read, or a `DOCTYPE`, is
///   `UnsupportedFormat` with no identity.
/// - A declared encoding other than UTF-8, UTF-16 or ASCII is
///   `UnsupportedFormat`. ASCII is read as UTF-8, of which it is a subset;
///   the bytes must still be valid UTF-8.
/// - A root other than `Project` in the MSPDI namespace is
///   `UnsupportedFormat` naming the root.
pub(super) fn recognize(source: &Source<'_>) -> Result<(), ReadError> {
    let mut rest: &str = &source.text;
    loop {
        rest = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if let Some(after) = rest.strip_prefix("<?") {
            let end = after.find("?>").ok_or_else(unreadable)?;
            check_declaration(&after[..end])?;
            rest = &after[end + 2..];
        } else if let Some(after) = rest.strip_prefix("<!--") {
            let end = after.find("-->").ok_or_else(unreadable)?;
            rest = &after[end + 3..];
        } else if rest.starts_with("<!") {
            // A DOCTYPE (or any other markup declaration) is not MSPDI.
            return Err(unreadable());
        } else if let Some(after) = rest.strip_prefix('<') {
            return root(after);
        } else {
            return Err(unreadable());
        }
    }
}

fn unreadable() -> ReadError {
    ReadError::UnsupportedFormat { identity: None }
}

/// Checks the `encoding` pseudo-attribute of an `xml` declaration. Other
/// processing instructions pass.
fn check_declaration(instruction: &str) -> Result<(), ReadError> {
    let Some(body) = instruction.strip_prefix("xml") else {
        return Ok(());
    };
    if !body.is_empty() && !body.starts_with([' ', '\t', '\r', '\n']) {
        return Ok(());
    }
    let mut rest = body;
    while let Some((name, value, after)) = attribute(rest) {
        if name == "encoding"
            && !matches!(
                value.to_ascii_lowercase().as_str(),
                "utf-8" | "utf8" | "utf-16" | "utf-16le" | "utf-16be" | "us-ascii" | "ascii"
            )
        {
            return Err(ReadError::UnsupportedFormat {
                identity: Some(format!("XML encoding {value}")),
            });
        }
        rest = after;
    }
    Ok(())
}

/// Reads the root start tag after its `<` and checks its name and namespace.
fn root(after: &str) -> Result<(), ReadError> {
    let name_end = after
        .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
        .ok_or_else(unreadable)?;
    let qualified = &after[..name_end];
    if qualified.is_empty() || qualified.contains(['<', '&', '"', '\'', '=']) {
        return Err(unreadable());
    }
    let mut rest = &after[name_end..];
    let mut default_namespace = None;
    let mut prefixes = Vec::new();
    loop {
        let trimmed = rest.trim_start_matches([' ', '\t', '\r', '\n']);
        if trimmed.starts_with('>') || trimmed.starts_with("/>") {
            break;
        }
        let (name, value, next) = attribute(trimmed).ok_or_else(unreadable)?;
        if name == "xmlns" {
            default_namespace = Some(value);
        } else if let Some(prefix) = name.strip_prefix("xmlns:") {
            prefixes.push((prefix, value));
        }
        rest = next;
    }
    let (prefix, local) = match qualified.split_once(':') {
        Some((prefix, local)) => (Some(prefix), local),
        None => (None, qualified),
    };
    let namespace = match prefix {
        Some(prefix) => prefixes
            .iter()
            .find(|(candidate, _)| *candidate == prefix)
            .map(|(_, value)| *value),
        None => default_namespace,
    };
    if local == "Project" && namespace == Some(NAMESPACE) {
        Ok(())
    } else {
        Err(ReadError::UnsupportedFormat {
            identity: Some(qualified.to_owned()),
        })
    }
}

/// Splits one `name="value"` (or single-quoted) attribute off the start of
/// `text`, after optional whitespace. Returns the name, the raw value, and
/// the rest.
fn attribute(text: &str) -> Option<(&str, &str, &str)> {
    let text = text.trim_start_matches([' ', '\t', '\r', '\n']);
    let equals = text.find('=')?;
    let name = text[..equals].trim_end_matches([' ', '\t', '\r', '\n']);
    if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "<>/\"'".contains(c)) {
        return None;
    }
    let value = text[equals + 1..].trim_start_matches([' ', '\t', '\r', '\n']);
    let quote = value.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let close = value[1..].find(quote)?;
    Some((name, &value[1..1 + close], &value[close + 2..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recognized(text: &str) -> Result<(), ReadError> {
        recognize(&Source::decode(text.as_bytes()))
    }

    #[test]
    fn the_root_needs_the_mspdi_namespace() {
        assert!(recognized(r#"<Project xmlns="http://schemas.microsoft.com/project">"#).is_ok());
        assert!(
            recognized(r#"<p:Project xmlns:p="http://schemas.microsoft.com/project"/>"#).is_ok()
        );
        assert_eq!(
            recognized("<Project>"),
            Err(ReadError::UnsupportedFormat {
                identity: Some("Project".into())
            })
        );
        assert_eq!(
            recognized(r#"<p:Project xmlns="http://schemas.microsoft.com/project">"#),
            Err(ReadError::UnsupportedFormat {
                identity: Some("p:Project".into())
            })
        );
    }

    #[test]
    fn the_prolog_may_hold_a_declaration_comments_and_instructions() {
        let text = "\u{FEFF}<?xml version='1.0' encoding='UTF-8'?>\n<!-- c -->\n<?pi x?>\n\
                    <Project xmlns='http://schemas.microsoft.com/project'>";
        assert!(recognize(&Source::decode(text.as_bytes())).is_ok());
        assert_eq!(
            recognized("<?xml version='1.0' encoding='windows-1252'?><Project/>"),
            Err(ReadError::UnsupportedFormat {
                identity: Some("XML encoding windows-1252".into())
            })
        );
        for ascii in ["us-ascii", "ASCII"] {
            let text = format!(
                "<?xml version='1.0' encoding='{ascii}'?>\
                 <Project xmlns='http://schemas.microsoft.com/project'/>"
            );
            assert!(recognized(&text).is_ok(), "{ascii}");
        }
        assert_eq!(
            recognized("<!DOCTYPE Project><Project/>"),
            Err(unreadable())
        );
        assert_eq!(recognized("<!-- open"), Err(unreadable()));
        assert_eq!(recognized("<Project xmlns="), Err(unreadable()));
    }

    #[test]
    fn utf16_input_decodes_with_its_byte_order_mark() {
        let text = "<Project xmlns='http://schemas.microsoft.com/project'/>";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        assert!(is_xml(&bytes));
        let source = Source::decode(&bytes);
        assert!(source.is_utf16() && source.invalid_at.is_none());
        assert!(recognize(&source).is_ok());

        let mut bytes = vec![0xFE, 0xFF];
        bytes.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        assert!(recognize(&Source::decode(&bytes)).is_ok());
    }

    #[test]
    fn the_xml_predicate_skips_whitespace_only() {
        assert!(is_xml(b" \r\n\t<a/>"));
        assert!(is_xml(b"\xEF\xBB\xBF<a/>"));
        assert!(!is_xml(b""));
        assert!(!is_xml(b"x<a/>"));
        assert!(!is_xml(b"\xD0\xCF\x11\xE0"));
    }
}
