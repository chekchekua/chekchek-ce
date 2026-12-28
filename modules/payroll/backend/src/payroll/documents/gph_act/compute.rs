//! The calculation of the act ([`compute`]): the fee by the months of its period, the ESV of each
//! month ([`Contribution`]), the withholdings and the advances taken.

use std::collections::BTreeSet;

use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::trace::{Source, Trace, Val};
use module_sdk_ledger::kernel::{Exact, Percent};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_treaty::TreatyRate;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use super::authorship::{FeeParts, explain_royalty, royalty_row, take_contract};
use super::insurance::Premiums;
use super::withheld::{Income, Withholdings, advance_trace, withholdings};
use super::{
    ADVANCE_FIELDS, GphActHeader, GphActTotals, GphEsvLine, WORKS, WorkLine, advance, breaks,
    contract_data, contract_of, decisions, month_parts_t,
};
use crate::hr::{Employee, PersonInfo, Timeline, calendar_days};
use crate::payroll::calc::esv::{
    EsvFixed, EsvLine, EsvPart, EsvPrev, diia_esv_person_month, esv_person_month, esv_prev,
};
use crate::payroll::calc::taxes::esv_minimum_applies;
use crate::payroll::calc::{AccrualRow, Env, T_ACCRUALS, T_ESV, T_TAXES};
use crate::payroll::documents::interim::InterimTaxLine;
use crate::payroll::domain::rules;
use crate::payroll::explain::taxes as rule;
use crate::payroll::extensions::person::Nonresident;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Kinds, kind_codes};
use crate::payroll::model::catalogs::gph_contract::{
    GigFeeForm, GphContractDataDraft, GphContractKind,
};
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia;
use crate::payroll::registers::payroll_accruals::history_bound;
use crate::payroll::registers::payroll_taxes::TAXES;

/// The row of works a contract gives.
pub(super) struct Works {
    pub qty: Exact,
    pub unit: Option<String>,
    pub price: Amount,
    pub amount: Amount,
}

/// Fills the row of works from the contract: the subject and 1 × the price of the contract, or, for
/// a fee by the hour, the hours of the period × the rate ([`super::hourly`]). It does so
/// only while the act has no works with an amount, a price or a name, so what the accountant typed
/// stays. A contract without a price gives nothing (the fee is by the tariff of each act).
pub(super) fn works_from_contract(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<()> {
    let w = WorkLine::F;
    // An act of a break alone has no works.
    let typed = !doc.rows(breaks::BREAKS.name()).is_empty()
        || doc
            .rows(WORKS.name())
            .iter()
            .any(|r| !r.blank_at(w.name) || !r.blank_at(w.amount) || !r.blank_at(w.price));
    if typed {
        return Ok(());
    }
    let Some(contract) = contract_of(ctx, doc)? else {
        return Ok(());
    };

    let card = contract_data(&contract)?;
    let works = match card.fee_form {
        Some(GigFeeForm::Hourly) => super::hourly::works(ctx, doc, &card)?,
        Some(GigFeeForm::Period | GigFeeForm::Volume) | None => {
            card.price.filter(|p| p.is_positive()).map(|price| Works {
                qty: Exact::new(Decimal::ONE),
                unit: None,
                price,
                amount: price,
            })
        }
    };
    let Some(works) = works else {
        return Ok(());
    };
    let name = match card.subject.as_deref().map(str::trim) {
        Some(subject) if !subject.is_empty() => subject.to_string(),
        _ => format!("Роботи (послуги) за договором «{}»", contract.name),
    };

    let mut row = Row::new();
    row.write(w.name, name);
    if let Some(unit) = works.unit {
        row.write(w.unit, unit);
    }
    row.write(w.qty, works.qty);
    row.write(w.price, Exact::new(works.price.decimal()));
    row.write(w.amount, works.amount);
    doc.tables.insert(WORKS.name().into(), vec![row]);
    Ok(())
}

pub(super) fn compute(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    clear(doc);
    let pay = Pay::write(doc)?;
    let Some(contract) = contract_card_of(ctx, doc)? else {
        return Ok(());
    };
    let Some(performer) = contract.employee else {
        return Ok(());
    };
    let (Some(from), Some(to)) = (
        doc.header.read(GphActHeader::F.period_from)?,
        doc.header.read(GphActHeader::F.period_to)?,
    ) else {
        return Ok(());
    };
    doc.header.write(GphActHeader::F.employee, performer);
    if to < from || pay.fee.is_negative() || !pay.income().is_positive() {
        return Ok(());
    }
    take_contract(doc, &contract, pay.fee)?;

    let ex = ctx.explain();
    let kinds = Kinds::load(ctx)?;
    // A gig contract uses the same act with its own accrual kind.
    let kind = kinds.by_code(if contract.kind == Some(GphContractKind::Gig) {
        kind_codes::GIG_FEE
    } else {
        kind_codes::GPH_FEE
    })?;
    let parts = FeeParts::of(doc, pay.fee)?;
    let (mut rows, row_traces) = fee_rows(doc, parts, (from, to), performer, kind, ex);

    let rates = Rates::of_month(ctx, &doc.org, Period::of(doc.date))?;
    let emp = Employee::load(ctx, &performer.id())?;
    // Дія Сіті: a specialist's gig fee is taxed at 5 % from the month after acquiring the status
    // (ПКУ пп. 170.14¹.1–170.14¹.2); a civil-law fee at 18 % (п. 167.1).
    let preferential = kind.diia_preferential && diia::is_specialist(&emp);
    // PDFO and military levy from the whole fee, no PSP (абз. 2 пп. 169.2.3 ПКУ)
    let treaty = treaty_of(ctx, doc, &emp)?;
    let premiums = Premiums::of(ctx, doc, (&emp, &kinds), pay.fee, ex)?;
    let income = Income {
        fee: pay.fee,
        breaks: pay.breaks,
        premium: premiums.sums(),
    };
    let withheld = withholdings(income, &rates, preferential, treaty, ex);
    let esv = Contribution::of(ctx, doc, &emp, &rows, preferential, ex)?;

    if let Some(royalty) = royalty_row(doc, &kinds, performer, parts)? {
        explain_royalty(ex, doc, parts, rows.len());
        rows.push(royalty);
    }
    write_accruals(doc, &kinds, performer, (rows, &premiums), ex)?;
    let taxes = tax_row(performer, income, &withheld, esv.total());
    doc.tables.insert(T_ESV.into(), esv.rows.clone());
    doc.tables.insert(T_TAXES.into(), vec![taxes]);
    write_header(
        doc,
        &pay,
        &withheld,
        &esv,
        preferential && rates.diia_pdfo_rate.is_some(),
    );
    premiums.write(doc, withheld.premium.1);
    write_advances(ctx, doc, performer, ex)?;

    for (k, trace) in row_traces.into_iter().enumerate() {
        ex.put(|| Subject::cell(T_ACCRUALS, k, "amount"), trace);
    }
    esv.put(ex);
    withheld.put(ex);
    Ok(())
}

/// The rate of the treaty if the performer is a nonresident on the date of the act and the act is
/// marked. For a resident the statement is cleared, so a change of the contract leaves no stale one.
fn treaty_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    emp: &Employee,
) -> Result<Option<TreatyRate>> {
    let f = GphActHeader::F;
    let nonresident = Nonresident::of(ctx, emp, doc.date)?.is_some();
    let h = &mut doc.header;
    // A blank flag adds no key: the act of a resident stays as it was.
    h.write(f.performer_nonresident, nonresident);
    if !nonresident {
        h.unset(f.treaty_exemption);
    }
    if h.read(f.treaty_exemption)? != Some(true) {
        h.unset(f.treaty_rate);
        h.unset(f.residence_certificate_country);
        h.unset(f.residence_certificate_date);
        h.unset(f.residence_certificate_year);
        return Ok(None);
    }
    Ok(Some(TreatyRate::stated(h.read(f.treaty_rate)?)))
}

/// Removes the results of the former calculation.
fn clear(doc: &mut Document) {
    let f = GphActHeader::F;
    let h = &mut doc.header;
    h.unset(f.amount);
    h.unset(f.break_pay);
    h.unset(f.pdfo);
    h.unset(f.pdfo_rate_percent);
    h.unset(f.diia_preferential);
    h.unset(f.military_levy);
    h.unset(f.insurance_premium);
    h.unset(f.insurance_exempt);
    h.unset(f.insurance_pdfo);
    h.unset(f.pdfo_advance);
    h.unset(f.military_levy_advance);
    h.unset(f.net_advance);
    h.unset(f.esv);
    h.unset(f.to_pay);
    for table in [T_ACCRUALS, T_ESV, T_TAXES] {
        doc.tables.insert(table.into(), Vec::new());
    }
}

/// What the act pays.
struct Pay {
    fee: Amount,
    /// The pay for the breaks is not a part of the fee: its own rate, no ESV.
    breaks: Amount,
}

impl Pay {
    /// Reads the works and the breaks of the act and writes their sums.
    fn write(doc: &mut Document) -> Result<Self> {
        // A row's amount is derived from the quantity and the price
        // ([`super::derive_work_amount`]); a blank amount in a row of the works is zero.
        let mut fee = Amount::ZERO;
        for r in doc.rows(WORKS.name()) {
            fee += r.read_or_default(WorkLine::F.amount)?;
        }
        let pay = Pay {
            fee,
            breaks: breaks::total(doc)?,
        };

        doc.totals.write(GphActTotals::F.total, pay.income());
        doc.header.write(GphActHeader::F.amount, pay.fee);
        if !pay.breaks.is_zero() {
            doc.header.write(GphActHeader::F.break_pay, pay.breaks);
        }
        Ok(pay)
    }

    fn income(&self) -> Amount {
        self.fee + self.breaks
    }
}

/// The card of the contract of the act.
fn contract_card_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<GphContractDataDraft>> {
    contract_of(ctx, doc)?
        .as_ref()
        .map(contract_data)
        .transpose()
}

/// The accrual rows of the fee for the works by the months of the period, with the trace of each.
fn fee_rows(
    doc: &Document,
    parts: FeeParts,
    (from, to): (Date, Date),
    performer: Ref<module_sdk_ledger::kinds::Employee>,
    kind: &AccrualKind,
    ex: Explain<'_>,
) -> (Vec<AccrualRow>, Vec<Option<Trace>>) {
    if !parts.works.is_positive() {
        return (Vec::new(), Vec::new());
    }
    let fee = parts.works + parts.royalty;
    let title = if kind.code == kind_codes::GIG_FEE {
        "Винагорода за гіг-контрактом"
    } else {
        "Винагорода за цивільно-правовим договором"
    };
    month_parts_t(fee, parts.royalty, from, to, ex)
        .into_iter()
        .map(|(month, first, last, amount, trace)| {
            let mut r = AccrualRow::new(performer, kind.reference(), month, amount);
            r.from = Some(first);
            r.to = Some(last);
            r.days = i64::from(calendar_days(first, last));
            r.source = Some(doc.id);
            r.note = format!("{title}, акт {}", doc.number);
            (r, trace)
        })
        .unzip()
}

/// The ESV by months of the act period, one maximum base with the person's other income.
#[derive(Default)]
struct Contribution {
    rows: Vec<Row>,
    /// The ESV of every row of «ЄСВ за місяцями дії», for the trace of the header field; the pay
    /// for a break is not a base of the contribution (ЗІР 201.04.01 № 43717).
    months: Vec<Amount>,
    traces: Vec<Option<Trace>>,
}

/// The other records of the performer in a month of action.
#[derive(Default)]
struct OtherRecords<'a> {
    /// The person's records of the same pool of the Дія Сіті minimum contribution (the wages or the
    /// gig fee, `diia_decisions::SEPARATE_GIG_MINIMUM`).
    pool: EsvFixed<'a>,
    /// The base of the other pool.
    cross_eff: Amount,
    /// Whether a labour record of the person qualifies for the minimum in the month (the minimum on
    /// wages + fee, [`decisions`]).
    labour_min: bool,
}

/// The act whose contribution is computed.
struct ActMonths<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    doc: &'a Document,
    env: &'a Env<'a>,
    emp: &'a Employee,
    info: PersonInfo,
    preferential: bool,
    ex: Explain<'a>,
}

impl Contribution {
    fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        emp: &Employee,
        rows: &[AccrualRow],
        preferential: bool,
        ex: Explain<'_>,
    ) -> Result<Self> {
        let env = Env::load(ctx, doc.org)?;
        let act = ActMonths {
            ctx,
            doc,
            env: &env,
            emp,
            info: PersonInfo::of(ctx, emp)?,
            preferential,
            ex,
        };
        let mut out = Contribution::default();
        for (k, r) in rows.iter().enumerate() {
            for mut line in act.lines(k, r)? {
                out.traces.push(line.trace.take());
                out.months.push(line.esv);
                out.rows.push(esv_row(&line));
            }
        }
        Ok(out)
    }

    fn total(&self) -> Amount {
        self.months.iter().copied().sum()
    }

    fn put(self, ex: Explain<'_>) {
        if !self.total().is_zero() {
            ex.put(
                || Subject::field(GphActHeader::F.esv.name()),
                esv_header_trace(ex, &self.traces, &self.months),
            );
        }
        for (k, trace) in self.traces.into_iter().enumerate() {
            ex.put(|| Subject::cell(T_ESV, k, "esv"), trace);
        }
    }
}

impl ActMonths<'_> {
    /// The contribution on the accrual row `k` of the act.
    fn lines(&self, k: usize, r: &AccrualRow) -> Result<Vec<EsvLine>> {
        let rates = Rates::of_month(self.ctx, &self.doc.org, r.action)?;
        let part = EsvPart {
            emp: self.emp,
            base: r.amount,
            base_own: r.amount,
            own_rows: 1,
            base_interim: Amount::ZERO,
            row: Some(k),
            prev: self.charged_before(self.emp, r.action)?,
            // a civil-law fee never has a minimum base of its own (not the main place of
            // work — п. 12 ч. 1 ст. 1, абз. 3 ч. 5 ст. 8 Закону № 2464-VI); the minimum of a person
            // with a labour record here is that of the record (`decisions::GPH_IN_PERSON_MINIMUM`)
            min_applies: false,
            min_refusal: Some(rules::taxes::reasons::ESV_MIN_NOT_MAIN_PLACE),
            disabled: self.info.disabled_on(self.emp, r.action.last_day()),
            pref_base: if self.preferential {
                r.amount
            } else {
                Amount::ZERO
            },
        };
        let others = self.other_records(r.action)?;
        let fixed = others.pool.sums.eff + others.cross_eff;

        let parts = [part];
        // Дія Сіті: the minimum contribution of a specialist (ч. 14¹ ст. 8 Закону № 2464-VI)
        if rates.diia_pdfo_rate.is_some()
            && let Some(lines) = diia_esv_person_month(
                &parts,
                r.action,
                &rates,
                &others.pool,
                others.cross_eff,
                self.ex,
            )
        {
            return Ok(lines);
        }
        if others.labour_min && decisions::GPH_IN_PERSON_MINIMUM {
            return Ok(vec![fee_in_person_minimum(
                &parts[0],
                r.action,
                &rates,
                &others.pool,
                fixed,
                self.ex,
            )]);
        }
        Ok(esv_person_month(
            &parts,
            r.action,
            &rates,
            fixed,
            others.pool.sums.base,
            self.ex,
            rule::GPH_FEE,
        ))
    }

    /// The contribution of a record charged on `action` by the other documents.
    fn charged_before(&self, emp: &Employee, action: Period) -> Result<EsvPrev> {
        esv_prev(
            self.env,
            emp.reference(),
            action,
            history_bound(self.doc),
            Some(AnyDocRef(self.doc.id)),
            &BTreeSet::new(),
        )
    }

    fn other_records(&self, action: Period) -> Result<OtherRecords<'_>> {
        let pool = diia::esv_pool(self.emp);
        let mut out = OtherRecords::default();
        for other in self.env.same_person(self.emp) {
            let mut charged = self.charged_before(other, action)?;
            if !diia::is_specialist(other) {
                charged.pref_base = Amount::ZERO;
            }
            if diia::esv_pool(other) == pool {
                out.pool.add(other, &charged);
            } else {
                out.cross_eff += charged.eff;
            }
            out.labour_min |= self.has_labour_minimum(other, action)?;
        }
        Ok(out)
    }

    /// Whether `record` is a labour record that qualifies for the minimum base in `action`.
    fn has_labour_minimum(&self, record: &Employee, action: Period) -> Result<bool> {
        if record.employment.is_contractor() {
            return Ok(false);
        }
        let tl = Timeline::load(self.ctx, &self.doc.org, record)?;
        if !tl.employed_any(action.first_day(), action.last_day()) {
            return Ok(false);
        }
        let person = PersonInfo::of(self.ctx, record)?;
        esv_minimum_applies(self.env, record, &person, &tl, action)
    }
}

/// Writes every amount into a fresh row.
fn esv_row(line: &EsvLine) -> Row {
    let f = GphEsvLine::F;
    let mut e = Row::new();
    e.write(f.employee, Ref::new(line.employee));
    e.write(f.action_period, line.action);
    e.write(f.base, line.base);
    e.write(f.accrued, line.accrued);
    e.write(f.total_base, line.total_base);
    e.write(f.base_delta, line.base_delta);
    if !line.min_add.is_zero() {
        e.write(f.min_add, line.min_add);
    }
    e.write(f.rate_percent, Percent::new(line.rate.value().normalize()));
    e.write(f.esv, line.esv);
    if line.diia {
        e.write(f.note, diia::ESV_NOTE.to_string());
    }
    e
}

/// The ESV of a civil-law fee of a person whose labour record here qualifies for the minimum base
/// in the month ([`decisions::GPH_IN_PERSON_MINIMUM`]): the effective base of the person's month is
/// `max(wages + fees, МЗП)` within the maximum (ч. 5 ст. 8 абз. 2, п. 1 ч. 1 ст. 7 Закону
/// № 2464-VI); the act takes the part of it that the other records do not carry yet, never more
/// than its own accruals. The addition up to the minimum stays with the labour record (the payroll
/// computes it with the fee, [`crate::payroll::calc::esv::esv_person_month`]). `fixed` holds the
/// other records of the person, `fixed_eff` their effective base (of all pools).
fn fee_in_person_minimum(
    part: &EsvPart<'_>,
    action: Period,
    rates: &Rates,
    fixed: &EsvFixed<'_>,
    fixed_eff: Amount,
    ex: Explain<'_>,
) -> EsvLine {
    let mut c = ex.calc();
    let accrued_v = c.amount("base", part.base, || {
        // saturate: an optional value not entered: none (0 / empty) is its meaning, as the form shows it
        Source::field(format!("{T_ACCRUALS}/{}/amount", part.row.unwrap_or(0)))
    });
    let accrued_v = if part.prev.base.is_zero() {
        accrued_v
    } else {
        let emp = part.emp.id;
        let prev = c.amount("prevBase", part.prev.base, || {
            Source::register(crate::payroll::registers::payroll_accruals::ACCRUALS)
                .filter("employee", emp)
                .filter("esvPeriod", action)
        });
        c.add(&accrued_v, &prev)
    };
    let accrued = accrued_v.amount();
    let person = part.emp.person_key();
    let register = || {
        Source::register(TAXES)
            .filter("person", person.clone())
            .filter("tax", "esv")
            .filter("actionPeriod", action)
    };
    let all = if fixed.sums.base.is_zero() {
        accrued_v.clone()
    } else {
        let other = c.amount("otherRecordsAccrued", fixed.sums.base, register);
        c.add(&accrued_v, &other)
    };
    let min_wage = rates.min_wage_t(&mut c, "minWage");
    let max_base = rates.max_base_t(&mut c);
    let all = rules::esv_base_t(&mut c, &all, true, &min_wage, &max_base);
    let carried = c.amount("otherRecordsBase", fixed_eff, register);
    let eff = c.sub_nonzero(&all, &carried);
    let eff = c.min(&eff, &accrued_v);
    let cap = c.sub_nonzero(&max_base, &carried);
    let eff = c.min(&eff, &cap);
    let eff = crate::payroll::domain::rules::taxes::non_negative_t(&mut c, &eff);
    let eff = c.because(
        eff,
        crate::payroll::domain::rules::taxes::reasons::ESV_IN_PERSON_MINIMUM,
    );
    let tariff = rates.esv_tariff(part.emp, part.disabled);
    let rate_v = rates.esv_rate_t(&mut c, "rate", tariff);
    let contribution = c.mul(&eff, &rate_v);
    let contribution = c.money(&contribution);
    let emp = part.emp.id;
    let prev = c.amount("prevEsv", part.prev.esv, || {
        Source::register(TAXES)
            .filter("employee", emp)
            .filter("tax", "esv")
            .filter("actionPeriod", action)
    });
    let esv = c.sub_nonzero(&contribution, &prev);
    let eff_a = eff.amount();
    EsvLine {
        employee: part.emp.id,
        action,
        base: part.base,
        total_base: eff_a,
        base_delta: eff_a - part.prev.eff,
        rate: rates.esv_percent_for(part.emp, part.disabled),
        esv: esv.amount(),
        min_applied: false,
        max_applied: eff_a < accrued && accrued + fixed.sums.base > rates.max_base,
        accrued,
        min_add: Amount::ZERO,
        diia: false,
        trace: c.finish(rule::GPH_FEE, &esv),
    }
}

/// The accruals of the act: the fee by months and the royalty, then the pay for the breaks and the
/// premiums of the insurance.
fn write_accruals(
    doc: &mut Document,
    kinds: &Kinds,
    performer: Ref<module_sdk_ledger::kinds::Employee>,
    (fee, premiums): (Vec<AccrualRow>, &Premiums),
    ex: Explain<'_>,
) -> Result<()> {
    let of_breaks = breaks::accruals(doc, kinds, performer)?;
    breaks::explain(ex, &of_breaks, fee.len());
    premiums.explain(ex, fee.len() + of_breaks.len());
    let rows = fee
        .iter()
        .chain(of_breaks.iter().map(|(_, r)| r))
        .chain(&premiums.rows)
        .map(AccrualRow::to_row)
        .collect();
    doc.tables.insert(T_ACCRUALS.into(), rows);
    Ok(())
}

/// The row of `taxes`: the whole income of the performer and what is withheld of it. The taxed
/// premiums are in the bases and not in the sum accrued to pay.
fn tax_row(
    performer: Ref<module_sdk_ledger::kinds::Employee>,
    income: Income,
    withheld: &Withholdings,
    esv: Amount,
) -> Row {
    let f = InterimTaxLine::F;
    let paid = income.fee + income.breaks;
    let mut t = Row::new();
    t.write(f.employee, performer);
    t.write(f.accrued, paid);
    t.write(f.pdfo_base, paid + withheld.premium.0);
    t.write(f.pdfo, withheld.pdfo);
    t.write(f.military_levy_base, paid + income.premium.taxed());
    t.write(f.military_levy, withheld.military_levy);
    t.write(f.to_pay, withheld.net(paid));
    // ESV on the fee belongs to the contractor's row, like the wage ESV of a payroll: a fee under a
    // civil-law contract is an ESV base (Закон № 2464-VI, п. 1 ч. 1 ст. 7) at 22 % (ст. 8), so the
    // payroll sheet and the payslips show the same ESV as Дт 92 Кт 651.
    t.insert(GphEsvLine::F.esv.name().to_string(), json!(esv));
    t
}

fn write_header(
    doc: &mut Document,
    pay: &Pay,
    withheld: &Withholdings,
    esv: &Contribution,
    diia_rate: bool,
) {
    let f = GphActHeader::F;
    let h = &mut doc.header;
    h.write(f.pdfo, withheld.pdfo);
    // Дія Сіті: whether the act is taxed at the preferential rate (for the print form). It is
    // written even when false, because a typed `write` leaves a blank `false` blank, while the
    // generic print shows «Ні».
    h.insert(
        f.diia_preferential.name().to_string(),
        Value::Bool(diia_rate),
    );
    // The digits of the percent without trailing zeros, as the act always wrote them.
    h.write(
        f.pdfo_rate_percent,
        Percent::new(withheld.rate.value().normalize()),
    );
    h.write(f.military_levy, withheld.military_levy);
    h.write(f.esv, esv.total());
    h.write(f.to_pay, withheld.net(pay.income()));
}

/// Records what the act takes of the advances paid to the performer before it.
fn write_advances(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    performer: Ref<module_sdk_ledger::kinds::Employee>,
    ex: Explain<'_>,
) -> Result<()> {
    let taken = advance::allocate(ctx, &doc.org, performer, Some(doc))?.of(&doc.id);
    for (k, field) in ADVANCE_FIELDS.into_iter().enumerate() {
        let v = taken.parts[k];
        if !v.is_zero() {
            doc.header.put(field, v);
            ex.put(|| Subject::field(field), advance_trace(ex, &taken, k)?);
        }
    }
    Ok(())
}

/// The trace of the header field «ЄСВ», which is the sum of the rows of «ЄСВ за місяцями дії». With
/// one month it is the trace of that row itself (the minimum contribution of a Дія Сіті specialist:
/// 8 647,00 × 22 % = 1 902,34, ч. 14¹ ст. 8 Закону № 2464-VI); with several it is their sum under
/// the rule of the fee (`payroll.gph_fee`), each month being a cell of the table.
fn esv_header_trace(ex: Explain<'_>, rows: &[Option<Trace>], months: &[Amount]) -> Option<Trace> {
    if !ex.is_on() {
        return None;
    }
    if let [only] = rows {
        return only.clone();
    }
    let mut c = ex.calc();
    let items: Vec<Val> = months
        .iter()
        .enumerate()
        .map(|(k, &esv)| {
            c.amount("esvMonth", esv, || {
                Source::field(format!("{T_ESV}/{k}/esv"))
            })
        })
        .collect();
    let total = match items.len() {
        0 => rules::zero_t(&mut c),
        _ => c.sum(&items),
    };
    c.finish(rule::GPH_FEE, &total)
}
