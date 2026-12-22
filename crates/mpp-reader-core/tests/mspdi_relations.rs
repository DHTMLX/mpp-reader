//! MSPDI relations: `PredecessorLink` checks.

use mpp_reader::{
    read, BaseUnit, Decoded, DiagnosticCode, EntityRef, FieldKey, FormatId, RelationId,
    RelationKind, Severity, TaskId, Value,
};

fn link(predecessor: i32, kind: u8, cross_project: u8) -> String {
    format!(
        "<PredecessorLink><PredecessorUID>{predecessor}</PredecessorUID><Type>{kind}</Type>\
         <CrossProject>{cross_project}</CrossProject><LinkLag>-4800</LinkLag>\
         <LagFormat>7</LagFormat></PredecessorLink>"
    )
}

/// Task 1 is a summary over tasks 2 and 3; task 4 is a root.
fn decode(links: &[(i32, String)]) -> Decoded {
    let task = |uid: i32, level: u8| {
        let links: String = links
            .iter()
            .filter(|(to, _)| *to == uid)
            .map(|(_, link)| link.as_str())
            .collect();
        format!("<Task><UID>{uid}</UID><OutlineLevel>{level}</OutlineLevel>{links}</Task>")
    };
    let text = format!(
        r#"<Project xmlns="http://schemas.microsoft.com/project"><Tasks>{}{}{}{}{}</Tasks></Project>"#,
        task(0, 0),
        task(1, 1),
        task(2, 2),
        task(3, 2),
        task(4, 1)
    );
    read(text.as_bytes()).unwrap()
}

#[test]
fn a_local_link_is_kept_whatever_cross_project_says() {
    let decoded = decode(&[(3, link(2, 1, 1)), (4, link(3, 3, 0))]);
    let relations = &decoded.project.relations;
    assert_eq!(relations.len(), 2);
    let first = &relations[0];
    assert_eq!(first.id, RelationId(1));
    assert_eq!((first.from, first.to), (TaskId(2), TaskId(3)));
    assert_eq!(first.kind, RelationKind::FinishToStart);
    assert_eq!(
        (first.lag.raw, first.lag.unit.base),
        (-4_800, BaseUnit::Days)
    );
    assert_eq!(
        first.extended.get(&FieldKey::Element {
            format: FormatId::Mspdi,
            name: "CrossProject".into()
        }),
        Some(&Value::Text("1".into()))
    );
    assert_eq!(relations[1].kind, RelationKind::StartToStart);
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn a_cross_project_link_to_an_absent_task_is_skipped() {
    let external = "<PredecessorLink><PredecessorUID>35</PredecessorUID><Type>1</Type>\
                    <CrossProject>1</CrossProject><CrossProjectName>C:\\other.mpp\\5</CrossProjectName>\
                    <LinkLag>0</LinkLag><LagFormat>7</LagFormat></PredecessorLink>";
    let decoded = decode(&[(2, external.to_owned()), (4, link(3, 1, 0))]);
    assert_eq!(decoded.project.relations.len(), 1);
    assert_eq!(decoded.project.relations[0].id, RelationId(2));
    let diagnostic = &decoded.diagnostics[0];
    assert_eq!(
        (diagnostic.severity, diagnostic.code),
        (Severity::Warning, DiagnosticCode::RecordSkipped)
    );
    assert_eq!(diagnostic.entity, Some(EntityRef::Relation(RelationId(1))));
    assert_eq!(
        diagnostic.stream.as_deref(),
        Some("Project/Tasks/Task/PredecessorLink")
    );
}

#[test]
fn self_ancestor_and_task_zero_links_are_skipped() {
    let decoded = decode(&[
        (2, link(2, 1, 0)),
        (2, link(1, 1, 0)),
        (1, link(3, 1, 0)),
        (4, link(0, 1, 0)),
    ]);
    assert!(decoded.project.relations.is_empty());
    let messages: Vec<&str> = decoded
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(
        messages,
        [
            // Links are read in task document order: task 1's link first.
            "relation links a task to one of its own ancestors",
            "relation links a task to itself",
            "relation refers to task unique ID zero"
        ]
    );
    assert_eq!(decoded.diagnostics[0].occurrences, 2);
}

#[test]
fn a_link_without_a_type_is_skipped_and_an_unknown_type_is_kept() {
    let untyped = "<PredecessorLink><PredecessorUID>2</PredecessorUID></PredecessorLink>";
    let decoded = decode(&[(3, untyped.to_owned()), (4, link(3, 7, 0))]);
    assert_eq!(decoded.project.relations.len(), 1);
    assert_eq!(decoded.project.relations[0].kind, RelationKind::Unknown(7));
    let codes: Vec<_> = decoded.diagnostics.iter().map(|item| item.code).collect();
    assert_eq!(
        codes,
        [DiagnosticCode::RecordSkipped, DiagnosticCode::UnknownValue]
    );
}

#[test]
fn links_of_a_dropped_task_keep_their_numbers() {
    let text = format!(
        r#"<Project xmlns="http://schemas.microsoft.com/project"><Tasks>
        <Task><UID>1</UID><OutlineLevel>1</OutlineLevel></Task>
        <Task><UID>1</UID><OutlineLevel>1</OutlineLevel>{}</Task>
        <Task><OutlineLevel>1</OutlineLevel>{}</Task>
        <Task><UID>2</UID><OutlineLevel>1</OutlineLevel>{}</Task>
        </Tasks></Project>"#,
        link(1, 1, 0),
        link(1, 1, 0),
        link(1, 1, 0)
    );
    let decoded = read(text.as_bytes()).unwrap();
    let relations: Vec<_> = decoded
        .project
        .relations
        .iter()
        .map(|item| (item.id, item.from, item.to))
        .collect();
    assert_eq!(relations, [(RelationId(3), TaskId(1), TaskId(2))]);
    // Only the dropped tasks are reported, not their links.
    let codes: Vec<_> = decoded.diagnostics.iter().map(|item| item.code).collect();
    assert_eq!(
        codes,
        [DiagnosticCode::DuplicateKey, DiagnosticCode::RecordSkipped]
    );
}
