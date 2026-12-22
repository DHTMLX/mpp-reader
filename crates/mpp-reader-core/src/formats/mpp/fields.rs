//! Field access shared by every entity that is described by a runtime field map.
//!
//! The reader resolves a mapped field to bytes in the primary fixed record, the
//! secondary fixed record, or a `Var2Data` payload, and decodes it according to
//! the descriptor's data type. Nothing here is entity-specific beyond the
//! `Entity` value it carries for diagnostics.

#[cfg(test)]
mod tests;

use super::entity::Entity;
use super::fieldmap::{Field, FieldMap, Storage};
use super::scalars;
use super::table::{VarMeta, VarPayload};
use crate::diagnostic::Diagnostics;
use crate::domain::{Cost, Duration, Rate, Units, Value, Work};
use crate::{Diagnostic, DiagnosticCode, Severity};

/// Duration unit code 7, days, used when a duration field has no unit field.
pub(crate) const DEFAULT_DURATION_UNIT: i16 = 7;

/// The message for a NaN or infinity, which no property carries.
pub(crate) const NON_FINITE: &str = "non-finite number dropped; the value is left absent";

pub(crate) struct FieldReader<'a> {
    map: &'a FieldMap,
    entity: Entity,
    primary: &'a [u8],
    secondary: Option<&'a [u8]>,
    primary_meta: &'a [u8],
    secondary_meta: Option<&'a [u8]>,
    var_meta: &'a VarMeta,
    var_data: &'a [u8],
    owner: i32,
    primary_offset: Option<usize>,
    secondary_offset: Option<usize>,
}

pub(crate) struct RowBytes<'a> {
    pub(crate) primary: &'a [u8],
    pub(crate) secondary: Option<&'a [u8]>,
    pub(crate) primary_meta: &'a [u8],
    pub(crate) secondary_meta: Option<&'a [u8]>,
    pub(crate) primary_offset: Option<usize>,
    pub(crate) secondary_offset: Option<usize>,
}

pub(crate) struct VariableBytes<'a> {
    pub(crate) meta: &'a VarMeta,
    pub(crate) data: &'a [u8],
}

impl<'a> FieldReader<'a> {
    pub(crate) fn new(
        map: &'a FieldMap,
        entity: Entity,
        row: RowBytes<'a>,
        variable: VariableBytes<'a>,
        owner: i32,
    ) -> Self {
        Self {
            map,
            entity,
            primary: row.primary,
            secondary: row.secondary,
            primary_meta: row.primary_meta,
            secondary_meta: row.secondary_meta,
            var_meta: variable.meta,
            var_data: variable.data,
            owner,
            primary_offset: row.primary_offset,
            secondary_offset: row.secondary_offset,
        }
    }

    /// Rebinds the reader to `owner`, the identity used for variable-data
    /// lookups and diagnostics, once that identity has been decoded.
    pub(crate) fn with_owner(mut self, owner: i32) -> Self {
        self.owner = owner;
        self
    }

    pub(crate) fn primary_meta(&self) -> &'a [u8] {
        self.primary_meta
    }

    /// The primary-metadata bit of field `id`, at `fallback` when the file
    /// stores no field map. The bitmap follows the row's eight-byte header.
    pub(crate) fn meta_bit(&self, id: u32, fallback: usize) -> Option<bool> {
        const BITMAP_AT: usize = 8;
        let position = self.map.position(id).unwrap_or(fallback);
        let byte = self.primary_meta.get(BITMAP_AT + position / 8)?;
        Some(byte & (1 << (position % 8)) != 0)
    }

    pub(crate) fn secondary_meta(&self) -> Option<&'a [u8]> {
        self.secondary_meta
    }

    pub(crate) fn fields(&self) -> &[Field] {
        &self.map.fields
    }

    pub(crate) fn field_key(&self, name: &str) -> Option<crate::FieldKey> {
        self.map.get(name).map(Field::key)
    }

    pub(crate) fn is_readable(&self, name: &str) -> bool {
        let Some(field) = self.map.get(name) else {
            return false;
        };
        match field.storage {
            Storage::Fixed { block, offset } => {
                let record = if block == 0 {
                    Some(self.primary)
                } else {
                    self.secondary
                };
                record.is_some_and(|record| {
                    offset
                        .checked_add(field.width)
                        .is_some_and(|end| record.get(offset..end).is_some())
                })
            }
            Storage::Var { key } => !matches!(
                self.var_meta.payload_state(self.var_data, self.owner, key),
                VarPayload::Truncated { .. }
            ),
        }
    }

    /// Reports every mapped field this row cannot supply (§19): a field outside its record loses data and is not silently
    /// treated as absent.
    pub(crate) fn report_invalid_fields(&self, diagnostics: &mut Diagnostics) {
        let storage = self.entity.storage();
        for field in &self.map.fields {
            let issue = match field.storage {
                Storage::Fixed { block, offset } => {
                    let (record, base, stream) = if block == 0 {
                        (Some(self.primary), self.primary_offset, "FixedData")
                    } else {
                        (self.secondary, self.secondary_offset, "Fixed2Data")
                    };
                    record.and_then(|record| {
                        let end = offset.checked_add(field.width);
                        (!end.is_some_and(|end| record.get(offset..end).is_some())).then(|| {
                            (
                                format!("{storage}/{stream}"),
                                base.and_then(|base| base.checked_add(offset)),
                                format!(
                                    "mapped {} field exceeds its fixed record",
                                    self.entity.label()
                                ),
                            )
                        })
                    })
                }
                Storage::Var { key } => {
                    match self.var_meta.payload_state(self.var_data, self.owner, key) {
                        VarPayload::Truncated { offset } => Some((
                            format!("{storage}/Var2Data"),
                            Some(offset),
                            format!(
                                "mapped {} field points to a truncated variable payload",
                                self.entity.label()
                            ),
                        )),
                        VarPayload::Absent | VarPayload::Value(_) => None,
                    }
                }
            };
            let Some((stream, offset, message)) = issue else {
                continue;
            };
            diagnostics.push(Diagnostic {
                severity: Severity::Error,
                code: DiagnosticCode::RecordTruncated,
                stream: Some(stream),
                offset: offset.map(|value| value as u64),
                entity: Some(self.entity.reference(self.owner)),
                field: Some(field.key()),
                occurrences: 1,
                message,
            });
        }
    }

    /// Reports every mapped number that [`scalars::f64`] drops because it is not
    /// finite. Runs for every decoded row, null placeholders included.
    pub(crate) fn report_non_finite(&self, diagnostics: &mut Diagnostics) {
        for field in &self.map.fields {
            let numeric = matches!(
                field.data_type.as_str(),
                "NUMERIC" | "WORK" | "CURRENCY" | "UNITS" | "RATE"
            );
            if numeric && self.field_bytes(field).is_some_and(scalars::is_non_finite) {
                diagnostics.push(Diagnostic {
                    severity: Severity::Warning,
                    code: DiagnosticCode::UnknownValue,
                    stream: Some(self.entity.storage().into()),
                    offset: None,
                    entity: Some(self.entity.reference(self.owner)),
                    field: Some(field.key()),
                    occurrences: 1,
                    message: NON_FINITE.into(),
                });
            }
        }
    }

    pub(crate) fn bytes(&self, name: &str) -> Option<&'a [u8]> {
        self.field_bytes(self.map.get(name)?)
    }

    pub(crate) fn integer(&self, name: &str) -> Option<i32> {
        scalars::i32(self.bytes(name)?)
    }

    pub(crate) fn short(&self, name: &str) -> Option<i16> {
        scalars::i16(self.bytes(name)?)
    }

    pub(crate) fn number(&self, name: &str) -> Option<f64> {
        scalars::f64(self.bytes(name)?)
    }

    pub(crate) fn text(&self, name: &str) -> Option<String> {
        Some(scalars::utf16(self.bytes(name)?))
    }

    pub(crate) fn date(&self, name: &str) -> Option<crate::DateTime> {
        scalars::compact_timestamp(self.bytes(name)?)
    }

    pub(crate) fn duration(&self, name: &str) -> Option<Duration> {
        let field = self.map.get(name)?;
        let raw = scalars::i32(self.field_bytes(field)?)?;
        scalars::duration(
            i64::from(raw),
            self.unit_code(field).unwrap_or(DEFAULT_DURATION_UNIT),
        )
    }

    pub(crate) fn work(&self, name: &str) -> Option<Work> {
        self.number(name).map(|raw| Work { raw })
    }

    pub(crate) fn cost(&self, name: &str) -> Option<Cost> {
        self.number(name).map(|raw| Cost { raw })
    }

    pub(crate) fn units(&self, name: &str) -> Option<Units> {
        self.number(name).map(|raw| Units { raw })
    }

    pub(crate) fn rate(&self, name: &str) -> Option<Rate> {
        let field = self.map.get(name)?;
        let raw = scalars::f64(self.field_bytes(field)?)?;
        Some(Rate {
            raw,
            unit: scalars::rate_unit(self.unit_code(field).unwrap_or(-1)),
        })
    }

    pub(crate) fn value(&self, field: &Field) -> Option<Value> {
        let raw = self.field_bytes(field)?;
        match field.data_type.as_str() {
            "STRING" => Some(Value::Text(scalars::utf16(raw))),
            "NOTES" | "BINARY" => Some(Value::Binary(raw.to_vec())),
            "GUID" => scalars::guid(raw).map(Value::Guid),
            "DATE" => scalars::compact_timestamp(raw).map(Value::Date),
            "INTEGER" => scalars::i32(raw).map(|value| Value::Integer(i64::from(value))),
            "SHORT"
            | "CONSTRAINT"
            | "PERCENTAGE"
            | "PRIORITY"
            | "TASK_TYPE"
            | "TIME_UNITS"
            | "ACCRUE"
            | "EARNED_VALUE_METHOD"
            | "RATE_UNITS"
            | "WORK_UNITS"
            | "WORKGROUP"
            | "BOOKING_TYPE"
            | "RESOURCE_REQUEST_TYPE" => {
                scalars::i16(raw).map(|value| Value::Integer(i64::from(value)))
            }
            "BOOLEAN" => scalars::i16(raw).map(|value| Value::Flag(value != 0)),
            "NUMERIC" => scalars::f64(raw).map(Value::Number),
            "WORK" => scalars::f64(raw).map(|raw| Value::Work(Work { raw })),
            "CURRENCY" => scalars::f64(raw).map(|raw| Value::Cost(Cost { raw })),
            "UNITS" => scalars::f64(raw).map(|raw| Value::Units(Units { raw })),
            "RATE" => scalars::f64(raw).map(|value| {
                Value::Rate(Rate {
                    raw: value,
                    unit: scalars::rate_unit(self.unit_code(field).unwrap_or(-1)),
                })
            }),
            "DURATION" => {
                let value = scalars::i32(raw)?;
                scalars::duration(
                    i64::from(value),
                    self.unit_code(field).unwrap_or(DEFAULT_DURATION_UNIT),
                )
                .map(Value::Duration)
            }
            _ => Some(Value::Binary(raw.to_vec())),
        }
    }

    /// Finds the unit code that scales a duration or rate field. The descriptor
    /// names its unit field where the appendices record one; otherwise the
    /// `<NAME>_UNITS` convention that resource rates use applies.
    fn unit_code(&self, field: &Field) -> Option<i16> {
        field
            .units_field
            .as_deref()
            .and_then(|name| self.short(name))
            .or_else(|| self.short(&format!("{}_UNITS", field.name)))
    }

    fn field_bytes(&self, field: &Field) -> Option<&'a [u8]> {
        match field.storage {
            Storage::Fixed { block, offset } => {
                let record = if block == 0 {
                    self.primary
                } else {
                    self.secondary?
                };
                let end = offset.checked_add(field.width)?;
                record.get(offset..end)
            }
            Storage::Var { key } => self.var_meta.payload(self.var_data, self.owner, key),
        }
    }
}
