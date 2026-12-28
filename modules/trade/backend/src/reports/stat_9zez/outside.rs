//! The operations of a quarter with nonresidents that the form does not take: a service is an
//! import or an export whatever document records it. The sources of the figures are not only the
//! contracts and the acts but also the currency bank accounts, the advance reports of business trips
//! and the turnover sheets (Роз'яснення Держстату щодо показників форми № 9-ЗЕЗ від 09.06.2025,
//! розд. І п. 3, розд. ІІ п. 1). The rows are built from the documents of
//! [`super::collect::SOURCES`]; the rest is named here, so that nothing is left out silently.
//!
//! * An expense of a document of another type whose creditor, or whose own party, is a nonresident
//!   (a manual operation, a payment by a corporate card), and the revenue from services from one.
//! * A cost of stock without a quantity whose creditor is a nonresident (its freight or insurance
//!   booked to the goods, Дт 281 Кт 632): it adds to the value of the goods, so it is a service. An
//!   entry with a quantity is a purchase of goods, which the form does not take.
//! * An advance report of a business trip abroad: the services received there, the per diem
//!   included, are the import of travel services (розд. ІІІ п. 22, розд. ІV п. 1).
//!
//! Only the documents' own entries count: an exchange difference or a write-off at the closing of a
//! month is no service. Neither is the VAT that the payer charges itself on the service of a
//! nonresident (ПКУ п. 208.2) and may not credit: an expense against the settlements of taxes is
//! its tax, while the service is the document of its receipt.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::ports::AccountableDeadlines;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};

use super::collect::SOURCES;
use crate::documents::codes::PURCHASE_ADJUSTMENT;

/// The accounts that an acquired service is recognized on.
fn expense_accounts() -> [&'static str; 11] {
    [
        acc::CAPITAL_INVESTMENTS.code(),
        acc::PRODUCTION.code(),
        acc::PREPAID_EXPENSES.code(),
        acc::MATERIAL_COSTS.code(),
        acc::OTHER_OPERATING_COSTS.code(),
        acc::OVERHEADS.code(),
        acc::ADMINISTRATIVE_EXPENSES.code(),
        acc::SELLING_EXPENSES.code(),
        acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
        acc::COST_OF_SALES.code(),
        acc::OTHER_EXPENSES.code(),
    ]
}

/// The accounts of the stock, whose cost takes in the services of its delivery (НП(С)БО 9 п. 9).
fn stock_accounts() -> [&'static str; 7] {
    [
        acc::MATERIALS.code(),
        acc::CURRENT_BIOLOGICAL_ASSETS.code(),
        acc::LOW_VALUE_ITEMS.code(),
        acc::SEMI_FINISHED_PRODUCTS.code(),
        acc::FINISHED_GOODS.code(),
        acc::AGRICULTURAL_PRODUCTS.code(),
        acc::GOODS.code(),
    ]
}

/// The accounts of the revenue from services.
fn revenue_accounts() -> [&'static str; 2] {
    [
        acc::REVENUE_SERVICES.code(),
        acc::OPERATING_LEASE_INCOME.code(),
    ]
}

/// The names of the nonresidents of the entries, each card read once.
#[derive(Default)]
struct Nonresidents(BTreeMap<Id, Option<String>>);

impl Nonresidents {
    /// The name of the card `id` if it is a nonresident counterparty.
    fn name(&mut self, ctx: &ReadCtx<'_>, id: Id) -> Result<Option<String>> {
        if let Some(known) = self.0.get(&id) {
            return Ok(known.clone());
        }
        let name = match ctx.catalog_item_opt(&id)? {
            Some(card)
                if card.catalog_type == Counterparty::CODE
                    && card.data.read(CounterpartyData::F.kind)?
                        == Some(CounterpartyKind::Nonresident) =>
            {
                Some(card.name)
            }
            Some(_) | None => None,
        };
        self.0.insert(id, name.clone());
        Ok(name)
    }

    /// The nonresident among the analytics of the side of an entry that names the partner.
    fn of_side(&mut self, ctx: &ReadCtx<'_>, sub: &[Option<String>; 3]) -> Result<Option<String>> {
        for value in sub.iter().flatten() {
            if let Some(name) = self.name(ctx, Id::parse(value)?)? {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }
}

/// What the account of an entry says about a service.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Booked {
    /// The debit of an expense.
    Expense,
    /// The debit of the stock.
    Stock,
    /// The credit of the revenue.
    Revenue,
}

/// The accounts that the services are recognized on.
fn sides() -> impl Iterator<Item = (&'static str, Booked)> {
    let expenses = expense_accounts().map(|a| (a, Booked::Expense));
    let stock = stock_accounts().map(|a| (a, Booked::Stock));
    let revenue = revenue_accounts().map(|a| (a, Booked::Revenue));
    expenses.into_iter().chain(stock).chain(revenue)
}

/// What a document outside the form brought from a nonresident.
#[derive(Default)]
struct Found {
    /// In hryvnias.
    amount: Amount,
    /// The part in foreign currencies.
    in_currency: BTreeMap<Currency, Amount>,
    /// The accounts of the expenses or of the revenue.
    accounts: BTreeSet<String>,
}

/// The operations found, by moment, document and nonresident.
type Operations = BTreeMap<(Moment, Id, String), Found>;

/// «52 042,45 грн (1 150,00 USD)».
fn sums(amount: Amount, in_currency: impl IntoIterator<Item = CurAmount>) -> String {
    let currencies: Vec<String> = in_currency
        .into_iter()
        .map(|c| format!("{} {}", format::amount(c.amount()), c.currency().as_str()))
        .collect();
    let hryvnias = format!("{} грн", format::amount(amount));
    if currencies.is_empty() {
        hryvnias
    } else {
        format!("{hryvnias} ({})", currencies.join(", "))
    }
}

/// The operations of `org` dated `from`..=`to` that the rows of the form do not hold, each named
/// for the accountant.
pub fn operations(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date) -> Result<Vec<String>> {
    let found = entries_with_nonresidents(ctx, org, from, to)?;
    let mut out = Vec::new();
    for ((_, id, name), f) in &found {
        let currencies = f.in_currency.iter().map(|(c, a)| CurAmount::new(*a, *c));
        let accounts: Vec<&str> = f.accounts.iter().map(String::as_str).collect();
        out.push(format!(
            "{}: {name}, {}, рахунок {}",
            title(ctx, id)?,
            sums(f.amount, currencies),
            accounts.join(", ")
        ));
    }
    let named: BTreeSet<Id> = found.keys().map(|(_, id, _)| *id).collect();
    out.extend(trips_abroad(ctx, org, from, to, &named)?);
    Ok(out)
}

/// The documents outside the rows of the form whose entries on expenses, stock or revenue are with
/// a nonresident.
fn entries_with_nonresidents(
    ctx: &ReadCtx<'_>,
    org: Id,
    from: Date,
    to: Date,
) -> Result<Operations> {
    let mut nonresidents = Nonresidents::default();
    let mut types: BTreeMap<Id, bool> = BTreeMap::new();
    let mut found = Operations::new();
    let period = EntryQuery {
        org: Some(org),
        from: Some(from),
        to: Some(to),
        source: Some(MovementSource::PRIMARY),
        ..Default::default()
    };
    for (account, booked) in sides() {
        let debit = booked != Booked::Revenue;
        let query = EntryQuery {
            dr: debit.then(|| account.to_string()),
            cr: (!debit).then(|| account.to_string()),
            ..period.clone()
        };
        for e in ctx.gl_entries(&query)? {
            let tax = debit && e.entry.cr.starts_with(acc::TAX_SETTLEMENTS.code());
            let goods = booked == Booked::Stock && e.entry.dr_qty.is_some();
            if tax || goods || in_rows(ctx, &mut types, e.recorder_id)? {
                continue;
            }
            let Some(name) = nonresident_of(ctx, &mut nonresidents, &e, booked)? else {
                continue;
            };

            let (own, cur) = if debit {
                (&e.entry.dr, e.entry.cr_cur.or(e.entry.dr_cur))
            } else {
                (&e.entry.cr, e.entry.dr_cur.or(e.entry.cr_cur))
            };
            let of_doc = found.entry((e.moment, e.recorder_id, name)).or_default();
            of_doc.amount += e.entry.amount;
            of_doc.accounts.insert(own.to_string());
            if let Some(cur) = cur.filter(|c| c.currency() != Currency::UAH) {
                *of_doc.in_currency.entry(cur.currency()).or_default() += cur.amount();
            }
        }
    }
    Ok(found)
}

/// The nonresident of the entry: the one its partner's side names, otherwise that of the document. A
/// cost of the stock is a service only of the creditor itself: the document of a nonresident may
/// move the stock for another reason.
fn nonresident_of(
    ctx: &ReadCtx<'_>,
    nonresidents: &mut Nonresidents,
    e: &StoredGlEntry,
    booked: Booked,
) -> Result<Option<String>> {
    let partner = if booked == Booked::Revenue {
        &e.entry.dr_sub
    } else {
        &e.entry.cr_sub
    };
    match nonresidents.of_side(ctx, partner)? {
        Some(name) => Ok(Some(name)),
        None if booked == Booked::Stock => Ok(None),
        None => party_of(ctx, nonresidents, e.recorder_id),
    }
}

/// Whether the document `id` needs no line here: the rows of the form are built from its type, or it
/// changes the price of goods.
fn in_rows(ctx: &ReadCtx<'_>, types: &mut BTreeMap<Id, bool>, id: Id) -> Result<bool> {
    if let Some(known) = types.get(&id) {
        return Ok(*known);
    }
    let own = ctx
        .document_type_of(&id)?
        .is_some_and(|t| SOURCES.contains(&t.as_str()) || t == PURCHASE_ADJUSTMENT);
    types.insert(id, own);
    Ok(own)
}

/// The nonresident that the document itself names (a payment straight to the expenses has no
/// partner in its entry).
fn party_of(ctx: &ReadCtx<'_>, nonresidents: &mut Nonresidents, id: Id) -> Result<Option<String>> {
    let Some(doc) = ctx.document_opt(&id)? else {
        return Ok(None);
    };
    match deal_party_id(ctx.app(), &doc)? {
        Some(party) => nonresidents.name(ctx, party),
        None => Ok(None),
    }
}

/// The advance reports of business trips abroad, without those already named.
fn trips_abroad(
    ctx: &ReadCtx<'_>,
    org: Id,
    from: Date,
    to: Date,
    named: &BTreeSet<Id>,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let Some(port) = ctx.port::<dyn AccountableDeadlines>() else {
        return Ok(out);
    };
    for trip in port.trips_abroad(ctx, &org, from, to)? {
        let id = trip.report.0;
        if !named.contains(&id) {
            let amount = trip_sum(trip.amount, trip.in_currency);
            out.push(format!(
                "{}: відрядження за кордон (добові, проживання, проїзд), {amount}",
                title(ctx, &id)?
            ));
        }
    }
    Ok(out)
}

/// The sum of the report of a trip; one saved before the totals were kept has no sum to name.
fn trip_sum(amount: Option<Amount>, in_currency: Vec<CurAmount>) -> String {
    match amount {
        Some(amount) => sums(amount, in_currency),
        None => "суму дивіться у звіті".to_string(),
    }
}

fn title(ctx: &ReadCtx<'_>, id: &Id) -> Result<String> {
    Ok(match ctx.document_title(id)? {
        Some(title) => title,
        None => id.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use rust_decimal_macros::dec;

    use super::*;

    #[test]
    fn a_trip_without_a_kept_total_names_no_zero() {
        let per_diem = CurAmount::new(Amount::new(dec!(240)), Currency::EUR);
        assert_eq!(
            trip_sum(Some(Amount::new(dec!(11695.25))), vec![per_diem]),
            "11 695,25 грн (240,00 EUR)"
        );
        assert_eq!(trip_sum(None, vec![per_diem]), "суму дивіться у звіті");
    }
}
