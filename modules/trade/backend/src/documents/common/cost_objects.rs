//! The cost objects of the service rows of a sale. The accounts of revenue (703) take a cost object;
//! 713 «Дохід від операційної оренди активів» and 719 «Інші доходи від операційної діяльності» do
//! not (`module_sdk_ledger::analytics`, the ceiling «Dimensions»), so there only the document names
//! the object.

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::object::{ANALYTIC_OBJECT, AnalyticObject, cost_object_card};
use module_sdk_ledger::analytics::split::{AnalyticsSplit, SPLIT, TargetKind};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Ref, TypedRow};

use super::rows::CONTRACT;
use super::{SERVICES, row_label, table_label};
use crate::documents::model::SaleServiceRow;
use crate::documents::sales_invoice::model::SalesInvoiceHeader;
use crate::ports::lease_acts;
use crate::rules::TradeNotice;

/// The parts of a service row split by «Розподілити рядок».
pub fn split_of(row: &Row) -> Result<Option<AnalyticsSplit>> {
    let target = SaleServiceRow::F.analytics.name();
    AnalyticsSplit::read(target, TargetKind::Block, SPLIT, row.get(SPLIT))
}

/// The analytics of the row as its entries take it: the values of the row over those of the header,
/// and of every part of a split row over both.
pub fn places(
    header: Option<&Analytics>,
    row: Option<&Analytics>,
    split: Option<&AnalyticsSplit>,
) -> Vec<Analytics> {
    let whole = match (row, header) {
        (Some(row), Some(header)) => row.over(header),
        (Some(only), None) | (None, Some(only)) => only.clone(),
        (None, None) => Analytics::new(),
    };
    match split {
        Some(split) => split
            .parts
            .iter()
            .map(|part| part.place.analytics().over(&whole))
            .collect(),
        None => vec![whole],
    }
}

/// The values of `place` that may be cost objects. A side takes one: two different ones are refused
/// where the account takes a cost object.
pub fn cost_objects(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    place: &Analytics,
) -> Result<BTreeSet<Id>> {
    let mut out = BTreeSet::new();
    for (_, value) in place.iter() {
        let listed = ctx
            .catalog_item_opt(value)?
            .is_some_and(|item| item.catalog_type == ANALYTIC_OBJECT);
        if listed
            && cost_object_card(ctx, Ref::<AnalyticObject>::new(*value))?
                .is_some_and(|card| card.may_be_cost_object)
        {
            out.insert(*value);
        }
    }
    Ok(out)
}

/// The service rows whose cost object does not reach the entry, because their income is not on 70.
pub fn cost_objects_not_posted(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let f = SaleServiceRow::F;
    let header = doc.header.read(SalesInvoiceHeader::F.analytics)?;
    let lease = match doc.header.read(CONTRACT)? {
        Some(contract) => lease_acts::income_account(ctx, &contract.id(), doc.date)?,
        None => None,
    };

    let mut out = Vec::new();
    for (i, row) in doc.rows(SERVICES).iter().enumerate() {
        let named = row.read(f.revenue_account)?;
        let Some(account) = income_account(named.as_ref(), lease.as_deref()) else {
            continue;
        };
        let own = row.read(f.analytics)?;
        let mut objects = BTreeSet::new();
        for place in places(header.as_ref(), own.as_ref(), split_of(row)?.as_ref()) {
            objects.extend(cost_objects(ctx, &place)?);
        }
        if objects.is_empty() {
            continue;
        }

        let names = objects
            .iter()
            .map(|id| Ok(format!("«{}»", ctx.repr(&id.to_string())?)))
            .collect::<Result<Vec<_>>>()?;
        let text = format!(
            "{}: об'єкт витрат {} не потрапить у проводку: рахунок {account} його не має. Дохід за об'єктом видно лише в документі, у картці рахунку й у звітах за аналітикою його немає",
            row_label(table_label(SERVICES), i),
            names.join(", "),
        );
        out.push(Notice::on(
            TradeNotice::CostObjectNotPosted,
            FieldError::new(
                format!("{SERVICES}[{i}].{}", f.revenue_account.name()),
                text,
            ),
        ));
    }
    Ok(out)
}

/// The account of the row when it is not revenue of 70: the account `named` in the row, else that of
/// the contract of an operating lease. A row without either goes to the revenue of the accounting
/// policy.
fn income_account<'a>(named: Option<&'a Account>, lease: Option<&'a str>) -> Option<&'a str> {
    named
        .map(Account::code)
        .filter(|a| !a.trim().is_empty())
        .or(lease)
        .filter(|a| !a.starts_with(acc::SALES_REVENUE.code()))
}

#[cfg(test)]
mod tests {
    use module_sdk_ledger::acc;

    use super::income_account;

    #[test]
    fn revenue_of_70_takes_the_cost_object() {
        let revenue = acc::REVENUE_SERVICES.account();
        assert_eq!(income_account(Some(&revenue), None), None);
        assert_eq!(income_account(None, None), None);
        // The row comes before the contract.
        assert_eq!(income_account(Some(&revenue), Some("713")), None);
    }

    #[test]
    fn other_operating_income_does_not() {
        let other = acc::OTHER_OPERATING_INCOME_ITEMS.account();
        assert_eq!(income_account(Some(&other), None), Some("719"));
        assert_eq!(income_account(None, Some("713")), Some("713"));
    }
}
