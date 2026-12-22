//! The child elements of one MSPDI entity element.
//!
//! An entity's readers take base properties by element name. Whatever is left
//! is either a simple element, which lands in `extended` under
//! `FieldKey::Element` as text, or a nested structure, which is reported once
//! per element kind as `OpaqueContent` unless a reader took it.

use super::{scalars, Ctx};
use crate::domain::{BaseUnit, Duration, Extended, FieldKey, Value};
use crate::{DiagnosticCode, EntityRef, FormatId, ReadOptions, Severity};
use roxmltree::Node;
use std::borrow::Cow;

pub(super) fn element_key(name: &str) -> FieldKey {
    FieldKey::Element {
        format: FormatId::Mspdi,
        name: name.to_owned(),
    }
}

/// The child elements of `node` whose local name is `name`.
pub(super) fn children<'a, 'input: 'a>(
    node: Node<'a, 'input>,
    name: &'a str,
) -> impl Iterator<Item = Node<'a, 'input>> + 'a {
    node.children()
        .filter(move |child| child.is_element() && child.tag_name().name() == name)
}

/// The text of the first child element named `name`, when it is not empty.
pub(super) fn child_text<'a>(node: Node<'a, '_>, name: &str) -> Option<Cow<'a, str>> {
    node.children()
        .find(|child| child.is_element() && child.tag_name().name() == name)
        .and_then(text)
}

/// An element's text, when it is not blank. A comment or processing
/// instruction splits the text into several nodes; they are joined, so no
/// part is lost. The common single-node case borrows.
fn text<'a>(node: Node<'a, '_>) -> Option<Cow<'a, str>> {
    let mut parts = node
        .children()
        .filter_map(|child| child.is_text().then(|| child.text()).flatten());
    let first = parts.next()?;
    let text = match parts.next() {
        None => Cow::Borrowed(first),
        Some(second) => {
            let mut joined = String::from(first);
            joined.push_str(second);
            parts.for_each(|part| joined.push_str(part));
            Cow::Owned(joined)
        }
    };
    (!text.trim().is_empty()).then_some(text)
}

/// The end of a message about a value that could not be read: it stays in
/// `extended` only when unknown fields are preserved.
pub(super) fn kept_as_text(options: &ReadOptions) -> &'static str {
    if options.preserve_unknown_fields {
        "it is kept as text"
    } else {
        "it is dropped, because unknown fields are not preserved"
    }
}

struct Entry<'a, 'input> {
    name: &'a str,
    node: Node<'a, 'input>,
    taken: bool,
}

pub(super) struct Fields<'a, 'input> {
    path: String,
    entity: Option<EntityRef>,
    simple: Vec<Entry<'a, 'input>>,
    nested: Vec<Node<'a, 'input>>,
}

impl<'a, 'input> Fields<'a, 'input> {
    /// Splits the children of `node` into simple and nested elements. A
    /// repeated simple element keeps its first value and is reported as
    /// `DuplicateKey`.
    pub(super) fn collect(
        node: Node<'a, 'input>,
        path: String,
        entity: Option<EntityRef>,
        ctx: &mut Ctx<'_>,
    ) -> Self {
        let mut simple: Vec<Entry<'a, 'input>> = Vec::new();
        let mut nested = Vec::new();
        for child in node.children().filter(Node::is_element) {
            let name = child.tag_name().name();
            if child.children().any(|grandchild| grandchild.is_element()) {
                nested.push(child);
            } else if simple.iter().any(|entry| entry.name == name) {
                ctx.report(
                    Severity::Warning,
                    DiagnosticCode::DuplicateKey,
                    child,
                    &path,
                    entity.clone(),
                    Some(element_key(name)),
                    format!("repeated element {name}; the first value is kept"),
                );
            } else {
                simple.push(Entry {
                    name,
                    node: child,
                    taken: false,
                });
            }
        }
        Self {
            path,
            entity,
            simple,
            nested,
        }
    }

    /// Takes the nested elements named `name`, so they are not reported as
    /// opaque.
    pub(super) fn nested(&mut self, name: &str) -> Vec<Node<'a, 'input>> {
        let (taken, kept) = std::mem::take(&mut self.nested)
            .into_iter()
            .partition(|node| node.tag_name().name() == name);
        self.nested = kept;
        taken
    }

    /// Takes a simple element's text; empty text is absent.
    pub(super) fn text(&mut self, name: &str) -> Option<Cow<'a, str>> {
        let entry = self.simple.iter_mut().find(|entry| entry.name == name)?;
        entry.taken = true;
        text(entry.node)
    }

    pub(super) fn string(&mut self, name: &str) -> Option<String> {
        self.text(name).map(Cow::into_owned)
    }

    /// Takes a simple element through `parse`. A value that does not parse is
    /// reported as `UnknownValue` and left in place, so it lands in
    /// `extended` as text when unknown fields are preserved.
    pub(super) fn parse<T>(
        &mut self,
        name: &str,
        ctx: &mut Ctx<'_>,
        parse: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let entry = self.simple.iter_mut().find(|entry| entry.name == name)?;
        let Some(text) = text(entry.node) else {
            entry.taken = true;
            return None;
        };
        if let Some(value) = parse(&text) {
            entry.taken = true;
            return Some(value);
        }
        let node = entry.node;
        ctx.report(
            Severity::Warning,
            DiagnosticCode::UnknownValue,
            node,
            &self.path,
            self.entity.clone(),
            Some(element_key(name)),
            format!(
                "{name} value could not be read; {}",
                kept_as_text(ctx.options)
            ),
        );
        None
    }

    /// Reports a decoded value with no known meaning as `UnknownValue`; the
    /// element is consumed, like a known one.
    pub(super) fn unknown(&self, name: &str, ctx: &mut Ctx<'_>, message: &str) {
        if let Some(entry) = self.simple.iter().find(|entry| entry.name == name) {
            ctx.report(
                Severity::Warning,
                DiagnosticCode::UnknownValue,
                entry.node,
                &self.path,
                self.entity.clone(),
                Some(element_key(name)),
                message,
            );
        }
    }

    /// Puts a taken element back, so it lands in `extended`.
    pub(super) fn keep(&mut self, name: &str) {
        if let Some(entry) = self.simple.iter_mut().find(|entry| entry.name == name) {
            entry.taken = false;
        }
    }

    pub(super) fn integer(&mut self, name: &str, ctx: &mut Ctx<'_>) -> Option<i64> {
        self.parse(name, ctx, scalars::integer)
    }

    pub(super) fn id(&mut self, name: &str, ctx: &mut Ctx<'_>) -> Option<i32> {
        self.parse(name, ctx, |text| {
            scalars::integer(text).and_then(|value| i32::try_from(value).ok())
        })
    }

    pub(super) fn boolean(&mut self, name: &str, ctx: &mut Ctx<'_>) -> Option<bool> {
        self.parse(name, ctx, scalars::boolean)
    }

    pub(super) fn date(&mut self, name: &str, ctx: &mut Ctx<'_>) -> Option<crate::DateTime> {
        self.parse(name, ctx, scalars::date_time)
    }

    pub(super) fn code(&mut self, name: &str, ctx: &mut Ctx<'_>) -> Option<i16> {
        self.parse(name, ctx, scalars::code)
    }

    /// An ISO 8601 duration element scaled by its format element.
    pub(super) fn duration(
        &mut self,
        name: &str,
        format: &str,
        default: i16,
        ctx: &mut Ctx<'_>,
    ) -> Option<Duration> {
        let code = self.code(format, ctx).unwrap_or(default);
        let value = self.parse(name, ctx, |text| scalars::duration(text, code));
        self.check_unit(name, value, ctx)
    }

    fn check_unit(
        &self,
        name: &str,
        value: Option<Duration>,
        ctx: &mut Ctx<'_>,
    ) -> Option<Duration> {
        if value.is_some_and(|value| matches!(value.unit.base, BaseUnit::Unknown(_))) {
            self.unknown(name, ctx, "unknown duration unit retained as a raw code");
        }
        value
    }

    /// An integer count of tenths of a minute scaled by its format element.
    pub(super) fn tenths(
        &mut self,
        name: &str,
        format: Option<&str>,
        default: i16,
        ctx: &mut Ctx<'_>,
    ) -> Option<Duration> {
        let code = format
            .and_then(|format| self.code(format, ctx))
            .unwrap_or(default);
        let value = self.parse(name, ctx, |text| scalars::tenths(text, code));
        self.check_unit(name, value, ctx)
    }

    /// The remaining simple elements as `Element` keys with text values, in
    /// document order, and one `OpaqueContent` per remaining nested kind.
    pub(super) fn finish(self, ctx: &mut Ctx<'_>) -> Extended {
        let mut extended = Extended::default();
        for nested in &self.nested {
            let name = nested.tag_name().name();
            ctx.report(
                Severity::Info,
                DiagnosticCode::OpaqueContent,
                *nested,
                &format!("{}/{name}", self.path),
                None,
                None,
                format!("{name} is not decoded"),
            );
        }
        if !ctx.options.preserve_unknown_fields {
            return extended;
        }
        for entry in self.simple.iter().filter(|entry| !entry.taken) {
            if let Some(text) = text(entry.node) {
                extended.insert(element_key(entry.name), Value::Text(text.into_owned()));
            }
        }
        extended
    }
}
