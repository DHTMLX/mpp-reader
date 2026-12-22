//! Cross-format parity: `read(NN.mpp)` against `read(NN.xml)`, the XML saved
//! by Project from the same file.
//!
//! Both sides are serialized to JSON and compared entity by entity, matched by
//! UID. Every property is compared exactly (binary64 values within a relative
//! 1e-9), except where a rule below says otherwise.

use mpp_reader::{read, Decoded};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn decode(name: &str) -> Value {
    let decoded: Decoded = read(&fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    // Row "source, diagnostics": not compared.
    serde_json::to_value(&decoded.project).unwrap()
}

/// MPP-only tasks that stand for another project's task (row "external-task
/// placeholders").
fn placeholders(name: &str) -> &'static [i64] {
    match name {
        "08_advanced_compatibility" => &[35],
        "08_external_dependency_source" => &[5],
        _ => &[],
    }
}

struct Parity {
    differences: Vec<String>,
}

impl Parity {
    fn run(name: &str) -> Vec<String> {
        let mpp = decode(&format!("{name}.mpp"));
        let xml = decode(&format!("{name}.xml"));
        let mut parity = Parity {
            differences: Vec::new(),
        };
        parity.properties(&mpp, &xml);
        let excluded = placeholders(name);
        parity.tasks(&mpp, &xml, excluded);
        parity.relations(&mpp, &xml, excluded);
        parity.calendars(&mpp, &xml);
        parity.resources(name, &mpp, &xml);
        parity.assignments(&mpp, &xml);
        parity.differences
    }

    fn properties(&mut self, mpp: &Value, xml: &Value) {
        let mut mpp = mpp["properties"].clone();
        let mut xml = xml["properties"].clone();
        for side in [&mut mpp, &mut xml] {
            common(side);
        }
        // Row "title": compared when both are set.
        both_or_neither(&mut mpp, &mut xml, "title");
        self.compare("properties", &mpp, &xml);
    }

    fn tasks(&mut self, mpp: &Value, xml: &Value, excluded: &[i64]) {
        let mut mpp_tasks: Vec<Value> = entities(mpp, "tasks");
        let xml_tasks: Vec<Value> = entities(xml, "tasks");
        // Row "external-task placeholders": the tasks after a placeholder
        // have their display ID shifted by one per placeholder.
        let shifts: Vec<i64> = mpp_tasks
            .iter()
            .filter(|task| excluded.contains(&id(task)))
            .filter_map(|task| task["display_id"].as_i64())
            .collect();
        mpp_tasks.retain(|task| !excluded.contains(&id(task)));
        for task in &mut mpp_tasks {
            if let Some(display) = task["display_id"].as_i64() {
                let shift = shifts.iter().filter(|at| **at < display).count() as i64;
                task["display_id"] = Value::from(display - shift);
            }
        }
        let order = |tasks: &[Value]| tasks.iter().map(id).collect::<Vec<_>>();
        if order(&mpp_tasks) != order(&xml_tasks) {
            self.differences.push(format!(
                "task order: mpp {:?}, xml {:?}",
                order(&mpp_tasks),
                order(&xml_tasks)
            ));
        }
        let mut mpp_by_id = by_id(mpp_tasks);
        let mut xml_by_id = by_id(xml_tasks);
        for (uid, mpp_task) in mpp_by_id.iter_mut() {
            let Some(xml_task) = xml_by_id.get_mut(uid) else {
                continue;
            };
            for side in [&mut *mpp_task, &mut *xml_task] {
                common(side);
                // Row "Task::open": not in MSPDI.
                remove(side, "open");
            }
            if *uid == 0 {
                // Rows "name of task UID 0" and "Task::wbs".
                both_or_neither(mpp_task, xml_task, "name");
                remove(mpp_task, "wbs");
                remove(xml_task, "wbs");
            } else if mpp_task.get("wbs").is_none() {
                // Row "Task::wbs": compared when MPP has a value.
                remove(xml_task, "wbs");
            }
        }
        self.compare_maps("task", &mpp_by_id, &xml_by_id);
    }

    fn relations(&mut self, mpp: &Value, xml: &Value, excluded: &[i64]) {
        // Row "relations": a set keyed by `(from, to)`; `id` and order are
        // not compared.
        let keyed = |project: &Value| {
            entities(project, "relations")
                .into_iter()
                .filter(|relation| {
                    !excluded.contains(&relation["from"].as_i64().unwrap_or_default())
                        && !excluded.contains(&relation["to"].as_i64().unwrap_or_default())
                })
                .map(|mut relation| {
                    let key = format!("{}->{}", relation["from"], relation["to"]);
                    remove(&mut relation, "id");
                    strip_extended(&mut relation);
                    (key, relation)
                })
                .collect::<BTreeMap<_, _>>()
        };
        self.compare_maps("relation", &keyed(mpp), &keyed(xml));
    }

    fn calendars(&mut self, mpp: &Value, xml: &Value) {
        let mut mpp_calendars = entities(mpp, "calendars");
        // Row "calendar set": the calendar of placeholder resource 0.
        mpp_calendars.retain(|calendar| calendar["resource"].as_i64() != Some(0));
        let mut mpp_by_id = by_id(mpp_calendars);
        let mut xml_by_id = by_id(entities(xml, "calendars"));
        for calendars in [&mut mpp_by_id, &mut xml_by_id] {
            for calendar in calendars.values_mut() {
                common(calendar);
                if calendar.get("resource").is_some() {
                    // Row "resource calendar name".
                    remove(calendar, "name");
                }
                if calendar.get("base").is_none() {
                    // Row "base calendar inherited".
                    for day in calendar["week"].as_array_mut().into_iter().flatten() {
                        remove(day, "inherited");
                    }
                }
            }
        }
        self.compare_maps("calendar", &mpp_by_id, &xml_by_id);
    }

    fn resources(&mut self, name: &str, mpp: &Value, xml: &Value) {
        let mut mpp_by_id = by_id(entities(mpp, "resources"));
        let mut xml_by_id = by_id(entities(xml, "resources"));
        for (uid, mpp_resource) in mpp_by_id.iter_mut() {
            let Some(xml_resource) = xml_by_id.get_mut(uid) else {
                continue;
            };
            for side in [&mut *mpp_resource, &mut *xml_resource] {
                common(side);
                // Rows "available_from / available_to" and "peak_units".
                for key in ["available_from", "available_to", "peak_units"] {
                    remove(side, key);
                }
            }
            if name == "13_costs" {
                // Bob's base rate is out of date: the `.mpp` stores the rate
                // before the last change of table A, Project's XML has the
                // rate in force on the day it was saved.
                if *uid == 2 {
                    remove(mpp_resource, "standard_rate");
                    remove(xml_resource, "standard_rate");
                }
                // The `.mpp` stores 0: Project's save of an imported file does
                // not write the roll-up, its XML does.
                for key in ["cost", "remaining_cost"] {
                    if mpp_resource[key]["raw"].as_f64() == Some(0.0) {
                        remove(mpp_resource, key);
                        remove(xml_resource, key);
                    }
                }
            }
            match mpp_resource["kind"].as_str() {
                Some("material") => {
                    // Row "material resource max_units, overtime_rate".
                    both_or_neither(mpp_resource, xml_resource, "max_units");
                    both_or_neither(mpp_resource, xml_resource, "overtime_rate");
                }
                Some("cost") => {
                    // Row "cost resource work, cost, max_units, rates".
                    for key in COST_RESOURCE_SUSPECTS {
                        remove(mpp_resource, key);
                        remove(xml_resource, key);
                    }
                }
                _ => {}
            }
        }
        self.compare_maps("resource", &mpp_by_id, &xml_by_id);
    }

    fn assignments(&mut self, mpp: &Value, xml: &Value) {
        let cost_resources: Vec<i64> = entities(mpp, "resources")
            .iter()
            .filter(|resource| resource["kind"] == "cost")
            .map(id)
            .collect();
        let mut mpp_by_id = by_id(entities(mpp, "assignments"));
        let mut xml_by_id = by_id(entities(xml, "assignments"));
        for (uid, mpp_assignment) in mpp_by_id.iter_mut() {
            let Some(xml_assignment) = xml_by_id.get_mut(uid) else {
                continue;
            };
            for side in [&mut *mpp_assignment, &mut *xml_assignment] {
                common(side);
            }
            // Row "Assignment::overtime_work": MPP absent ≡ zero.
            if mpp_assignment.get("overtime_work").is_none()
                && xml_assignment["overtime_work"]["raw"].as_f64() == Some(0.0)
            {
                remove(xml_assignment, "overtime_work");
            }
            let resource = mpp_assignment["resource"].as_i64().unwrap_or_default();
            if cost_resources.contains(&resource) {
                // Rows "cost-resource assignment units, delay" and
                // "cost-resource assignment leveling_delay".
                both_or_neither(mpp_assignment, xml_assignment, "units");
                both_or_neither(mpp_assignment, xml_assignment, "delay");
                remove(mpp_assignment, "leveling_delay");
                remove(xml_assignment, "leveling_delay");
            }
        }
        self.compare_maps("assignment", &mpp_by_id, &xml_by_id);
    }

    fn compare_maps<K: Ord + std::fmt::Display>(
        &mut self,
        label: &str,
        mpp: &BTreeMap<K, Value>,
        xml: &BTreeMap<K, Value>,
    ) {
        for key in mpp.keys().filter(|key| !xml.contains_key(*key)) {
            self.differences.push(format!("{label} {key}: only in mpp"));
        }
        for key in xml.keys().filter(|key| !mpp.contains_key(*key)) {
            self.differences.push(format!("{label} {key}: only in xml"));
        }
        for (key, value) in mpp {
            if let Some(other) = xml.get(key) {
                self.compare(&format!("{label} {key}"), value, other);
            }
        }
    }

    fn compare(&mut self, path: &str, mpp: &Value, xml: &Value) {
        match (mpp, xml) {
            (Value::Object(left), Value::Object(right)) => {
                let keys: std::collections::BTreeSet<&String> =
                    left.keys().chain(right.keys()).collect();
                for key in keys {
                    let path = format!("{path}.{key}");
                    match (left.get(key), right.get(key)) {
                        (Some(a), Some(b)) => self.compare(&path, a, b),
                        (a, b) => self
                            .differences
                            .push(format!("{path}: mpp {a:?}, xml {b:?}")),
                    }
                }
            }
            (Value::Array(left), Value::Array(right)) if left.len() == right.len() => {
                for (index, (a, b)) in left.iter().zip(right).enumerate() {
                    self.compare(&format!("{path}[{index}]"), a, b);
                }
            }
            (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
                // Row "binary64 values": within a relative 1e-9.
                let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
                if (a - b).abs() > 1e-9 * a.abs().max(b.abs()) {
                    self.differences.push(format!("{path}: mpp {a}, xml {b}"));
                }
            }
            (a, b) if a == b => {}
            (a, b) => self.differences.push(format!("{path}: mpp {a}, xml {b}")),
        }
    }
}

/// Row "cost resource work, cost, max_units, rates" (MPP-side suspect).
const COST_RESOURCE_SUSPECTS: [&str; 9] = [
    "work",
    "actual_work",
    "remaining_work",
    "cost",
    "remaining_cost",
    "cost_per_use",
    "max_units",
    "standard_rate",
    "overtime_rate",
];

/// Rules that apply to every entity: rows "guid", "notes", "`extended`
/// except `Shared`", and "`Shared` flags".
fn common(entity: &mut Value) {
    remove(entity, "guid");
    remove(entity, "notes");
    strip_extended(entity);
}

fn strip_extended(entity: &mut Value) {
    if let Some(extended) = entity.get_mut("extended").and_then(Value::as_object_mut) {
        let kept: Map<String, Value> = std::mem::take(extended)
            .into_iter()
            .filter(|(key, value)| {
                !key.contains(':')
                    && !(key.starts_with("flag")
                        && value["type"] == "flag"
                        && value["raw"] == Value::Bool(false))
            })
            .collect();
        *extended = kept;
    }
}

fn both_or_neither(mpp: &mut Value, xml: &mut Value, key: &str) {
    if mpp.get(key).is_none() || xml.get(key).is_none() {
        remove(mpp, key);
        remove(xml, key);
    }
}

fn remove(entity: &mut Value, key: &str) {
    if let Some(object) = entity.as_object_mut() {
        object.remove(key);
    }
}

fn entities(project: &Value, key: &str) -> Vec<Value> {
    project[key].as_array().cloned().unwrap_or_default()
}

fn id(entity: &Value) -> i64 {
    entity["id"].as_i64().expect("entity id")
}

fn by_id(entities: Vec<Value>) -> BTreeMap<i64, Value> {
    entities
        .into_iter()
        .map(|entity| (id(&entity), entity))
        .collect()
}

fn assert_parity(name: &str) {
    let differences = Parity::run(name);
    assert!(
        differences.is_empty(),
        "{name}: {} differences\n{}",
        differences.len(),
        differences.join("\n")
    );
}

macro_rules! parity_tests {
    ($($test:ident => $name:literal,)*) => {
        $(
            #[test]
            fn $test() {
                assert_parity($name);
            }
        )*
    };
}

parity_tests! {
    manual_basic => "01_manual_basic",
    auto_basic => "02_auto_basic",
    mixed_scheduling => "03_mixed_scheduling",
    resources => "04_resources",
    progress_and_baseline => "05_progress_and_baseline",
    calendars => "06_calendars",
    advanced_compatibility => "08_advanced_compatibility",
    external_dependency_source => "08_external_dependency_source",
    calendar_matrix => "09_calendar_matrix",
    assignments => "10_assignments",
    links_project16 => "11_links_project16",
    collapsed_project16 => "12_collapsed_project16",
    costs => "13_costs",
}
