//! MSPDI project properties and tasks on inline documents.

use mpp_reader::{
    read, read_with_options, Decoded, DiagnosticCode, EntityRef, FieldKey, FormatId, ReadOptions,
    Severity, Task, TaskId, Value,
};

fn decode(body: &str) -> Decoded {
    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    read(text.as_bytes()).unwrap()
}

fn tasks(tasks: &[&str]) -> String {
    let tasks: String = tasks
        .iter()
        .map(|task| format!("<Task>{task}</Task>"))
        .collect();
    format!("<Tasks>{tasks}</Tasks>")
}

fn task(decoded: &Decoded, id: i32) -> &Task {
    decoded.project.task(TaskId(id)).unwrap()
}

fn element(name: &str) -> FieldKey {
    FieldKey::Element {
        format: FormatId::Mspdi,
        name: name.into(),
    }
}

fn parents(decoded: &Decoded) -> Vec<(i32, Option<i32>)> {
    decoded
        .project
        .tasks
        .iter()
        .map(|task| (task.id.0, task.parent.map(|parent| parent.0)))
        .collect()
}

#[test]
fn parents_follow_outline_levels_and_task_zero_is_never_a_parent() {
    let decoded = decode(&tasks(&[
        "<UID>0</UID><OutlineLevel>0</OutlineLevel>",
        "<UID>1</UID><OutlineLevel>1</OutlineLevel>",
        "<UID>2</UID><OutlineLevel>2</OutlineLevel>",
        "<UID>3</UID><OutlineLevel>3</OutlineLevel>",
        "<UID>4</UID><OutlineLevel>2</OutlineLevel>",
        "<UID>5</UID><OutlineLevel>1</OutlineLevel>",
    ]));
    assert_eq!(
        parents(&decoded),
        [
            (0, None),
            (1, None),
            (2, Some(1)),
            (3, Some(2)),
            (4, Some(1)),
            (5, None)
        ]
    );
    let summaries: Vec<i32> = decoded
        .project
        .tasks
        .iter()
        .filter(|task| task.summary == Some(true))
        .map(|task| task.id.0)
        .collect();
    assert_eq!(summaries, [1, 2]);
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn an_outline_gap_attaches_to_the_nearest_shallower_task() {
    let decoded = decode(&tasks(&[
        "<UID>0</UID><OutlineLevel>0</OutlineLevel>",
        "<UID>1</UID><OutlineLevel>2</OutlineLevel>",
        "<UID>2</UID><OutlineLevel>1</OutlineLevel>",
        "<UID>3</UID><OutlineLevel>3</OutlineLevel>",
    ]));
    assert_eq!(
        parents(&decoded),
        [(0, None), (1, None), (2, None), (3, Some(2))]
    );
    let gaps: Vec<_> = decoded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code == DiagnosticCode::UnknownValue)
        .collect();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].occurrences, 2);
    assert_eq!(gaps[0].entity, Some(EntityRef::Task(TaskId(1))));
    assert_eq!(gaps[0].field, Some(element("OutlineLevel")));
    assert_eq!(gaps[0].stream.as_deref(), Some("Project/Tasks/Task"));
}

#[test]
fn a_file_without_task_zero_derives_the_same_parents() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><OutlineLevel>1</OutlineLevel>",
        "<UID>2</UID><OutlineLevel>2</OutlineLevel>",
    ]));
    assert_eq!(parents(&decoded), [(1, None), (2, Some(1))]);
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn a_null_task_is_kept_and_is_never_a_parent() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><OutlineLevel>1</OutlineLevel>",
        "<UID>7</UID><IsNull>1</IsNull>",
        "<UID>2</UID><OutlineLevel>2</OutlineLevel>",
    ]));
    assert_eq!(parents(&decoded), [(1, None), (7, None), (2, Some(1))]);
    assert_eq!(
        task(&decoded, 7).extended.get(&element("IsNull")),
        Some(&Value::Text("1".into()))
    );
}

#[test]
fn a_repeated_task_uid_keeps_the_first() {
    let decoded = decode(&tasks(&[
        "<UID>3</UID><Name>first</Name>",
        "<UID>3</UID><Name>second</Name>",
    ]));
    assert_eq!(decoded.project.tasks.len(), 1);
    assert_eq!(task(&decoded, 3).name.as_deref(), Some("first"));
    assert_eq!(decoded.diagnostics.len(), 1);
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::DuplicateKey);
    assert_eq!(decoded.diagnostics[0].severity, Severity::Warning);
}

#[test]
fn summary_is_derived_and_open_is_never_set() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><OutlineLevel>1</OutlineLevel><Summary>1</Summary>",
        "<UID>2</UID><OutlineLevel>2</OutlineLevel><Summary>0</Summary>",
        "<UID>3</UID><OutlineLevel>1</OutlineLevel><Summary>1</Summary>",
    ]));
    assert_eq!(task(&decoded, 1).summary, Some(true));
    assert_eq!(task(&decoded, 2).summary, None);
    assert_eq!(task(&decoded, 3).summary, None);
    assert!(decoded.project.tasks.iter().all(|task| task.open.is_none()));
    assert!(task(&decoded, 1)
        .extended
        .get(&element("Summary"))
        .is_none());
}

#[test]
fn notes_are_plain_text_with_utf8_raw_bytes() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><Notes>Call &amp; confirm — résumé</Notes>",
    ]));
    let notes = task(&decoded, 1).notes.as_ref().unwrap();
    assert_eq!(notes.text.as_deref(), Some("Call & confirm — résumé"));
    assert_eq!(notes.raw, "Call & confirm — résumé".as_bytes());
}

#[test]
fn timephased_data_and_baselines_are_one_opaque_notice_per_kind() {
    let nested = "<Baseline><Number>0</Number></Baseline>\
                  <TimephasedData><Type>1</Type></TimephasedData>";
    let decoded = decode(&tasks(&[
        &format!("<UID>1</UID>{nested}"),
        &format!("<UID>2</UID>{nested}"),
    ]));
    let notices: Vec<_> = decoded
        .diagnostics
        .iter()
        .map(|item| {
            (
                item.severity,
                item.code,
                item.stream.as_deref(),
                item.occurrences,
            )
        })
        .collect();
    assert_eq!(
        notices,
        [
            (
                Severity::Info,
                DiagnosticCode::OpaqueContent,
                Some("Project/Tasks/Task/Baseline"),
                2
            ),
            (
                Severity::Info,
                DiagnosticCode::OpaqueContent,
                Some("Project/Tasks/Task/TimephasedData"),
                2
            ),
        ]
    );
}

#[test]
fn diagnostics_carry_the_element_byte_offset() {
    let body = tasks(&["<UID>1</UID>", "<UID>1</UID>"]);
    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    let decoded = read(text.as_bytes()).unwrap();
    let second = text.rfind("<Task>").unwrap();
    assert_eq!(decoded.diagnostics[0].offset, Some(second as u64));
}

#[test]
fn a_calendar_uid_of_minus_one_means_none() {
    let decoded = decode(&tasks(&["<UID>1</UID><CalendarUID>-1</CalendarUID>"]));
    assert_eq!(task(&decoded, 1).calendar, None);
    assert!(decoded.diagnostics.is_empty());
    assert!(task(&decoded, 1)
        .extended
        .get(&element("CalendarUID"))
        .is_none());
}

#[test]
fn a_calendar_uid_that_names_no_calendar_is_absent_and_reported() {
    let body = format!(
        "<Calendars><Calendar><UID>1</UID><BaseCalendarUID>-1</BaseCalendarUID></Calendar>\
         </Calendars>{}",
        tasks(&[
            "<UID>1</UID><CalendarUID>1</CalendarUID>",
            "<UID>2</UID><CalendarUID>7</CalendarUID>",
        ])
    );
    let decoded = decode(&body);
    assert_eq!(task(&decoded, 1).calendar, Some(mpp_reader::CalendarId(1)));
    assert_eq!(task(&decoded, 2).calendar, None);
    assert_eq!(decoded.diagnostics.len(), 1);
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::UnknownValue);
    assert_eq!(
        decoded.diagnostics[0].entity,
        Some(EntityRef::Task(TaskId(2)))
    );
    assert_eq!(
        task(&decoded, 2).extended.get(&element("CalendarUID")),
        Some(&Value::Text("7".into()))
    );
}

#[test]
fn text_split_by_a_comment_is_read_whole() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><Name>Hello<!-- c --> World</Name>",
        "<UID>2</UID><Name><!-- c -->Lead</Name><Notes>a<?pi x?>b</Notes>",
    ]));
    assert_eq!(task(&decoded, 1).name.as_deref(), Some("Hello World"));
    assert_eq!(task(&decoded, 2).name.as_deref(), Some("Lead"));
    assert_eq!(
        task(&decoded, 2)
            .notes
            .as_ref()
            .and_then(|notes| notes.text.as_deref()),
        Some("ab")
    );
}

#[test]
fn honor_constraints_is_read_inverted() {
    let honored = decode("<HonorConstraints>0</HonorConstraints>");
    assert_eq!(honored.project.properties.honor_constraints, Some(true));
    let ignored = decode("<HonorConstraints>1</HonorConstraints>");
    assert_eq!(ignored.project.properties.honor_constraints, Some(false));
}

#[test]
fn base_values_use_domain_units() {
    let decoded = decode(&tasks(&[
        "<UID>1</UID><Duration>PT40H0M0S</Duration>\
         <DurationFormat>39</DurationFormat><Work>PT1H40M0S</Work><Cost>200000</Cost>\
         <LevelingDelay>9600</LevelingDelay><LevelingDelayFormat>8</LevelingDelayFormat>\
         <ConstraintType>2</ConstraintType><ConstraintDate>2027-01-04T08:00:00</ConstraintDate>",
    ]));
    let task = task(&decoded, 1);
    let duration = task.duration.unwrap();
    assert_eq!((duration.raw, duration.estimated), (24_000, true));
    assert_eq!(task.work.unwrap().raw, 100_000.0);
    assert_eq!(task.cost.unwrap().as_major_units(), 2_000.0);
    let delay = task.leveling_delay.unwrap();
    assert_eq!((delay.raw, delay.unit.elapsed), (9_600, true));
    let constraint = task.constraint.as_ref().unwrap();
    assert_eq!(
        constraint.date.map(|date| date.to_string()).as_deref(),
        Some("2027-01-04T08:00:00")
    );
}

#[test]
fn a_value_that_does_not_parse_is_kept_as_text() {
    let decoded = decode(&tasks(&["<UID>1</UID><Start>soon</Start>"]));
    let task = task(&decoded, 1);
    assert_eq!(task.start, None);
    assert_eq!(
        task.extended.get(&element("Start")),
        Some(&Value::Text("soon".into()))
    );
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::UnknownValue);
    assert_eq!(decoded.diagnostics[0].field, Some(element("Start")));
}

#[test]
fn extra_elements_land_under_element_keys() {
    let body = tasks(&["<UID>1</UID><FreeSlack>43200</FreeSlack><Hyperlink/>\
         <Critical>1</Critical><Critical>0</Critical>"]);
    let decoded = decode(&body);
    let extended = &task(&decoded, 1).extended;
    assert_eq!(
        extended.get(&element("FreeSlack")),
        Some(&Value::Text("43200".into()))
    );
    assert_eq!(
        extended.get(&element("Critical")),
        Some(&Value::Text("1".into()))
    );
    assert!(extended.get(&element("Hyperlink")).is_none());
    assert_eq!(decoded.diagnostics.len(), 1);
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::DuplicateKey);
    assert_eq!(decoded.diagnostics[0].field, Some(element("Critical")));

    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    let options = ReadOptions {
        preserve_unknown_fields: false,
        ..ReadOptions::default()
    };
    let concise = read_with_options(text.as_bytes(), &options).unwrap();
    assert!(concise.project.task(TaskId(1)).unwrap().extended.is_empty());
}

#[test]
fn an_unreadable_value_is_reported_as_dropped_without_preserved_fields() {
    let text = format!(
        r#"<Project xmlns="http://schemas.microsoft.com/project">{}</Project>"#,
        tasks(&["<UID>1</UID><Start>soon</Start>"])
    );
    let options = ReadOptions {
        preserve_unknown_fields: false,
        ..ReadOptions::default()
    };
    let decoded = read_with_options(text.as_bytes(), &options).unwrap();
    assert!(task(&decoded, 1).extended.is_empty());
    let message = &decoded.diagnostics[0].message;
    assert!(!message.contains("kept"), "{message}");
    assert!(message.contains("dropped"), "{message}");
    let kept = decode(&tasks(&["<UID>1</UID><Start>soon</Start>"]));
    assert!(kept.diagnostics[0].message.ends_with("it is kept as text"));
}
