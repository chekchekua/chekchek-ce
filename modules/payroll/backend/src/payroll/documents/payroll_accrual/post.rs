//! Posting of «Нарахування зарплати» ([`post`]): the accruals, the ESV of each month of action
//! ([`EsvEntries`]), the withholdings of each employee and the deductions.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use module_sdk_ledger::core_catalogs::{TaxSettlement, require_tax_settlement};
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind as _;

use super::model::PayrollAccrualHeader;
use crate::hr::{Employee, Timeline, WageDims};
use crate::model::policy::PayrollPolicy;
use crate::payroll::calc::deductions;
use crate::payroll::calc::esv::EsvLine;
use crate::payroll::calc::taxes::{
    EmployeeTaxes, PartRates, compute_taxes, diia_split_rates, settlement_split, tax_parts,
};
use crate::payroll::calc::{
    AccrualRow, Env, T_ESV, T_TAXES, accrual_cells, accrual_rows, doc_period,
};
use crate::payroll::closing::payroll_vacation_reserve::{
    CHORNOBYL_KIND, RESERVE_ACCOUNT, ReserveOfDocument, ReservePart, charged_to_reserve,
    chornobyl_compensation_entry, reserve_side,
};
use crate::payroll::documents::interim::{self, InterimDoc};
use crate::payroll::documents::posting::{
    SubValues, WageAccounts, cell_of, entry, explained, part_movements, post_accrual_rows,
    post_withholdings, seeded, tax_movements,
};
use crate::payroll::domain::rules::split_by_weights;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method};
use crate::payroll::model::rates::{Rates, StaffRates};
use crate::payroll::registers::payroll_taxes::{PayrollTax, tax};

/// «Розрахунки з різними дебіторами».
const DEBTORS: &str = module_sdk_ledger::acc::OTHER_DEBTORS_GROUP.code();

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let p = doc_period(doc)?.ok_or_else(|| {
        Error::field(PayrollAccrualHeader::F.period.name(), "Не заповнено місяць")
    })?;
    let env = Env::load(ctx, doc.org)?;
    let chart = ctx.chart()?;
    let rows = accrual_rows(doc, p)?;
    let taxes = match super::stored_taxes(&env, doc, p)? {
        Some(taxes) => taxes,
        None => compute_taxes(&env, doc, p)?,
    };
    let mut set = MovementSet::new();

    // Each entry names the cell of the document it took the amount from (`explains`): the amount of
    // a row, the ESV of a month of action, or the PDFO and the military levy of an employee.
    let cells = accrual_cells(doc, p)?;
    let mut employees: HashMap<Id, Employee> =
        post_accrual_rows(ctx, &chart, &env.kinds, &rows, &cells, None, &mut set)?
            .into_iter()
            .map(|(id, places)| (id, places.into_employee()))
            .collect();
    for t in &taxes.employees {
        if let Entry::Vacant(e) = employees.entry(t.employee) {
            e.insert(Employee::load(ctx, &t.employee)?);
        }
    }

    let mut esv = EsvEntries::read(ctx, &chart, &env, doc, p, &rows)?;
    for (row, line) in taxes.esv.iter().enumerate() {
        esv.post(row, line, &employees[&line.employee], &mut set)?;
    }

    let rates = StaffRates::of_month(ctx, &doc.org, p)?;
    for t in &taxes.employees {
        let emp = &employees[&t.employee];
        let rates = &*rates.of(emp)?;
        for m in withholding_movements(&env, rates, &rows, p, emp, t)? {
            set.movement(m);
        }
        let split = settlement_split(
            &env.kinds,
            &rows,
            &emp.id,
            t.pdfo,
            t.military_levy,
            diia_split_rates(rates, emp),
        )?;
        let cells = [
            cell_of(doc, T_TAXES, t.row, "pdfo", t.pdfo)?,
            cell_of(doc, T_TAXES, t.row, "militaryLevy", t.military_levy)?,
        ];
        post_withholdings(ctx, &chart, emp.id, &emp.name, &split, p, cells, &mut set)?;
    }
    deductions::post(ctx, &chart, doc, p, &mut set)?;
    Ok(set)
}

/// The social tax benefit, the PDFO and the military levy of an employee in the taxes register. The
/// separate accrual documents of the month recorded their own PDFO and military levy bases, so this
/// document records the rest of the month's bases. The benefit the last payment to a dismissed
/// employee applied is already out of the base of that payment.
fn withholding_movements(
    env: &Env<'_>,
    rates: &Rates,
    rows: &[AccrualRow],
    p: Period,
    emp: &Employee,
    t: &EmployeeTaxes,
) -> Result<Vec<RegMovement>> {
    let mut out = Vec::new();
    if !t.psp.is_zero() {
        out.extend(tax_movements(
            emp.id,
            PayrollTax::Psp,
            p,
            t.pdfo_base,
            t.psp,
        ));
    }
    // The PDFO and the military levy by income feature.
    let parts = tax_parts(
        &env.kinds,
        &PartRates::of(rates, emp),
        rows,
        &emp.id,
        t.pdfo,
        t.military_levy,
    )?;
    out.extend(part_movements(
        emp.id,
        p,
        &parts,
        t.own_pdfo_base - (t.psp - t.other_psp),
        t.own_military_levy_base,
    ));
    Ok(out)
}

/// The entries of the ESV of the document. The ESV goes to the places of the accruals it is charged
/// on (the account and the division of the employment terms on their days): after a transfer to the
/// sales division, the ESV for the days there is also a selling expense. With a vacation reserve,
/// the ESV on the amounts charged to it (vacation pay, compensation of unused vacation:
/// [`charged_to_reserve`]) goes to 471 (Інструкція № 291, субрах. 471).
struct EsvEntries<'a> {
    ctx: &'a PostingCtx<'a>,
    chart: &'a Chart,
    env: &'a Env<'a>,
    doc: &'a Document,
    rows: &'a [AccrualRow],
    interim: Vec<InterimDoc>,
    item: Id,
    /// The short term, for a provision that the kind of the accrual names.
    term: Option<Id>,
    /// The ЄСВ and the account of its settlements from the card of the tax.
    tax: TaxSettlement,
    /// While the reserve is in use, the ESV on the vacation pay follows it to 471. This includes
    /// the balance of a reserve created before the enterprise became a micro-enterprise
    /// (`reserve_in_use`), and is read at the first row of vacation pay.
    reserve: ReserveOfDocument<'a>,
    timelines: HashMap<Id, Timeline>,
}

/// What the ESV of one line is charged on.
#[derive(Default)]
struct EsvWeights {
    /// The accruals by the place of their expense.
    places: Vec<(WageDims, Amount)>,
    /// The accruals charged to the vacation reserve.
    reserve: Amount,
    /// The reserve pays a compensation of unused vacation too.
    compensation: bool,
    base: Amount,
    /// The part of the ESV charged on the vacation pay of the Chornobyl leave is compensated from
    /// the State Budget too.
    chornobyl: Amount,
}

/// The ESV of one line split by [`EsvWeights`].
struct EsvParts {
    /// Parallel to [`EsvWeights::places`].
    places: Vec<Amount>,
    reserve: Amount,
}

impl<'a> EsvEntries<'a> {
    fn read(
        ctx: &'a PostingCtx<'a>,
        chart: &'a Chart,
        env: &'a Env<'a>,
        doc: &'a Document,
        p: Period,
        rows: &'a [AccrualRow],
    ) -> Result<Self> {
        let policy = PayrollPolicy::from_policy(&ctx.policy()?)?;
        Ok(EsvEntries {
            ctx,
            chart,
            env,
            doc,
            rows,
            interim: interim::load_month(ctx, &doc.org, p)?,
            item: seeded(ctx, ExpenseItem::CODE, "esv")?,
            term: ctx.catalog_by_code("term", "current")?.map(|c| c.id),
            tax: require_tax_settlement(ctx, tax::ESV_ITEM)?,
            reserve: ReserveOfDocument::new(ctx, doc.org, p.first_day(), policy.vacation_reserve),
            timelines: HashMap::new(),
        })
    }

    /// Posts the line in row `row` of the table `esv`.
    fn post(
        &mut self,
        row: usize,
        line: &EsvLine,
        emp: &Employee,
        set: &mut MovementSet,
    ) -> Result<()> {
        let weights = self.weights(line, emp)?;
        if let Some(e) = self.chornobyl_entry(line, emp, &weights)? {
            set.entry(e);
        }

        // The parts of the ESV (the vacation pay on the reserve) add up to the cell.
        let cell = cell_of(self.doc, T_ESV, row, "esv", line.esv)?;
        for e in self.entries(line, emp, &weights)? {
            set.entry(explained(e, cell.as_ref()));
        }
        for m in tax_movements(
            emp.id,
            PayrollTax::Esv,
            line.action,
            line.base_delta,
            line.esv,
        ) {
            set.movement(m);
        }
        Ok(())
    }

    fn weights(&mut self, line: &EsvLine, emp: &Employee) -> Result<EsvWeights> {
        if let Entry::Vacant(e) = self.timelines.entry(emp.id) {
            e.insert(Timeline::load(self.ctx, &self.doc.org, emp)?);
        }
        let places = self.timelines[&emp.id].wage_places(emp);
        let all: Vec<(&AccrualRow, Option<&str>)> = self
            .rows
            .iter()
            .map(|r| (r, None))
            .chain(
                self.interim
                    .iter()
                    .flat_map(|d| d.rows.iter().map(|r| (r, d.vacation_kind.as_deref()))),
            )
            .collect();
        let kinds = &self.env.kinds;
        let offset = interim::offset_with_days(kinds, self.rows);
        let of_time = self.rows.iter().chain(
            self.interim
                .iter()
                .filter(|d| !offset.contains(&d.id))
                .flat_map(|d| &d.rows),
        );
        let accounts = WageAccounts::new(&places, kinds, of_time)?;

        let mut out = EsvWeights::default();
        for (r, vacation_kind) in all
            .into_iter()
            .filter(|(r, _)| r.employee == line.employee && r.action == line.action)
        {
            let kind = kinds.require(&r.kind)?;
            if kind.esv {
                out.base += r.amount;
                if vacation_kind == Some(CHORNOBYL_KIND) {
                    out.chornobyl += r.amount;
                }
            }
            if charged_to_reserve(kind.method, vacation_kind) && self.reserve.in_use()? {
                out.compensation |= kind.method == Method::Compensation;
                out.reserve += r.amount;
            } else if kind.esv {
                for (place, amount) in places_of(self.chart, &accounts, kind, r)? {
                    match out.places.iter_mut().find(|(known, _)| *known == place) {
                        Some((_, weight)) => *weight += amount,
                        None => out.places.push((place, amount)),
                    }
                }
            }
        }
        if out.places.is_empty() {
            out.places
                .push((accounts.on(line.action.last_day()), Amount::ZERO));
        }
        Ok(out)
    }

    /// The compensation from the State Budget of the ESV on the vacation pay of the Chornobyl
    /// leave.
    fn chornobyl_entry(
        &self,
        line: &EsvLine,
        emp: &Employee,
        weights: &EsvWeights,
    ) -> Result<Option<GlEntry>> {
        if !(weights.chornobyl.is_positive() && weights.base.is_positive()) {
            return Ok(None);
        }
        let others = (weights.base - weights.chornobyl).max_of(Amount::ZERO);
        let shares = split_by_weights(line.esv, &[others, weights.chornobyl]);
        chornobyl_compensation_entry(
            self.ctx,
            self.chart,
            shares[1],
            format!(
                "Компенсація з бюджету ЄСВ «чорнобильської» відпустки: {} за {}",
                emp.name,
                line.action.label_ua()
            ),
        )
    }

    /// The expense entries of a line by place, and the entry of the reserve.
    fn entries(
        &self,
        line: &EsvLine,
        emp: &Employee,
        weights: &EsvWeights,
    ) -> Result<Vec<GlEntry>> {
        let parts = weights.split(line.esv)?;
        let cr = SubValues {
            tax: Some(self.tax.id()),
            ..Default::default()
        };
        let label = format!(
            "ЄСВ {}% за {}: {}",
            line.rate.value().normalize(),
            line.action.label_ua(),
            emp.name
        );

        let mut out = Vec::new();
        // A line without a sum still gives one entry, on its first place.
        let nothing = parts.reserve.is_zero() && parts.places.iter().all(|p| p.is_zero());
        for (i, ((place, _), part)) in weights.places.iter().zip(&parts.places).enumerate() {
            if part.is_zero() && !(i == 0 && nothing) {
                continue;
            }
            out.push(entry(
                self.chart,
                &place.expense_account,
                &SubValues {
                    term: self.term,
                    ..SubValues::charge(place, self.item)
                },
                self.tax.account(),
                &cr,
                *part,
                label.clone(),
            )?);
        }
        if !parts.reserve.is_zero() {
            let paid = if weights.compensation {
                "відпускні, компенсація відпустки"
            } else {
                "відпускні"
            };
            out.push(entry(
                self.chart,
                RESERVE_ACCOUNT,
                // The ESV part of the provision: the item «Єдиний соціальний внесок» on 471.
                &reserve_side(self.ctx, ReservePart::Esv)?,
                self.tax.account(),
                &cr,
                parts.reserve,
                format!("{label} ({paid} — за рахунок забезпечення)"),
            )?);
        }
        Ok(out)
    }
}

/// The places of the expense of a row. The ESV is a part of the cost of the labour it is charged
/// on, so it follows the account of the kind ([`AccrualKind::cost_account`]): a provision (Дт 473
/// Кт 651: НП(С)БО 11 п. 16, the provision covers the costs it was made for), an investment, 949
/// for a forced absence and for income in kind. A gift has no part in the making of a product, so
/// the ESV on it is no direct cost (НП(С)БО 16 п. 13, 14). A debtor does not owe the ESV (Інструкція № 291: 37 does not correspond with 65): the
/// ESV on the sick pay and the maternity benefit (Дт 378) stays on the employee's expense account.
fn places_of(
    chart: &Chart,
    accounts: &WageAccounts<'_>,
    kind: &AccrualKind,
    r: &AccrualRow,
) -> Result<Vec<(WageDims, Amount)>> {
    match kind.cost_account() {
        Some(account) if !chart.is_under(account, DEBTORS) => {
            let end = r.to.or(r.from).unwrap_or_else(|| r.action.last_day());
            Ok(vec![(accounts.on_account(end, account), r.amount)])
        }
        _ => accounts.of(r),
    }
}

impl EsvWeights {
    /// П1 (`module_sdk_ledger::gl::split_regulated`): first the ESV is split between the regulated
    /// places (the account, the division, the item of [`WageDims::regulated`], and the reserve
    /// (471)) by the weights that the books without the R types have; then the share of each place
    /// is split between its values of R. Splitting over the places with the values at once could
    /// move a kopeck between the accounts.
    fn split(&self, esv: Amount) -> Result<EsvParts> {
        let rows: Vec<(Option<usize>, Option<WageDims>, Amount)> = self
            .places
            .iter()
            .enumerate()
            .map(|(i, (place, weight))| (Some(i), Some(place.regulated()), *weight))
            .chain(std::iter::once((None, None, self.reserve)))
            .collect();
        // saturate: a place whose rows net to a negative amount takes no part of the ESV
        let level = |amount: Amount, weights: &[Amount]| -> Result<Vec<Amount>> {
            let weights: Vec<Amount> = weights.iter().map(|w| w.max_of(Amount::ZERO)).collect();
            Ok(split_by_weights(amount, &weights))
        };
        let mut out = EsvParts {
            places: vec![Amount::ZERO; self.places.len()],
            reserve: Amount::ZERO,
        };
        for (at, part) in module_sdk_ledger::gl::split_regulated(esv, rows, level)? {
            match at {
                Some(i) => out.places[i] = part,
                None => out.reserve = part,
            }
        }
        Ok(out)
    }
}
