//! Fixture coverage for the relation, calendar, resource, and assignment
//! tables.

use mpp_reader::{
    read, BaseUnit, CalendarId, Decoded, DiagnosticCode, RateUnit, Recurrence, RelationKind,
    ResourceKind, Severity, TaskId, Unit, Weekday,
};
use std::path::Path;

struct Expected {
    file: &'static str,
    calendars: usize,
    resources: usize,
    relations: usize,
    assignments: usize,
}

const EXPECTED: &[Expected] = &[
    Expected {
        file: "01_manual_basic.mpp",
        calendars: 2,
        resources: 0,
        relations: 15,
        assignments: 0,
    },
    Expected {
        file: "02_auto_basic.mpp",
        calendars: 2,
        resources: 0,
        relations: 15,
        assignments: 0,
    },
    Expected {
        file: "03_mixed_scheduling.mpp",
        calendars: 2,
        resources: 0,
        relations: 18,
        assignments: 0,
    },
    Expected {
        file: "04_resources.mpp",
        calendars: 8,
        resources: 6,
        relations: 15,
        assignments: 17,
    },
    Expected {
        file: "05_progress_and_baseline.mpp",
        calendars: 9,
        resources: 6,
        relations: 15,
        assignments: 17,
    },
    Expected {
        file: "06_calendars.mpp",
        calendars: 10,
        resources: 2,
        relations: 18,
        assignments: 3,
    },
    Expected {
        file: "07_resources_and_custom_fields.mpp",
        calendars: 8,
        resources: 6,
        relations: 15,
        assignments: 17,
    },
    Expected {
        file: "08_advanced_compatibility.mpp",
        calendars: 11,
        resources: 6,
        relations: 11,
        assignments: 8,
    },
    Expected {
        file: "08_external_dependency_source.mpp",
        calendars: 2,
        resources: 0,
        relations: 2,
        assignments: 0,
    },
    Expected {
        file: "09_calendar_matrix.mpp",
        calendars: 25,
        resources: 8,
        relations: 0,
        assignments: 9,
    },
    Expected {
        file: "10_assignments.mpp",
        calendars: 10,
        resources: 8,
        relations: 0,
        assignments: 19,
    },
];

#[test]
fn every_fixture_decodes_its_entity_tables() {
    for expected in EXPECTED {
        let decoded = decode(expected.file);
        let project = &decoded.project;
        assert_eq!(
            project.calendars.len(),
            expected.calendars,
            "{}",
            expected.file
        );
        assert_eq!(
            project.resources.len(),
            expected.resources,
            "{}",
            expected.file
        );
        assert_eq!(
            project.relations.len(),
            expected.relations,
            "{}",
            expected.file
        );
        assert_eq!(
            project.assignments.len(),
            expected.assignments,
            "{}",
            expected.file
        );

        for relation in &project.relations {
            assert!(
                project.task(relation.from).is_some() && project.task(relation.to).is_some(),
                "dangling relation endpoint in {}",
                expected.file
            );
            assert_ne!(relation.from, relation.to, "{}", expected.file);
            assert_eq!(project.relation(relation.id), Some(relation));
        }
        for calendar in &project.calendars {
            assert_eq!(project.calendar(calendar.id), Some(calendar));
            assert_eq!(calendar.week.len(), 7, "{}", expected.file);
            assert_eq!(
                calendar
                    .week
                    .iter()
                    .map(|day| day.weekday)
                    .collect::<Vec<_>>(),
                Weekday::WEEK.to_vec(),
                "{}",
                expected.file
            );
            for day in &calendar.week {
                assert_eq!(day.working, !day.periods.is_empty(), "{}", expected.file);
            }
            if let Some(base) = calendar.base {
                assert!(project.calendar(base).is_some(), "{}", expected.file);
                assert_ne!(base, calendar.id, "{}", expected.file);
            }
        }
        for resource in &project.resources {
            assert_eq!(project.resource(resource.id), Some(resource));
            assert!(resource.name.is_some(), "{}", expected.file);
            assert!(resource.kind.is_some(), "{}", expected.file);
            if let Some(calendar) = resource.calendar {
                assert_eq!(
                    project.calendar(calendar).and_then(|item| item.resource),
                    Some(resource.id),
                    "{}",
                    expected.file
                );
            }
        }
    }
}

#[test]
fn a_file_without_resources_has_no_placeholder_resource() {
    // Every fixture stores an internal resource row at unique ID zero, even
    // those with no resources at all; it must not reach the caller.
    let decoded = decode("01_manual_basic.mpp");
    assert!(decoded.project.resources.is_empty());
    assert!(decoded
        .project
        .calendars
        .iter()
        .any(|calendar| calendar.resource.is_some()));
}

#[test]
fn relation_type_and_lag_survive_decoding() {
    let decoded = decode("02_auto_basic.mpp");
    let relation = |id: i32| {
        decoded
            .project
            .relations
            .iter()
            .find(|item| item.id.0 == id)
            .unwrap_or_else(|| panic!("relation {id}"))
    };

    let lead = relation(14);
    assert_eq!(lead.from, TaskId(14));
    assert_eq!(lead.to, TaskId(15));
    assert_eq!(lead.kind, RelationKind::FinishToStart);
    assert_eq!(lead.lag.raw, -4_800);
    assert_eq!(lead.lag.unit.base, BaseUnit::Days);
    assert_eq!(lead.lag.as_minutes(), -480.0);

    assert_eq!(relation(12).kind, RelationKind::StartToStart);
    assert_eq!(relation(12).lag.raw, 4_800);
    assert_eq!(relation(19).kind, RelationKind::FinishToFinish);
    assert!(decoded
        .project
        .relations
        .iter()
        .all(|item| item.extended.is_empty()));
}

#[test]
fn deleted_and_duplicate_relation_rows_resolve_to_one_live_set() {
    // The fixture stores twenty physical rows: fifteen live relations, one
    // deleted row, and four duplicates of already-decoded rows.
    let decoded = decode("01_manual_basic.mpp");
    let mut ids: Vec<i32> = decoded
        .project
        .relations
        .iter()
        .map(|relation| relation.id.0)
        .collect();
    let unique = {
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        sorted
    };
    ids.sort_unstable();
    assert_eq!(ids, unique);
    assert!(!ids.contains(&16), "the deleted row must not survive");
}

#[test]
fn calendar_weeks_resolve_inheritance_and_exceptions() {
    let decoded = decode("06_calendars.mpp");
    let calendar = |name: &str| {
        decoded
            .project
            .calendars
            .iter()
            .find(|item| item.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("calendar {name}"))
    };

    // "Standard" stores every day as inherited; the built-in week resolves it.
    let standard = calendar("Standard");
    assert!(standard.base.is_none());
    assert!(standard.week.iter().all(|day| day.inherited));
    assert!(!standard.day(Weekday::Sunday).unwrap().working);
    let monday = standard.day(Weekday::Monday).unwrap();
    assert!(monday.working);
    assert_eq!(monday.periods.len(), 2);
    assert_eq!(monday.periods[0].from.to_string(), "08:00:00");
    assert_eq!(monday.periods[0].to().to_string(), "12:00:00");
    assert_eq!(monday.periods[1].from.to_string(), "13:00:00");
    assert_eq!(monday.periods[1].to().to_string(), "17:00:00");

    // A shift crossing midnight keeps its start and length.
    let night = calendar("Night Shift");
    let monday = night.day(Weekday::Monday).unwrap();
    assert_eq!(monday.periods.len(), 1);
    assert_eq!(monday.periods[0].from.to_string(), "23:00:00");
    assert_eq!(monday.periods[0].duration.as_minutes(), 60.0);
    assert_eq!(monday.periods[0].to().to_string(), "00:00:00");
    assert_eq!(night.day(Weekday::Tuesday).unwrap().periods.len(), 3);

    // A full-day calendar is one 24-hour period.
    let day_and_night = calendar("24 Hours");
    assert!(day_and_night.week.iter().all(|day| day.working));
    assert_eq!(
        day_and_night.day(Weekday::Sunday).unwrap().periods[0]
            .duration
            .as_minutes(),
        1_440.0
    );

    // Working and non-working exceptions are distinguished by their periods.
    let office = calendar("Office");
    assert_eq!(office.exceptions.len(), 3);
    let holiday = &office.exceptions[0];
    assert_eq!(holiday.name.as_deref(), Some("Company Holiday"));
    assert_eq!(holiday.from.to_string(), "2026-09-14T00:00:00");
    assert_eq!(holiday.to, holiday.from);
    assert!(!holiday.working && holiday.periods.is_empty());
    assert_eq!(holiday.occurrences, Some(1));
    assert_eq!(holiday.recurrence, Some(Recurrence::Daily { frequency: 1 }));
    let short_day = &office.exceptions[1];
    assert!(short_day.working);
    assert_eq!(short_day.periods.len(), 1);
    assert_eq!(short_day.periods[0].duration.as_minutes(), 240.0);
    assert_eq!(office.exceptions[2].periods.len(), 2);

    assert!(decoded
        .project
        .calendars
        .iter()
        .all(|calendar| calendar.work_weeks.is_empty()));
}

#[test]
fn a_derived_calendar_inherits_its_base_week() {
    let decoded = decode("06_calendars.mpp");
    let admin = decoded
        .project
        .calendars
        .iter()
        .find(|item| item.name.as_deref() == Some("Admin Tue-Sat"))
        .unwrap();
    let derived = decoded
        .project
        .calendars
        .iter()
        .find(|item| item.base == Some(admin.id))
        .expect("a resource calendar derived from Admin Tue-Sat");

    assert!(derived.name.is_none());
    assert!(derived.week.iter().all(|day| day.inherited));
    assert!(!derived.day(Weekday::Monday).unwrap().working);
    assert_eq!(
        derived.day(Weekday::Saturday).unwrap().periods,
        admin.day(Weekday::Saturday).unwrap().periods
    );
}

#[test]
fn resource_kinds_come_from_metadata_bits() {
    let decoded = decode("08_advanced_compatibility.mpp");
    let resource = |name: &str| {
        decoded
            .project
            .resources
            .iter()
            .find(|item| item.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("resource {name}"))
    };

    let people = resource("Project Manager");
    assert_eq!(people.kind, Some(ResourceKind::Work));
    assert_eq!(people.display_id, Some(1));
    assert_eq!(people.initials.as_deref(), Some("P"));
    assert_eq!(people.standard_rate.unwrap().raw, 50.0);
    assert_eq!(
        people.standard_rate.unwrap().unit,
        RateUnit::Time(Unit {
            base: BaseUnit::Hours,
            elapsed: false
        })
    );
    assert_eq!(people.max_units.unwrap().as_percent(), 100.0);
    assert!(people.guid.is_some());
    // Availability is stored as the "not applicable" sentinel in this corpus.
    assert_eq!(people.available_from, None);
    assert_eq!(people.available_to, None);

    let material = resource("Server Hardware");
    assert_eq!(material.kind, Some(ResourceKind::Material));
    assert_eq!(material.material_label.as_deref(), Some("unit"));
    // Rate-unit code 8: a flat price per unit of material, not elapsed minutes.
    assert_eq!(material.standard_rate.unwrap().amount(), 2_500.0);
    assert_eq!(material.standard_rate.unwrap().unit, RateUnit::Flat);
    assert_eq!(material.cost.unwrap().as_major_units(), 7_500.0);

    let travel = resource("Travel Expenses");
    assert_eq!(travel.kind, Some(ResourceKind::Cost));
    assert_eq!(travel.standard_rate.unwrap().unit, RateUnit::Flat);
    // Flat rates only on material and cost resources: no rate-unit warnings.
    assert!(!decoded
        .diagnostics
        .iter()
        .any(|item| item.message.contains("rate unit")));
    assert!(decoded
        .project
        .resources
        .iter()
        .all(|item| item.accrue_at.is_some()));
}

#[test]
fn resource_extended_keeps_the_fields_without_a_base_property() {
    let decoded = decode("08_advanced_compatibility.mpp");
    let resource = &decoded.project.resources[0];
    assert!(!resource.extended.is_empty());
    // Fields with no base property, such as the rate-unit codes and the
    // cost-rate and availability payloads, keep their native identifiers.
    assert!(resource
        .extended
        .iter()
        .any(|(key, _)| key.to_string() == "mpp14:0x0C400046"));
    assert!(resource
        .extended
        .iter()
        .all(|(key, _)| key.to_string() != "mpp14:0x0C400004"));
}

#[test]
fn project_calendar_and_week_start_are_decoded() {
    for expected in EXPECTED {
        let decoded = decode(expected.file);
        let properties = &decoded.project.properties;
        let (calendar, week_start) = match expected.file {
            "06_calendars.mpp" => (3, Weekday::Sunday),
            "09_calendar_matrix.mpp" => (5, Weekday::Monday),
            "10_assignments.mpp" => (1, Weekday::Monday),
            _ => (1, Weekday::Sunday),
        };
        assert_eq!(
            properties.calendar,
            Some(CalendarId(calendar)),
            "{}",
            expected.file
        );
        assert_eq!(properties.week_start, Some(week_start), "{}", expected.file);
        for key in ["mpp14:0x0240000E", "mpp14:0x02400025"] {
            assert!(
                properties
                    .extended
                    .iter()
                    .all(|(field, _)| field.to_string() != key),
                "{key} left in extended in {}",
                expected.file
            );
        }
    }
}

#[test]
fn project_16_links_keep_their_type_and_lag() {
    // Fixture 02's schedule, saved by Project 2016: the lag int is at +14
    // and its units at +18 (§10).
    let decoded = decode("11_links_project16.mpp");
    let source = decode("02_auto_basic.mpp");
    let links = |decoded: &Decoded| -> Vec<_> {
        let relations = decoded.project.relations.iter();
        relations
            .map(|item| {
                (
                    item.id,
                    item.from,
                    item.to,
                    item.kind,
                    item.lag.raw,
                    item.lag.unit,
                )
            })
            .collect()
    };
    assert_eq!(links(&decoded), links(&source));
    assert_eq!(decoded.project.relations.len(), 15);
    assert!(decoded
        .project
        .relations
        .iter()
        .any(|item| item.lag.raw == -4_800));
    assert_eq!(warnings(&decoded), Vec::<String>::new());
}

#[test]
fn project_16_collapsed_summary_and_project_calendar() {
    // Saved by Project 2016 from a new project: "Closed phase" (1) shows
    // collapsed in Project and "Open phase" (4) expanded. The collapsed
    // flag is not where a Project 2010 field map puts it (§8.3).
    let decoded = decode("12_collapsed_project16.mpp");
    let task = |id: i32| decoded.project.task(TaskId(id)).unwrap();
    assert_eq!((task(1).summary, task(1).open), (Some(true), None));
    assert_eq!((task(4).summary, task(4).open), (Some(true), Some(true)));

    // A new file stores zeros, not -1, for the base calendar's base and
    // resource (§7); it is still the project calendar, owned by no resource.
    let standard = &decoded.project.calendars[0];
    assert_eq!(standard.name.as_deref(), Some("Standard"));
    assert_eq!((standard.base, standard.resource), (None, None));
    assert_eq!(decoded.project.properties.calendar, Some(standard.id));
    assert_eq!(warnings(&decoded), Vec::<String>::new());
}

/// Messages of the diagnostics above `Info`, without unmapped-field reports.
fn warnings(decoded: &Decoded) -> Vec<String> {
    let diagnostics = decoded.diagnostics.iter();
    diagnostics
        .filter(|item| item.severity != Severity::Info && item.code != DiagnosticCode::UnknownField)
        .map(|item| item.message.clone())
        .collect()
}

fn decode(file: &str) -> Decoded {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(file);
    read(&std::fs::read(&path).unwrap_or_else(|_| panic!("read {}", path.display())))
        .unwrap_or_else(|error| panic!("decode {file}: {error}"))
}
