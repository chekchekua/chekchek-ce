//! «Авансовий звіт» in the currency of the advance ([`Report`]): the hryvnias of its expenses and
//! per diem.
//!
//! НП(С)БО 21 п. 6: currency issued under report is an advance, so an expense within it takes the
//! rate of the day of the issue (several issues are spent in their order,
//! [`module_sdk_ledger::accountable::CurrencyAdvances`]), and what is spent above it takes the rate
//! of the day the report is approved (п. 5): the debt to the employee is in hryvnias.

use chrono::Datelike;
use module_sdk_ledger::accountable::{CurrencyAdvances, FormerDifference, Spent};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, Currency, Days, FxRate, Rounding};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Currencies, TypedRow};

use super::TABLE;
use super::model::{AdvanceReportHeader, AdvanceReportTables, ExpenseLine};
use super::per_diem::{PerDiem, fx_on, times};
use crate::documents::common::preview_bound;

/// The currency of the report, if it is a foreign one: a blank field means a report in hryvnias.
pub fn of_report(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Currency>> {
    let Some(card) = doc.header.read(AdvanceReportHeader::F.currency)? else {
        return Ok(None);
    };
    let currency = module_sdk_ledger::fx::currency(ctx, Some(card.id()))?;
    Ok(currency.is_foreign().then_some(currency))
}

/// An amount of the report in the currency with its hryvnias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Value {
    spent: Spent,
    above_uah: Amount,
}

impl Value {
    /// A row whose amount is not entered yet: the check of the row asks for it.
    fn blank(currency: Currency) -> Self {
        Value {
            spent: Spent {
                covered: CurAmount::zero(currency),
                covered_uah: Amount::ZERO,
                above: CurAmount::zero(currency),
            },
            above_uah: Amount::ZERO,
        }
    }

    pub fn uah(&self) -> Amount {
        self.spent.covered_uah + self.above_uah
    }

    /// The credits of 372: the part within the advance in its currency, the part above in hryvnias.
    pub(super) fn credits(&self) -> Credits {
        Credits(
            [
                (self.spent.covered_uah, Some(self.spent.covered)),
                (self.above_uah, None),
            ]
            .into_iter()
            .filter(|(uah, _)| !uah.is_zero())
            .collect(),
        )
    }
}

/// The parts of the credit of 372 for one row, taken in their order.
pub(super) struct Credits(std::collections::VecDeque<(Amount, Option<CurAmount>)>);

impl Credits {
    /// A row in hryvnias.
    pub fn uah(amount: Amount) -> Self {
        Credits([(amount, None)].into_iter().collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The parts for the next `uah`; the last of a currency part takes the rest of its currency.
    pub fn take(&mut self, uah: Amount) -> Vec<(Amount, Option<CurAmount>)> {
        let mut left = uah;
        let mut out = Vec::new();
        while !left.is_zero() {
            let Some((part, cur)) = self.0.pop_front() else {
                out.push((left, None));
                break;
            };
            if part <= left {
                left -= part;
                out.push((part, cur));
                continue;
            }
            let share = cur.map(|c| {
                let number = Amount::new(c.amount().decimal() * left.decimal() / part.decimal());
                CurAmount::new(number, c.currency())
            });
            out.push((left, share));
            let rest = cur
                .zip(share)
                .map(|(c, s)| CurAmount::new(c.amount() - s.amount(), c.currency()));
            self.0.push_front((part - left, rest));
            break;
        }
        out
    }
}

/// The amounts of a report in a currency.
#[derive(Debug, Clone)]
pub struct Report {
    pub currency: Currency,
    /// By the rows of the expenses.
    pub rows: Vec<Value>,
    pub per_diem: Value,
    /// What the closing recognised on the spent part of the advance before the rule of the rate of
    /// the issue acted: the report reverses it ([`Report::reversals`]).
    pub former: Vec<FormerDifference>,
    /// The currency of the advances left after the report, for the person to return.
    pub left: CurAmount,
    /// Something is spent above the advance and the currency has no rate on the date of the report.
    pub lacks_rate: bool,
}

impl Report {
    /// `per_diem` is the per diem of the report ([`super::per_diem::per_diem`]). `None` for a report
    /// in hryvnias.
    pub fn read(
        ctx: &dyn BoundedReads,
        doc: &Document,
        per_diem: &PerDiem,
        bound: MomentBound,
    ) -> Result<Option<Self>> {
        let Some(currency) = of_report(ctx, doc)? else {
            return Ok(None);
        };
        let Some(employee) = doc.header.read(AdvanceReportHeader::F.employee)? else {
            return Ok(None);
        };
        let mut advances = CurrencyAdvances::read(
            ctx,
            &doc.org,
            &employee.id().to_string(),
            currency,
            bound,
            Some(AnyDocRef(doc.id)),
        )?;
        let rate = fx_on(ctx, currency, doc.date)?;
        let mut lacks_rate = false;
        let mut value = |cur: Amount| -> Result<Value> {
            let spent = advances.take(CurAmount::new(cur, currency))?;
            let above_uah = match rate {
                _ if spent.above.is_zero() => Amount::ZERO,
                Some(rate) => FxRate::convert(rate, spent.above)?,
                None => {
                    lacks_rate = true;
                    Amount::ZERO
                }
            };
            Ok(Value { spent, above_uah })
        };

        let mut rows = Vec::new();
        for row in doc.rows(TABLE) {
            rows.push(match row.read_number(ExpenseLine::F.amount_cur)? {
                Some(cur) => value(cur)?,
                None => Value::blank(currency),
            });
        }
        let per_diem = value(per_diem_cur(per_diem, currency))?;
        Ok(Some(Report {
            currency,
            rows,
            per_diem,
            former: advances.undone(),
            left: advances.left()?,
            lacks_rate,
        }))
    }
}

/// The per diem of all the days in the currency of the report; a per diem in Ukraine is in hryvnias.
fn per_diem_cur(per_diem: &PerDiem, currency: Currency) -> Amount {
    match per_diem.abroad.as_ref().filter(|a| a.currency == currency) {
        Some(a) if per_diem.days.get() > 0 => times(a.rate_cur.amount(), per_diem.days),
        _ => Amount::ZERO,
    }
}

/// What a report in a currency leaves of the balance of the person.
pub(crate) struct Outcome {
    /// The currency of the advances left to return.
    pub left: CurAmount,
    /// The hryvnias of the differences of the former rule that the report reverses
    /// ([`Report::reversals`]): they leave the balance of the person with it.
    pub reversed: Amount,
}

/// `None` for a report in hryvnias.
pub(crate) fn outcome(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Outcome>> {
    if of_report(ctx, doc)?.is_none() {
        return Ok(None);
    }
    let per_diem = super::per_diem::per_diem(ctx, doc)?;
    let report = Report::read(ctx, doc, &per_diem, preview_bound(doc))?;
    Ok(report.map(|r| Outcome {
        left: r.left,
        reversed: r.reversed(doc.date),
    }))
}

/// Writes the hryvnias of the rows and gives `per_diem` the hryvnias of the advance. Returns the
/// differences of the former rule that the report reverses.
pub(super) fn fill(
    ctx: &dyn BoundedReads,
    doc: &mut Document,
    per_diem: &mut PerDiem,
) -> Result<Amount> {
    let bound = preview_bound(doc);
    let Some(report) = Report::read(ctx, doc, per_diem, bound)? else {
        // A draft without the employee keeps what is entered.
        if of_report(ctx, doc)?.is_some() {
            return Ok(Amount::ZERO);
        }
        // Without the currency of the report its amounts in the currency are nothing.
        if !doc.rows(TABLE).is_empty() {
            for row in doc.rows_mut(TABLE) {
                row.unset(ExpenseLine::F.amount_cur);
            }
        }
        return Ok(Amount::ZERO);
    };
    if !report.rows.is_empty() {
        for (row, value) in doc.rows_mut(TABLE).iter_mut().zip(&report.rows) {
            row.write(ExpenseLine::F.amount, value.uah());
        }
    }
    report.value_per_diem(per_diem);
    Ok(report.reversed(doc.date))
}

/// The differences of the former rule that a report cannot reverse itself: they were recognised in
/// an earlier year and are corrected through account 44 by an accounting note (НП(С)БО 6 п. 4).
pub(super) fn of_earlier_years(
    ctx: &dyn BoundedReads,
    doc: &Document,
) -> Result<Vec<FormerDifference>> {
    if of_report(ctx, doc)?.is_none() {
        return Ok(Vec::new());
    }
    let per_diem = super::per_diem::per_diem(ctx, doc)?;
    let bound = preview_bound(doc);
    let Some(report) = Report::read(ctx, doc, &per_diem, bound)? else {
        return Ok(Vec::new());
    };
    let mut former = report.former;
    former.retain(|d| d.date.year() < doc.date.year());
    Ok(former)
}

impl Report {
    /// The differences of the former rule that the report of `date` reverses: those of its year.
    pub(super) fn reversals(&self, date: Date) -> impl Iterator<Item = &FormerDifference> {
        self.former
            .iter()
            .filter(move |d| d.date.year() == date.year())
    }

    /// The hryvnias of [`Report::reversals`].
    fn reversed(&self, date: Date) -> Amount {
        self.reversals(date).map(|d| d.uah).sum()
    }

    /// The per diem abroad in the hryvnias of the advance instead of the rate of the trip.
    pub fn value_per_diem(&self, per_diem: &mut PerDiem) {
        let abroad = per_diem
            .abroad
            .as_ref()
            .is_some_and(|a| a.currency == self.currency);
        if abroad && let Some(of_day) = self.per_diem.uah() / per_diem.days {
            per_diem.amount = self.per_diem.uah();
            per_diem.rate = (of_day * Days::new(1)).round(Rounding::Kopeck);
        }
    }
}

/// The checks of a report in a currency: every row has its amount in the currency, no tax credit
/// (a seller abroad charges no Ukrainian VAT) and no supplier contract in a currency; the per diem
/// abroad is in the currency of the report; what is above the advance has a rate.
pub(super) fn check(
    ctx: &dyn BoundedReads,
    doc: &Document,
    per_diem: &PerDiem,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let bound = preview_bound(doc);
    let Some(report) = Report::read(ctx, doc, per_diem, bound)? else {
        return Ok(());
    };
    let (h, l, code) = (AdvanceReportHeader::F, ExpenseLine::F, report.currency);

    for (i, row) in doc.rows(TABLE).iter().enumerate() {
        let mut error = |field: &str, text: &str| {
            errors.push(FieldError::new(
                super::row_path(i, field),
                super::row_msg(i, text),
            ));
        };
        if !row
            .read_number(l.amount_cur)?
            .is_some_and(|a| a.is_positive())
        {
            error(
                l.amount_cur.name(),
                &format!("вкажіть суму в {code}, більшу за нуль"),
            );
        }
        if row.read(l.vat_amount)?.is_some_and(|v| !v.is_zero()) {
            error(
                l.vat_amount.name(),
                "у звіті у валюті податкового кредиту немає: витрату з українським ПДВ внесіть окремим звітом у гривні",
            );
        }
        if let Some(contract) = row.read(l.contract)?
            && module_sdk_ledger::fx::contract_currency_of(ctx, &contract.id())?.is_foreign()
        {
            error(
                l.contract.name(),
                "договір у валюті: оплату постачальникові проведіть документом «Списання з банківського рахунку» або «Видатковий касовий ордер»",
            );
        }
    }
    if let Some(a) = &per_diem.abroad
        && a.currency != report.currency
        && a.rate_cur.is_positive()
    {
        errors.push(FieldError::new(
            h.per_diem_currency.name(),
            format!(
                "Добові — у {}, а звіт — у {code}: добові в іншій валюті внесіть окремим авансовим звітом",
                a.currency
            ),
        ));
    }

    if report.lacks_rate {
        errors.push(FieldError::new(
            h.currency.name(),
            format!(
                "Витрачено більше, ніж видано під звіт у {code}, а курс НБУ {code} на {} не встановлено; задайте курс у розділі «Курси валют»",
                kernel::format_date_ua(doc.date)
            ),
        ));
    }
    Ok(())
}

/// A report in hryvnias of an employee who still has currency issued under report: the currency the
/// report should name.
pub(super) fn left_in_hryvnias(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Currency>> {
    let Some(employee) = doc.header.read(AdvanceReportHeader::F.employee)? else {
        return Ok(None);
    };
    if of_report(ctx, doc)?.is_some() {
        return Ok(None);
    }
    Ok(module_sdk_ledger::accountable::open_currencies(
        ctx,
        &doc.org,
        &employee.id().to_string(),
        preview_bound(doc),
        Some(AnyDocRef(doc.id)),
    )?
    .into_iter()
    .next())
}

/// The rows of the expenses with the currency of the report.
pub fn lines(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<ExpenseLine>> {
    doc.table_in(
        AdvanceReportTables::F.expenses,
        &Currencies::of(ctx).with_header(&doc.header),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parts_of_a_credit_are_taken_in_their_order() {
        let a = |s: &str| s.parse::<Amount>().unwrap();
        let eur = |s: &str| Some(CurAmount::new(a(s), Currency::EUR));
        // 100 EUR × 45,00 within the advance and 2 275,00 above it
        let mut c = Credits([(a("4500"), eur("100")), (a("2275"), None)].into());
        assert_eq!(c.take(a("900")), [(a("900"), eur("20"))]);
        assert_eq!(
            c.take(a("5875")),
            [(a("3600"), eur("80")), (a("2275"), None)]
        );
        assert_eq!(Credits::uah(a("12")).take(a("12")), [(a("12"), None)]);
    }
}
