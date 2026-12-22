//! Non-finite numbers, through the production task and resource readers.

use super::super::props::Props;
use super::super::test_support::single_record;
use super::super::{resource, task};
use super::*;
use crate::domain::Extended;
use crate::{Producer, ReadOptions};

const ID: i32 = 42;

/// What a reader made of the one record: its typed numbers and the rest.
struct Outcome {
    typed: Vec<(&'static str, Option<f64>)>,
    extended: Extended,
    diagnostics: Vec<Diagnostic>,
}

impl Outcome {
    fn number(&self, field: &Field) -> Option<f64> {
        if let Some((_, value)) = self.typed.iter().find(|(name, _)| *name == field.name) {
            return *value;
        }
        match self.extended.get(&field.key())? {
            Value::Number(raw)
            | Value::Work(Work { raw })
            | Value::Cost(Cost { raw })
            | Value::Units(Units { raw })
            | Value::Rate(Rate { raw, .. }) => Some(*raw),
            other => panic!("{}: {other:?}", field.name),
        }
    }
}

fn producer() -> Producer {
    Producer {
        application: "Microsoft.Project 14.0".into(),
        version: Some(14),
    }
}

fn put(map: &FieldMap, record: &mut [u8], name: &str, value: &[u8]) {
    let Storage::Fixed { block: 0, offset } = map.get(name).unwrap().storage else {
        panic!("{name} is not in the primary record");
    };
    record[offset..offset + value.len()].copy_from_slice(value);
}

/// Stores a finite, a NaN and an infinite value in every numeric field in turn.
/// The finite one must be read, the others dropped with one warning.
fn sweep(map: &FieldMap, base: &[u8], read: impl Fn(&[u8], &[(u16, &[u8])]) -> Outcome) {
    let (mut types, mut variable) = (Vec::new(), 0);
    for field in &map.fields {
        let numeric = ["NUMERIC", "WORK", "CURRENCY", "UNITS", "RATE"];
        if !numeric.contains(&field.data_type.as_str()) {
            continue;
        }
        for stored in [1.0, f64::NAN, f64::INFINITY] {
            let bytes = stored.to_le_bytes();
            let mut record = base.to_vec();
            let outcome = match field.storage {
                Storage::Fixed { block: 0, offset } => {
                    record[offset..offset + 8].copy_from_slice(&bytes);
                    read(&record, &[])
                }
                Storage::Fixed { .. } => panic!("{} needs a secondary record", field.name),
                Storage::Var { key } => {
                    variable += 1;
                    read(&record, &[(key, &bytes)])
                }
            };
            let reported: Vec<_> = outcome
                .diagnostics
                .iter()
                .filter(|item| item.message == NON_FINITE)
                .map(|item| (item.code, item.field.clone(), item.occurrences))
                .collect();
            let (value, warnings) = if stored.is_finite() {
                (Some(stored), Vec::new())
            } else {
                let warning = (DiagnosticCode::UnknownValue, Some(field.key()), 1);
                (None, vec![warning])
            };
            assert_eq!(outcome.number(field), value, "{} {stored}", field.name);
            assert_eq!(reported, warnings, "{} {stored}", field.name);
        }
        types.push(field.data_type.as_str());
    }
    for name in ["NUMERIC", "WORK", "CURRENCY"] {
        assert!(types.contains(&name), "{name}");
    }
    assert!(variable > 0);
}

#[test]
fn a_task_drops_and_reports_non_finite_numbers() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Task);
    let mut blank = vec![0; map.maximum(0)];
    put(&map, &mut blank, "UNIQUE_ID", &ID.to_le_bytes());
    // With no name and no dates the record is a null placeholder, which is
    // decoded too. Some of the dates are in the secondary record.
    let mut dated = blank.clone();
    put(&map, &mut dated, "CREATED", &[0xC0, 0x12, 0x10, 0x27]);
    for record in [blank, dated] {
        sweep(&map, &record, |record, variable| {
            // Three administrative rows precede the first task.
            let rows = [&[0; 47][..]; 4];
            let storage = Entity::Task.storage();
            let mut streams = single_record(storage, &rows, record, ID, variable);
            let mut meta = streams.0[&format!("{storage}/FixedMeta")][..16].to_vec();
            meta.extend([0; 4 * 92]);
            let secondary = vec![0; map.maximum(1)];
            streams.0.insert(format!("{storage}/Fixed2Meta"), meta);
            streams.0.insert(format!("{storage}/Fixed2Data"), secondary);
            let mut diagnostics = Diagnostics::default();
            let mut tasks = task::read_tasks(
                &mut streams,
                &Props::default(),
                &producer(),
                0,
                &ReadOptions::default(),
                &mut diagnostics,
            )
            .unwrap();
            assert_eq!(tasks.len(), 1);
            let task = tasks.remove(0);
            Outcome {
                typed: vec![
                    ("WORK", task.work.map(|value| value.raw)),
                    ("COST", task.cost.map(|value| value.raw)),
                    ("FIXED_COST", task.fixed_cost.map(|value| value.raw)),
                ],
                extended: task.extended,
                diagnostics: diagnostics.finish(),
            }
        });
    }
}

#[test]
fn a_resource_drops_and_reports_non_finite_numbers() {
    let map = FieldMap::for_entity(&Props::default(), Entity::Resource);
    let mut record = vec![0; map.maximum(0)];
    put(&map, &mut record, "UNIQUE_ID", &ID.to_le_bytes());
    sweep(&map, &record, |record, variable| {
        let storage = Entity::Resource.storage();
        let mut diagnostics = Diagnostics::default();
        let mut resources = resource::read_resources(
            &mut single_record(storage, &[&[0; 37]], record, ID, variable),
            &Props::default(),
            &[],
            &producer(),
            0,
            &ReadOptions::default(),
            &mut diagnostics,
        )
        .unwrap();
        assert_eq!(resources.len(), 1);
        let item = resources.remove(0);
        Outcome {
            typed: vec![
                ("MAX_UNITS", item.max_units.map(|value| value.raw)),
                ("PEAK", item.peak_units.map(|value| value.raw)),
                ("STANDARD_RATE", item.standard_rate.map(|value| value.raw)),
                ("OVERTIME_RATE", item.overtime_rate.map(|value| value.raw)),
                ("COST_PER_USE", item.cost_per_use.map(|value| value.raw)),
                ("WORK", item.work.map(|value| value.raw)),
                ("ACTUAL_WORK", item.actual_work.map(|value| value.raw)),
                ("REMAINING_WORK", item.remaining_work.map(|value| value.raw)),
                ("OVERTIME_WORK", item.overtime_work.map(|value| value.raw)),
                ("COST", item.cost.map(|value| value.raw)),
                ("ACTUAL_COST", item.actual_cost.map(|value| value.raw)),
                ("REMAINING_COST", item.remaining_cost.map(|value| value.raw)),
            ],
            extended: item.extended,
            diagnostics: diagnostics.finish(),
        }
    });
}
