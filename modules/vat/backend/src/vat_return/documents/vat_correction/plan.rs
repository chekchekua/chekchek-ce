//! `vat.correctionPlan.get`: what to file for a period whose books changed after the filing (a
//! clarifying calculation, a «звітна нова» return before the deadline, or nothing), with the
//! п. 50.1 ПКУ fine, the interest forecast and the payment shortfall.

use chrono::{Datelike, Duration};
use module_sdk_ledger::kernel::{Exact, Rounding, Share};
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use module_sdk_ledger::tax_profile::{ReturnOfMonth, vat_return_of_month};
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};

use super::VatCorrectionHeader;
use super::{NBU_RATE, VAT_CORRECTION};
use module_sdk_ledger::calendar::{NormCalendar, PaymentCount};
use module_sdk_ledger::notice::{Notice, Notices};

use super::CarryMode;
use crate::model::rates::ua_date;
use crate::rules::{VatNotice, VatReturnNotice};
use crate::vat_return::domain::layers::{D2_TABLE, Layer};
use crate::vat_return::domain::lines::{
    L9, L16, L16_1, L16_2, L17, L18, L19_1, L20_1, L20_2, L21, Line,
};
use crate::vat_return::domain::tables::{TableRow, merged_rows, storno};
use crate::vat_return::queries::declaration::{
    self, ClarifiedPeriod, Month, MonthInput, plain, round,
};
use crate::vat_return::queries::filed::{D2_FORMS, Filed, Revision, Source};

/// A calculation line: columns 4, 5, 6 for both columns of the form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatCorrectionPlanLine")]
pub struct PlanLine {
    #[schemars(with = "String")]
    pub code: Line,
    pub label: String,
    pub base_before: Amount,
    pub base_after: Amount,
    pub base_diff: Amount,
    pub vat_before: Amount,
    pub vat_after: Amount,
    pub vat_diff: Amount,
}

/// The filed revision the calculation clarifies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatCorrectionPlanFiled")]
pub struct PlanFiled {
    pub source: Source,
    pub file_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document: Option<Id>,
    pub filed_at: Date,
}

/// `vat.correctionPlan.get`: what to file for a period whose books changed after the filing.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatCorrectionPlan")]
pub struct Plan {
    pub period: Period,
    pub date: Date,
    pub deadline: Date,
    /// `CORRECTION` is a clarifying calculation, `NEW` a «звітна нова» return before the deadline,
    /// `NONE` nothing to file.
    #[serde(serialize_with = "action_code")]
    #[schemars(with = "String", extend("enum" = <Action as module_sdk_ledger::codes::CodeEnum>::CODES))]
    pub action: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filed: Option<PlanFiled>,
    pub lines: Vec<PlanLine>,
    pub underpayment: Amount,
    pub overpayment: Amount,
    pub carry_diff: Amount,
    #[serde(serialize_with = "carry_code")]
    #[schemars(with = "String", extend("enum" = <CarryMode as module_sdk_ledger::codes::CodeEnum>::CODES))]
    pub carry_mode: CarryMode,
    pub routed_amount: Amount,
    pub affected_periods: Vec<Period>,
    #[schemars(with = "rust_decimal::Decimal")]
    pub penalty_rate: Share,
    pub penalty: Amount,
    pub penalty_note: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interest_forecast: Option<Amount>,
    pub payment_shortfall: Amount,
    /// Line 18.2, the reference field: the liabilities of the period not paid on the day.
    pub unpaid_liabilities: Amount,
    /// Line 18.2: the reduction of the unpaid liabilities (positive).
    pub liability_reduction: Amount,
    /// The amount of п. 200¹.3 ПКУ on the day of the calculation (line 19.1, column 3).
    pub sea_amount: Amount,
    pub already_corrected: bool,
    pub basis: String,
    pub notes: Notices,
    /// The storno rows of Д2 (column 6 of the calculation).
    pub d2: Vec<Layer>,
    #[serde(skip)]
    pub corrected: Option<Month>,
}

/// What to file for the period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
#[code_enum(closed)]
pub enum Action {
    /// A clarifying calculation (ст. 50 ПКУ).
    #[value(code = "CORRECTION")]
    Correction,
    /// A «звітна нова» return before the deadline (п. 50.1 ПКУ).
    #[value(code = "NEW")]
    New,
    /// Nothing to file.
    #[value(code = "NONE")]
    None,
}

fn action_code<S: serde::Serializer>(a: &Action, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(a.code())
}

fn carry_code<S: serde::Serializer>(c: &CarryMode, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(c.code())
}

fn none_plan(period: Period, date: Date, deadline: Date, note: Notice) -> Plan {
    Plan {
        period,
        date,
        deadline,
        action: Action::None,
        filed: None,
        lines: Vec::new(),
        underpayment: Amount::ZERO,
        overpayment: Amount::ZERO,
        carry_diff: Amount::ZERO,
        carry_mode: CarryMode::None,
        routed_amount: Amount::ZERO,
        affected_periods: Vec::new(),
        penalty_rate: Share::ZERO,
        penalty: Amount::ZERO,
        penalty_note: String::new(),
        interest_forecast: None,
        payment_shortfall: Amount::ZERO,
        unpaid_liabilities: Amount::ZERO,
        liability_reduction: Amount::ZERO,
        sea_amount: Amount::ZERO,
        already_corrected: false,
        basis: String::new(),
        notes: Notices::from(note),
        d2: Vec::new(),
        corrected: None,
    }
}

/// Recomputes the return lines from a filed revision with a different line 16.1 (the chain of
/// розд. VI п. 6): `(18, 20.2, 21)`. It uses the return's own chain of lines 16–21
/// ([`Totals::compute`]): the filed line 20.1 is the tax debt, and the filed line 20.2 is the
/// requested refund, limited to line 20 − 20.1 (`clamp`), so the limit is computed in one place.
fn rerun(rev: &Revision, r16_1: Amount) -> (Amount, Amount, Amount) {
    let filed = crate::vat_return::registers::settings::ReturnSettings {
        tax_debt: rev.vat(&L20_1),
        // The split of line 20.2 into 20.2.1 and 20.2.2 does not change 18, 20.2 and 21.
        refund_to_account: rev.vat(&L20_2),
        ..Default::default()
    };
    let t = crate::vat_return::queries::declaration::Totals::compute(
        rev.vat(&L9),
        rev.vat(&L17) - rev.vat(&L16),
        r16_1,
        rev.vat(&L16_2),
        rev.line(&L19_1).0,
        &filed,
        true,
    );
    (t.r18, t.r20_2, t.r21)
}

/// The penalty relief that applies, with its note: пп. 69.38 підрозд. 10 розд. XX ПКУ as of the
/// calculation day (the dated norm `tax_self_correction_relief`): «на період з 1 серпня 2023 року
/// до припинення або скасування воєнного стану … у разі самостійного виправлення». An error that
/// falls in a martial law period gives no relief by itself: п. 69.1 of the same підрозділ exempts
/// only a payer that could not fulfil the obligation in time, which is not automatic, and the
/// special norm for self-correction is пп. 69.38.
fn relief(ctx: &dyn module_sdk_ledger::BoundedReads, date: Date) -> Result<Option<String>> {
    let on = module_sdk_ledger::norms::keys::TAX_SELF_CORRECTION_RELIEF.in_force(ctx, date)?;
    if on {
        return Ok(Some("Штраф і пеня не нараховуються: самостійне виправлення помилок з 01.08.2023 до припинення воєнного стану (пп. 69.38 підрозд. 10 розд. XX ПКУ)".into()));
    }
    Ok(None)
}

/// VAT paid to the budget through a date (Dt 641 «ПДВ» Ct 30x / 31x).
fn paid(ctx: &dyn PostingReads, org: &Id, date: Date) -> Result<Amount> {
    crate::sea::paid_to_budget(ctx, org, date)
}

/// Line 18 of a filed return and the last day of its payment.
struct FiledLiability {
    period: Period,
    amount: Amount,
    due: Date,
}

/// Posted calculations other than `skip` dated through `date`: their underpayment and fine.
fn earlier_corrections(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    date: Date,
    skip: Option<AnyDocRef>,
) -> Result<Amount> {
    let mut sum = Amount::ZERO;
    for d in ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![VAT_CORRECTION.into()]),
        to: Some(date),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })? {
        if Some(AnyDocRef(d.id)) == skip {
            continue;
        }
        let f = super::CorrectionFigures::F;
        let get = |id| d.header.read_or_default(id);
        sum += get(f.underpayment)? + get(f.penalty)?;
    }
    Ok(sum)
}

/// The interest forecast (ПКУ пп. 129.1.3, п. 129.4 абз. 3): from the 91st calendar day after the
/// payment deadline through `date`, `base × NBU rate of the day × share / days of the year`
/// («(перевірити)» the divisor 365 / 366 in a leap year). `Err` says why the forecast is not
/// computed, as a note to the accountant.
fn interest(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    due: Date,
    date: Date,
    base: Amount,
) -> Result<std::result::Result<Amount, &'static str>> {
    if !base.is_positive() {
        return Ok(Ok(Amount::ZERO));
    }
    // Reads the norms as of the calculation day, without a fallback (their history is in the
    // module's data file). Before 01.01.2017 (Закон № 1797-VIII) interest on a self-correction
    // followed a different rule: the norms are not in force, so the interest is not computed.
    let (Some(days), Some(share)) = (
        super::INTEREST_DAYS.on(ctx, date)?,
        super::INTEREST_SHARE.on(ctx, date)?,
    ) else {
        return Ok(Err(super::INTEREST_BEFORE_2017));
    };
    let mut d = due + Duration::days(days.get() + 1);
    let mut total = Exact::default();
    while d <= date {
        // The NBU discount rate of the day, a fraction per annum; a stored value that is not a
        // number is an error.
        let Some(rate) = NBU_RATE.on(ctx, d)? else {
            return Ok(Err(
                "Прогноз пені не розраховано: не задано облікову ставку НБУ (норма «Облікова ставка НБУ»)",
            ));
        };
        let year_days: i64 = if module_sdk_ledger::kernel::dates::is_leap_year(d.year()) {
            366
        } else {
            365
        };
        let daily = (Exact::from(base) * rate * Exact::new(share.value()))
            .checked_div(Exact::new(year_days.into()))
            // saturate: a year of zero days does not occur; zero penalty otherwise
            .unwrap_or_default();
        total += daily;
        d += Duration::days(1);
    }
    Ok(Ok(total.round(Rounding::Kopeck)))
}

/// The plan of the calculation of `period` on `date`. `doc` is the calculation being saved: it
/// supplies its п. 200¹.3 ПКУ amount and line 18.2 reduction, and does not count among the
/// «earlier» calculations.
pub fn plan(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    period: Period,
    date: Date,
    doc: Option<&Document>,
) -> Result<Plan> {
    let correction = Correction {
        ctx,
        org,
        period,
        clarified: ClarifiedPeriod::load(ctx, org, period)?,
        date,
        doc,
        filed: Filed::load(ctx, org, doc.map(|d| AnyDocRef(d.id)))?,
        cal: NormCalendar::load(ctx)?,
        // Counts the days of payment from the unmoved deadline unless the policy says otherwise.
        count: PaymentCount::of_policy(&ctx.policy(org, date)?)?,
    };
    let deadline = super::return_filing_deadline(ctx, org, &correction.cal, period)?;
    let Some(rev) = correction.filed.latest(period) else {
        return Ok(none_plan(
            period,
            date,
            deadline,
            Notice::new(
                VatReturnNotice::CorrectionReturnNotFiled,
                format!("Декларацію з ПДВ за {} не подано", period.label_ua()),
            ),
        ));
    };
    correction.plan_against(rev, deadline)
}

/// The calculation of a filed period: what it reads the figures of the plan from.
struct Correction<'a> {
    ctx: &'a dyn module_sdk_ledger::PostingReads,
    org: &'a Id,
    period: Period,
    clarified: ClarifiedPeriod,
    date: Date,
    doc: Option<&'a Document>,
    filed: Filed,
    cal: NormCalendar,
    count: PaymentCount,
}

impl Correction<'_> {
    /// The plan against `rev`, the latest filed revision of the period.
    fn plan_against(&self, rev: &Revision, deadline: Date) -> Result<Plan> {
        let corrected = self.corrected_month(rev)?;
        let lines = compare_lines(&corrected, rev)?;
        let d18 = vat_diff(&lines, &L18);
        let carry_diff = vat_diff(&lines, &L21);
        let underpayment = d18.max_of(Amount::ZERO);
        let affected_periods = self.affected_periods(carry_diff);
        let carry_mode = if !affected_periods.is_empty() {
            CarryMode::Chain
        } else if !carry_diff.is_zero() {
            CarryMode::Routed
        } else {
            CarryMode::None
        };

        let fine = self.fine(underpayment)?;
        let (interest_forecast, not_computed) = match self.interest_forecast(&fine, underpayment)? {
            Ok(amount) => (Some(amount), None),
            Err(why) => (None, Some(why)),
        };
        let payments = self.payments(d18, underpayment + fine.amount)?;
        let unchanged = lines
            .iter()
            .all(|l| l.base_diff.is_zero() && l.vat_diff.is_zero());
        // A month taken in by the return of the first period has no return to file anew.
        let action = if self.date <= deadline && !self.clarified.taken_in {
            Action::New
        } else if unchanged {
            Action::None
        } else {
            Action::Correction
        };

        let mut plan = Plan {
            period: self.period,
            date: self.date,
            deadline,
            action,
            filed: Some(PlanFiled {
                source: rev.source,
                file_name: rev.submission.file_name.clone(),
                document: rev.document,
                filed_at: rev.submission.d_fill,
            }),
            lines,
            underpayment,
            overpayment: (-d18).max_of(Amount::ZERO),
            carry_diff,
            carry_mode,
            routed_amount: if carry_mode == CarryMode::Routed {
                carry_diff
            } else {
                Amount::ZERO
            },
            affected_periods,
            penalty_rate: fine.rate,
            penalty: fine.amount,
            penalty_note: fine.note,
            interest_forecast,
            payment_shortfall: payments.shortfall,
            unpaid_liabilities: payments.unpaid_liabilities,
            liability_reduction: payments.liability_reduction,
            sea_amount: corrected.totals.sea,
            already_corrected: rev.source == Source::Correction,
            basis: rev.describe(self.ctx)?,
            notes: Notices::default(),
            d2: self.storno_layers(&corrected)?,
            corrected: Some(corrected),
        };
        plan.notes = notes_of(&plan, not_computed);
        Ok(plan)
    }

    /// The return of the period by the books as they are now.
    fn corrected_month(&self, rev: &Revision) -> Result<Month> {
        if self.clarified.taken_in {
            return Ok(Month::empty(self.period, self.clarified.span));
        }
        let sea_amount = match self.doc {
            Some(d) => d
                .header
                .read(VatCorrectionHeader::F.sea_amount)?
                .filter(|a| a.is_positive()),
            None => None,
        };
        declaration::month(
            self.ctx,
            self.org,
            self.period,
            &self.filed,
            &MonthInput {
                sea_amount,
                sea_day: Some(self.date),
                r16_2: Some(rev.vat(&L16_2)),
                clamp: true,
                sea_closed: None,
            },
        )
    }

    /// The chain of the next filed periods whose line 18 or 20.2 the change of line 21 reaches
    /// (розд. VI п. 5–6).
    fn affected_periods(&self, carry_diff: Amount) -> Vec<Period> {
        let mut affected = Vec::new();
        let mut carry = carry_diff;
        let mut period = self.period.next();
        while !carry.is_zero() {
            let Some(rev) = self.filed.for_carry(period) else {
                break;
            };
            let (r18, r20_2, r21) = rerun(rev, rev.vat(&L16_1) + carry);
            if r18 == rev.vat(&L18) && r20_2 == rev.vat(&L20_2) {
                break;
            }
            affected.push(period);
            carry = r21 - rev.vat(&L21);
            period = period.next();
        }
        affected
    }

    /// The fine of п. 50.1 ПКУ and its relief.
    fn fine(&self, underpayment: Amount) -> Result<Fine> {
        let relief = relief(self.ctx, self.date)?;
        let rate = module_sdk_ledger::norms::keys::TAX_SELF_CORRECTION_PENALTY_RATE
            .on(self.ctx, self.date)?;
        let relieved = relief.is_some();
        if !underpayment.is_positive() {
            return Ok(Fine {
                rate: Share::ZERO,
                amount: Amount::ZERO,
                note: "Податкові зобов'язання не занижено: штраф не нараховується".into(),
                relieved,
            });
        }
        Ok(match relief {
            Some(note) => Fine {
                rate: Share::ZERO,
                amount: Amount::ZERO,
                note,
                relieved,
            },
            // The fine to the kopeck, line 18.1 in whole hryvnias (п. 4 розд. III Порядку № 21).
            None => Fine {
                rate,
                amount: round(underpayment.part(rate, Rounding::Kopeck)),
                note: format!(
                    "Штраф {} % суми недоплати (п. 50.1 ПКУ пп. «а»): сплатити до подання уточнюючого розрахунку",
                    rate.percent_value().normalize()
                ),
                relieved,
            },
        })
    }

    /// [`interest`] on the underpayment with its fine; none under the relief.
    fn interest_forecast(
        &self,
        fine: &Fine,
        underpayment: Amount,
    ) -> Result<std::result::Result<Amount, &'static str>> {
        if fine.relieved {
            return Ok(Ok(Amount::ZERO));
        }
        let due =
            super::return_payment_deadline(self.ctx, self.org, &self.cal, self.period, self.count)?;
        interest(self.ctx, due, self.date, underpayment + fine.amount)
    }

    /// What was paid through the day against the calculation: `d18` is the change of line 18, and
    /// `to_pay` the underpayment with its fine, paid before the filing (п. 50.1 пп. «а», an
    /// estimate).
    fn payments(&self, d18: Amount, to_pay: Amount) -> Result<Payments> {
        let liabilities = self.filed_liabilities(|filed, period| filed.latest(period))?;
        let paid_total = paid(self.ctx, self.org, self.date)?;
        // The returns as filed; the calculations filed since are counted by their underpayment.
        let due: Amount = self
            .filed_liabilities(|filed, period| {
                filed
                    .of(period)
                    .into_iter()
                    .find(|r| r.source == Source::Declaration)
            })?
            .iter()
            .filter(|l| l.due <= self.date)
            .map(|l| l.amount)
            .sum();
        let itself = self.doc.map(|d| AnyDocRef(d.id));
        let earlier = earlier_corrections(self.ctx, self.org, self.date, itself)?;
        let free = (paid_total - due - earlier).max_of(Amount::ZERO);
        let shortfall = (to_pay - free).max_of(Amount::ZERO);
        if !d18.is_negative() {
            return Ok(Payments {
                shortfall,
                unpaid_liabilities: Amount::ZERO,
                liability_reduction: Amount::ZERO,
            });
        }

        // Line 18.2: the unpaid liabilities of the period, payments covering the oldest first.
        let mut unpaid_liabilities = Amount::ZERO;
        let mut rest = paid_total;
        for l in &liabilities {
            let covered = l.amount.min_of(rest.max_of(Amount::ZERO));
            rest -= covered;
            if l.period == self.period {
                unpaid_liabilities = l.amount - covered;
            }
        }
        let mut liability_reduction = (-d18).min_of(unpaid_liabilities);
        if let Some(doc) = self.doc
            && let Some(asked) = doc
                .header
                .read(VatCorrectionHeader::F.liability_reduction)?
            && asked.is_positive()
        {
            liability_reduction = liability_reduction.min_of(asked);
        }
        Ok(Payments {
            shortfall,
            unpaid_liabilities,
            liability_reduction,
        })
    }

    /// Line 18 of the filed periods, oldest first, by the revision that `revision_of` picks (a
    /// period without one is left out, and so is a month inside another return: its file is not
    /// marked as filed, and that return declares its operations).
    fn filed_liabilities(
        &self,
        revision_of: impl for<'f> Fn(&'f Filed, Period) -> Option<&'f Revision>,
    ) -> Result<Vec<FiledLiability>> {
        let mut periods: Vec<Period> = self.filed.revisions.iter().map(|r| r.period).collect();
        periods.sort();
        periods.dedup();

        let mut out = Vec::new();
        for period in periods {
            let Some(rev) = revision_of(&self.filed, period) else {
                continue;
            };
            if matches!(
                vat_return_of_month(self.ctx, self.org, period)?,
                ReturnOfMonth::InsideOf(_)
            ) {
                continue;
            }
            out.push(FiledLiability {
                period,
                amount: rev.vat(&L18),
                due: super::return_payment_deadline(
                    self.ctx, self.org, &self.cal, period, self.count,
                )?,
            });
        }
        Ok(out)
    }

    /// Д2: the storno rows of the layers.
    fn storno_layers(&self, corrected: &Month) -> Result<Vec<Layer>> {
        let filed_rows = merged_rows(
            self.filed.annexes_of(self.period, D2_FORMS, false),
            D2_TABLE,
        )?;
        let corrected_rows: Vec<TableRow> = corrected.layers.iter().map(Layer::row).collect();
        Ok(storno(&filed_rows, &corrected_rows)
            .iter()
            .filter_map(Layer::from_row)
            .collect())
    }
}

/// The fine of a calculation, with the note that explains it.
struct Fine {
    rate: Share,
    amount: Amount,
    note: String,
    /// Neither the fine nor the interest is charged on the day ([`relief`]).
    relieved: bool,
}

/// What the payments through the day of the calculation leave unpaid.
struct Payments {
    /// The part of the underpayment and its fine to be paid before the filing.
    shortfall: Amount,
    /// Line 18.2 ([`Plan::unpaid_liabilities`], [`Plan::liability_reduction`]).
    unpaid_liabilities: Amount,
    liability_reduction: Amount,
}

/// Every line of the return of the period: as filed and as the books give it now.
fn compare_lines(corrected: &Month, rev: &Revision) -> Result<Vec<PlanLine>> {
    let mut lines = Vec::new();
    for l in declaration::lines_of(&corrected.figures, &corrected.totals) {
        let code = Line::parse(&l.code)
            .map_err(|e| Error::internal(format!("рядок декларації з ПДВ «{}»: {e}", l.code)))?;
        let (base_before, vat_before) = rev.line(&code);
        let base_after = if l.tag_base.is_some() {
            l.base
        } else {
            Amount::ZERO
        };
        lines.push(PlanLine {
            code,
            label: l.label,
            base_before,
            base_after,
            base_diff: base_after - base_before,
            vat_before,
            vat_after: l.vat,
            vat_diff: l.vat - vat_before,
        });
    }
    Ok(lines)
}

/// The change of column Б of a line; a line the return does not have does not change.
fn vat_diff(lines: &[PlanLine], code: &Line) -> Amount {
    match lines.iter().find(|l| l.code == *code) {
        Some(line) => line.vat_diff,
        None => Amount::ZERO,
    }
}

/// The notes to the plan; `not_computed` says why the interest is not forecast.
fn notes_of(plan: &Plan, not_computed: Option<&'static str>) -> Notices {
    let mut notes = Notices::default();
    if plan.action == Action::New {
        notes.put(Notice::new(
            VatReturnNotice::CorrectionByNewReturn,
            format!(
                "До граничного строку подання ({}) помилку виправляють звітною новою декларацією, без штрафу (п. 50.1 ПКУ)",
                ua_date(plan.deadline)
            ),
        ));
    }
    if plan.carry_mode == CarryMode::Chain {
        let names: Vec<String> = plan.affected_periods.iter().map(|p| p.label_ua()).collect();
        notes.put(Notice::new(
            VatReturnNotice::CorrectionChain,
            format!(
                "Зміна рядка 21 впливає на рядок 18 або 20.2 наступних періодів: потрібні уточнюючі розрахунки за {} (розд. VI п. 6 Порядку № 21)",
                names.join(", ")
            ),
        ));
    }
    if plan.carry_mode == CarryMode::Routed {
        notes.put(Notice::new(
            VatReturnNotice::CorrectionRouted,
            format!(
                "Різниця рядка 21 ({}) включається до рядка 16.2 декларації за {} (розд. VI п. 5 Порядку № 21)",
                plain(plan.carry_diff),
                Period::of(plan.date).label_ua()
            ),
        ));
    }
    if plan.payment_shortfall.is_positive() {
        notes.put(Notice::new(
            VatNotice::CorrectionPaymentShortfall,
            shortfall_text(plan.payment_shortfall),
        ));
    }
    if let Some((month, sea)) = plan
        .corrected
        .as_ref()
        .and_then(|m| m.sea_by_books.map(|sea| (m, sea)))
    {
        notes.put(Notice::new(
            VatReturnNotice::CorrectionSeaAmountByBooks,
            sea.text(
                month.totals.r19,
                "в уточнюючий розрахунок («Сума за п. 200¹.3 ПКУ на момент подання»)",
            ),
        ));
    }
    if let Some(why) = not_computed {
        notes.put(Notice::new(
            VatReturnNotice::CorrectionInterestNotComputed,
            why,
        ));
    }
    notes
}

pub(super) fn shortfall_text(a: Amount) -> String {
    format!(
        "Перед поданням уточнюючого розрахунку сплатіть суму недоплати і штраф (п. 50.1 ПКУ): не сплачено {}",
        crate::model::rates::money(a).replace('\u{a0}', " ")
    )
}
