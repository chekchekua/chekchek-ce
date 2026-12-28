//! The tax of a payment to the budget. «Сплата податків і зборів» names it in the record of the
//! money (`money_nature`); «Інше списання» and a manual operation name only an account of 64 or 65,
//! and the tax is in the analytics of their entry.

use std::collections::HashMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::TaxData;
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind, Ref, TypedRow};

use crate::domain::classify::CashFact;
use crate::domain::tax_expense::{PaidTax, Standing, VatOf};
use crate::extensions::vat_payment::month_of;
use crate::model::status::Timeline;

/// What the exceptions of пп. 177.4.3 ПКУ say of the tax of the catalog.
pub fn standing_of(tax: &CatalogItem) -> Result<Standing> {
    let budget_code = tax.data.read(TaxData::F.budget_code)?;
    Ok(PaidTax {
        code: &tax.code,
        budget_code: match &budget_code {
            Some(code) => code.trim(),
            None => "",
        },
    }
    .standing())
}

/// Whether a paid tax is an expense of an entrepreneur on the general system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Expense,
    NoExpense,
    /// ПДВ of a period that the payment does not name ([`VatOf::Unclear`]): no expense yet.
    VatOfUnknownMonth,
}

/// The taxes of the payments, read in the order of the records of the money: a document may pay
/// two taxes with equal sums.
#[derive(Default)]
pub struct PaidTaxes {
    standings: HashMap<Id, Standing>,
    /// The taxes of the entries of a document not yet taken, by its sums (negative: returned).
    of_entries: HashMap<Id, Vec<(Amount, Ref<Tax>)>>,
}

impl PaidTaxes {
    /// The tax of the payment; `None`: neither the record nor the entry names one.
    pub fn of(&mut self, ctx: &ReadCtx<'_>, paid: &CashFact) -> Result<Option<Ref<Tax>>> {
        if paid.tax.is_some() {
            return Ok(paid.tax);
        }
        let left = match self.of_entries.get_mut(&paid.recorder) {
            Some(left) => left,
            None => {
                let named = taxes_of_entries(ctx, &paid.recorder)?;
                self.of_entries.entry(paid.recorder).or_insert(named)
            }
        };
        let sum = if paid.sign > 0 {
            -paid.amount
        } else {
            paid.amount
        };
        let at = left.iter().position(|(amount, _)| *amount == sum);
        Ok(at.map(|at| left.remove(at).1))
    }

    /// What the exceptions of the norm say of the tax ([`PaidTax::standing`]).
    pub fn standing(&mut self, ctx: &ReadCtx<'_>, tax: Ref<Tax>) -> Result<Standing> {
        if let Some(known) = self.standings.get(&tax.id()) {
            return Ok(*known);
        }
        let standing = standing_of(&ctx.catalog_item(&tax.id())?)?;
        self.standings.insert(tax.id(), standing);
        Ok(standing)
    }

    /// Whether the payment of the tax is an expense of an entrepreneur on the general system.
    pub fn verdict(
        &mut self,
        ctx: &ReadCtx<'_>,
        timeline: &Timeline,
        paid: &CashFact,
        tax: Ref<Tax>,
    ) -> Result<Verdict> {
        Ok(match self.standing(ctx, tax)? {
            Standing::Expense => Verdict::Expense,
            Standing::Never => Verdict::NoExpense,
            Standing::Vat => {
                let named = match ctx.document_opt(&paid.recorder)? {
                    Some(doc) => month_of(&doc)?,
                    None => None,
                };
                match timeline.vat_of(paid.moment.date, named) {
                    VatOf::Payer => Verdict::NoExpense,
                    VatOf::NonPayer => Verdict::Expense,
                    VatOf::Unclear => Verdict::VatOfUnknownMonth,
                }
            }
        })
    }
}

/// The sums that the entries of the document pay to the budget (Дт 64, 65 Кт the money), negative
/// for the money the budget returned (Дт the money Кт 64, 65), with the tax of their analytics, in
/// the order of the entries.
fn taxes_of_entries(ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Vec<(Amount, Ref<Tax>)>> {
    let chart = ctx.chart()?;
    let budget = |account: &Account| {
        acc::TAX_SETTLEMENTS.covers(account) || acc::INSURANCE_SETTLEMENTS.covers(account)
    };
    let money = |account: &Account| {
        acc::CASH.covers(account)
            || acc::BANK_ACCOUNTS.covers(account)
            || acc::OTHER_FUNDS.covers(account)
    };
    let mut out = Vec::new();
    for stored in ctx.recorder_entries(recorder)? {
        let entry = stored.entry;
        let (account, sub, amount) = if budget(&entry.dr) && money(&entry.cr) {
            (&entry.dr, &entry.dr_sub, entry.amount)
        } else if budget(&entry.cr) && money(&entry.dr) {
            (&entry.cr, &entry.cr_sub, -entry.amount)
        } else {
            continue;
        };
        let named = chart
            .get(account.code())
            .and_then(|a| a.subconto_index(Tax::CODE))
            .and_then(|i| sub[i].as_deref());
        if let Some(tax) = module_sdk_ledger::stored_id(named, "аналітика «Податок»")?
        {
            out.push((amount, Ref::new(tax)));
        }
    }
    Ok(out)
}
