//! The return of a period: its figures, the clarifying calculations routed to line 16.2, the
//! negative value carried in and out, and the rows of Д2. A return is requested by the last month
//! of its period ([`span_of`]): a month, or the quarter of a ФОП that chose it (п. 202.3 ПКУ). A
//! quarter's figures are the exact sums of its months, rounded once.

use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use super::d2;
use super::figures::{figures, figures_but_10_4, filing_day, first_period};
use super::plain;
use super::totals::Totals;
use chrono::Datelike;
use module_sdk_ledger::tax_profile::{VatReturnPeriod, vat_first_return};

use crate::vat_return::domain::layers::Layer;
use module_sdk_ledger::typed::FieldSet;

use crate::model::rates::{money, ua_date};
use crate::vat_return::documents::vat_correction::{CarryMode, LINES_TABLE, VatCorrectionHeader};
use crate::vat_return::domain::lines::{Figures, L19_1, L21, round};
use crate::vat_return::queries::filed::{D2_FORMS, Filed};
use crate::vat_return::registers::settings::ReturnSettings;

/// A clarifying calculation routed to line 16.2 of the return of its month (Порядок № 21 розд.
/// VI п. 5): the row of the table «Дані уточнюючих розрахунків» (Т2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatRoutedCorrection")]
pub struct RoutedCorrection {
    pub document: Id,
    pub number: String,
    pub date: Date,
    /// The period it clarifies.
    pub period: Period,
    /// The registration number of the calculation in the DPS (from the receipt).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dps_reg_number: Option<i64>,
    /// Column 6 of line 21 of the calculation.
    pub amount: Amount,
    /// Its storno rows of Д2.
    #[serde(skip)]
    pub d2: Vec<Layer>,
}

/// Posted calculations dated in `period` whose line 21 difference goes to line 16.2 of that period.
pub fn routed_corrections(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<RoutedCorrection>> {
    let mut out = Vec::new();
    for d in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![
            crate::vat_return::documents::vat_correction::VAT_CORRECTION.into(),
        ]),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })? {
        let h = VatCorrectionHeader::read_draft(&d.header).strict()?;
        if h.figures.carry_mode != Some(CarryMode::Routed) {
            continue;
        }
        let Some(clarified) = h.period else {
            continue;
        };
        let amount = d
            .table(LINES_TABLE)?
            .into_iter()
            .find(|r| r.code.as_ref() == Some(&L21))
            .map(|r| r.vat_diff)
            // saturate: a line missing from the return is zero (the form leaves it blank)
            .unwrap_or(Amount::ZERO);
        out.push(RoutedCorrection {
            document: d.id,
            number: d.number.clone(),
            date: d.date,
            period: clarified,
            dps_reg_number: h.dps_reg_number,
            amount,
            d2: crate::vat_return::documents::vat_correction::d2_rows_of(&d)?,
        });
    }
    Ok(out)
}

/// The return period requested by the month `period`, from the single reader in the core
/// ([`module_sdk_ledger::tax_profile::vat_return_period_of_month`]): the month for a monthly payer,
/// the quarter for a ФОП, including its first and last periods (п. 202.3 ПКУ). A month inside a
/// payer's period is rejected with the period to use instead. An organization without a VAT status
/// in that month gets its calendar month.
pub fn span_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    period: Period,
) -> Result<VatReturnPeriod> {
    module_sdk_ledger::tax_profile::vat_return_period_of_month(ctx, org, period)
}

/// The period of the filed return that a clarifying calculation of the month `period` corrects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClarifiedPeriod {
    /// The last month of the period: the key of the return.
    pub month: Period,
    pub span: VatReturnPeriod,
    /// The return of the first period took the operations of this month in, so nothing is left in
    /// the filed return ([`module_sdk_ledger::tax_profile::ReturnOfMonth::TakenIn`]).
    pub taken_in: bool,
}

impl ClarifiedPeriod {
    pub fn load(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        month: Period,
    ) -> Result<Self> {
        use module_sdk_ledger::tax_profile::{ReturnOfMonth, vat_return_of_month};
        let (span, taken_in) = match vat_return_of_month(ctx, org, month)? {
            ReturnOfMonth::TakenIn { own, .. } => (own, true),
            ReturnOfMonth::Return(_) | ReturnOfMonth::InsideOf(_) => {
                (span_of(ctx, org, month)?, false)
            }
        };
        Ok(ClarifiedPeriod {
            month,
            span,
            taken_in,
        })
    }
}

/// The calendar months a return period touches, in order.
pub fn months_of(span: &VatReturnPeriod) -> Vec<Period> {
    let mut out = Vec::new();
    let mut p = Period::of(span.from());
    let last = Period::of(span.to());
    while p <= last {
        out.push(p);
        p = p.next();
    }
    out
}

/// The figures of a return period: the exact sums of its months (a quarter is the sum of the events
/// of its three months), with each remark listed once.
pub fn span_figures(ctx: &dyn PostingReads, org: &Id, span: &VatReturnPeriod) -> Result<Figures> {
    sum_of_months(span, |m| figures(ctx, org, m))
}

/// [`span_figures`] without line 10.4, for a reader of the liabilities and the credit: the line has
/// no VAT, and its documents are not read.
pub fn span_figures_but_10_4(
    ctx: &dyn PostingReads,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<Figures> {
    sum_of_months(span, |m| figures_but_10_4(ctx, org, m))
}

/// The sums of the figures of the months of a period, with each remark listed once.
fn sum_of_months(
    span: &VatReturnPeriod,
    of_month: impl Fn(Period) -> Result<Figures>,
) -> Result<Figures> {
    let mut out = Figures::default();
    for m in months_of(span) {
        let f = of_month(m)?;
        for (line, (b, v)) in f.sums {
            out.add(line, b, v);
        }
        for n in f.notes {
            if !out.notes.contains(&n) {
                out.notes.push(n);
            }
        }
    }
    Ok(out)
}

/// One return period computed from the books.
#[derive(Debug, Clone)]
pub struct Month {
    /// The last month of the period: the key of the return (the journal, the settings).
    pub period: Period,
    /// The dates of the period ([`span_of`]).
    pub span: VatReturnPeriod,
    pub figures: Figures,
    pub totals: Totals,
    pub settings: ReturnSettings,
    /// The amount of п. 200¹.3 ПКУ was estimated by the books: nobody gave the one of the electronic
    /// cabinet.
    pub sea_by_books: Option<SeaByBooks>,
    pub routed: Vec<RoutedCorrection>,
    /// The rows of Д2 (empty without line 19).
    pub layers: Vec<Layer>,
    /// The layers carried in were not found in the filed Д2 (a return filed before the program
    /// filled table 1).
    pub layers_incomplete: bool,
}

impl Month {
    /// A return with no figures: what is left of a return whose operations another one took in
    /// ([`ClarifiedPeriod::taken_in`]).
    pub fn empty(period: Period, span: VatReturnPeriod) -> Month {
        Month {
            period,
            span,
            figures: Figures::default(),
            totals: Totals::default(),
            settings: ReturnSettings::default(),
            sea_by_books: None,
            routed: Vec::new(),
            layers: Vec::new(),
            layers_incomplete: false,
        }
    }
}

/// The amount of п. 200¹.3 ПКУ by the books on a day. It may be negative: the books do not have
/// every operation of the СЕА account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeaByBooks {
    pub on: Date,
    pub amount: Amount,
}

impl SeaByBooks {
    /// What the return says of the estimate; `enter` is where the amount of the cabinet goes.
    pub fn text(&self, negative_value: Amount, enter: &str) -> String {
        let on = ua_date(self.on);
        let sum = money(self.amount).replace('\u{a0}', " ");
        let effect = if !self.amount.is_positive() {
            let state = if self.amount.is_zero() {
                "дорівнює нулю".to_string()
            } else {
                format!("від'ємна ({sum})")
            };
            format!(
                "за даними програми на {on} вона {state}, тож усе від'ємне значення {} потрапило в рядок 19.1, а рядок 20 порожній",
                plain(negative_value)
            )
        } else {
            format!(
                "за даними програми на {on} вона становить {sum}, від неї залежить поділ від'ємного значення {} між рядками 19.1 і 20",
                plain(negative_value)
            )
        };
        format!(
            "Рядок 19.1: суму за п. 200¹.3 ПКУ не введено — {effect}. Звірте суму з Електронним кабінетом і внесіть її {enter}"
        )
    }
}

/// The inputs of a month's computation that come from outside the books.
#[derive(Debug, Clone, Default)]
pub struct MonthInput {
    /// The amount of п. 200¹.3 ПКУ (otherwise: the settings, the filed return, the simulator).
    pub sea_amount: Option<Amount>,
    /// The day the amount of п. 200¹.3 ПКУ is simulated on (otherwise: [`filing_day`]).
    pub sea_day: Option<Date>,
    /// The п. 200¹.3 ПКУ amount «на момент подання» kept in the closed month's snapshot (the
    /// service field of line 19.1). In the dry run of a re-closing it replaces the estimate on the
    /// filing day, which depends on today and on the next month's registrations, not on the month's
    /// books (Порядок № 21 розд. V п. 5 пп. 2). The amounts from the settings and from the filed
    /// return still take precedence.
    pub sea_closed: Option<Amount>,
    /// Line 16.2 instead of the routed calculations of the month.
    pub r16_2: Option<Amount>,
    /// Limit line 20.2 to line 20 − 20.1.
    pub clamp: bool,
}

/// Line 21 and the layers of Д2 carried into `period` (line 16.1).
pub fn carry_into(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    filed: &Filed,
) -> Result<(Amount, Vec<Layer>, bool)> {
    let span = span_of(ctx, org, period)?;
    // The first return of a registration: there is no return of it before (п. 202.1, 202.3 ПКУ).
    if span.from().day() != 1 || vat_first_return(ctx, org, &span)?.is_some() {
        return Ok((Amount::ZERO, Vec::new(), false));
    }
    // The previous return covers the period that ends the day before this one starts (a month, or a
    // quarter after a change of the period).
    let prev = period_before(&span);
    if let Some(rev) = filed.for_carry(prev) {
        let r21 = rev.vat(&L21);
        let layers =
            crate::vat_return::domain::layers::from_forms(filed.annexes_of(prev, D2_FORMS, true))?;
        let sum: Amount = layers.iter().map(|l| l.carry).sum();
        let incomplete = (round(sum) - r21).abs() > Amount::from_int(1);
        return Ok((r21, layers, incomplete));
    }
    match first_period(ctx, org)? {
        Some(first) if prev >= first => {
            let m = month(ctx, org, prev, filed, &MonthInput::default())?;
            Ok((m.totals.r21, m.layers, m.layers_incomplete))
        }
        _ => Ok((Amount::ZERO, Vec::new(), false)),
    }
}

/// The month of the return before the period `span`: the month of the day before it starts.
fn period_before(span: &VatReturnPeriod) -> Period {
    // saturate: a period that starts on the first representable day has no day before it, so it
    // uses its own month
    Period::of(span.from().pred_opt().unwrap_or(span.from()))
}

/// The line 16.1 of `period` (line 21 of the previous return, filed or computed).
pub fn carried_in(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Amount> {
    let filed = Filed::load(ctx, org, None)?;
    Ok(carry_into(ctx, org, period, &filed)?.0)
}

/// Computes a month from the books with line 16.1 of the filed revision of the previous one.
pub fn month(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    filed: &Filed,
    input: &MonthInput,
) -> Result<Month> {
    let span = span_of(ctx, org, period)?;
    let f = span_figures(ctx, org, &span)?;
    let (r16_1, carried, incomplete) = carry_into(ctx, org, period, filed)?;
    let mut routed = Vec::new();
    for m in months_of(&span) {
        routed.extend(routed_corrections(ctx, org, m)?);
    }
    let r16_2 = input
        .r16_2
        .unwrap_or_else(|| round(routed.iter().map(|r| r.amount).sum()));
    let settings = crate::vat_return::registers::settings::load(ctx, org, period)?;
    let liabilities = f.liabilities();
    let credit = f.credit_without_carry();
    let negative = (credit + r16_1 + r16_2 - liabilities).max_of(Amount::ZERO);
    let (sea, sea_by_books) = if negative.is_positive() {
        let given = input.sea_amount.or(settings.sea_amount);
        sea_of_return(ctx, org, (period, &span), filed, (given, input))?
    } else {
        (Amount::ZERO, None)
    };
    let totals = Totals::compute(
        liabilities,
        credit,
        r16_1,
        r16_2,
        sea,
        &settings,
        input.clamp,
    );
    let layers = if totals.r19.is_positive() {
        let routed_rows: Vec<Layer> = match input.r16_2 {
            Some(_) => Vec::new(),
            None => routed.iter().flat_map(|r| r.d2.iter().cloned()).collect(),
        };
        let mut items = Vec::new();
        // The decrease of the liabilities by пп. «в» пп. 97.4 is a row of its own, not a part of the
        // liabilities that absorb the credit.
        let mut absorbing = f.exact_liabilities();
        for m in months_of(&span) {
            items.extend(d2::credit_items(ctx, org, m)?);
            let zero_rate = super::special_export::negative_items(ctx, org, m)?;
            absorbing += zero_rate.iter().map(|i| i.vat).sum();
            items.extend(zero_rate);
        }
        items.sort_by_key(|i| i.moment);
        // Uses the exact liabilities, because the rows of Д2 hold kopecks and the credit items are
        // exact; line 19 in whole hryvnias remains the total they are fitted to.
        let mut l = crate::vat_return::domain::layers::compute(
            carried,
            routed_rows,
            &items,
            absorbing,
            totals.r19,
            period,
        );
        crate::vat_return::domain::layers::distribute(&mut l, totals.r20_1, totals.r20_2);
        l
    } else {
        Vec::new()
    };
    Ok(Month {
        period,
        span,
        figures: f,
        totals,
        settings,
        sea_by_books,
        routed,
        layers,
        layers_incomplete: incomplete,
    })
}

/// The amount of п. 200¹.3 ПКУ of a return with a negative value: `given` by the accountant, else
/// the one of the filed return or of the closed month, else the estimate by the books, returned
/// the second time as such.
fn sea_of_return(
    ctx: &dyn PostingReads,
    org: &Id,
    (period, span): (Period, &VatReturnPeriod),
    filed: &Filed,
    (given, input): (Option<Amount>, &MonthInput),
) -> Result<(Amount, Option<SeaByBooks>)> {
    if let Some(amount) = given {
        return Ok((amount, None));
    }

    let kept = filed
        .latest(period)
        .map(|r| r.line(&L19_1).0)
        .filter(|a| a.is_positive())
        .or(input.sea_closed);
    if let (Some(amount), None) = (kept, input.sea_day) {
        return Ok((amount, None));
    }

    let on = match input.sea_day {
        Some(day) => day,
        None => {
            let cal = module_sdk_ledger::calendar::NormCalendar::load(ctx)?;
            filing_day(&cal, span, ctx.app().today())?
        }
    };
    let amount = crate::sea::balance_for(ctx, org, on, Some(period))?.balance;
    Ok((amount, Some(SeaByBooks { on, amount })))
}
