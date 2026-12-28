//! Reads of the income book and of the money movements it is built from: the facts of a record of
//! the core register `money_nature` (the nature of a money movement, declared by its module), the
//! classified movements of a period, the records of `fop.income`, their signed amounts and their
//! sums by declaration row.

use std::collections::HashMap;

use chrono::Datelike;

use module_sdk_ledger::cash::{MoneyNature, NatureRecord};
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;
use module_sdk_ledger::typed::{AnyDocRef, RegisterRecord};

use crate::domain::classify::{CashFact, Class, classify};
use crate::domain::declaration::IncomeByRows;
use crate::model::changed_rules::MONEY_GIVEN_BACK;
use crate::model::overrides;
use crate::model::policy::FopPolicy;
use crate::model::status::Timeline;
use crate::queries::agent_money::is_fee_of_committent;
use crate::registers::INCOME;
use crate::registers::fop_income::{IncomeKind, IncomeRecord};

/// A record of the income book: the calculator `fop.income` writes every row of the register,
/// so a row that does not read is an error, not a row to skip.
pub fn record(m: &StoredMovement) -> Result<IncomeRecord> {
    IncomeRecord::from_reg_row(&m.row)
}

/// The rows for which `keep` holds (a row that does not read is an error).
fn keep(
    rows: impl IntoIterator<Item = StoredMovement>,
    keep: impl Fn(&StoredMovement) -> Result<bool>,
) -> Result<Vec<StoredMovement>> {
    let mut out = Vec::new();
    for m in rows {
        if keep(&m)? {
            out.push(m);
        }
    }
    Ok(out)
}

/// The facts of a `money_nature` record: everything that the module that moved the money wrote,
/// without reading its document (`taxes` caches the codes of the taxes of the payments to the
/// budget).
pub(crate) fn fact(
    ctx: &ReadCtx<'_>,
    taxes: &mut HashMap<Id, String>,
    m: &StoredMovement,
) -> Result<CashFact> {
    let r = NatureRecord::from_reg_row(&m.row)?;
    let tax_code = match r.tax {
        Some(t) => match taxes.get(&t.id()) {
            Some(c) => c.clone(),
            None => {
                let code = ctx.catalog_item(&t.id())?.code;
                taxes.insert(t.id(), code.clone());
                code
            }
        },
        None => String::new(),
    };
    Ok(CashFact {
        recorder: m.recorder_id,
        moment: m.moment,
        sign: m.sign,
        // The whole sale an acquirer or an agent credits less its commission.
        amount: r.gross_sale,
        withheld: r.gross_sale - r.amount,
        nature: r.nature,
        vat: r.vat,
        counterparty: r.counterparty,
        employee: r.employee,
        tax: r.tax,
        tax_code,
        kved: r.kved,
    })
}

/// The income records a period should have, from the classification of the money (the control of
/// the step `fop.income_check`): the facts and the class of every `money_nature` record of the
/// period.
pub fn classified_movements(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<(CashFact, Class)>> {
    let kind = crate::model::status::org_kind(ctx, org)?;
    let mut taxes = HashMap::new();
    let mut out = Vec::new();
    let q = MovementQuery::new(NatureRecord::CODE, *org)
        .after(MomentBound::start_of_day(from))
        .through(MomentBound::end_of_day(to));
    for m in ctx.movements(&q)? {
        let f = fact(ctx, &mut taxes, &m)?;
        let c = class_of(ctx, org, kind, &f)?;
        out.push((f, c));
    }
    Ok(out)
}

/// The class of a movement of money: the accountant's, else by its nature and the policy. A payment
/// whose account says nothing, made «на підставі» a receipt, gives that money back, so the class of
/// the receipt decides: a receipt that was income makes it a refund, any other is not of the book.
/// In the periods that a database of an earlier release has closed or declared it stays as it was
/// ([`MONEY_GIVEN_BACK`]). A receipt that is the fee paid apart by the committent of an agent is
/// income.
pub(crate) fn class_of(ctx: &ReadCtx<'_>, org: &Id, kind: OrgKind, f: &CashFact) -> Result<Class> {
    let (class, manual) = own_class(ctx, org, kind, f)?;
    if manual || f.nature != MoneyNature::NeedsDecision {
        return Ok(class);
    }
    if f.sign > 0 {
        let fee = kind != OrgKind::Legal && is_fee_of_committent(ctx, org, AnyDocRef(f.recorder))?;
        return Ok(if fee {
            Class::Income(IncomeKind::Sale)
        } else {
            class
        });
    }
    if !rule_start::acts_on(ctx, org, &MONEY_GIVEN_BACK, f.moment.date)? {
        return Ok(class);
    }
    let of_income = returned_receipt(ctx, org, kind, f)?
        .iter()
        .any(|(_, receipt)| matches!(receipt, Class::Income(_)));
    Ok(if of_income { Class::Refund } else { class })
}

/// The class of the movement by itself and whether the accountant set it.
fn own_class(ctx: &ReadCtx<'_>, org: &Id, kind: OrgKind, f: &CashFact) -> Result<(Class, bool)> {
    let policy = FopPolicy::of(ctx, org, f.moment.date)?;
    let over = overrides::get(ctx, &f.recorder)?;
    let class = classify(f, kind, &policy, over.as_ref().map(|o| o.kind.as_str()));
    Ok((class, over.is_some()))
}

/// The money of the receipt that the payment `f` gives back («на підставі»), with its classes;
/// empty for a payment made on no receipt.
pub(crate) fn returned_receipt(
    ctx: &ReadCtx<'_>,
    org: &Id,
    kind: OrgKind,
    f: &CashFact,
) -> Result<Vec<(CashFact, Class)>> {
    let basis = ctx.document_opt(&f.recorder)?.and_then(|d| d.based_on);
    let Some(basis) = basis else {
        return Ok(Vec::new());
    };
    let mut out = money_of(ctx, org, kind, AnyDocRef(basis))?;
    out.retain(|(receipt, _)| receipt.sign > 0);
    Ok(out)
}

/// The movements of money of one document with their classes by themselves.
pub(crate) fn money_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    kind: OrgKind,
    document: AnyDocRef,
) -> Result<Vec<(CashFact, Class)>> {
    let mut taxes = HashMap::new();
    let mut out = Vec::new();
    for m in ctx.movements(&MovementQuery::new(NatureRecord::CODE, *org).recorder(document.id()))? {
        let f = fact(ctx, &mut taxes, &m)?;
        let (class, _) = own_class(ctx, org, kind, &f)?;
        out.push((f, class));
    }
    Ok(out)
}

/// What the payments made «на підставі» the receipt gave back through the day `to`.
pub(crate) fn given_back(
    ctx: &ReadCtx<'_>,
    org: &Id,
    receipt: AnyDocRef,
    to: Date,
) -> Result<Amount> {
    let mut sum = Amount::ZERO;
    for doc in ctx.documents_based_on(&receipt.id())? {
        for m in ctx.movements(&MovementQuery::new(NatureRecord::CODE, *org).recorder(doc.id))? {
            if m.sign < 0 && m.moment.date <= to {
                sum += NatureRecord::from_reg_row(&m.row)?.amount;
            }
        }
    }
    Ok(sum)
}

/// The income of a range from commission agents that came by no money, VAT included: from
/// the settlements of their contracts, not from the rows the calculator `fop.commission_income`
/// wrote, so a book it did not recalculate differs. What was closed or declared before the update
/// that brought the rule is not in the book ([`commission_income::former_rule_through`]).
pub fn commission_income(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    from: Date,
    to: Date,
) -> Result<Amount> {
    use crate::calculators::commission_income;
    let kind = crate::model::status::org_kind(ctx, org)?;
    let kept = commission_income::former_rule_through(ctx, org)?;
    let mut sum = Amount::ZERO;
    for (agent, contract) in commission_income::deals(ctx, org, to)? {
        for row in commission_income::deal_income(ctx, org, agent, contract)? {
            let date = row.at.moment.date;
            if date >= from
                && date <= to
                && kept.is_none_or(|last| date > last)
                && t.on(date)
                    .is_some_and(|s| s.value().commission_income(kind))
            {
                // For one no longer a VAT payer the book takes the whole sum.
                sum += row.gross;
            }
        }
    }
    Ok(sum)
}

/// Rows of `fop.income` of a range (income book source).
pub fn income_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<StoredMovement>> {
    // The movements in the date window.
    ctx.movements_of_period(INCOME, org, from, to, &DimFilter::new())
}

/// Rows of `fop.income` that `doc` itself recorded on its date: the day's [`income_rows`] with the
/// document as the recorder, read by the recorder alone (a bounded read, for the warnings of the
/// form).
pub fn own_income_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<StoredMovement>> {
    Ok(ctx
        .recorder_movements(&doc.id)?
        .into_iter()
        .filter(|m| m.register == INCOME && m.org == doc.org && m.moment.date == doc.date)
        .collect())
}

/// Signed amount of an income row (`refund` negative); passive rows give 0.
pub fn signed_income(m: &StoredMovement) -> Result<Amount> {
    Ok(signed(&record(m)?))
}

/// Signed amount of a record (`refund` negative); passive records give 0.
pub fn signed(r: &IncomeRecord) -> Amount {
    if r.kind == IncomeKind::Refund {
        -r.amount
    } else if r.kind.is_income() {
        r.amount
    } else {
        Amount::ZERO
    }
}

/// The date of the receipt whose income the record changes, when that receipt is in an earlier tax
/// period than the record: a refund of an advance (ЗІР 107.01.07 № 42109; the calculator
/// `fop.income` matches it with the receipts of the buyer) or a correction of the income of a
/// commission agent. The income book has the record on its own date; the declaration moves it to the
/// period of the receipt.
pub fn income_date(m: &StoredMovement) -> Result<Option<Date>> {
    Ok(record(m)?.income_date)
}

/// The date that places an income book record in a period of the declaration: for a refunded
/// advance of an earlier tax period, the date of its receipt ([`income_date`]); otherwise the date
/// of the record.
pub fn effective_date(m: &StoredMovement) -> Result<Date> {
    // saturate: an income without its own date is dated by the movement
    Ok(income_date(m)?.unwrap_or(m.moment.date))
}

/// The signed income of a record as it counts toward the limit of a year ([`signed_income`]): a
/// refund of an advance received in another year reduces the income of that year, not of this one
/// («дохід періоду повернення на цю суму не зменшується»).
pub fn year_signed_income(m: &StoredMovement, year: Year) -> Result<Amount> {
    Ok(match income_date(m)? {
        Some(d) if !year.contains(d) => Amount::ZERO,
        Some(_) | None => signed_income(m)?,
    })
}

/// The kinds of records that change the income of an earlier receipt.
const LATER_KINDS: [IncomeKind; 2] = [IncomeKind::Refund, IncomeKind::Correction];

/// The refunds and corrections dated in a range (by their own date) that change the income of an
/// earlier tax period ([`income_date`]).
pub fn changes_of_prior_periods(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<StoredMovement>> {
    let mut out = Vec::new();
    for kind in LATER_KINDS {
        let rows = ctx.movements(
            &MovementQuery::new(INCOME, *org)
                .filter(DimFilter::new().dim(IncomeRecord::F.kind, &kind))
                .after(MomentBound::start_of_day(from))
                .through(MomentBound::end_of_day(to)),
        )?;
        out.extend(keep(rows, |m| Ok(income_date(m)?.is_some()))?);
    }
    Ok(out)
}

/// The last days whose records that change the income of a period are known when it is computed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Known {
    refunds: Date,
    corrections: Date,
}

impl Known {
    /// Everything recorded.
    pub const ALL: Known = Known {
        refunds: dates::OPEN_END,
        corrections: dates::OPEN_END,
    };

    /// The data as they stood at the end of the day: a closing step gives the same result whatever
    /// is recorded afterwards.
    pub fn through(day: Date) -> Self {
        Known {
            refunds: day,
            corrections: day,
        }
    }

    /// The reporting declaration of a period that ends on `end`. An advance refunded afterwards is
    /// still its income (ЗІР 107.01.07 № 44167); the money of a committent never was, so what a later
    /// document showed of it is in the declaration (п. 44.1, 292.4 ПКУ).
    pub fn reporting(end: Date) -> Self {
        Known {
            refunds: end,
            ..Known::ALL
        }
    }

    /// The declaration of a period that ends on `end`, filed on `day`: what was recorded later is in
    /// the declaration that clarifies it.
    pub fn filed(end: Date, day: Date) -> Self {
        Known {
            refunds: end,
            corrections: day,
        }
    }

    /// The same for an earlier period that ends on `end`.
    pub fn of_earlier(self, end: Date) -> Self {
        Known {
            refunds: self.refunds.min(end),
            ..self
        }
    }

    fn of(self, kind: IncomeKind) -> Date {
        if kind == IncomeKind::Correction {
            self.corrections
        } else {
            self.refunds
        }
    }
}

/// The income book records that belong to a range of the declaration: the records of the range,
/// less those that change an earlier period, plus the later `known` ones that change the receipts of
/// the range ([`effective_date`]).
pub fn attributed_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: Date,
    to: Date,
    known: Known,
) -> Result<Vec<StoredMovement>> {
    let in_range = |d: Date| from <= d && d <= to;
    let mut rows = keep(income_rows(ctx, org, from, to)?, |m| {
        Ok(in_range(effective_date(m)?))
    })?;
    for kind in LATER_KINDS {
        let through = known.of(kind);
        if through <= to {
            continue;
        }
        let later = ctx.movements_of_period(
            INCOME,
            org,
            dates::next_day(to),
            through,
            &DimFilter::new().dim(IncomeRecord::F.kind, &kind),
        )?;
        rows.extend(keep(later, |m| Ok(income_date(m)?.is_some_and(in_range)))?);
    }
    Ok(rows)
}

/// The corrections recorded after the day `to` that are `known` and change the income of the days
/// through it.
pub fn later_corrections(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    to: Date,
    known: Known,
) -> Result<Vec<StoredMovement>> {
    if known.corrections <= to {
        return Ok(Vec::new());
    }
    let later = ctx.movements_of_period(
        INCOME,
        org,
        dates::next_day(to),
        known.corrections,
        &DimFilter::new().dim(IncomeRecord::F.kind, &IncomeKind::Correction),
    )?;
    keep(later, |m| Ok(income_date(m)?.is_some_and(|d| d <= to)))
}

/// The income of a range by the rows 01–07 of the declaration: each income book record goes by the
/// group of the status on its date.
pub fn income_by_rows(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    from: Date,
    to: Date,
) -> Result<IncomeByRows> {
    income_by_rows_as_of(ctx, org, timeline, from, to, Known::ALL)
}

/// [`income_by_rows`] with the `known` later changes of the receipts of the range
/// ([`attributed_rows`]). A record that changes an earlier period goes by the group of the status on
/// the date of the receipt.
pub fn income_by_rows_as_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    timeline: &Timeline,
    from: Date,
    to: Date,
    known: Known,
) -> Result<IncomeByRows> {
    let mut out = IncomeByRows::default();
    for m in attributed_rows(ctx, org, from, to, known)? {
        let r = record(&m)?;
        if r.kind == IncomeKind::Passive {
            out.passive += r.amount;
            continue;
        }
        let v = signed(&r);
        if v.is_zero() {
            continue;
        }
        let sign_vat = if r.kind == IncomeKind::Refund {
            -r.vat
        } else {
            r.vat
        };
        out.vat += sign_vat;
        let group = timeline
            .on(effective_date(&m)?)
            .map(OnDate::into_value)
            .and_then(|s| s.group);
        out.add(r.kind, r.rate_class, group, v);
        if v.is_positive() && !out.kveds.contains(&r.kved) {
            out.kveds.push(r.kved);
        }
    }
    // The income of the year before the start of accounting (document «Вступні дані єдиного
    // податку»): the limit and the cumulative declaration count from 1 January (п. 291.4, 296.7
    // ПКУ).
    let legal = crate::model::status::org_kind(ctx, org)? == OrgKind::Legal;
    for year in from.year()..=to.year() {
        // The years of the dates in the books are calendar years (`parse_date`).
        let year = Year::new(year).map_err(|e| Error::internal(e.to_string()))?;
        if let Some(o) = crate::queries::opening::of_year(ctx, org, year)? {
            o.add_to(&mut out, timeline, legal, from, to);
        }
    }
    Ok(out)
}
