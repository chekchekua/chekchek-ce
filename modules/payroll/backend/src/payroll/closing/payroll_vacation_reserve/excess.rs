//! The uses of a month above the balance of 471 ([`charge_excess`]).

use std::collections::BTreeMap;

use module_sdk_ledger::gl::CorrQuery;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind as _;

use super::parts::{ReservePart, reserve_side};
use super::{RESERVE_ACCOUNT, STEP_CODE};
use crate::hr::{Employee, Timeline, WageDims};
use crate::payroll::documents::posting::{SubValues, entry, seeded};
use crate::payroll::domain::rules::split_by_weights;
use crate::payroll::rules::notices::PayrollClosingNotice as N;

/// The accepted method: the provision is used only within its actual credit balance, the excess
/// goes at once to the expenses of the current period, and 471 is left at zero, never debit. A
/// provision is a liability (НП(С)БО 11 п. 4) and covers only what it was made for (п. 16), so 471
/// is not debit at the end of a month (a balance date of the interim statements, п. 17).
///
/// The documents of the month charge the vacation pay and the compensations (Dt 471 Ct 661) and the
/// ESV on them (Dt 471 Ct 651) to 471 in full. When the balance of 471 at the end of the month,
/// with the credits of this step (`credited`: the accrual of the month and the initial provision),
/// is debit, the excess (not more than the uses of the month) moves to the expenses of the month.
/// The balance covers the uses in proportion of the pay and the ESV (with the ESV of 22 % the pay
/// covered is the balance / 1,22). The rest is reversed from 471 (red storno Dt 471 Ct 661 / 651)
/// and charged to the expense account of the employee on the last day of the month (Dt 23 / 91 / 92
/// / 93 Ct 661 / 651), across the employees in proportion of their pay charged to 471 (the order of
/// the uses within a month is not set, unverified). Returns the amount reversed from 471.
pub(super) fn charge_excess(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    credited: Amount,
    chart: &Chart,
    out: &mut StepOutcome,
) -> Result<Amount> {
    let balance = -ctx.account_net(
        org,
        &AccountQuery::new(RESERVE_ACCOUNT),
        MomentBound::end_of_day(period.last_day()),
    )? + credited;
    if !balance.is_negative() {
        return Ok(Amount::ZERO);
    }
    let uses = Uses::read(ctx, org, period)?;
    if !uses.pay_total().is_positive() {
        return Ok(Amount::ZERO);
    }

    let excess = Excess::of(&uses, balance);
    let mut posting = ExcessPosting {
        chart,
        label: period.label_ua(),
        places: wage_places(ctx, org, &uses, period.last_day())?,
        moved: Vec::new(),
    };
    posting.pay(ctx, &uses, excess.pay, out)?;
    posting.esv(ctx, &uses, excess.esv(), out)?;

    let text = excess.text(&posting.label, &posting.moved);
    out.diagnostics
        .push(Notice::new(N::VacationReserveExcess, text).into());
    Ok(excess.total)
}

/// What the documents of a month charged to 471.
struct Uses {
    /// The pay by (settlement account, employee).
    pay: BTreeMap<(String, Id), Amount>,
    /// The ESV by (account, tax).
    esv: BTreeMap<(String, Option<Id>), Amount>,
}

impl Uses {
    fn read(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Self> {
        let q = CorrQuery::new(RESERVE_ACCOUNT, period.first_day(), period.last_day())
            .by_corr_subconto(1)
            .exclude_source(STEP_CODE);
        let mut pay: BTreeMap<(String, Id), Amount> = BTreeMap::new();
        let mut esv: BTreeMap<(String, Option<Id>), Amount> = BTreeMap::new();
        for r in ctx.corr_turnovers_by_subconto(org, &q)? {
            if r.dr.is_zero() {
                continue;
            }
            // The first subconto of 66 (the employee) and of 65 (the tax). Both are references,
            // read only for these accounts, because another account may keep a code there.
            let sub = || {
                module_sdk_ledger::stored_id(r.corr_sub[0].as_deref(), "аналітика рахунку проводки")
            };
            if r.corr
                .starts_with(module_sdk_ledger::acc::EMPLOYEE_PAYMENTS.code())
                && let Some(emp) = sub()?
            {
                *pay.entry((r.corr.clone(), emp)).or_insert(Amount::ZERO) += r.dr;
            } else if r
                .corr
                .starts_with(module_sdk_ledger::acc::INSURANCE_SETTLEMENTS.code())
            {
                *esv.entry((r.corr.clone(), sub()?)).or_insert(Amount::ZERO) += r.dr;
            }
        }
        pay.retain(|_, a| a.is_positive());
        esv.retain(|_, a| a.is_positive());
        Ok(Uses { pay, esv })
    }

    fn pay_total(&self) -> Amount {
        self.pay.values().copied().sum()
    }

    fn total(&self) -> Amount {
        let esv: Amount = self.esv.values().copied().sum();
        self.pay_total() + esv
    }
}

/// The uses above the balance of 471, split between the pay and the ESV.
struct Excess {
    uses: Amount,
    total: Amount,
    pay: Amount,
    /// The part of the balance that covers the pay.
    pay_covered: Amount,
}

impl Excess {
    /// `balance` is the debit (negative) balance of 471 after the uses.
    fn of(uses: &Uses, balance: Amount) -> Self {
        let (all, pay_total) = (uses.total(), uses.pay_total());
        let total = (-balance).min_of(all);
        let covered = all - total;
        // The part of the balance that covers the pay is in proportion to the pay in the uses.
        let pay_covered = Amount::new(covered.decimal() * pay_total.decimal() / all.decimal());
        Excess {
            uses: all,
            total,
            pay: pay_total - pay_covered,
            pay_covered,
        }
    }

    fn esv(&self) -> Amount {
        self.total - self.pay
    }

    /// The text of the diagnostic; `moved` are the entries that charge the expenses.
    fn text(&self, label: &str, moved: &[(String, String, Amount)]) -> String {
        let covered = self.uses - self.total;
        format!(
            "Відпускні й компенсації відпустки за {label} з ЄСВ ({} грн) перевищили залишок забезпечення на рахунку 471 ({} грн): з 471 — {} грн ({} грн оплати і {} грн ЄСВ), {} грн — на витрати місяця ({}); дебетового сальдо 471 немає (НП(С)БО 11 п. 4, 16, 17)",
            module_sdk_ledger::kernel::format_amount_ua(self.uses),
            module_sdk_ledger::kernel::format_amount_ua(covered),
            module_sdk_ledger::kernel::format_amount_ua(covered),
            module_sdk_ledger::kernel::format_amount_ua(self.pay_covered),
            module_sdk_ledger::kernel::format_amount_ua(covered - self.pay_covered),
            module_sdk_ledger::kernel::format_amount_ua(self.total),
            moved
                .iter()
                .map(|(d, c, a)| format!(
                    "Дт {d} Кт {c} {}",
                    module_sdk_ledger::kernel::format_amount_ua(*a)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// An employee of the uses with the place of the wages on the last day of the month.
struct UsePlace {
    place: WageDims,
    employee: Employee,
}

fn wage_places(
    ctx: &ReadCtx<'_>,
    org: &Id,
    uses: &Uses,
    on: chrono::NaiveDate,
) -> Result<BTreeMap<Id, UsePlace>> {
    let mut places = BTreeMap::new();
    for (_, id) in uses.pay.keys() {
        if places.contains_key(id) {
            continue;
        }
        let employee = Employee::load(ctx, id)?;
        let tl = Timeline::load(ctx, org, &employee)?;
        let place = tl.dims_on(&employee, on).into_value().wage();
        places.insert(*id, UsePlace { place, employee });
    }
    Ok(places)
}

/// The entries that move the excess from 471 to the expenses of the month.
struct ExcessPosting<'a> {
    chart: &'a Chart,
    /// The month, as the texts of the entries name it.
    label: String,
    places: BTreeMap<Id, UsePlace>,
    /// What the expense accounts got: (debit, credit, amount), in the order of the entries.
    moved: Vec<(String, String, Amount)>,
}

impl ExcessPosting<'_> {
    /// The storno takes the use from its part on 471, the pay.
    fn pay(
        &mut self,
        ctx: &ReadCtx<'_>,
        uses: &Uses,
        excess: Amount,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let reserve = reserve_side(ctx, ReservePart::Pay)?;
        let item = seeded(ctx, ExpenseItem::CODE, ReservePart::Pay.item())?;
        let weights: Vec<Amount> = uses.pay.values().copied().collect();
        for ((corr, id), part) in uses.pay.keys().zip(split_by_weights(excess, &weights)) {
            if part.is_zero() {
                continue;
            }
            let UsePlace { place, employee } = &self.places[id];
            let account = &place.expense_account;
            let person = SubValues {
                employee: Some(*id),
                ..Default::default()
            };
            out.movements.entry(entry(
                self.chart,
                RESERVE_ACCOUNT,
                &reserve,
                corr,
                &person,
                -part,
                format!(
                    "Відпускні, компенсація відпустки понад залишок забезпечення за {}: {} — сторно з 471",
                    self.label, employee.name
                ),
            )?);
            out.movements.entry(entry(
                self.chart,
                account,
                &SubValues::wage(place, item),
                corr,
                &person,
                part,
                format!(
                    "Відпускні, компенсація відпустки понад залишок забезпечення за {}: {} — на витрати місяця",
                    self.label, employee.name
                ),
            )?);
            add_moved(&mut self.moved, account, corr, part);
        }
        Ok(())
    }

    /// The storno takes the use from its part on 471, the ESV; the expenses of the ESV follow the
    /// pay of the employees.
    fn esv(
        &mut self,
        ctx: &ReadCtx<'_>,
        uses: &Uses,
        excess: Amount,
        out: &mut StepOutcome,
    ) -> Result<()> {
        if uses.esv.is_empty() {
            return Ok(());
        }
        let reserve = reserve_side(ctx, ReservePart::Esv)?;
        let item = seeded(ctx, ExpenseItem::CODE, ReservePart::Esv.item())?;
        let pay_weights: Vec<Amount> = uses.pay.values().copied().collect();
        let weights: Vec<Amount> = uses.esv.values().copied().collect();
        for ((corr, tax), part) in uses.esv.keys().zip(split_by_weights(excess, &weights)) {
            if part.is_zero() {
                continue;
            }
            let tax = SubValues {
                tax: *tax,
                ..Default::default()
            };
            out.movements.entry(entry(
                self.chart,
                RESERVE_ACCOUNT,
                &reserve,
                corr,
                &tax,
                -part,
                format!(
                    "ЄСВ на відпускні понад залишок забезпечення за {} — сторно з 471",
                    self.label
                ),
            )?);
            for ((_, id), share) in uses.pay.keys().zip(split_by_weights(part, &pay_weights)) {
                if share.is_zero() {
                    continue;
                }
                let UsePlace { place, employee } = &self.places[id];
                let account = &place.expense_account;
                out.movements.entry(entry(
                    self.chart,
                    account,
                    &SubValues::charge(place, item),
                    corr,
                    &tax,
                    share,
                    format!(
                        "ЄСВ на відпускні понад залишок забезпечення за {}: {} — на витрати місяця",
                        self.label, employee.name
                    ),
                )?);
                add_moved(&mut self.moved, account, corr, share);
            }
        }
        Ok(())
    }
}

fn add_moved(moved: &mut Vec<(String, String, Amount)>, dr: &str, cr: &str, amount: Amount) {
    match moved.iter_mut().find(|(d, c, _)| d == dr && c == cr) {
        Some((_, _, sum)) => *sum += amount,
        None => moved.push((dr.to_string(), cr.to_string(), amount)),
    }
}
