//! Cost data of fixture 13 in both formats: `13_costs.mpp` and the XML
//! Project saved with it.

use mpp_reader::{
    read, Accrual, BaseUnit, CostRateTableId, Decoded, DiagnosticCode, Rate, RateUnit, ResourceId,
    TaskId, Unit,
};
use std::path::Path;

const FILES: [&str; 2] = ["13_costs.mpp", "13_costs.xml"];

fn decode(name: &str) -> Decoded {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(name);
    read(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn fixed_costs_and_accruals_are_decoded() {
    let set = [
        (1, 100.0, Accrual::Start),
        (9, 200.0, Accrual::Prorated),
        (19, 300.0, Accrual::End),
        (20, 1_000.0, Accrual::Start),
        (21, 500.0, Accrual::End),
        (22, 250.0, Accrual::Prorated),
    ];
    for file in FILES {
        let decoded = decode(file);
        assert_eq!(decoded.project.tasks.len(), 23, "{file}");
        for task in &decoded.project.tasks {
            let (amount, accrual) = set
                .iter()
                .find(|(id, ..)| TaskId(*id) == task.id)
                .map_or((0.0, Accrual::Prorated), |(_, amount, accrual)| {
                    (*amount, *accrual)
                });
            let label = format!("{file} task {}", task.id.0);
            assert_eq!(task.fixed_cost.unwrap().as_major_units(), amount, "{label}");
            assert_eq!(task.fixed_cost_accrual, Some(accrual), "{label}");
        }
    }
}

#[test]
fn assignments_name_their_rate_table() {
    for file in FILES {
        for assignment in &decode(file).project.assignments {
            let expected = match assignment.id.0 {
                3 | 6 => CostRateTableId::B,
                // Not stored on the resource: the assignment costs nothing.
                4 => CostRateTableId::C,
                _ => CostRateTableId::A,
            };
            let label = format!("{file} assignment {}", assignment.id.0);
            assert_eq!(assignment.rate_table, Some(expected), "{label}");
        }
    }
}

#[test]
fn a_rate_scale_leaves_units_per_hour() {
    for file in FILES {
        for assignment in &decode(file).project.assignments {
            // Assignments 8 and 10 are fixed quantities of a material, 1–7
            // and 17 work.
            let expected = match assignment.id.0 {
                11 => Some((BaseUnit::Minutes, 2.0)),
                12 => Some((BaseUnit::Hours, 2.0)),
                9 => Some((BaseUnit::Days, 1.0)),
                13 => Some((BaseUnit::Days, 0.25)),
                14 => Some((BaseUnit::Weeks, 0.5)),
                15 => Some((BaseUnit::Months, 0.5)),
                16 => Some((BaseUnit::Years, 0.125)),
                _ => None,
            };
            let label = format!("{file} assignment {}", assignment.id.0);
            let units = assignment.units.unwrap().as_fraction();
            let scale = assignment.rate_scale.map(|unit| {
                assert!(!unit.elapsed, "{label}");
                (unit.base, units)
            });
            assert_eq!(scale, expected, "{label}");
            if scale.is_some() {
                // The tasks are 40 hours long.
                let quantity = assignment.work.unwrap().as_hours();
                assert_eq!(quantity, units * 40.0, "{label}");
            }
        }
    }
}

const HOURS: RateUnit = time(BaseUnit::Hours);
const DAYS: RateUnit = time(BaseUnit::Days);

const fn time(base: BaseUnit) -> RateUnit {
    RateUnit::Time(Unit {
        base,
        elapsed: false,
    })
}

/// A row: start, standard rate, overtime rate, cost per use.
type Row = (Option<&'static str>, (f64, RateUnit), (f64, RateUnit), f64);
type Table = (CostRateTableId, Vec<Row>);

#[test]
fn rate_tables_are_decoded_as_stored() {
    use CostRateTableId::{A, B};
    let none = (0.0, HOURS);
    let expected: [(i32, Vec<Table>); 6] = [
        (
            1,
            vec![(
                A,
                vec![
                    (None, (50.0, HOURS), (75.0, HOURS), 0.0),
                    (
                        Some("2027-01-06T00:00:00"),
                        (60.0, HOURS),
                        (90.0, HOURS),
                        0.0,
                    ),
                ],
            )],
        ),
        (
            2,
            vec![(
                A,
                vec![
                    (None, (40.0, HOURS), none, 0.0),
                    (Some("2026-06-01T00:00:00"), (45.0, HOURS), none, 0.0),
                ],
            )],
        ),
        (
            3,
            vec![
                (A, vec![(None, (50.0, HOURS), none, 0.0)]),
                (
                    B,
                    vec![
                        (None, (80.0, HOURS), (120.0, HOURS), 15.0),
                        (
                            Some("2027-01-07T00:00:00"),
                            (90.0, DAYS),
                            (135.0, DAYS),
                            20.0,
                        ),
                    ],
                ),
            ],
        ),
        // Table B only: no table A is made up from the base rate.
        (4, vec![(B, vec![(None, (80.0, HOURS), none, 0.0)])]),
        (
            5,
            vec![(
                A,
                vec![
                    (None, (10.0, RateUnit::Flat), none, 0.0),
                    (
                        Some("2027-01-07T00:00:00"),
                        (12.0, RateUnit::Flat),
                        none,
                        0.0,
                    ),
                ],
            )],
        ),
        (6, vec![]),
    ];
    for file in FILES {
        let decoded = decode(file);
        for (id, tables) in &expected {
            let resource = decoded.project.resource(ResourceId(*id)).unwrap();
            let actual: Vec<_> = resource
                .rate_tables
                .iter()
                .map(|table| {
                    let rates: Vec<_> = table
                        .rates
                        .iter()
                        .map(|row| {
                            let pair = |rate: Option<Rate>| {
                                let rate = rate.unwrap();
                                (rate.amount(), rate.unit)
                            };
                            (
                                row.from.map(|from| from.to_string()),
                                pair(row.standard_rate),
                                pair(row.overtime_rate),
                                row.cost_per_use.unwrap().as_major_units(),
                            )
                        })
                        .collect();
                    (table.id, rates)
                })
                .collect();
            let tables: Vec<_> = tables
                .iter()
                .map(|(table, rows)| {
                    let rows: Vec<_> = rows
                        .iter()
                        .map(|(from, standard, overtime, per_use)| {
                            (from.map(str::to_owned), *standard, *overtime, *per_use)
                        })
                        .collect();
                    (*table, rows)
                })
                .collect();
            assert_eq!(actual, tables, "{file} resource {id}");
        }
    }
}

#[test]
fn files_without_rate_tables_report_none() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mpp14");
    let mut read_files = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if FILES.contains(&name.as_str()) || !(name.ends_with(".mpp") || name.ends_with(".xml")) {
            continue;
        }
        let decoded = decode(&name);
        for resource in &decoded.project.resources {
            assert_eq!(resource.rate_tables, [], "{name}");
        }
        for assignment in &decoded.project.assignments {
            assert_eq!(assignment.rate_table, Some(CostRateTableId::A), "{name}");
            assert_eq!(assignment.rate_scale, None, "{name}");
        }
        for diagnostic in &decoded.diagnostics {
            let message = &diagnostic.message;
            assert!(!message.contains("rate table"), "{name}: {message}");
            assert!(!message.contains("rate scale"), "{name}: {message}");
            assert!(!message.contains("accrual"), "{name}: {message}");
        }
        read_files += 1;
    }
    assert_eq!(read_files, 25);
}

#[test]
fn an_out_of_date_standard_rate_stays_as_stored() {
    // Bob's rate rose from 40 to 45 on 2026-06-01. The `.mpp` still stores 40;
    // Project wrote the rate in force to its XML.
    for (file, rate) in FILES.into_iter().zip([40.0, 45.0]) {
        let decoded = decode(file);
        let bob = decoded.project.resource(ResourceId(2)).unwrap();
        assert_eq!(bob.standard_rate.unwrap().amount(), rate, "{file}");
    }
}

#[test]
fn json_names_tables_by_letter_and_leaves_out_what_is_absent() {
    let project = serde_json::to_value(decode(FILES[0]).project).unwrap();
    let resources = project["resources"].as_array().unwrap();
    let carol = &resources[2]["rate_tables"];
    assert_eq!(
        (&carol[0]["id"], &carol[1]["id"]),
        (&"a".into(), &"b".into())
    );
    assert!(carol[1]["rates"][0].get("from").is_none());
    assert_eq!(carol[1]["rates"][1]["from"], "2027-01-07T00:00:00");
    assert!(resources[5].get("rate_tables").is_none());
    let assignments = project["assignments"].as_array().unwrap();
    assert_eq!(assignments[2]["rate_table"], "b");
    assert!(assignments[2].get("rate_scale").is_none());
    assert_eq!(assignments[8]["rate_scale"], "days");
}

#[test]
fn cost_fields_leave_extended() {
    for file in FILES {
        let project = decode(file).project;
        let keys = project
            .tasks
            .iter()
            .flat_map(|task| task.extended.iter())
            .chain(
                project
                    .resources
                    .iter()
                    .flat_map(|item| item.extended.iter()),
            )
            .chain(
                project
                    .assignments
                    .iter()
                    .flat_map(|item| item.extended.iter()),
            )
            .map(|(key, _)| key.to_string());
        for key in keys {
            assert!(
                ![
                    "mpp14:0x0B400008",
                    "mpp14:0x0B4000C8",
                    "mpp14:0x0C40003D",
                    "mpp14:0x0C40003E",
                    "mpp14:0x0C40003F",
                    "mpp14:0x0C400040",
                    "mpp14:0x0C400041",
                    "mpp14:0x0F400050",
                    "mpp14:0x0F40010E",
                    "mspdi:FixedCost",
                    "mspdi:FixedCostAccrual",
                    "mspdi:CostRateTable",
                    "mspdi:RateScale",
                    "mspdi:HasFixedRateUnits",
                ]
                .contains(&key.as_str()),
                "{key} left in extended in {file}"
            );
        }
    }
}

#[test]
fn project_xml_rates_are_not_opaque() {
    let decoded = decode(FILES[1]);
    assert!(decoded.diagnostics.iter().all(|item| {
        item.code != DiagnosticCode::OpaqueContent
            || !item.stream.as_deref().unwrap_or_default().contains("Rates")
    }));
}
