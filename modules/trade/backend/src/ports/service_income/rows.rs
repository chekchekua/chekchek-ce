//! The income of the service rows of «Реалізація товарів і послуг» and «Коригування реалізації»
//! (`module_sdk_ledger::ports::ServiceIncome::rows`). The ledger gives the turnover of a document on
//! every account of income; the rows share it by their amounts without VAT.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::split::AnalyticsSplit;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::kinds::{Contract, Item};
use module_sdk_ledger::ports::{CostObjectKey, ServiceIncomeRow, counted_object_key};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Currencies, Doc, Ref, doc_in};

use crate::documents::codes::{SALES_ADJUSTMENT, SALES_INVOICE};
use crate::documents::common::{SERVICES, cost_objects, places, split_of};
use crate::documents::sales_adjustment::decrease_lowers_liabilities;
use crate::documents::sales_adjustment::lines::line_index;
use crate::documents::sales_adjustment::model::{AdjustmentKind, ChangeFields, SalesAdjustment};
use crate::documents::sales_invoice::SalesInvoice;
use crate::model::items::Resolver;

/// How far, in hryvnias a row, the turnover of an account may be from the share of its rows: a
/// document in a currency rounds the VAT of a row to a hundredth of the currency.
const ROUNDING_OF_ROW: i64 = 1;

/// The rows of the documents of `org` posted from `from` to `to`; with `only`, those of these keys.
pub(super) fn rows(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
    only: Option<&BTreeSet<CostObjectKey>>,
) -> Result<Vec<ServiceIncomeRow>> {
    let mut out = Vec::new();
    for id in documents(ctx, org, from, to)? {
        let Some(sold) = Sold::read(ctx, &id)? else {
            continue;
        };
        let services = sold.services(ctx)?;
        let wanted = |key: &CostObjectKey| only.is_none_or(|keys| keys.contains(key));
        if !services.iter().flat_map(|s| &s.keys).any(wanted) {
            continue;
        }

        let shares = spread(&sold.lines, &sold.turnovers(ctx)?)?;
        for service in &services {
            let share = &shares[service.line];
            for (key, amount) in service.keys.iter().zip(service.amounts(share.amount)?) {
                if amount.is_zero() || !wanted(key) {
                    continue;
                }
                out.push(ServiceIncomeRow {
                    date: sold.doc.date,
                    document: id,
                    item: service.item,
                    contract: sold.sale.header.contract,
                    key: key.clone(),
                    account: share.account.clone(),
                    amount,
                });
            }
        }
    }
    Ok(out)
}

/// The documents with an entry between the customers (36) and the income of services, in their order
/// on the timeline. A decrease of the price of a service on 703 is on 704.
fn documents(ctx: &dyn PostingReads, org: &Id, from: Date, to: Date) -> Result<Vec<Id>> {
    let customers = acc::CUSTOMERS.code();
    let other = acc::OTHER_OPERATING_INCOME.code();
    let mut found: BTreeMap<Moment, Id> = BTreeMap::new();
    for (dr, cr) in [
        (customers, acc::REVENUE_SERVICES.code()),
        (customers, other),
        (acc::REVENUE_DEDUCTIONS.code(), customers),
        (other, customers),
    ] {
        let entries = ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(from),
            to: Some(to),
            dr: Some(dr.to_string()),
            cr: Some(cr.to_string()),
            ..Default::default()
        })?;
        found.extend(entries.iter().map(|e| (e.moment, e.recorder_id)));
    }
    Ok(found.into_values().collect())
}

/// A row of a document with its account of income, as the posting finds it now.
#[derive(Debug, Clone)]
struct IncomeLine {
    account: Account,
    /// Without VAT, in the currency of the contract, above zero for a decrease too.
    net: Amount,
}

/// A service row of a document.
struct Service {
    /// The index among the lines of the document.
    line: usize,
    item: Ref<Item>,
    /// The keys of its parts; one for a row that is not split.
    keys: Vec<CostObjectKey>,
    split: Option<AnalyticsSplit>,
}

impl Service {
    /// The amounts of the parts of `total`.
    fn amounts(&self, total: Amount) -> Result<Vec<Amount>> {
        match &self.split {
            Some(split) => split.amounts(total),
            None => Ok(vec![total]),
        }
    }
}

/// The place of a service row of the document among its lines and in the sale.
struct ServiceAt {
    line: usize,
    item: Ref<Item>,
    /// The index of the row of the sale; `None` for a line that an adjustment does not tie to one.
    of_sale: Option<usize>,
}

/// A posted sale, or a change of its price, with the lines that share its income.
struct Sold {
    doc: Document,
    sale: Doc<SalesInvoice>,
    lines: Vec<IncomeLine>,
    services: Vec<ServiceAt>,
    /// The account of the VAT of the document, 643.
    vat: Account,
}

impl Sold {
    /// The document `id`; `None` for another type, a document without services and the difference of
    /// the equivalent of the price, which is no income of a service.
    fn read(ctx: &dyn PostingReads, id: &Id) -> Result<Option<Self>> {
        let Some(doc) = ctx.document_opt(id)? else {
            return Ok(None);
        };
        if doc.rows(SERVICES).is_empty() {
            return Ok(None);
        }
        match doc.doc_type.as_str() {
            SALES_INVOICE => Self::of_sale(ctx, doc).map(Some),
            SALES_ADJUSTMENT => Self::of_adjustment(ctx, doc),
            _ => Ok(None),
        }
    }

    fn of_sale(ctx: &dyn PostingReads, doc: Document) -> Result<Self> {
        let sale = doc_in::<SalesInvoice>(doc.clone(), &Currencies::of(ctx))?;
        let accounts = accounts_of(ctx, &doc, &sale)?;
        let chart = ctx.chart()?;
        let mut lines = Vec::new();
        for row in &sale.tables.goods {
            let of = accounts.accounts(ctx, &row.item.id())?;
            lines.push(IncomeLine {
                account: Account::parse(&of.revenue, &chart)?,
                net: row.line.total.amount() - row.line.vat.amount(),
            });
        }

        let mut services = Vec::new();
        for (i, row) in sale.tables.services.iter().enumerate() {
            services.push(ServiceAt {
                line: lines.len(),
                item: row.item,
                of_sale: Some(i),
            });
            let of = accounts
                .accounts(ctx, &row.item.id())?
                .with_revenue(row.revenue_account.as_ref());
            lines.push(IncomeLine {
                account: Account::parse(&of.revenue, &chart)?,
                net: row.line.total.amount() - row.line.vat.amount(),
            });
        }
        Ok(Sold {
            vat: accounts.trade().vat_liability.clone(),
            doc,
            sale,
            lines,
            services,
        })
    }

    fn of_adjustment(ctx: &dyn PostingReads, doc: Document) -> Result<Option<Self>> {
        let currencies = Currencies::of(ctx);
        let change = doc_in::<SalesAdjustment>(doc.clone(), &currencies)?;
        if change.header.equivalent_difference {
            return Ok(None);
        }
        let sale = doc_in::<SalesInvoice>(ctx.document(&change.header.sale.id())?, &currencies)?;
        let accounts = accounts_of(ctx, &doc, &sale)?;
        let chart = ctx.chart()?;

        let increase = change.header.kind == Some(AdjustmentKind::Increase);
        // A decrease that keeps the liabilities takes the VAT out of the income too (п. 192.2 ПКУ).
        let less_vat = increase || decrease_lowers_liabilities(ctx, &doc)?;
        let line = |item: Ref<Item>, own: Option<&Account>, sums: &ChangeFields| {
            let of = accounts.accounts(ctx, &item.id())?.with_revenue(own);
            let vat = if less_vat {
                sums.vat.amount()
            } else {
                Amount::ZERO
            };
            Ok::<_, Error>(IncomeLine {
                account: if of.sales_revenue() && !increase {
                    accounts.trade().sales_returns.clone()
                } else {
                    Account::parse(&of.revenue, &chart)?
                },
                net: sums.total.amount() - vat,
            })
        };

        let mut lines = Vec::new();
        for row in &change.tables.goods {
            lines.push(line(row.item, None, &row.change)?);
        }
        let mut services = Vec::new();
        for row in &change.tables.services {
            services.push(ServiceAt {
                line: lines.len(),
                item: row.item,
                of_sale: line_index(row.sale_line),
            });
            lines.push(line(row.item, row.revenue_account.as_ref(), &row.change)?);
        }
        Ok(Some(Sold {
            vat: accounts.trade().vat_liability.clone(),
            doc,
            sale,
            lines,
            services,
        }))
    }

    /// The service rows with the keys of their parts. The analytics of an adjustment is that of the
    /// row of the sale it changes.
    fn services(&self, ctx: &dyn PostingReads) -> Result<Vec<Service>> {
        let stored = self.sale.doc.rows(SERVICES);
        let mut out = Vec::with_capacity(self.services.len());
        for at in &self.services {
            let row = at.of_sale.and_then(|i| self.sale.tables.services.get(i));
            let split = match at.of_sale.and_then(|i| stored.get(i)) {
                Some(row) => split_of(row)?,
                None => None,
            };
            let own = row.and_then(|r| r.analytics.as_ref());
            let keys = places(self.sale.header.analytics.as_ref(), own, split.as_ref())
                .iter()
                .map(|place| key_of(ctx, at.item, place))
                .collect::<Result<Vec<_>>>()?;
            out.push(Service {
                line: at.line,
                item: at.item,
                keys,
                split,
            });
        }
        Ok(out)
    }

    /// The turnover of the document without VAT on every account of income: Дт 36 Кт 70, 71 of a
    /// sale and an increase, the reverse of a decrease, less the VAT that goes to 64 (Дт 70, 71
    /// Кт 64, of a decrease Дт 643 Кт 704, 71). Дт 641 Кт 719 is the kopecks of the VAT of an
    /// advance.
    fn turnovers(&self, ctx: &dyn PostingReads) -> Result<BTreeMap<Account, Amount>> {
        let chart = ctx.chart()?;
        let income = |account: &str| {
            [
                acc::SALES_REVENUE.code(),
                acc::OTHER_OPERATING_INCOME.code(),
            ]
            .iter()
            .any(|a| chart.is_under(account, a))
        };
        let customers = |account: &str| chart.is_under(account, acc::CUSTOMERS.code());
        let entries = ctx.gl_entries(&EntryQuery {
            recorder: Some(self.doc.id),
            ..Default::default()
        })?;

        let mut out: BTreeMap<Account, Amount> = BTreeMap::new();
        for e in entries.iter().map(|e| &e.entry) {
            if income(&e.cr) && (customers(&e.dr) || e.dr == self.vat) {
                *out.entry(e.cr.clone()).or_default() += e.amount;
            }
            let taxes = chart.is_under(&e.cr, acc::TAX_SETTLEMENTS.code());
            if income(&e.dr) && (customers(&e.cr) || taxes) {
                *out.entry(e.dr.clone()).or_default() -= e.amount;
            }
        }
        out.retain(|_, amount| !amount.is_zero());
        Ok(out)
    }
}

/// The accounts of the lines of `doc`, which is `sale` or a change of its price: the accounts of an
/// adjustment are those of the sale, so the contract is read on the date of the sale.
fn accounts_of(
    ctx: &dyn PostingReads,
    doc: &Document,
    sale: &Doc<SalesInvoice>,
) -> Result<Resolver> {
    let contract: Ref<Contract> = sale.header.contract;
    Resolver::new(ctx, ctx.policy(&doc.org, doc.date)?)?.under_contract(
        ctx,
        &contract.id(),
        sale.doc.date,
    )
}

/// The key of the costs of a service with the analytics `place`: its only cost object, else the
/// service.
fn key_of(ctx: &dyn PostingReads, item: Ref<Item>, place: &Analytics) -> Result<CostObjectKey> {
    let objects = cost_objects(ctx, place)?;
    let object = match objects.first() {
        Some(object) if objects.len() == 1 => Some(Ref::new(*object)),
        Some(_) | None => None,
    };
    Ok(counted_object_key(object, Some(item)))
}

/// What a line has of the income of its document.
#[derive(Debug, Clone, PartialEq)]
struct Share {
    account: Option<Account>,
    amount: Amount,
}

/// Shares the `turnovers` of a document between its `lines`: on every account by the lines of that
/// account. When the accounts of the lines are not those of the entries, all the lines share the
/// whole turnover, on the only account of the entries or on none.
fn spread(lines: &[IncomeLine], turnovers: &BTreeMap<Account, Amount>) -> Result<Vec<Share>> {
    let mut shares = vec![
        Share {
            account: None,
            amount: Amount::ZERO,
        };
        lines.len()
    ];
    if recognized(lines, turnovers)? {
        for (account, turnover) in turnovers {
            let of: Vec<usize> = (0..lines.len())
                .filter(|&i| lines[i].account == *account)
                .collect();
            share_out(lines, &of, *turnover, Some(account), &mut shares)?;
        }
    } else {
        let all: Vec<usize> = (0..lines.len()).collect();
        let total: Amount = turnovers.values().copied().sum();
        let only = turnovers.keys().next().filter(|_| turnovers.len() == 1);
        share_out(lines, &all, total, only, &mut shares)?;
    }
    Ok(shares)
}

/// Shares `total` on `account` between the lines `of` by their amounts.
fn share_out(
    lines: &[IncomeLine],
    of: &[usize],
    total: Amount,
    account: Option<&Account>,
    shares: &mut [Share],
) -> Result<()> {
    let net: Amount = of.iter().map(|&i| lines[i].net).sum();
    if net.is_zero() {
        return Ok(());
    }

    let weights: Vec<_> = of.iter().map(|&i| lines[i].net.decimal()).collect();
    for (&i, amount) in of.iter().zip(Amount::allocate(total, &weights)?) {
        shares[i] = Share {
            account: account.cloned(),
            amount,
        };
    }
    Ok(())
}

/// Whether the accounts of the lines are those of the entries: the same accounts, and each with the
/// share of the turnover that its lines have.
fn recognized(lines: &[IncomeLine], turnovers: &BTreeMap<Account, Amount>) -> Result<bool> {
    let mut nets: BTreeMap<&Account, Amount> = BTreeMap::new();
    for line in lines.iter().filter(|l| !l.net.is_zero()) {
        *nets.entry(&line.account).or_default() += line.net;
    }
    let net: Amount = nets.values().copied().sum();
    if !nets.keys().copied().eq(turnovers.keys()) || net.is_zero() {
        return Ok(false);
    }

    let total: Amount = turnovers.values().copied().sum();
    let weights: Vec<_> = nets.values().map(|a| a.decimal()).collect();
    let expected = Amount::allocate(total, &weights)?;
    let rounding: Amount = lines
        .iter()
        .map(|_| Amount::from_int(ROUNDING_OF_ROW))
        .sum();
    Ok(turnovers
        .values()
        .zip(expected)
        .all(|(turnover, share)| (*turnover - share).abs() <= rounding))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use module_sdk_ledger::acc;
    use module_sdk_ledger::prelude::*;
    use module_sdk_ledger::testing::amount as a;
    use module_sdk_ledger::typed::Account;
    use pretty_assertions::assert_eq;

    use super::{IncomeLine, spread};

    fn services() -> Account {
        acc::REVENUE_SERVICES.account()
    }

    fn other() -> Account {
        acc::OTHER_OPERATING_INCOME_ITEMS.account()
    }

    /// What the lines (account, amount without VAT) get of the turnovers.
    fn shares(
        lines: &[(Account, &str)],
        turnovers: &[(Account, &str)],
    ) -> Vec<(Option<Account>, Amount)> {
        let lines: Vec<IncomeLine> = lines
            .iter()
            .map(|(account, net)| IncomeLine {
                account: account.clone(),
                net: a(net),
            })
            .collect();
        let turnovers: BTreeMap<Account, Amount> = turnovers
            .iter()
            .map(|(account, sum)| (account.clone(), a(sum)))
            .collect();
        spread(&lines, &turnovers)
            .unwrap()
            .into_iter()
            .map(|s| (s.account, s.amount))
            .collect()
    }

    #[test]
    fn every_line_keeps_its_amount_and_account() {
        assert_eq!(
            shares(
                &[
                    (services(), "100.00"),
                    (other(), "30.00"),
                    (other(), "20.01")
                ],
                &[(services(), "100.00"), (other(), "50.01")],
            ),
            [
                (Some(services()), a("100.00")),
                (Some(other()), a("30.00")),
                (Some(other()), a("20.01")),
            ]
        );
    }

    /// 100 and 50 of a currency at 41,00: 4 100,00 and 2 050,00.
    #[test]
    fn a_currency_document_is_shared_in_hryvnias() {
        assert_eq!(
            shares(
                &[(services(), "100.00"), (other(), "50.00")],
                &[(services(), "4100.00"), (other(), "2050.00")],
            ),
            [
                (Some(services()), a("4100.00")),
                (Some(other()), a("2050.00"))
            ]
        );
    }

    #[test]
    fn a_decrease_is_negative() {
        assert_eq!(
            shares(&[(other(), "10.00")], &[(other(), "-10.00")]),
            [(Some(other()), a("-10.00"))]
        );
    }

    /// The card names 719 now, the document was posted to 703.
    #[test]
    fn the_only_account_of_the_entries_is_that_of_every_line() {
        assert_eq!(
            shares(
                &[(other(), "60.00"), (services(), "40.00")],
                &[(services(), "100.00")],
            ),
            [
                (Some(services()), a("60.00")),
                (Some(services()), a("40.00"))
            ]
        );
    }

    /// The accounts are the same, but the second line moved from 719 to 703.
    #[test]
    fn several_accounts_that_do_not_match_give_no_account() {
        assert_eq!(
            shares(
                &[
                    (services(), "60.00"),
                    (services(), "30.00"),
                    (other(), "10.00")
                ],
                &[(services(), "60.00"), (other(), "40.00")],
            ),
            [(None, a("60.00")), (None, a("30.00")), (None, a("10.00"))]
        );
    }
}
