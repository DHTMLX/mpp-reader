//! Control characters XML 1.0 forbids.
//!
//! XML 1.0 allows no C0 control character other than tab, line feed and
//! carriage return, neither raw nor as a character reference (`&#x0B;`), and
//! `roxmltree` rejects the whole document on one. Before parsing, each such
//! character, and each reference to one, is replaced with a space, so a file
//! with one bad note still reads. The reader reports the replacements in one
//! aggregated `Warning`.
//!
//! A raw control character is one byte, so its space keeps every offset. A
//! reference is longer than its space; [`Cleaned::original`] maps a position
//! in the cleaned text back to the source text.

use std::borrow::Cow;

/// The source text with forbidden control characters replaced.
pub(super) struct Cleaned<'t> {
    pub(super) text: Cow<'t, str>,
    /// How many characters and references were replaced.
    pub(super) replaced: usize,
    /// The source text position of the first replacement.
    pub(super) first: Option<usize>,
    /// For each replaced reference: the position in `text` just after its
    /// space, and the bytes removed up to and including it.
    shifts: Vec<(usize, usize)>,
}

impl<'t> Cleaned<'t> {
    pub(super) fn new(text: &'t str) -> Self {
        let edits = edits(text.as_bytes());
        let Some(&(first, _)) = edits.first() else {
            return Self {
                text: Cow::Borrowed(text),
                replaced: 0,
                first: None,
                shifts: Vec::new(),
            };
        };
        let mut cleaned = String::with_capacity(text.len());
        let mut shifts = Vec::new();
        let mut removed = 0;
        let mut at = 0;
        for &(start, end) in &edits {
            cleaned.push_str(&text[at..start]);
            cleaned.push(' ');
            if end - start > 1 {
                removed += end - start - 1;
                shifts.push((cleaned.len(), removed));
            }
            at = end;
        }
        cleaned.push_str(&text[at..]);
        Self {
            text: Cow::Owned(cleaned),
            replaced: edits.len(),
            first: Some(first),
            shifts,
        }
    }

    /// The source text position of position `at` in the cleaned text.
    pub(super) fn original(&self, at: usize) -> usize {
        let index = self.shifts.partition_point(|(end, _)| *end <= at);
        at + index.checked_sub(1).map_or(0, |index| self.shifts[index].1)
    }
}

/// Whether XML 1.0 forbids the character `value` everywhere.
fn forbidden(value: u32) -> bool {
    value < 0x20 && !matches!(value, 0x09 | 0x0A | 0x0D)
}

/// The byte ranges to replace, in order. Raw control characters count
/// everywhere; references count outside comments, CDATA sections and
/// processing instructions, where `&#…;` is literal text.
fn edits(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut edits = Vec::new();
    let mut literal_until: Option<&[u8]> = None;
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if forbidden(u32::from(bytes[at])) {
            edits.push((at, at + 1));
            at += 1;
            continue;
        }
        if let Some(end) = literal_until {
            if rest.starts_with(end) {
                literal_until = None;
                at += end.len();
            } else {
                at += 1;
            }
            continue;
        }
        if rest.starts_with(b"<!--") {
            literal_until = Some(b"-->");
            at += 4;
        } else if rest.starts_with(b"<![CDATA[") {
            literal_until = Some(b"]]>");
            at += 9;
        } else if rest.starts_with(b"<?") {
            literal_until = Some(b"?>");
            at += 2;
        } else if let Some(length) = control_reference(rest) {
            edits.push((at, at + length));
            at += length;
        } else {
            at += 1;
        }
    }
    edits
}

/// The length of a character reference at the start of `text` that names a
/// forbidden control character.
fn control_reference(text: &[u8]) -> Option<usize> {
    let body = text.strip_prefix(b"&#")?;
    let (digits, radix, prefix) = match body.strip_prefix(b"x") {
        Some(hex) => (hex, 16, 3),
        None => (body, 10, 2),
    };
    // Eight digits hold any character; the bound keeps the scan linear.
    let length = digits.iter().take(9).position(|byte| *byte == b';')?;
    let value = std::str::from_utf8(&digits[..length]).ok()?;
    if value.is_empty() || !value.chars().all(|c| c.is_digit(radix)) {
        return None;
    }
    let value = u32::from_str_radix(value, radix).ok()?;
    forbidden(value).then_some(prefix + length + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controls_and_their_references_become_spaces() {
        let cleaned = Cleaned::new("<a>x\u{0B}y&#x0B;z&#11;w&#x000c;\tv&#10;&#x41;</a>");
        assert_eq!(cleaned.text, "<a>x y z w \tv&#10;&#x41;</a>");
        assert_eq!((cleaned.replaced, cleaned.first), (4, Some(4)));
    }

    #[test]
    fn references_stay_literal_in_comments_cdata_and_instructions() {
        let text = "<a><!-- &#x0B; --><![CDATA[&#11;]]><?p &#1;?>&#1;</a>";
        let cleaned = Cleaned::new(text);
        assert_eq!(
            cleaned.text,
            "<a><!-- &#x0B; --><![CDATA[&#11;]]><?p &#1;?> </a>"
        );
        let raw = Cleaned::new("<a><![CDATA[\u{01}]]></a>");
        assert_eq!(raw.text, "<a><![CDATA[ ]]></a>");
    }

    #[test]
    fn positions_map_back_to_the_source() {
        let cleaned = Cleaned::new("a&#11;b&#x0B;c\u{01}d");
        assert_eq!(cleaned.text, "a b c d");
        let source = "a&#11;b&#x0B;c\u{01}d";
        for (at, character) in cleaned.text.char_indices().filter(|(_, c)| *c != ' ') {
            assert_eq!(&source[cleaned.original(at)..][..1], character.to_string());
        }
        assert_eq!(cleaned.original(1), 1);
        assert_eq!(cleaned.original(3), 7);
    }

    #[test]
    fn clean_text_is_borrowed() {
        let cleaned = Cleaned::new("<a>&amp;&#x20;\r\n\t</a>");
        assert!(matches!(cleaned.text, Cow::Borrowed(_)));
        assert_eq!((cleaned.replaced, cleaned.first), (0, None));
    }
}
