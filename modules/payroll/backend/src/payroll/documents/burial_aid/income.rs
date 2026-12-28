//! The 4ДФ rows of the burial aid (the port «Доходи фізичних осіб»; ознака доходу 146): a row per
//! recipient, the sum of its documents.
//!
//! * графи 3а, 4а, 5а — the month of the document: the whole aid and the taxes of the excess;
//! * графи 3, 4, 5 — the month of the payment: the money paid to the recipient from 685 without a
//!   contract (Дт 685 Кт 30 / 31 / 33) settles the documents in date order, and the part `p` of
//!   what is due pays the income `p × aid / net` with its taxes. The last part takes the rest, so
//!   the paid columns of a settled document equal its accrued ones.
//!
//! The aid has no contract, so a payment from 685 under a contract is of another debt. A payment
//! dated before the document settles the debt that was there before it: only what the recipient
//! already had above that debt (the debit balance of 685 without a contract on the day before) is
//! the aid paid before its document. Графа 3 is the income in fact paid (Порядок № 4 розд. II
//! підрозд. 2 п. 4 пп. 2), so it stays in the month of the payment, and графа 3а in the month of
//! the document: the document warns of its late date ([`paid_before`]).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::CounterpartyData;
use module_sdk_ledger::ports::{PersonIncome, PersonIncomeRow};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind as _, TypedRow as _};

use super::{BurialAid, BurialAidHeader};
use crate::domain::text::OrBlank;
use crate::payroll::model::income_feature::IncomeFeature;

/// The money accounts of a payment.
const MONEY: [&str; 3] = [
    acc::CASH.code(),
    acc::BANK_ACCOUNTS.code(),
    acc::OTHER_FUNDS.code(),
];

/// The provider of the port.
pub struct BurialAidIncome;

/// An aid accrued: the income, its taxes and what is due to the recipient.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Aid {
    doc: Id,
    date: Date,
    recipient: Id,
    income: Amount,
    pdfo: Amount,
    levy: Amount,
    net: Amount,
}

/// The aid paid by a payment on `date`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Paid {
    doc: Id,
    date: Date,
    income: Amount,
    pdfo: Amount,
    levy: Amount,
}

impl PersonIncome for BurialAidIncome {
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        period: Period,
    ) -> Result<Vec<PersonIncomeRow>> {
        // A later document may have been paid in the period.
        let aids = aids(ctx, org)?;
        let Some(last) = aids.last() else {
            return Ok(Vec::new());
        };
        let settlements = settlements(ctx, org, &aids, period.last_day().max(last.date))?;
        let paid = settle(&aids, &settlements);

        // One row per recipient: графа 3а holds the income of a person by its ознака.
        let mut rows: BTreeMap<Id, PersonIncomeRow> = BTreeMap::new();
        for aid in &aids {
            let mut part = blank_row(ctx, aid)?;
            if period.contains(aid.date) {
                (part.accrued, part.pdfo_accrued, part.ml_accrued) =
                    (aid.income, aid.pdfo, aid.levy);
            }
            for p in paid
                .iter()
                .filter(|p| p.doc == aid.doc && period.contains(p.date))
            {
                part.paid += p.income;
                part.pdfo_paid += p.pdfo;
                part.ml_paid += p.levy;
            }
            if part.accrued.is_zero() && part.paid.is_zero() {
                continue;
            }
            match rows.get_mut(&aid.recipient) {
                None => {
                    rows.insert(aid.recipient, part);
                }
                Some(row) => {
                    row.accrued += part.accrued;
                    row.paid += part.paid;
                    row.pdfo_accrued += part.pdfo_accrued;
                    row.pdfo_paid += part.pdfo_paid;
                    row.ml_accrued += part.ml_accrued;
                    row.ml_paid += part.ml_paid;
                }
            }
        }
        Ok(rows.into_values().collect())
    }
}

/// The date of the first payment of the aid `doc` made before the date of the document; `None`
/// when there is none.
pub(super) fn paid_before(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<Date>> {
    let mut all = aids(ctx, &doc.org)?;
    all.retain(|a| a.doc != doc.id);
    let own = aid_of(doc)?;
    all.retain(|a| a.recipient == own.recipient);
    let place = all.partition_point(|a| a.date <= own.date);
    all.insert(place, own);
    let settlements = settlements(ctx, &doc.org, &all, own.date)?;
    Ok(settle(&all, &settlements)
        .into_iter()
        .filter(|p| p.doc == doc.id && p.date < doc.date)
        .map(|p| p.date)
        .min())
}

fn aid_of(d: &Document) -> Result<Aid> {
    let (f, h) = (BurialAidHeader::F, &d.header);
    Ok(Aid {
        doc: d.id,
        date: d.date,
        recipient: h.read_req(f.counterparty)?.id(),
        income: h.read_req(f.amount)?,
        pdfo: h.read_req(f.pdfo)?,
        levy: h.read_req(f.military_levy)?,
        net: h.read_req(f.net)?,
    })
}

/// The posted documents of `org`, in date order.
fn aids(ctx: &dyn PostingReads, org: &Id) -> Result<Vec<Aid>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![BurialAid::CODE.to_string()]),
        status: Some(DocStatus::Posted),
        ascending: true,
        ..Default::default()
    })?;
    docs.iter().map(aid_of).collect()
}

/// The settlements with a recipient on 685 without a contract.
#[derive(Debug, Default)]
struct Settlements {
    /// The money paid, in date order.
    payments: Vec<(Date, Amount)>,
    /// Every turnover, the entries of the aids included: debit positive, credit negative.
    turnovers: Vec<(Date, Amount)>,
}

impl Settlements {
    /// The payments that make what the recipient has above the debts to him on the day before
    /// `date`: the earlier money settled the debts, so these are the last ones, in date order.
    fn advance_before(&self, date: Date) -> Vec<(Date, Amount)> {
        let balance: Amount = self
            .turnovers
            .iter()
            .filter(|(d, _)| *d < date)
            .map(|(_, a)| *a)
            .sum();
        let mut left = balance.max(Amount::ZERO);
        let mut out = Vec::new();
        for &(day, amount) in self.payments.iter().rev().filter(|(d, _)| *d < date) {
            let part = amount.min_of(left);
            if part.is_positive() {
                out.push((day, part));
                left -= part;
            }
        }
        out.reverse();
        out
    }
}

/// The settlements on 685 without a contract up to `to`, by recipient.
fn settlements(
    ctx: &dyn PostingReads,
    org: &Id,
    aids: &[Aid],
    to: Date,
) -> Result<BTreeMap<Id, Settlements>> {
    let chart = ctx.chart()?;
    let account = acc::OTHER_CREDITORS.code();
    let mut out: BTreeMap<Id, Settlements> = aids
        .iter()
        .map(|a| (a.recipient, Settlements::default()))
        .collect();
    for e in ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        to: Some(to),
        account: Some(account.to_string()),
        ..Default::default()
    })? {
        let g = &e.entry;
        for (side, subs, debit) in [(&g.dr, &g.dr_sub, true), (&g.cr, &g.cr_sub, false)] {
            if !chart.is_under(side, account) {
                continue;
            }
            let sub = |i: usize, what: &str| {
                module_sdk_ledger::stored_id(subs.get(i).and_then(Option::as_deref), what)
            };
            let (recipient, contract) = (
                sub(0, "контрагент розрахунків за допомогою на поховання")?,
                sub(1, "договір розрахунків за допомогою на поховання")?,
            );
            let Some(s) = recipient
                .filter(|_| contract.is_none())
                .and_then(|r| out.get_mut(&r))
            else {
                continue;
            };
            s.turnovers
                .push((e.moment.date, if debit { g.amount } else { -g.amount }));
            if debit && MONEY.iter().any(|m| chart.is_under(&g.cr, m)) {
                s.payments.push((e.moment.date, g.amount));
            }
        }
    }
    for s in out.values_mut() {
        s.payments.sort_by_key(|(date, _)| *date);
    }
    Ok(out)
}

/// Settles the aids of each recipient: first by what he was paid above the debts before the date
/// of the aid, then by the payments from that date on, in date order.
fn settle(aids: &[Aid], settlements: &BTreeMap<Id, Settlements>) -> Vec<Paid> {
    let mut out = Vec::new();
    for (recipient, s) in settlements {
        let mut own: Vec<Open> = aids
            .iter()
            .filter(|a| a.recipient == *recipient)
            .map(|a| Open { aid: *a, left: *a })
            .collect();
        // The aids of one day share the advance: their own entries are not in the balance before it.
        let mut advances: BTreeMap<Date, Vec<(Date, Amount)>> = BTreeMap::new();
        for open in &mut own {
            let day = open.aid.date;
            let parts = advances.entry(day).or_insert_with(|| s.advance_before(day));
            for (paid_on, left) in parts.iter_mut() {
                let (part, paid) = open.pay(*paid_on, *left);
                *left -= part;
                out.extend(paid);
            }
        }
        for &(date, amount) in &s.payments {
            let mut rest = amount;
            for open in own.iter_mut().filter(|o| o.aid.date <= date) {
                let (part, paid) = open.pay(date, rest);
                rest -= part;
                out.extend(paid);
            }
        }
    }
    out
}

/// An aid with what of it is not paid yet.
struct Open {
    aid: Aid,
    left: Aid,
}

impl Open {
    /// Pays the aid from `money` on `date`: the part taken and the income it pays. The last part
    /// takes the rest.
    fn pay(&mut self, date: Date, money: Amount) -> (Amount, Option<Paid>) {
        let part = money.min_of(self.left.net);
        if !part.is_positive() {
            return (Amount::ZERO, None);
        }
        let share = |whole: Amount| part.mul_dec(whole.decimal() / self.aid.net.decimal());
        let paid = if part == self.left.net {
            (self.left.income, self.left.pdfo, self.left.levy)
        } else {
            (
                share(self.aid.income),
                share(self.aid.pdfo),
                share(self.aid.levy),
            )
        };
        self.left.net -= part;
        self.left.income -= paid.0;
        self.left.pdfo -= paid.1;
        self.left.levy -= paid.2;
        let paid = Paid {
            doc: self.aid.doc,
            date,
            income: paid.0,
            pdfo: paid.1,
            levy: paid.2,
        };
        (part, Some(paid))
    }
}

/// The row of an aid without sums.
fn blank_row(ctx: &dyn PostingReads, aid: &Aid) -> Result<PersonIncomeRow> {
    let card = ctx.catalog_item(&aid.recipient)?;
    Ok(PersonIncomeRow {
        counterparty: aid.recipient,
        // A РНОКПП erased after the posting leaves графа 2 blank, which the calculation rejects.
        rnokpp: card.data.read(CounterpartyData::F.edrpou)?.or_blank(),
        income_code: IncomeFeature::BURIAL_AID.to_string(),
        accrued: Amount::ZERO,
        paid: Amount::ZERO,
        pdfo_accrued: Amount::ZERO,
        pdfo_paid: Amount::ZERO,
        ml_accrued: Amount::ZERO,
        ml_paid: Amount::ZERO,
        document: Some(aid.doc),
    })
}
