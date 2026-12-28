//! The rows of «Розрахунковий листок»: what the payroll documents of the month hold for the employee
//! ([`Slip`]), the payments, and the rows of the report made of them.

use std::collections::BTreeSet;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::std_params;
use module_sdk_ledger::typed::{FieldId, Ref, ReportRowValues as _, TypedRow};

use super::{PayslipParams, SETTLEMENT_ACCOUNTS, SlipRow, explained, only_row, owed};
use crate::hr::Employee;
use crate::payroll::calc::deductions::DeductionLine;
use crate::payroll::calc::{ACCRUAL_DOC, T_ACCRUALS, T_DEDUCTIONS, T_ESV, T_TAXES};
use crate::payroll::documents::payroll_accrual::model::{
    AccrualLine, DeductionLineRow, EsvLine, TaxLine,
};
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::reports::common::{card_params, employee_param, posted_payrolls};
use crate::print::common::MonthPsp;

pub(super) fn run(ctx: &ReadCtx<'_>, p: &PayslipParams) -> Result<ReportResult> {
    let emp = Employee::load(ctx, &p.employee.id())?;
    if emp.org != Some(p.org.id()) {
        return Err(Error::field(
            "employee",
            format!("Працівник «{}» належить іншій організації", emp.name),
        ));
    }
    let (org, from, to) = (p.org.id(), p.period.first_day(), p.period.last_day());
    let mut result = ReportResult::new(
        format!("Розрахунковий листок: {}", emp.name),
        format!(
            "{} (з {} по {})",
            p.period.label_ua(),
            module_sdk_ledger::kernel::format_date_ua(from),
            module_sdk_ledger::kernel::format_date_ua(to)
        ),
        SlipRow::columns(),
    );

    let opening = owed(ctx, &org, p.employee, MomentBound::start_of_day(from))?;
    let closing = owed(ctx, &org, p.employee, MomentBound::end_of_day(to))?;
    let mut slip = Slip::new(ctx, p)?;
    for doc in posted_payrolls(ctx, &org, from, to)? {
        slip.read(&doc)?;
    }
    let paid = slip.payments()?;
    // Credits of 661 / 663 by other documents (manual operations, opening balances in the month)
    // get their own row, so the slip adds up: opening + accrued − withheld − paid = closing, as on
    // the printed payslip.
    let other = closing - (opening + slip.accrued.sum - slip.withheld() - paid.sum);
    slip.accrued_by_others(other);

    result
        .rows
        .push(slip.balance("Заборгованість на початок місяця", opening));
    result.rows.push(slip.accrued.group("Нараховано"));
    result.rows.push(slip.withheld_group()?);
    result.rows.push(paid.group("Виплачено"));
    result
        .rows
        .push(slip.balance("Заборгованість на кінець місяця", closing));
    result.rows.extend(slip.for_reference()?);

    result.totals.put("opening", opening);
    result.totals.put("accrued", slip.accrued.sum);
    result.totals.put("withheld", slip.withheld());
    result.totals.put("paid", paid.sum);
    result.totals.put("closing", closing);
    Ok(result)
}

/// The rows of one section of the slip and their sum.
#[derive(Default)]
struct Section {
    rows: Vec<ReportRow>,
    sum: Amount,
}

impl Section {
    fn push(&mut self, row: ReportRow, amount: Amount) {
        self.rows.push(row);
        self.sum += amount;
    }

    fn group(&self, title: &str) -> ReportRow {
        let mut group = line(0, title, self.sum).style(RowStyle::Group);
        group.children = self.rows.clone();
        group
    }
}

/// What the payroll documents of the month hold for the employee.
struct Slip<'a> {
    ctx: &'a ReadCtx<'a>,
    p: &'a PayslipParams,
    kinds: Kinds,
    names: module_sdk_ledger::Names<'a>,
    payrolls: BTreeSet<Id>,
    accrued: Section,
    /// The taxable income that is not paid (`tax_only` kinds).
    benefit: Amount,
    /// The `taxes` and `esv` rows of the employee, each with its document and its row number: a tax
    /// cell is explained when one row makes it.
    tax_rows: Vec<(Document, usize)>,
    esv_rows: Vec<(Document, usize)>,
    pdfo: Amount,
    military_levy: Amount,
    psp: MonthPsp<(Document, usize)>,
    esv: Amount,
    /// Deductions under writs and employer's orders, trade union dues and loans (Dt 661), each with
    /// its basis (ст. 110 КЗпП «розміри і підстави відрахувань»).
    deductions: Section,
}

impl<'a> Slip<'a> {
    fn new(ctx: &'a ReadCtx<'a>, p: &'a PayslipParams) -> Result<Self> {
        Ok(Slip {
            ctx,
            p,
            kinds: Kinds::load(ctx)?,
            names: ctx.names(),
            payrolls: BTreeSet::new(),
            accrued: Section::default(),
            benefit: Amount::ZERO,
            tax_rows: Vec::new(),
            esv_rows: Vec::new(),
            pdfo: Amount::ZERO,
            military_levy: Amount::ZERO,
            psp: MonthPsp::default(),
            esv: Amount::ZERO,
            deductions: Section::default(),
        })
    }

    fn read(&mut self, doc: &Document) -> Result<()> {
        self.payrolls.insert(doc.id);
        self.read_accruals(doc)?;
        self.read_taxes(doc)?;
        self.read_deductions(doc)?;
        for (i, r) in doc.rows(T_ESV).iter().enumerate() {
            if self.is_of_employee(r, EsvLine::F.employee.any())? {
                self.esv_rows.push((doc.clone(), i));
            }
        }
        Ok(())
    }

    fn is_of_employee(
        &self,
        r: &Row,
        field: FieldId<Ref<module_sdk_ledger::kinds::Employee>>,
    ) -> Result<bool> {
        Ok(r.read(field)? == Some(self.p.employee))
    }

    fn read_accruals(&mut self, doc: &Document) -> Result<()> {
        let f = AccrualLine::F;
        let c = SlipRow::F;
        for (i, r) in doc.rows(T_ACCRUALS).iter().enumerate() {
            if !self.is_of_employee(r, f.employee.any())? {
                continue;
            }
            let amount = r.read_or_default(f.amount)?;
            let id = r.read(f.kind)?.map(|k| k.id());
            let kind = id.and_then(|k| self.kinds.get(&k));
            if kind.is_some_and(|k| k.tax_only) {
                self.benefit += amount;
                continue;
            }

            let name = match (kind, id) {
                (Some(k), _) => k.name.clone(),
                (None, Some(id)) => self.names.get(&id.to_string()),
                // A row without a kind has no name to show.
                (None, None) => String::new(),
            };
            let action = match r.read(f.action_period)? {
                Some(p) => p.to_string(),
                // A row without an action period shows it blank.
                None => String::new(),
            };
            let row = ReportRow::new(1)
                .cell(c.name.name(), name)
                .cell(c.action_period.name(), action)
                .amount(c.amount.name(), amount)
                .drill(c.amount.name(), Drill::document(doc.id));
            let mut row = explained(self.ctx, row, doc, T_ACCRUALS, i, f.amount)?;
            let days = r.read_or_default(f.days)?;
            if days != 0 {
                row = row.cell(c.days.name(), days);
            }
            self.accrued.push(row, amount);
        }
        Ok(())
    }

    fn read_taxes(&mut self, doc: &Document) -> Result<()> {
        let f = TaxLine::F;
        for (i, t) in doc.rows(T_TAXES).iter().enumerate() {
            if !self.is_of_employee(t, f.employee.any())? {
                continue;
            }
            self.tax_rows.push((doc.clone(), i));
            self.pdfo += t.read_or_default(f.pdfo)?;
            self.military_levy += t.read_or_default(f.military_levy)?;
            self.psp.add(
                doc.doc_type == ACCRUAL_DOC,
                t.read_or_default(f.psp)?,
                (doc.clone(), i),
            );
            self.esv += t.read_or_default(f.esv)?;
        }
        Ok(())
    }

    fn read_deductions(&mut self, doc: &Document) -> Result<()> {
        let c = SlipRow::F;
        for (i, r) in doc.rows(T_DEDUCTIONS).iter().enumerate() {
            let Some(l) = DeductionLine::from_row(r)? else {
                continue;
            };
            if l.employee != self.p.employee.id() || l.withheld.is_zero() {
                continue;
            }
            let title = crate::print::common::deduction_title(self.ctx, l.kind.code(), &l.order)?;
            let row = line(1, &title, l.withheld)
                .drill(c.amount.name(), Drill::document(doc.id))
                .drill(c.name.name(), Drill::document(l.order));
            let row = explained(
                self.ctx,
                row,
                doc,
                T_DEDUCTIONS,
                i,
                DeductionLineRow::F.withheld,
            )?;
            self.deductions.push(row, l.withheld);
        }
        Ok(())
    }

    /// Payments and other debits of 661/663 not made by the payroll documents.
    fn payments(&self) -> Result<Section> {
        let c = SlipRow::F;
        let employee = self.p.employee.id().to_string();
        let mut out = Section::default();
        for account in SETTLEMENT_ACCOUNTS {
            let entries = self.ctx.gl_entries(&EntryQuery {
                org: Some(self.p.org.id()),
                from: Some(self.p.period.first_day()),
                to: Some(self.p.period.last_day()),
                dr: Some(account.into()),
                ..Default::default()
            })?;
            for e in entries {
                if e.entry.dr_sub[0].as_deref() != Some(employee.as_str())
                    || self.payrolls.contains(&e.recorder_id)
                {
                    continue;
                }
                // saturate: a report or a read method shows a missing value as empty (0 / blank);
                // it writes nothing to the books
                let title = self.ctx.document_title(&e.recorder_id)?.unwrap_or_default();
                // A payment row links to the payment; only its name looks like a link.
                let row = line(1, &title, e.entry.amount).drill_row(
                    c.name.name(),
                    &[c.amount.name()],
                    &Drill::document(e.recorder_id),
                );
                out.push(row, e.entry.amount);
            }
        }
        Ok(out)
    }

    fn accrued_by_others(&mut self, other: Amount) {
        if !other.is_zero() {
            let row = self.with_salary_card(line(
                1,
                "Розрахунки за іншими документами (рахунки 661, 663)",
                other,
            ));
            self.accrued.push(row, other);
        }
    }

    fn withheld(&self) -> Amount {
        self.pdfo + self.military_levy + self.deductions.sum
    }

    /// The employee's 661 card shows the withholdings (Dt 661 Ct 641/642); ESV is the employer's
    /// expense and appears in the payroll sheet.
    fn withheld_group(&self) -> Result<ReportRow> {
        let f = TaxLine::F;
        let mut group = line(0, "Утримано", self.withheld()).style(RowStyle::Group);
        for (title, amount, field) in [
            ("ПДФО", self.pdfo, f.pdfo.any()),
            ("Військовий збір", self.military_levy, f.military_levy.any()),
        ] {
            let row = self.with_salary_card(line(1, title, amount));
            group = group.child(only_row(self.ctx, row, &self.tax_rows, T_TAXES, field)?);
        }
        group.children.extend(self.deductions.rows.clone());
        Ok(group)
    }

    /// The rows «Довідково»: the social tax benefit, the income taxed but not paid, the ESV.
    fn for_reference(&self) -> Result<Vec<ReportRow>> {
        let mut out = vec![only_row(
            self.ctx,
            line(0, "Довідково: податкова соціальна пільга", self.psp.amount),
            &self.psp.rows,
            T_TAXES,
            TaxLine::F.psp,
        )?];
        if !self.benefit.is_zero() {
            out.push(line(
                0,
                "Довідково: оподатковуваний дохід без виплати (добові понад норму тощо)",
                self.benefit,
            ));
        }
        let sheet = Drill::report(
            "payroll.sheet",
            self.month_params(employee_param(&self.p.employee.id().to_string())),
        );
        out.push(only_row(
            self.ctx,
            line(0, "Довідково: ЄСВ, нарахований роботодавцем", self.esv)
                .drill(SlipRow::F.amount.name(), sheet),
            &self.esv_rows,
            T_ESV,
            EsvLine::F.esv,
        )?);
        Ok(out)
    }

    fn balance(&self, title: &str, amount: Amount) -> ReportRow {
        self.with_salary_card(line(0, title, amount).style(RowStyle::Total))
    }

    /// The amount of the row opens the employee's card of the account 661.
    fn with_salary_card(&self, row: ReportRow) -> ReportRow {
        let employee = self.p.employee.id().to_string();
        let params = self.month_params(card_params(SETTLEMENT_ACCOUNTS[0], &employee));
        row.drill(
            SlipRow::F.amount.name(),
            Drill::report("account_card", params),
        )
    }

    fn month_params(&self, more: Value) -> Value {
        std_params(
            &self.p.org.id(),
            self.p.period.first_day(),
            self.p.period.last_day(),
            more,
        )
    }
}

fn line(level: u32, title: &str, amount: Amount) -> ReportRow {
    ReportRow::new(level)
        .cell(SlipRow::F.name.name(), title)
        .amount(SlipRow::F.amount.name(), amount)
}
