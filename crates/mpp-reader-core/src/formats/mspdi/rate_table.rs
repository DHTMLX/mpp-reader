//! Cost-rate tables: `Resources/Resource/Rates/Rate`, one element per row.

use super::element::{child_text, children, element_key};
use super::resource::{rate_unit_issue, HOURS};
use super::{scalars, Ctx};
use crate::domain::{CostRate, CostRateTable, CostRateTableId, ResourceKind};
use crate::formats::mpp::scalars as mpp;
use crate::{DateTime, DiagnosticCode, EntityRef, Severity};
use roxmltree::Node;
use std::collections::HashMap;

const PATH: &str = "Project/Resources/Resource/Rates/Rate";
/// What Project writes as the start of a first row, which has none.
const NO_START: DateTime = DateTime::new(1984, 1, 1, 0, 0, 0);

/// Groups the rows by `RateTable`: tables A first, rows in document order,
/// which is the order Project prices by.
pub(super) fn read(
    containers: Vec<Node<'_, '_>>,
    entity: &EntityRef,
    kind: Option<ResourceKind>,
    ctx: &mut Ctx<'_>,
) -> Vec<CostRateTable> {
    let mut tables: Vec<(i64, CostRateTable)> = Vec::new();
    let mut index: HashMap<i64, usize> = HashMap::new();
    for node in containers
        .iter()
        .flat_map(|container| children(*container, "Rate"))
    {
        let mut row = Row { node, entity, ctx };
        let code = child_text(node, "RateTable")
            .as_deref()
            .and_then(scalars::integer);
        let Some(code) = code else {
            row.ctx.skipped(
                node,
                PATH,
                Some(entity.clone()),
                "rate has no readable RateTable",
            );
            continue;
        };
        let position = index.get(&code).copied();
        let mut from = row.value("RatesFrom", scalars::date_time);
        if position.is_none() {
            from = from.filter(|from| *from != NO_START);
        }
        let rate = CostRate {
            from,
            standard_rate: row.rate("StandardRate", "StandardRateFormat", kind),
            overtime_rate: row.rate("OvertimeRate", "OvertimeRateFormat", kind),
            cost_per_use: row.value("CostPerUse", scalars::cost),
        };
        if let Some(position) = position {
            tables[position].1.rates.push(rate);
            continue;
        }
        let id = mpp::rate_table_id(code);
        if matches!(id, CostRateTableId::Unknown(_)) {
            row.unknown(
                "RateTable",
                "unknown cost rate table retained as a raw code",
            );
        }
        index.insert(code, tables.len());
        tables.push((
            code,
            CostRateTable {
                id,
                rates: vec![rate],
            },
        ));
    }
    tables.sort_by_key(|(code, table)| (matches!(table.id, CostRateTableId::Unknown(_)), *code));
    tables.into_iter().map(|(_, table)| table).collect()
}

/// One `Rate` element. A row has no `extended`, so unlike an entity's values
/// one that cannot be read is dropped.
struct Row<'r, 'a, 'input, 'o> {
    node: Node<'a, 'input>,
    entity: &'r EntityRef,
    ctx: &'r mut Ctx<'o>,
}

impl Row<'_, '_, '_, '_> {
    fn value<T>(&mut self, name: &str, parse: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        let text = child_text(self.node, name)?;
        let value = parse(&text);
        if value.is_none() {
            self.unknown(
                name,
                &format!("{name} value could not be read; it is dropped"),
            );
        }
        value
    }

    fn rate(
        &mut self,
        name: &str,
        format: &str,
        kind: Option<ResourceKind>,
    ) -> Option<crate::domain::Rate> {
        let code = self.value(format, scalars::code).unwrap_or(HOURS);
        let rate = self.value(name, |text| scalars::rate(text, code))?;
        if let Some(message) = rate_unit_issue(rate, kind) {
            self.unknown(name, message);
        }
        Some(rate)
    }

    fn unknown(&mut self, name: &str, message: &str) {
        let node = children(self.node, name).next().unwrap_or(self.node);
        self.ctx.report(
            Severity::Warning,
            DiagnosticCode::UnknownValue,
            node,
            PATH,
            Some(self.entity.clone()),
            Some(element_key(name)),
            message,
        );
    }
}
