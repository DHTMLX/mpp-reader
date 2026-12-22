//! MSPDI cost data on inline documents: codes and values Project does not
//! write.

use mpp_reader::{
    read, Accrual, BaseUnit, CostRateTableId, Decoded, Diagnostic, DiagnosticCode, FieldKey,
    FormatId, Severity, Value,
};

fn decode(body: &str) -> Decoded {
    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    read(text.as_bytes()).unwrap()
}

fn element(name: &str) -> FieldKey {
    FieldKey::Element {
        format: FormatId::Mspdi,
        name: name.into(),
    }
}

/// The diagnostics as severity, code and field.
fn summary(diagnostics: &[Diagnostic]) -> Vec<(Severity, DiagnosticCode, Option<FieldKey>)> {
    diagnostics
        .iter()
        .map(|item| (item.severity, item.code, item.field.clone()))
        .collect()
}

fn unknown(name: &str) -> (Severity, DiagnosticCode, Option<FieldKey>) {
    (
        Severity::Warning,
        DiagnosticCode::UnknownValue,
        Some(element(name)),
    )
}

#[test]
fn an_unknown_fixed_cost_accrual_is_retained_and_reported() {
    let decoded = decode(
        "<Tasks><Task><UID>1</UID><FixedCost>1250</FixedCost>\
         <FixedCostAccrual>4</FixedCostAccrual></Task>\
         <Task><UID>2</UID><FixedCost>NaN</FixedCost></Task></Tasks>",
    );
    let tasks = &decoded.project.tasks;
    assert_eq!(tasks[0].fixed_cost.unwrap().as_major_units(), 12.5);
    assert_eq!(tasks[0].fixed_cost_accrual, Some(Accrual::Unknown(4)));
    assert_eq!(
        (tasks[1].fixed_cost, tasks[1].fixed_cost_accrual),
        (None, None)
    );
    assert_eq!(
        tasks[1].extended.get(&element("FixedCost")),
        Some(&Value::Text("NaN".into()))
    );
    assert_eq!(
        summary(&decoded.diagnostics),
        [unknown("FixedCostAccrual"), unknown("FixedCost")]
    );
}

fn assignment(fields: &str) -> Decoded {
    decode(&format!(
        "<Resources><Resource><UID>1</UID><Name>Sand</Name><Type>0</Type></Resource></Resources>\
         <Tasks><Task><UID>1</UID></Task></Tasks>\
         <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID>\
         <ResourceUID>1</ResourceUID>{fields}</Assignment></Assignments>"
    ))
}

#[test]
fn rate_table_and_rate_scale_codes() {
    let decoded = assignment("<CostRateTable>4</CostRateTable><RateScale>7</RateScale>");
    let item = &decoded.project.assignments[0];
    assert_eq!(item.rate_table, Some(CostRateTableId::E));
    assert_eq!(item.rate_scale.unwrap().base, BaseUnit::Years);
    assert!(item.extended.is_empty());
    assert!(decoded.diagnostics.is_empty());

    let decoded = assignment(
        "<CostRateTable>5</CostRateTable><HasFixedRateUnits>0</HasFixedRateUnits>\
         <RateScale>6</RateScale>",
    );
    let item = &decoded.project.assignments[0];
    assert_eq!(item.rate_table, Some(CostRateTableId::Unknown(5)));
    assert_eq!(item.rate_scale, None);
    assert_eq!(item.extended.len(), 1);
    assert_eq!(
        item.extended.get(&element("RateScale")),
        Some(&Value::Text("6".into()))
    );
    assert_eq!(
        summary(&decoded.diagnostics),
        [unknown("CostRateTable"), unknown("RateScale")]
    );
}

#[test]
fn a_fixed_quantity_has_no_rate_scale() {
    let decoded = assignment("<HasFixedRateUnits>1</HasFixedRateUnits><RateScale>0</RateScale>");
    let item = &decoded.project.assignments[0];
    assert_eq!(item.rate_scale, None);
    assert!(item.extended.is_empty());
    assert!(decoded.diagnostics.is_empty());

    // Project writes no such pair, and follows the scale when it reads one.
    let decoded = assignment("<HasFixedRateUnits>1</HasFixedRateUnits><RateScale>3</RateScale>");
    let item = &decoded.project.assignments[0];
    assert_eq!(item.rate_scale.unwrap().base, BaseUnit::Days);
    assert!(item.extended.is_empty());
    assert_eq!(
        summary(&decoded.diagnostics),
        [unknown("HasFixedRateUnits")]
    );
}

fn rate(table: &str, from: &str, standard: &str) -> String {
    format!(
        "<Rate><RatesFrom>{from}</RatesFrom><RatesTo>2049-12-31T23:59:00</RatesTo>{table}\
         <StandardRate>{standard}</StandardRate><StandardRateFormat>2</StandardRateFormat></Rate>"
    )
}

fn resource(rates: &[String]) -> Decoded {
    decode(&format!(
        "<Resources><Resource><UID>1</UID><Name>Ann</Name><Type>1</Type>\
         <Rates>{}</Rates></Resource></Resources>",
        rates.concat()
    ))
}

const EPOCH: &str = "1984-01-01T00:00:00";

#[test]
fn rate_rows_keep_document_order_and_only_the_first_has_no_start() {
    let decoded = resource(&[
        rate("<RateTable>1</RateTable>", EPOCH, "80"),
        rate("<RateTable>0</RateTable>", EPOCH, "50"),
        rate("<RateTable>0</RateTable>", "2027-01-06T00:00:00", "60"),
        rate("<RateTable>0</RateTable>", EPOCH, "40"),
        rate("<RateTable>4</RateTable>", "2027-02-01T00:00:00", "20"),
    ]);
    let rows: Vec<_> = decoded.project.resources[0]
        .rate_tables
        .iter()
        .flat_map(|table| table.rates.iter().map(|row| (table.id, row)))
        .map(|(id, row)| {
            assert_eq!((row.overtime_rate, row.cost_per_use), (None, None));
            let from = row.from.map(|from| from.to_string()).unwrap_or_default();
            (id, from, row.standard_rate.unwrap().amount())
        })
        .collect();
    assert_eq!(
        rows,
        [
            (CostRateTableId::A, String::new(), 50.0),
            (CostRateTableId::A, "2027-01-06T00:00:00".into(), 60.0),
            (CostRateTableId::A, EPOCH.into(), 40.0),
            (CostRateTableId::B, String::new(), 80.0),
            (CostRateTableId::E, "2027-02-01T00:00:00".into(), 20.0),
        ]
    );
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn a_rate_without_a_readable_table_is_skipped() {
    let decoded = resource(&[
        rate("", EPOCH, "80"),
        rate("<RateTable>x</RateTable>", EPOCH, "70"),
        rate("<RateTable>7</RateTable>", EPOCH, "60"),
        rate("<RateTable>0</RateTable>", "soon", "50"),
    ]);
    let tables = &decoded.project.resources[0].rate_tables;
    let ids: Vec<_> = tables.iter().map(|table| table.id).collect();
    assert_eq!(ids, [CostRateTableId::A, CostRateTableId::Unknown(7)]);
    assert_eq!(tables[0].rates[0].from, None);
    assert_eq!(
        summary(&decoded.diagnostics),
        [
            (Severity::Warning, DiagnosticCode::RecordSkipped, None),
            unknown("RateTable"),
            unknown("RatesFrom"),
        ]
    );
    assert_eq!(decoded.diagnostics[0].occurrences, 2);
}
