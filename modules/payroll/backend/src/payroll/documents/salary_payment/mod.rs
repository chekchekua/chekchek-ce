//! Document `payroll.salary_payment` («Виплата зарплати»): Dt 661/663, Ct 311 (bank) or 301 (cash
//! desk), register `cash` (expense). It is entered on the basis of the monthly payroll, the accrual
//! for the first half of the month, a vacation (paid before it starts) or a dismissal (the
//! compensation of unused vacation), and the net amounts of the source are filled in.
//!
//! On the basis of a civil-law or gig act (`payroll.gph_act`) the payment pays only the net: Dt 663
//! (685) Ct 311/301. The PDFO and the military levy of the fee are withheld by the act on its date
//! (ПКУ пп. 168.1.1, 168.1.5: the liability exists from the accrual; пп. 168.1.2 is the term of the
//! transfer on payment), so a row that pays an act carries no taxes (they are rejected). A row on
//! 663 / 685 without an act with the PDFO and the military levy is an advance of a fee paid before
//! the act: the payment withholds them itself (пп. 168.1.2), Dt 663 (685) Ct 641 / 642, and the act
//! of the performer after it withholds only the rest (`payroll.gph_act::advance_withheld`).
//!
//! «Заповнити» (`payroll.salaryPayment.fill`) fills, like «Відомість на виплату» in BAS, everything
//! to pay for the month in one document: the net wages of the posted monthly payroll and the unpaid
//! rest of the civil-law and gig acts of the month.
//!
//! Controls: paying an act beyond its rest is an error, and so is paying an act that other posted
//! payments have already paid in full (an obvious duplicate). Paying more than the credit balance
//! of 661 / 663 for the employee before the payment is a warning, like the closing check
//! `salary_overpaid` (a debit balance of 661 at the month end).
//!
//! The month a payment is for. The balance of 661 does not know the months: with the wages of other
//! months unpaid, a second payment for a month already paid would pass this check silently and pay
//! off the debt of another month. The settlements by month are therefore the documents themselves.
//! What is due for a month is the net of its posted monthly payroll and of the separate accruals
//! dated in it (the first half of the month, a vacation, a dismissal); what is paid for it is the
//! rows of the posted payments «За місяць» of that month (ст. 115 КЗпП: the wages are paid for the
//! period worked; «Відомість … Заповнити» of BAS fills what is accrued for the month less what is
//! paid for the month). «Заповнити» fills only the unpaid rest of the month; a payment beyond what
//! is due for a month whose payroll is posted is a warning (an overpayment is legal, it is withheld
//! or returned under ст. 127 КЗпП).

pub mod print {
    pub mod bank_register;
    pub mod payment_sheet;
}
mod acts;
mod advance_esv;
mod advance_row;
mod basis;
mod dates;
mod due;
mod invariants;
mod model;
mod moved_benefit;
pub(crate) mod pay;
mod refusal;
pub mod register;
mod settlements;

use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::kernel::trace::{Cell, Source, TraceTable, Unit, Value};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::xml::{ReportPeriod, journal, registry};
use std::collections::BTreeMap;

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::payroll::rules::notices::PayrollDocNotice as N;

use crate::domain::text::fmt_amount;
use crate::hr::{Dismissal, Employee, Vacation};
use crate::payroll::calc::{ACCRUAL_DOC, T_TAXES, accrual_rows, doc_period, vacation_storno};
use crate::payroll::documents::gph_act::{GPH_ACT, GphAct, GphActHeader};
use crate::payroll::documents::payroll_accrual::PayrollAccrual;
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::documents::posting::{SubValues, entry, seeded};
use crate::payroll::documents::salary_advance::SalaryAdvance;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::catalogs::gph_contract::{GphContract, GphContractData};
use crate::payroll::registers::payroll_settlements::push;
use crate::payroll::registers::payroll_taxes::tax::{MILITARY_LEVY_ITEM, PDFO_ITEM};
pub(crate) use acts::{Paid, Settled, paid_by_acts};
use due::{Filled, Net, Opening, Owed, PaidBy};
pub use model::{PaymentAccount, PaymentMethod, SETTLEMENT_ACCOUNTS, SalaryPaymentTotals};
use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{
    BankAccountData, CashDeskData, CashMove, HolderKind, HolderRef, MoneyNature,
};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::document::{
    fill,
    fill::{FilledTable, Generated, RowKey},
};
use module_sdk_ledger::explain::Explain;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::links::Pays;
use module_sdk_ledger::typed::{
    AnyDocRef, DocFields, DocTables, FieldSet, Kind, Link, Ref, TableId, TypedRow,
};
use module_sdk_ledger::{
    kinds,
    kinds::{BankAccount, CashDesk, CashFlowItem},
};
use refusal::{NOTHING_TO_PAY, before_accrual, fill_check, month_of, nothing_to_pay, start_after};
use settlements::{accruals_of, month_accruals, overpayment_warnings, settlements_of_month};

/// The wage settlement accounts (661, 663) whose net a payment pays.
const WAGE_ACCOUNTS: &[&str] = &[acc::WAGES.code(), acc::OTHER_EMPLOYEE_PAYMENTS.code()];

module_sdk_ledger::document_kind!(
    /// «Виплата зарплати».
    pub SalaryPayment = "payroll.salary_payment"
);

module_sdk_ledger::typed_document!(
    SalaryPayment => header = SalaryPaymentHeader, tables = SalaryPaymentTables, totals = SalaryPaymentTotals
);

pub const PAYMENT_DOC: &str = SalaryPayment::CODE;
pub const T_PAYMENTS: &str = PAYMENTS.name();
/// The command «Заповнити» of the form.
pub const FILL: &str = "payroll.salaryPayment.fill";

/// The header of «Виплата зарплати».
///
/// Only a holder of the chosen method fits: in hryvnias (wages are paid in money that is legal
/// tender in Ukraine: Закон «Про оплату праці», ст. 23 ч. 1; Конституція, ст. 99, гривня) and not
/// from a VAT or a deposit account. The conditions name the method, so choosing it fills the only
/// fitting holder (`autoFill`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SalaryPaymentHeader {
    #[field(key, label = "За місяць")]
    pub period: Option<Period>,
    #[field(
        label = "Спосіб виплати",
        default_value(json!(PaymentMethod::Bank.code()))
    )]
    pub method: PaymentMethod,
    #[field(
        label = "Банківський рахунок",
        visible_when(Condition::field_in(Self::F.method, &[PaymentMethod::Bank.code()])),
        choice(
            ChoiceParam::values("$currencyCode", &["UAH"])
                .when(Condition::field_in(Self::F.method.name(), &[PaymentMethod::Bank.code()]))
                .message("Зарплата виплачується в гривнях, а «{value}» — у валюті {actual}")
        ),
        choice(
            ChoiceParam::values("kind", &["VAT", "DEPOSIT"])
                .negate()
                .when(Condition::field_in(Self::F.method.name(), &[PaymentMethod::Bank.code()]))
                .message("З рахунку «{value}» (СЕА ПДВ або депозитного) зарплату не виплачують: оберіть поточний рахунок")
        ),
        auto_fill
    )]
    pub bank_account: Option<Ref<BankAccount>>,
    #[field(
        label = "Каса",
        visible_when(Condition::field_in(Self::F.method, &[PaymentMethod::Cash.code()])),
        choice(
            ChoiceParam::values("$currencyCode", &["UAH"])
                .when(Condition::field_in(Self::F.method.name(), &[PaymentMethod::Cash.code()]))
                .message("Зарплата виплачується в гривнях, а «{value}» — у валюті {actual}")
        ),
        auto_fill
    )]
    pub cash_desk: Option<Ref<CashDesk>>,
    #[field(label = "Стаття руху грошових коштів")]
    pub cash_flow_item: Option<Ref<CashFlowItem>>,
}

/// A row of «Виплати»: what is paid to an employee from a settlement account.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct PaymentLine {
    #[field(party(role = EMPLOYEE), label = "Працівник", choice(crate::hr::paid_in_month()))]
    pub employee: Ref<kinds::Employee>,
    #[field(
        label = "Рахунок розрахунків",
        default_value(json!(PaymentAccount::Wages.code()))
    )]
    pub account: PaymentAccount,
    #[field(label = "Сума")]
    pub amount: Amount,
    #[field(
        label = "ПДФО, що утримується при виплаті",
        hint = "Лише для авансу виконавцю до акта (пп. 168.1.2 ПКУ); з винагороди за актом податки утримує акт"
    )]
    pub pdfo: Option<Amount>,
    #[field(
        label = "Військовий збір, що утримується при виплаті",
        hint = "Лише для авансу виконавцю до акта; з винагороди за актом збір утримує акт"
    )]
    pub military_levy: Option<Amount>,
    /// The contract of an advance before the act ([`advance::contract_field`]).
    #[field(
        label = "Договір (аванс до акта)",
        meta = |_| crate::payroll::documents::gph_act::advance::contract_field()
    )]
    pub contract: Option<Ref<GphContract>>,
    #[field(
        label = "Акт (ЦПД, гіг-контракт)",
        hint = "Акт, за яким виплачується винагорода: програма стежить, щоб його не виплатили двічі",
        choice(
            ChoiceParam::values("$status", &["POSTED"])
                .message("Акт «{value}» не проведено: виплачують за проведеним актом")
        ),
        choice(
            ChoiceParam::field("employee", Self::F.employee.name())
                .message("Акт «{value}» складено з іншим виконавцем, ніж працівник рядка")
        )
    )]
    pub act: Option<Link<Pays, GphAct>>,
}

/// The table parts of the payment.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SalaryPaymentTables {
    #[table(label = "Виплати")]
    pub payments: Vec<PaymentLine>,
}

/// The payment rows.
pub const PAYMENTS: TableId<PaymentLine, SalaryPaymentTables> = SalaryPaymentTables::F.payments;

pub struct SalaryPaymentType;

impl DocumentType for SalaryPaymentType {
    fn meta(&self) -> DocumentTypeMeta {
        model::type_meta()
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        if let Ok(item) =
            ctx.require_catalog_by_code(module_sdk_ledger::kinds::CashFlowItem::CODE, "salary")
        {
            doc.header
                .write(SalaryPaymentHeader::F.cash_flow_item, Ref::new(item.id));
        }
        // The wages leave the same account as any other payment, until the accountant chooses another
        // (the account of the sickness fund). «Каса» is filled when it is the only one.
        let main = module_sdk_ledger::cash::main_holder(
            ctx,
            HolderKind::Bank,
            &doc.org,
            doc.date,
            Some(Currency::UAH),
        )?;
        if let Some(account) = main {
            doc.header
                .write(SalaryPaymentHeader::F.bank_account, Ref::new(account));
        }
        // Filling «на підставі» an accrual document or an act is done by the typed factories
        // `impl FromBasis<…> for SalaryPayment` ([`fill_based_on`]), which the platform runs after
        // this.
        Ok(())
    }

    /// The rows «Заповнити» and «на підставі» fill: their amounts, PDFO and military levy are
    /// explained on saving ([`explain_filled`]).
    fn filled_tables(&self) -> &'static [FilledTable] {
        &[PAYMENTS_FILLED]
    }

    fn explain_filled(&self, ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
        explain_filled(ctx, doc)
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(FILL)
    }

    fn fill_check(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &Document,
    ) -> Result<()> {
        fill_check(ctx, doc)
    }

    fn fill_press_refusals(&self) -> &'static [&'static str] {
        &[NOTHING_TO_PAY]
    }

    /// A row follows the employee chosen in it and the advance taxes follow its amount
    /// ([`advance_row::follow_changes`]).
    fn fields_changed(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        advance_row::follow_changes(ctx, doc, changed)
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // Fills the taxes of an advance entered without them (a new document; a posted one keeps
        // what it withheld, and the form recomputes them on a change, `advance_row`).
        if !doc.is_posted() {
            advance_row::fill_advance_taxes(ctx, doc, None)?;
        }
        // (row number from 1, amount) of the rows with an amount
        let amounts: Vec<(usize, Amount)> = doc
            .rows(T_PAYMENTS)
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                pay::amount(r, PaymentLine::F.amount)
                    // saturate: a row whose amount or employee cannot be read is left out of the list; the check of the document reports the row
                    .ok()
                    .map(|a| (i + 1, a))
            })
            .collect();
        let total: Amount = amounts.iter().map(|(_, a)| *a).sum();
        doc.totals.write(SalaryPaymentTotals::F.total, total);
        // The explanation of the total: the sum of the column «Сума» (`payroll.payment_total`).
        if !amounts.is_empty() {
            let ex = ctx.explain();
            let mut c = ex.calc();
            let table = c.table(|| {
                let mut t = TraceTable::new(T_PAYMENTS)
                    .column("row", Unit::Count)
                    .column("amount", Unit::Money);
                for (row, amount) in &amounts {
                    t.push_row([Cell::from(*row), Cell::from(*amount)]);
                }
                t
            });
            let sum = c
                .column_sum(&table, "amount", Value::money(total))
                .unwrap_or_else(|| c.amount("total", total, Source::Input));
            ex.put(
                || Subject::total("total"),
                c.finish(crate::payroll::explain::payments::PAYMENT_TOTAL, &sum),
            );
        }
        Ok(())
    }

    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        out.notices(exported_return_warning(ctx, doc)?);
        out.notices(dismissed_unpaid_warnings(ctx, doc)?);
        out.notices(advance_esv::warnings(ctx, doc)?);
        Ok(())
    }

    /// Paying more than is due reads the acts, the advances and the settlements of the month
    /// (other documents): a warning of the posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        out.notices(overpayment_warnings(ctx, doc)?);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        post_payment(ctx, doc)
    }
}

/// The net payments of a monthly payroll, a first-half accrual, a vacation or a dismissal: per
/// employee and settlement account, the accrued amount less the PDFO, the military levy and (on
/// 661) the deductions; only the positive ones. `signed` keeps the negative nets too: the
/// settlements of a month add up every document of the month, and a monthly payroll that reverses
/// the first-half accrual (the whole month absent without salary) owes the employee less than
/// nothing on its own. That net cancels the net of the first half; it is not zero. A payment «на
/// підставі» one document pays only positive nets. `kinds`: the accrual kinds ([`Kinds::load`]).
/// The settlements of a month read every accrual document of it, so they load the kinds once, not
/// the whole payroll environment of the organization (`Env::load`) per document.
fn accrual_nets(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    kinds: &Kinds,
    src: &Document,
    p: Period,
    signed: bool,
) -> Result<Vec<Net>> {
    {
        let rows = accrual_rows(src, p)?;
        let month_rates = crate::payroll::model::rates::StaffRates::of_month(ctx, &src.org, p)?;
        let mut payments = Vec::new();
        for (k, t) in src.rows(T_TAXES).iter().enumerate() {
            let employee = t.read_req(TaxLine::F.employee)?.id();
            let (pdfo, ml) = (
                // saturate: a field of the document or its row: a blank or malformed value reads as
                // not entered; the typed check of the document reports a malformed one
                t.read(TaxLine::F.pdfo)?.unwrap_or_default(),
                // saturate: a field of the document or its row: a blank or malformed value reads as
                // not entered; the typed check of the document reports a malformed one
                t.read(TaxLine::F.military_levy)?.unwrap_or_default(),
            );
            // Deductions (alimony, loans, trade union dues) are withheld from the wages on 661.
            // saturate: a field of the document or of its row: a blank or malformed value reads as
            // not entered; the typed check of the document reports a malformed one
            let mut deductions = t.read(TaxLine::F.deductions)?.unwrap_or_default();
            let emp = Employee::load(ctx, &employee)?;
            let diia = crate::payroll::calc::taxes::diia_split_rates(&*month_rates.of(&emp)?, &emp);
            for (account, gross, pdfo, ml) in crate::payroll::calc::taxes::settlement_split(
                kinds, &rows, &employee, pdfo, ml, diia,
            )? {
                let withheld = if account == module_sdk_ledger::acc::WAGES.code() {
                    std::mem::replace(&mut deductions, Amount::ZERO)
                } else {
                    Amount::ZERO
                };
                let wages = account == module_sdk_ledger::acc::WAGES.code();
                let mut net = Net::new(src, k, t, employee, account, gross, pdfo, ml, withheld)?;
                if wages {
                    net = net.with_storno_unwithheld(storno_unwithheld(&rows, &employee, t)?);
                }
                if net.net.is_positive() || (signed && !net.net.is_zero()) {
                    payments.push(net);
                }
            }
        }
        Ok(payments)
    }
}

/// The part of the storno of a vacation granted in advance that the payroll row `t` pays to the
/// employee all the same: «До виплати» above the net of the row (the limit of the deductions, ч. 1
/// ст. 128 КЗпП).
fn storno_unwithheld(
    rows: &[crate::payroll::calc::AccrualRow],
    employee: &Id,
    t: &Row,
) -> Result<Amount> {
    if !rows
        .iter()
        .any(|r| r.employee == *employee && vacation_storno::is_storno(r))
    {
        return Ok(Amount::ZERO);
    }
    let f = TaxLine::F;
    let net = t.read_or_default(f.accrued)?
        - t.read_or_default(f.pdfo)?
        - t.read_or_default(f.military_levy)?
        - t.read_or_default(f.deductions)?;
    Ok((t.read_or_default(f.to_pay)? - net).max_of(Amount::ZERO))
}

/// The filled values of a payment (`DocumentType::explain_filled`): the rows of the source it was
/// entered «на підставі» and of «Заповнити» for its month are computed again with the recording on
/// ([`due::put_traces`]). Nothing is changed. For a month that «Заповнити» rejects, its acts are
/// still explained.
fn explain_filled(ctx: &ReadCtx<'_>, doc: &Document) -> Result<()> {
    let ex = ctx.explain();
    if !ex.is_on() {
        return Ok(());
    }
    let mut sets = Vec::new();
    if let Some(id) = doc.based_on
        && let Some(src) = ctx.document_opt(&id)?
        && (src.doc_type == GPH_ACT
            || src.doc_type == ACCRUAL_DOC
            || crate::payroll::documents::interim::INTERIM_TYPES.contains(&src.doc_type.as_str()))
    {
        // The «на підставі» rows are explained without the balance owed: the note about a smaller
        // balance is the one of «Заповнити» below, which reads it.
        sets.push(basis::based_on_rows(
            ctx,
            doc,
            &src,
            &mut Owed::new(Explain::OFF),
        )?);
    }
    if let Some(p) = doc_period(doc)? {
        sets.push(month_rows(ctx, doc, p, Owed::new(ex))?);
    }
    due::put_traces(ex, doc, &sets)
}

fn post_payment(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let chart = ctx.chart()?;
    let h = SalaryPaymentHeader::F;
    // A blank method means the bank (the field has its default).
    // saturate: a field of the document or of its row: a blank or malformed value reads as not
    // entered; the typed check of the document reports a malformed one
    let method = doc.header.read(h.method)?.unwrap_or(PaymentMethod::Bank);
    let cash = method == PaymentMethod::Cash;
    let (kind, holder, credit) = paid_from(ctx, doc, method)?;
    let cfi = match doc.header.read(h.cash_flow_item)? {
        Some(r) => r.id(),
        None => seeded(ctx, module_sdk_ledger::kinds::CashFlowItem::CODE, "salary")?,
    };
    let cr = SubValues {
        bank_account: (!cash).then_some(holder),
        cash_desk: cash.then_some(holder),
        cash_flow_item: Some(cfi),
        ..Default::default()
    };
    let mut set = MovementSet::new();
    let mut total = Amount::ZERO;
    // The wages of each employee: the payee recorded with the nature of the money (the expense
    // book of a single tax payer names whom the wages were paid to).
    let mut by_employee: Vec<(Id, Amount)> = Vec::new();
    for (i, row) in doc.rows(T_PAYMENTS).iter().enumerate() {
        let emp = Employee::load(ctx, &pay::employee_req(row)?)?;
        // saturate: a payment row without its own account pays the wages (661, the typical
        // account of the field)
        let account =
            pay::account_opt(row)?.unwrap_or_else(|| module_sdk_ledger::acc::WAGES.code().into());
        let amount = pay::amount(row, PaymentLine::F.amount)?;
        total += amount;
        match by_employee.iter_mut().find(|(e, _)| *e == emp.id) {
            Some((_, a)) => *a += amount,
            None => by_employee.push((emp.id, amount)),
        }
        // The counterparty of the contract (685 is kept by it): of the act the row pays, or of
        // the contract of an advance. The act that takes the advance books the offset with the
        // same counterparty.
        let counterparty = match row_act(ctx, doc, row)? {
            Some(act) => gph_counterparty(ctx, Some(act))?,
            None => contract_counterparty(ctx, pay::contract(row)?)?,
        };
        let dr = SubValues {
            employee: Some(emp.id),
            counterparty,
            ..Default::default()
        };
        push_advance_taxes(ctx, &mut set, doc, (i, row), (&account, &dr), &emp)?;
        // Дт 661 / 663 lowers the debt to the employee in `payroll.settlements` too
        push(
            &mut set,
            &chart,
            crate::payroll::documents::posting::explained(
                entry(
                    &chart,
                    &account,
                    &dr,
                    &credit,
                    &cr,
                    amount,
                    format!("Виплата зарплати {}: {}", doc.number, emp.name),
                )?,
                cell_of(doc, i, "amount", amount)?.as_ref(),
            ),
        );
    }
    // Wages are paid in hryvnias (Закон «Про оплату праці», ст. 23 ч. 1; a holder in another
    // currency is rejected by the checks), so the amount in the currency of the holder is the
    // hryvnia amount itself.
    let paid = CurAmount::uah(total);
    // The money paid out is wages (the nature of the money), by the employee paid.
    let parts = by_employee
        .into_iter()
        .map(|(e, a)| (MoneyNature::Salary.facts().employee(Some(Ref::new(e))), a))
        .collect();
    set.regs.extend(
        CashMove::of(
            kind,
            Some(HolderRef::new(holder)),
            paid.currency(),
            MoneyNature::Salary,
        )
        .sign(-1)
        .valued(
            Valued::new(paid, total)
                .ok_or_else(|| Error::internal("виплата в гривнях: дві різні суми"))?,
        )?
        .movements_parts(parts)?,
    );
    Ok(set)
}

/// The bank account or the cash desk of the payment and its GL account.
fn paid_from(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    method: PaymentMethod,
) -> Result<(HolderKind, Id, String)> {
    let h = SalaryPaymentHeader::F;
    let cash = method == PaymentMethod::Cash;
    let (kind, holder, credit) = match method {
        PaymentMethod::Cash => (
            HolderKind::Cash,
            doc.header.read_req(h.cash_desk)?.id(),
            acc::CASH_UAH.code(),
        ),
        PaymentMethod::Bank => (
            HolderKind::Bank,
            doc.header.read_req(h.bank_account)?.id(),
            acc::BANK_UAH.code(),
        ),
    };
    // The holder's own GL account (e.g. a sub-account of 311) is used when set.
    let holder_item = ctx.catalog_item(&holder)?;
    let own = if cash {
        holder_item.data.opt_text_at(CashDeskData::F.account)?
    } else {
        holder_item.data.opt_text_at(BankAccountData::F.account)?
    };
    let credit = own.unwrap_or_else(|| credit.to_string());
    Ok((kind, holder, credit))
}

fn push_advance_taxes(
    ctx: &PostingCtx<'_>,
    set: &mut MovementSet,
    doc: &Document,
    (i, row): (usize, &Row),
    (account, dr): (&str, &SubValues),
    emp: &Employee,
) -> Result<()> {
    let chart = ctx.chart()?;
    // The advance of a civil-law or gig fee paid before the act: the payment withholds its
    // ПДФО and military levy itself (пп. 168.1.2 ПКУ: paid before accrued). A row of an act
    // carries none, because the act withheld them.
    for (field, tax_code, label) in [
        ("pdfo", PDFO_ITEM, "ПДФО"),
        ("militaryLevy", MILITARY_LEVY_ITEM, "Військовий збір"),
    ] {
        let withheld = row.get_amount(field)?;
        if withheld.is_zero() {
            continue;
        }
        // The settlement account comes from the card of the tax.
        let settlement = module_sdk_ledger::core_catalogs::require_tax_settlement(ctx, tax_code)?;
        push(
            set,
            &chart,
            crate::payroll::documents::posting::explained(
                entry(
                    &chart,
                    account,
                    dr,
                    settlement.account(),
                    &SubValues {
                        tax: Some(settlement.id()),
                        ..Default::default()
                    },
                    withheld,
                    format!(
                        "{label} з авансу винагороди за ЦПХ при виплаті {}: {}",
                        doc.number, emp.name
                    ),
                )?,
                cell_of(doc, i, field, withheld)?.as_ref(),
            ),
        );
    }
    Ok(())
}

/// The cell of the row of the payments that an entry took its amount from (`explains`).
fn cell_of(doc: &Document, i: usize, field: &str, amount: Amount) -> Result<Option<String>> {
    crate::payroll::documents::posting::cell_of(doc, T_PAYMENTS, i, field, amount)
}

/// The counterparty of the civil-law contract of an act (for 685).
fn gph_counterparty(ctx: &dyn PostingReads, act: Option<Id>) -> Result<Option<Id>> {
    let Some(act) = act else {
        return Ok(None);
    };
    let Some(act) = ctx.document_opt(&act)? else {
        return Ok(None);
    };
    if act.doc_type != GPH_ACT {
        return Ok(None);
    }
    contract_counterparty(
        ctx,
        act.header
            .read(GphActHeader::F.contract)
            .map(|c| c.map(|r| r.id()))?,
    )
}

/// The counterparty of a civil-law contract (for 685).
fn contract_counterparty(ctx: &dyn PostingReads, contract: Option<Id>) -> Result<Option<Id>> {
    let Some(c) = contract else {
        return Ok(None);
    };
    let Some(c) = ctx.catalog_item_opt(&c)? else {
        return Ok(None);
    };
    Ok(c.data
        .read(<GphContractData as FieldSet>::F.counterparty)?
        .map(|r| r.id()))
}

/// The act that a payment row pays: the row's own `act`, or else the act the payment was entered on
/// the basis of (for payments saved before the row field existed). The latter applies only to the
/// only row of the payment, and only when the row is made out to the performer of the act.
/// Otherwise the act in the header would be taken for a row of another employee, so the act would
/// count as paid while the debt to its performer on 663 remained (Закон № 996-XIV ст. 9 ч. 3: the
/// analytics equal the synthetics).
pub(crate) fn row_act(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    row: &Row,
) -> Result<Option<Id>> {
    act_of_row(ctx, doc, doc.rows(T_PAYMENTS).len(), pay::act(row)?, || {
        pay::employee(row)
    })
}

/// [`row_act`] for a row already read: it takes the row's own `act`, the number of rows of the
/// payment and its employee (read only when the act of the base document is considered).
fn act_of_row(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    rows: usize,
    act: Option<Id>,
    employee: impl FnOnce() -> Result<Option<Id>>,
) -> Result<Option<Id>> {
    if let Some(act) = act {
        return Ok(Some(act));
    }
    let Some(base) = doc.based_on.filter(|_| rows == 1) else {
        return Ok(None);
    };
    let Some(act) = ctx.document_opt(&base)? else {
        return Ok(None);
    };
    let performer = act
        .header
        .read(GphActHeader::F.employee)
        .map(|e| e.map(|r| r.id()))?;
    Ok(
        (act.doc_type == GPH_ACT && performer.is_some() && performer == employee()?)
            .then_some(act.id),
    )
}

/// Ст. 116 КЗпП («при звільненні працівника виплата всіх сум, що належать йому …, провадиться в
/// день звільнення»): a payment to an employee dismissed in the month of the payment, or before its
/// date, that leaves something owed on 661 / 663 (a debt of earlier months that the payment «за
/// місяць» does not take) gets a warning at the employee's first row. It is not rejected: the
/// accountant may pay the rest by another payment on the same day.
fn dismissed_unpaid_warnings(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let mut seen: Vec<Id> = Vec::new();
    let month = doc_period(doc)?.unwrap_or_else(|| Period::of(doc.date));
    for (i, row) in doc.rows(T_PAYMENTS).iter().enumerate() {
        let account = pay::account(row)?;
        let Some(emp) = pay::employee(row)? else {
            continue;
        };
        if !WAGE_ACCOUNTS.contains(&account.as_str()) || seen.contains(&emp) {
            continue;
        }
        seen.push(emp);
        let Some(dismissed) = dismissal_date(ctx, &doc.org, Ref::new(emp))? else {
            continue;
        };
        if dismissed > doc.date.max(month.last_day()) || dismissed < month.first_day() {
            continue;
        }
        let mut paid = Amount::ZERO;
        for r in doc.rows(T_PAYMENTS) {
            if pay::employee(r)? == Some(emp) && WAGE_ACCOUNTS.contains(&pay::account(r)?.as_str())
            {
                paid += pay::amount(r, PaymentLine::F.amount)?
                    + pay::amount(r, PaymentLine::F.pdfo)?
                    + pay::amount(r, PaymentLine::F.military_levy)?;
            }
        }
        let owed =
            crate::payroll::reports::payslip::owed(ctx, &doc.org, Ref::new(emp), before(doc))?;
        let left = owed - paid;
        if left.is_positive() {
            out.push(Notice::on(N::PaymentDismissedUnpaid, FieldError::new(
                format!("{T_PAYMENTS}[{i}].amount"),
                format!(
                    "«{}» звільнено {}: після цієї виплати працівникові лишається невиплаченим {} грн на рахунках 661, 663 (зокрема за попередні місяці). При звільненні всі належні суми виплачуються в день звільнення (ст. 116 КЗпП) — додайте їх до виплати або оформіть виплату за ті місяці",
                    person_name(ctx, Some(emp))?,
                    module_sdk_ledger::kernel::format_date_ua(dismissed),
                    fmt_amount(left)
                ),
            )));
        }
    }
    Ok(out)
}

/// The dismissal date of an employee in the organization: the last working day from the posted
/// dismissal, or else from the card. `None` means not dismissed.
pub(crate) fn dismissal_date(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    emp: Ref<kinds::Employee>,
) -> Result<Option<chrono::NaiveDate>> {
    let e = Employee::load(ctx, &emp.id())?;
    let tl = crate::hr::Timeline::load(ctx, org, &e)?;
    Ok(tl.employment_end(chrono::NaiveDate::MAX))
}

/// The balance bound just before the payment: a saved payment sees everything before its moment
/// (not its own movements); a new draft sees everything up to the end of its day.
pub(crate) fn before(doc: &Document) -> MomentBound {
    if doc.seq > 0 {
        MomentBound::Before(doc.moment())
    } else {
        MomentBound::end_of_day(doc.date)
    }
}

fn person_name(ctx: &dyn module_sdk_ledger::BoundedReads, id: Option<Id>) -> Result<String> {
    Ok(match id {
        Some(id) => ctx
            .catalog_item_opt(&id)?
            .map(|e| e.name)
            // saturate: text for the user: a missing value shows as empty text
            .unwrap_or_default(),
        None => String::new(),
    })
}

/// The salary from the opening balance still to pay for month `p` before the start of accounting
/// ([`module_sdk_ledger::closing::accounting_start`]): the credit balance of 661 by employee on the
/// eve of the start, less the 661 rows of the other posted salary payments for the months before
/// the start ([`Opening`]; the rest may be zero). Empty if `p` is not before the start.
fn opening_due(ctx: &dyn PostingReads, doc: &Document, p: Period) -> Result<Vec<Opening>> {
    let Some(start) = start_after(ctx, &doc.org, p)? else {
        return Ok(Vec::new());
    };
    // saturate: calendar arithmetic on a date the program accepts
    // (module_sdk_ledger::kernel::MIN_YEAR…MAX_YEAR) cannot fail; the fallback is never taken
    let eve = start.pred_opt().unwrap_or(start);
    let mut due: BTreeMap<Id, Amount> = BTreeMap::new();
    for r in ctx.account_balance(
        &doc.org,
        &AccountQuery::new(module_sdk_ledger::acc::WAGES.code()).by_subconto(1),
        MomentBound::end_of_day(eve),
    )? {
        let what = "аналітика «Працівник» рахунку 661";
        let Some(emp) = module_sdk_ledger::stored_id(r.sub[0].as_deref(), what)? else {
            continue;
        };
        let credit = r.cr - r.dr;
        if credit.is_positive() {
            *due.entry(emp).or_insert(Amount::ZERO) += credit;
        }
    }
    if due.is_empty() {
        return Ok(Vec::new());
    }
    let start_month = Period::of(start);
    let mut paid: BTreeMap<Id, Vec<PaidBy>> = BTreeMap::new();
    for pay in ctx.all_documents(&DocFilter {
        org: Some(doc.org),
        types: Some(vec![PAYMENT_DOC.into()]),
        status: Some(DocStatus::Posted),
        from: Some(start),
        ..Default::default()
    })? {
        if pay.id == doc.id || doc_period(&pay)?.is_none_or(|m| m >= start_month) {
            continue;
        }
        for (i, r) in pay.rows(T_PAYMENTS).iter().enumerate() {
            if pay::account(r)? != module_sdk_ledger::acc::WAGES.code() {
                continue;
            }
            if let Some(emp) = pay::employee(r)?
                && due.contains_key(&emp)
            {
                due::add_paid(paid.entry(emp).or_default(), &pay, i, r)?;
            }
        }
    }
    Ok(due
        .into_iter()
        .map(|(employee, balance)| Opening {
            employee,
            balance,
            // saturate: an optional value that was not entered means none (0 / empty), as the form
            // shows it
            paid: paid.remove(&employee).unwrap_or_default(),
            start,
        })
        .collect())
}

/// A rejected «Заповнити» changes nothing: the rows already in the table are those of the previous
/// filling, and the message says so (the table is not cleared, because the rows may have been typed
/// by hand).
pub(super) fn unchanged_rows(doc: &Document) -> String {
    if doc.rows(T_PAYMENTS).is_empty() {
        String::new()
    } else {
        ". Таблицю «Виплати» не змінено: рядки в ній — з попереднього заповнення або введені вручну, їх не перераховано".into()
    }
}

/// «Заповнити» (`payroll.salaryPayment.fill`): everything to pay for the month of the form
/// ([`month_rows`]). It covers the unpaid remainder of the posted civil-law and gig acts dated in
/// the month (the net, since the acts withheld their taxes), then the unpaid remainder of the
/// month: the net of the posted monthly payroll and of the separate accruals of the month, less
/// what the other posted payments for the month paid. It is not cut by the balance of 661 / 663 (if
/// less is owed, the document gets a warning, [`balance_short_warning`]). The rows generated by the
/// previous fill are replaced; rows entered by hand stay.
pub fn fill(ctx: &dyn PostingReads, doc: &mut Document) -> Result<()> {
    let rows = due_rows(ctx, doc)?;
    let rows: Vec<Generated> = rows.iter().map(generated).collect();
    fill::merge_into(doc, &PAYMENTS_FILLED, rows)?;
    Ok(())
}

/// The posted acts of month `p` drawn up by the date of the payment `doc`. An act dated after the
/// payment is not yet drawn up on that date, so this payment pays nothing of it.
fn month_acts(ctx: &dyn PostingReads, doc: &Document, p: Period) -> Result<Vec<Document>> {
    ctx.all_documents(&month_acts_filter(doc, p))
}

/// The filter of the posted acts of month `p` drawn up by the date of the payment `doc`.
pub(super) fn month_acts_filter(doc: &Document, p: Period) -> DocFilter {
    DocFilter {
        org: Some(doc.org),
        types: Some(vec![GPH_ACT.into()]),
        status: Some(DocStatus::Posted),
        from: Some(p.first_day()),
        to: Some(p.last_day().min(doc.date)),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    }
}

/// What «Заповнити» gives for the month of the payment: the rows with something to pay, or the
/// error [`NOTHING_TO_PAY`] (the other errors come from its check, [`fill_check`]).
fn due_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Filled>> {
    let p = month_of(doc)?;
    let rows: Vec<Filled> = month_rows(ctx, doc, p, Owed::new(ctx.explain()))?
        .into_iter()
        .filter(|r| r.due)
        .collect();
    if rows.is_empty() {
        return Err(nothing_to_pay(doc, p, &month_accruals(ctx, &doc.org, p)?)?);
    }
    Ok(rows)
}

/// The «Виплати» rows that «Заповнити» and «на підставі» fill and the core merges. The key of a row
/// is the employee, the settlement account and the act it pays; a row entered by hand stays with
/// the employee's rows.
pub const PAYMENTS_FILLED: FilledTable =
    FilledTable::new(T_PAYMENTS, payment_key).grouped(payment_group);

/// The rule of the rows of a payment (the origin of its generated rows).
const PAYMENT_RULE: &str = "payroll.payment_due";

fn payment_key(_doc: &Document, r: &Row) -> Result<Option<RowKey>> {
    let Some(employee) = pay::employee(r)? else {
        return Ok(None);
    };
    Ok(Some(RowKey::of([
        employee.to_string(),
        pay::account(r)?,
        RowKey::part(pay::act(r)?),
    ])))
}

fn payment_group(r: &Row) -> Result<Option<String>> {
    Ok(pay::employee(r)?.map(|e| e.to_string()))
}

/// The generated row of a filled payment row.
fn generated(f: &Filled) -> Generated {
    // Builds the same key as [`payment_key`], from the typed values of the row.
    let key = RowKey::of([
        f.employee.to_string(),
        f.account.clone(),
        RowKey::part(f.act),
    ]);
    Generated::new(f.row(), key, PAYMENT_RULE)
}

/// The rows of «Заповнити» for month `p`, including those with nothing to pay (`due: false`): the
/// wages (sorted by employee), then the acts (sorted by contractor), with the traces of their
/// numbers ([`due`]; recorded only on saving). A payment dated before every payroll of its month
/// ([`before_accrual`]) takes the separate accruals made by its date and nothing of the payroll.
/// `owed`:
/// what is still owed per employee and account, consumed by the rows below.
fn month_rows(
    ctx: &dyn PostingReads,
    doc: &Document,
    p: Period,
    mut owed: Owed,
) -> Result<Vec<Filled>> {
    let ex = ctx.explain();
    // The acts of the month drawn up by the date of the payment (money paid before the act is an
    // advance without a base document).
    let acts = month_acts(ctx, doc, p)?;
    let paid = paid_by_acts(ctx, &doc.org, Some(AnyDocRef(doc.id)))?;
    let policy = crate::model::policy::PayrollPolicy::for_org(ctx, &doc.org, p.last_day())?;
    let mut gph_rows = Vec::new();
    // The advances of every performer, computed over the payments and the acts, which are read
    // once.
    let mut advances = crate::payroll::documents::gph_act::advance::Allocations::default();
    for act in &acts {
        let employee = act
            .header
            .read_req(GphActHeader::F.employee)
            .map(|e| e.id())?;
        let none = Paid::default();
        // saturate: an optional value that was not entered means none (0 / empty), as the form
        // shows it
        let done = paid.get(&act.id).unwrap_or(&none);
        let account = policy.gph_settlement_account.code().to_string();
        let advance = advances.act(ctx, act)?;
        let row = due::act_row(ex, act, employee, account.clone(), done, &advance)?;
        if row.due
            && account != module_sdk_ledger::acc::OTHER_CREDITORS.code()
            && let Some(left) = owed.left(ctx, doc, employee, &account)?
        {
            owed.set(employee, &account, left - row.amount);
        }
        gph_rows.push((person_name(ctx, Some(employee))?, row));
    }
    gph_rows.sort_by_cached_key(|(name, _)| module_sdk_ledger::catalog::uk_sort_key(name));
    let gph_rows = gph_rows.into_iter().map(|(_, r)| r);
    // the monthly payroll
    let mut accruals = month_accruals(ctx, &doc.org, p)?;
    // A payment dated before the payroll of its month sees on its date only the debts of earlier
    // months; rows capped by them would silently lose the employees hired in the month and the sick
    // pay on 663. The wages of the month are due after the month is accrued (ст. 115 КЗпП: twice a
    // month, not later than seven days after the period paid for); a payment before that pays the
    // accrual «за першу половину місяця» and the other separate accruals of the month.
    if before_accrual(doc, p, &accruals).is_some() {
        accruals.clear();
    }
    // The rest of the month is what is accrued for it less what the other posted payments paid for
    // it. If less is owed on 661 / 663, that is a warning, not a cut.
    let mut salary_rows = Vec::new();
    let month = settlements_of_month(ctx, doc, p, &accruals)?;
    for ((employee, account), nets) in &month.due {
        let paid_by = month.paid_by(*employee, account);
        let row = due::month_row(ex, ctx, doc, nets, paid_by, &mut owed)?;
        salary_rows.push((person_name(ctx, Some(*employee))?, row));
    }
    // A month before the start of accounting has no payroll in the database, so its salary is the
    // opening balance of 661 by employee («Введення залишків», the wizard), less what the other
    // posted payments for the months before the start paid. If less is still owed, that is a
    // warning reason, not a cut.
    if accruals.is_empty() {
        for o in opening_due(ctx, doc, p)? {
            let row = due::opening_row(ex, ctx, doc, &o, &mut owed)?;
            salary_rows.push((person_name(ctx, Some(o.employee))?, row));
        }
    }
    salary_rows.sort_by_cached_key(|(name, _)| module_sdk_ledger::catalog::uk_sort_key(name));
    Ok(salary_rows
        .into_iter()
        .map(|(_, r)| r)
        .chain(gph_rows)
        .collect())
}

/// Payroll return forms («Податковий розрахунок», додаток 4ДФ) whose figures a payment changes: the
/// income paid and the tax withheld in the month of the payment.
const PAYROLL_RETURNS: &[&str] = &["J0500111", "J0500110"];

/// Warns about a payment entered or changed after the payroll return of its month was exported: the
/// exported 4ДФ no longer shows what was paid and withheld (п. 50.1 ПКУ: a new return or a
/// correction is needed). There is no warning for a payment that the exported return already
/// includes.
fn exported_return_warning(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let month = Period::of(doc.date);
    let period = ReportPeriod::month(month);
    // The journal of submissions belongs to `regforms`. A build without it has neither the forms of
    // the return (its point `module_sdk_ledger::xml::RegForms` is not declared, and the
    // contributions of the area are dropped) nor the journal, so nothing is exported.
    if PAYROLL_RETURNS
        .iter()
        .all(|form| registry::find(ctx, form).is_none())
    {
        return Ok(Vec::new());
    }
    let updated_at = ctx.document_saved_at(&doc.id)?;
    for form in PAYROLL_RETURNS {
        let prior = journal::prior(ctx, &doc.org, form, &period, 1)?;
        let Some(last) = prior.last else {
            continue;
        };
        // A document saved before the export is already in the exported figures.
        if doc.is_posted() && updated_at.as_ref().is_some_and(|u| *u < last.created_at) {
            continue;
        }
        return Ok(vec![Notice::on(
            N::PaymentAfterTaxReturnExport,
            FieldError::new(
                "date",
                format!(
                    "Розрахунок {form} за {} уже вивантажено ({}, {}): ця виплата змінює виплачений дохід і утриманий податок у додатку 4ДФ. Після проведення сформуйте «звітний новий» або «уточнюючий» (п. 50.1 ПКУ)",
                    month.label_ua(),
                    last.file_name,
                    last.d_fill.format("%d.%m.%Y")
                ),
            ),
        )]);
    }
    Ok(Vec::new())
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(SalaryPaymentType)
        .print(print::payment_sheet::PaymentSheet)
        // The register of the salary project for the bank of a payment through the bank.
        .print(print::bank_register::BankRegisterForm)
        .typed::<SalaryPayment>()
        .invariants()
        .based_on::<PayrollAccrual>()
        .based_on::<SalaryAdvance>()
        .based_on::<Vacation>()
        .based_on::<Dismissal>()
        .based_on::<GphAct>()
        // Paying wages out of a cash desk or a bank account moves `cash`, a legal operation of the
        // mirror of the money.
        .legal_paths(module_sdk_ledger::cash::register::RULES);
    dates::register_calendar(m);
}
