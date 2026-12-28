//! `payroll.esv_base_by_action_month` (hand-written): the ESV base of vacation pay, sick pay and a
//! civil-law fee belongs to the months they are accrued for (Закон № 2464-VI ст. 7 ч. 1 п. 1: the
//! base is the wage accrued for the month; vacation pay «розподіляється на місяці, до яких вона
//! належить», Інструкція № 449 розд. III п. 2 пп. 4 **(unverified)**; a back-dated wage belongs to
//! the month of the document).
//!
//! It checks a document that charges ESV (the monthly payroll, a civil-law act). For every (person,
//! month of action) the document touches, the person's ESV base charged by all documents up to and
//! including this one lies between:
//! * from below, the ESV-able accruals of that month of action (by the accrual's ESV base month,
//!   `esvPeriod`) in the documents charged by then, capped at the maximum base; and
//! * from above, the larger of those accruals and the month's minimum wage (the top-up to the
//!   minimum), capped at the maximum base.
//!
//! An August base booked into July lies above July's accruals and below August's. The monthly
//! payroll of their month charges the accruals of that month's separate documents (vacation pay,
//! the first half), so they count from a payroll no earlier than their month. A specialist of a Дія
//! Сіті resident in a month under the preferential regime has the minimum contribution
//! (`payroll.diia_city_conditions_monthly`), so the rule does not check that specialist.
//!
//! `Cm·Bug`: the calculation splits the base this way, and the public API cannot produce a
//! violation (a Rust test covers the violation case).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;
use module_sdk_ledger::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome,
};
use module_sdk_ledger::{RecorderData, RuleMeta};
use serde_json::json;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::payroll::calc::ACCRUAL_DOC;
use crate::payroll::documents::gph_act::GPH_ACT;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::rates::{self, Rates};
use crate::payroll::registers::ledger_rules::signed_value;
use crate::payroll::registers::payroll_accruals::{
    ACCRUALS, AccrualFact, employee_action_facts, month_facts,
};
use crate::payroll::registers::payroll_taxes::{TAXES, TaxMove, employee_esv_facts, tax};
use crate::payroll::rules::SINCE;

/// Code of the rule.
pub const ESV_BASE_BY_ACTION_MONTH: &str = "payroll.esv_base_by_action_month";

/// The documents that charge the ESV.
const CHARGING: &[&str] = &[ACCRUAL_DOC, GPH_ACT];

/// `payroll.esv_base_by_action_month`.
pub struct EsvBaseByActionMonth;

impl Invariant for EsvBaseByActionMonth {
    fn code(&self) -> &str {
        ESV_BASE_BY_ACTION_MONTH
    }

    fn label(&self) -> &str {
        "База ЄСВ належить до місяців, за які нараховано дохід"
    }

    fn norm(&self) -> &str {
        "Закон № 2464-VI ст. 7 ч. 1 п. 1 (база — зарплата, нарахована за місяць), ст. 8 ч. 5 абз. 2 (мінімальна база), ст. 1 ч. 1 п. 4 (максимальна); Інструкція № 449 розд. III п. 2 пп. 4 (відпускні — за місяцями, до яких належать; перевірити)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified("Закон № 2464-VI", "ст. 7 ч. 1 п. 1", 2026, 11, 1))
            .also(Basis::new(
                "Інструкція № 449 (наказ Мінфіну від 20.04.2015 № 449)",
                "розд. III п. 2 пп. 4 (норму ще звіряємо)",
            ))
            .area("payroll")
            .level(Level::L2)
            // The calculation splits the base by month of action; the findings on every accounting
            // scenario and the 5 demo templates were triaged (run as `Warn` first).
            .gate(Gate::Commit)
            .outcome(Outcome::Bug)
            .since(SINCE)
            .cost(Cost::PerRecorder)
            .registers(&[TAXES])
            .legal_paths(CHARGING)
            .violation_test(
                "modules/payroll/backend/tests/it/payroll/rules.rs::an_esv_base_in_another_month_is_rolled_back",
            )
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        if !CHARGING.contains(&doc.doc_type.as_str()) {
            return Ok(());
        }
        let own = own_bases(doc)?;
        if own.is_empty() {
            return Ok(());
        }
        let Some(d) = ctx.read.document_opt(&doc.id)? else {
            return Ok(());
        };
        let records = Employee::list(&ctx.read, &doc.org)?;
        let check = MonthsOfDocument::new(ctx, doc, d.date, &records, &own)?;
        let (accrued, bases) = check.read(&own)?;
        for key in &check.months {
            // saturate: a person and month without accruals: 0 accrued
            let accrued = accrued.get(key).copied().unwrap_or_default();
            // saturate: a person and month without an ESV base: a base of 0
            let base = bases.get(key).copied().unwrap_or_default();
            if let Some(finding) = check.finding(key, accrued, base)? {
                out.push(finding);
            }
        }
        Ok(())
    }
}

/// A person and a month of action.
type PersonMonth = (String, Period);

/// The ESV bases of the movements of the document: the employee, the month of action, the base.
fn own_bases(doc: &RecorderData) -> Result<Vec<(Id, Period, Amount)>> {
    let mut out = Vec::new();
    for m in doc.movements.iter().filter(|m| m.register == TAXES) {
        if m.row.dim(TaxMove::F.tax.name()) != Some(tax::ESV) {
            continue;
        }
        let month = m
            .row
            .dim(TaxMove::F.action_period.name())
            // saturate: the month of action of an ESV movement is a dimension the posting wrote: a value that is not a period skips the movement
            .and_then(|s| s.parse::<Period>().ok());
        if let (Some(employee), Some(month)) = (m.row.ref_id(TaxMove::F.employee)?, month) {
            out.push((employee, month, Amount::new(signed_value(m, "base")?)));
        }
    }
    Ok(out)
}

/// The persons and months of action whose ESV base the document changed.
struct MonthsOfDocument<'a> {
    ctx: &'a CheckCtx<'a>,
    doc: &'a RecorderData,
    through: MomentBound,
    month: Period,
    kinds: Kinds,
    records: &'a [Employee],
    person_of: HashMap<Id, String>,
    months: BTreeSet<PersonMonth>,
}

impl<'a> MonthsOfDocument<'a> {
    fn new(
        ctx: &'a CheckCtx<'a>,
        doc: &'a RecorderData,
        date: chrono::NaiveDate,
        records: &'a [Employee],
        own: &[(Id, Period, Amount)],
    ) -> Result<Self> {
        let person_of: HashMap<Id, String> =
            records.iter().map(|e| (e.id, e.person_key())).collect();
        let months = own
            .iter()
            .filter_map(|(e, a, _)| person_of.get(e).map(|p| (p.clone(), *a)))
            .collect();
        Ok(MonthsOfDocument {
            ctx,
            doc,
            through: MomentBound::end_of_day(date),
            month: Period::of(date),
            kinds: Kinds::load(&ctx.read)?,
            records,
            person_of,
            months,
        })
    }

    /// The income accrued for the months and their ESV bases, those of the document included.
    ///
    /// Reads only the accruals and ESV of the (person, month of action) pairs, by their month keys,
    /// not the organization's whole history (the same parts as `calc::esv::esv_prev`): the accruals
    /// of ESV kinds for the month of action; the accruals dated in that month whose ESV month is set
    /// to it (`esvPeriod`, the month of their document's date); and the records' ESV for the month
    /// of action.
    fn read(
        &self,
        own: &[(Id, Period, Amount)],
    ) -> Result<(BTreeMap<PersonMonth, Amount>, BTreeMap<PersonMonth, Amount>)> {
        let esv_kinds = self.kinds.ids_where(|k| k.esv);
        let mut dated: HashMap<Period, std::rc::Rc<Vec<AccrualFact>>> = HashMap::new();
        let mut charged = ChargedBy {
            check: self,
            seen: HashMap::new(),
        };
        let mut accrued: BTreeMap<PersonMonth, Amount> = BTreeMap::new();
        let mut bases: BTreeMap<PersonMonth, Amount> = BTreeMap::new();
        for key in &self.months {
            let (person, month) = key;
            let in_month = match dated.get(month) {
                Some(v) => v.clone(),
                None => {
                    let v = month_facts(&self.ctx.read, &self.doc.org, *month, self.through, None)?;
                    dated.insert(*month, v.clone());
                    v
                }
            };
            for e in self.records.iter().filter(|e| &e.person_key() == person) {
                for f in self.accruals_of(e, *month, &esv_kinds, &in_month)? {
                    if self.kinds.get(&f.kind).is_some_and(|k| k.esv) && charged.counts(&f)? {
                        *accrued.entry(key.clone()).or_default() += f.amount;
                    }
                }
                // The ESV of the other documents; the movements of this one as the check sees them
                // (below).
                for t in employee_esv_facts(
                    &self.ctx.read,
                    &self.doc.org,
                    e.reference(),
                    *month,
                    self.through,
                    Some(AnyDocRef(self.doc.id)),
                )? {
                    if t.tax == tax::ESV && t.action == *month {
                        *bases.entry(key.clone()).or_default() += t.base;
                    }
                }
            }
        }
        for (employee, month, base) in own {
            if let Some(p) = self.person_of.get(employee) {
                *bases.entry((p.clone(), *month)).or_default() += *base;
            }
        }
        Ok((accrued, bases))
    }

    /// The accruals of a record whose ESV month is `month` (as `esv_prev`), so a fact belongs to one
    /// pair: a retro row for February dated in March is among the facts of the March dates but
    /// belongs to February's pair.
    fn accruals_of(
        &self,
        e: &Employee,
        month: Period,
        esv_kinds: &[Id],
        in_month: &[AccrualFact],
    ) -> Result<Vec<AccrualFact>> {
        let mut out = employee_action_facts(
            &self.ctx.read,
            &self.doc.org,
            e.reference(),
            month,
            esv_kinds,
            self.through,
            None,
        )?;
        out.retain(|f| f.esv_period() == month);
        out.extend(
            in_month
                .iter()
                .filter(|f| f.employee == e.id && f.action != month && f.esv_period() == month)
                .cloned(),
        );
        Ok(out)
    }

    fn finding(
        &self,
        (person, month): &PersonMonth,
        accrued: Amount,
        base: Amount,
    ) -> Result<Option<Finding>> {
        let mut of_person = self.records.iter().filter(|e| &e.person_key() == person);
        let rates = Rates::of_month(&self.ctx.read, &self.doc.org, *month)?;
        if rates.diia_pdfo_rate.is_some()
            && of_person
                .clone()
                .any(crate::payroll::queries::diia::is_specialist)
        {
            return Ok(None);
        }
        let min_wage = rates::min_wage(&self.ctx.read, month.first_day())?;
        let upper = accrued.max_of(min_wage);
        let (bound, shown, excess) = if accrued.is_positive() && !base.is_positive() {
            ("не нараховано, хоча нараховано дохід", accrued, accrued)
        } else if !accrued.is_positive() && base.is_positive() {
            ("нараховано без доходу цього місяця", Amount::ZERO, base)
        } else if accrued.is_positive() && base > upper {
            (
                "більша за нарахований дохід (з доплатою до мінімальної бази)",
                upper,
                base - upper,
            )
        } else {
            return Ok(None);
        };
        let who = of_person
            .next()
            .map(|e| e.name.clone())
            // saturate: the person's name in the message is empty if no record of the organization
            // has that person
            .unwrap_or_default();
        Ok(Some(
            Finding::new(format!(
                "{who}: база ЄСВ за {} — {} грн {bound} ({} грн)",
                month.label_ua(),
                fmt_amount(base),
                fmt_amount(shown),
            ))
            .document(self.doc.id)
            .key(json!({"person": person, "month": month}))
            .magnitude(excess.decimal())
            .cause("Базу ЄСВ віднесено не до місяця, за який нараховано дохід (відпускні, лікарняні, перерахунок)")
            .fix("Повідомте про помилку програми (Ctrl+Shift+B); перерахуйте зарплату за місяць")
            .details(json!({
                "register": TAXES,
                "accruals": ACCRUALS,
                "person": person,
                "month": month,
                "base": base,
                "accrued": accrued,
                "upper": upper,
            })),
        ))
    }
}

/// The documents counted: charged by then (a monthly payroll, an act; a separate document of a month
/// up to the month of this one, charged by the payroll of its month).
struct ChargedBy<'a> {
    check: &'a MonthsOfDocument<'a>,
    seen: HashMap<Id, bool>,
}

impl ChargedBy<'_> {
    fn counts(&mut self, f: &AccrualFact) -> Result<bool> {
        if let Some(known) = self.seen.get(&f.recorder) {
            return Ok(*known);
        }
        let counts = self
            .check
            .ctx
            .read
            .document_opt(&f.recorder)?
            // saturate: a movement whose document is gone (deleted from the books) counts in the month of this document
            .is_none_or(|d| {
                CHARGING.contains(&d.doc_type.as_str()) || Period::of(d.date) <= self.check.month
            });
        self.seen.insert(f.recorder, counts);
        Ok(counts)
    }
}
