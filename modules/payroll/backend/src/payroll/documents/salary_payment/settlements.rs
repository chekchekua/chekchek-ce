//! What was accrued and paid for a month, and the warnings of a payment above it.

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use super::acts::acts_of;
use super::due::{self, Net, PaidBy};
use super::moved_benefit::paid_earlier;
use super::{
    PAYMENT_DOC, PaymentLine, SalaryPaymentHeader, T_PAYMENTS, WAGE_ACCOUNTS, accrual_nets, before,
    pay, person_name, row_act,
};
use crate::domain::text::fmt_amount;
use crate::payroll::calc::{ACCRUAL_DOC, doc_period};
use crate::payroll::documents::gph_act::{GPH_ACT, advance as gph_advance};
use crate::payroll::documents::interim::{ADVANCE_DOC, INTERIM_TYPES};
use crate::payroll::documents::payroll_accrual::model::PayrollAccrualHeader;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::registers::payroll_settlements::{EmployeeSettlementMove, SETTLEMENTS};
use crate::payroll::rules::notices::PayrollDocNotice as N;

/// Warns about paying an employee more than the credit balance of 661 / 663 (what the organization
/// owes) before the payment. It is a warning because an advance of wages is legal, but usually it
/// is a mistake.
pub(super) fn overpayment_warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    // An act paid beyond its rest is not a warning: the posting rejects it (`acts::act_errors`),
    // and the judgement of the saved version warns of that rejection before «Провести» (one notice
    // from one function).
    let mut out: Vec<Notice> = Vec::new();
    let acts = acts_of(ctx, doc)?;
    let act_rows: Vec<usize> = acts.iter().map(|(i, _)| *i).collect();

    // What is paid by employee and account (the net and the taxes withheld on payment).
    let mut by: BTreeMap<(String, String), (usize, Id, Amount)> = BTreeMap::new();
    for (i, row) in doc.rows(T_PAYMENTS).iter().enumerate() {
        let account = pay::account(row)?;
        let Some(emp) = pay::employee(row)? else {
            continue;
        };
        if !WAGE_ACCOUNTS.contains(&account.as_str()) || act_rows.contains(&i) {
            continue;
        }
        let mut debit = pay::amount(row, PaymentLine::F.amount)?
            + pay::amount(row, PaymentLine::F.pdfo)?
            + pay::amount(row, PaymentLine::F.military_levy)?;
        // An advance of a civil-law or gig fee paid before the act is not an overpayment: the part
        // that the posted acts take of it, and the rest too while a contract of the performer is in
        // force (the next act of the contract takes it). Without such a contract, only what no act
        // takes is compared with what is owed.
        if gph_advance::is_advance_row(ctx, doc, row)? {
            if gph_advance::contract_in_force(
                ctx,
                &doc.org,
                Ref::new(emp),
                pay::contract(row)?.map(Ref::new),
                doc.date,
            )? {
                continue;
            }
            debit -= gph_advance::taken_of_row(ctx, doc, i, Ref::new(emp))?;
            if !debit.is_positive() {
                continue;
            }
        }
        let e = by
            .entry((emp.to_string(), account))
            .or_insert((i, emp, Amount::ZERO));
        e.2 += debit;
    }

    let month = month_settlements(ctx, doc)?;
    for ((_, account), (i, emp, debit)) in by {
        // The credit balance is what is owed to the employee.
        let due = -ctx.account_net(
            &doc.org,
            &AccountQuery::new(&account).sub(0, emp),
            before(doc),
        )?;
        let month_w = match &month {
            Some((p, m)) => month_overpayment(ctx, m, *p, i, emp, &account, debit)?,
            None => None,
        };
        let over_month = month_w.is_some();
        if debit <= due
            && let Some(w) = month_w
        {
            out.push(Notice::on(N::PaymentOverMonthAccrued, w));
            continue;
        }
        // A row within what is due for the month but above the balance means a payment without a
        // month or a debt of the employee for other months; it is not an overpayment.
        if debit > due
            && !over_month
            && let Some((p, m)) = &month
            && m.accrued
        {
            out.push(Notice::on(
                N::PaymentBalanceShort,
                balance_short_warning(ctx, doc, m, *p, i, emp, &account, debit, due)?,
            ));
            continue;
        }
        if debit > due {
            let name = person_name(ctx, Some(emp))?;
            out.push(Notice::on(N::PaymentOverBalance, FieldError::new(
                format!("{T_PAYMENTS}[{i}].amount"),
                format!(
                    "Виплати, рядок {}: «{name}» на рахунку {account} до виплати {} грн, а виплачується {} грн — переплата {} грн. Перевірте, чи не виплачено це раніше",
                    i + 1,
                    fmt_amount(due.max(Amount::ZERO)),
                    fmt_amount(debit),
                    fmt_amount(debit - due.max(Amount::ZERO))
                ),
            )));
        }
    }
    Ok(out)
}

/// КЗпП ст. 127 ч. 1, ч. 2 п. 1, ст. 128 ч. 1: a row within what is due for its month pays more
/// than the organization owes the employee on the account. The balance does not know the months,
/// but the documents do: payments without a month (a bank or cash operation, a manual one, a
/// payment without «За місяць») posted after the payroll of the month may have paid this month, and
/// the accountant decides. The rest of the difference is a debt of the employee for other months,
/// withheld only by an order of the employer, within a month and 20 % of each payment; the sick pay
/// paid for an earlier month and accrued in this one ([`paid_earlier`]) is not. The amount
/// is never cut silently: a warning names both parts.
#[expect(
    clippy::too_many_arguments,
    reason = "the separate inputs of one step, kept from before X1; grouping them is a separate refactor"
)]
fn balance_short_warning(
    ctx: &dyn PostingReads,
    doc: &Document,
    m: &MonthSettlements,
    p: Period,
    i: usize,
    emp: Id,
    account: &str,
    debit: Amount,
    balance: Amount,
) -> Result<FieldError> {
    let name = person_name(ctx, Some(emp))?;
    let short = debit - balance.max(Amount::ZERO);
    let rest = (m.due(emp, account) - m.paid(emp, account).amount).max(Amount::ZERO);
    let owed = if balance.is_positive() {
        format!(
            "організація винна працівникові лише {} грн",
            fmt_amount(balance)
        )
    } else {
        "організація працівникові нічого не винна".to_string()
    };
    let rest_text = if rest == debit {
        String::new()
    } else {
        format!(" (до виплати за місяць {} грн)", fmt_amount(rest))
    };

    let mut text = format!(
        "Виплати, рядок {}: «{name}» за {} виплачується {} грн{rest_text}, а на рахунку {account} {owed} (на {} грн менше).",
        i + 1,
        p.label_ua(),
        fmt_amount(debit),
        fmt_amount(short),
    );

    let (unbound, numbers) = unbound_payments(ctx, doc, m, emp, account)?;
    let by_unbound = unbound.min_of(short);
    if by_unbound.is_positive() {
        text.push_str(&format!(
            " Після нарахування за {} виплачено без зазначення місяця {} грн ({}): якщо це виплата за {}, зменште суму рядка.",
            p.label_ua(),
            fmt_amount(unbound),
            numbers.join(", "),
            p.label_ua(),
        ));
    }

    let mut debt = short - by_unbound;
    if debt.is_positive() {
        let benefit = paid_earlier(ctx, doc, (p, emp, account))?;
        let moved = benefit.amount.min_of(debt);
        if moved.is_positive() {
            text.push_str(&benefit.text(moved));
            debt -= moved;
        }
    }
    if debt.is_positive() {
        text.push_str(&format!(
            " Працівник винен {} грн за інші місяці (переплата): суму за місяць не зменшено — борг утримують лише за наказом роботодавця, виданим не пізніше місяця від дня виплати зайвої суми, і не більше 20 % кожної виплати (ст. 127, 128 КЗпП); якщо наказу ще немає — оформіть «Утримання з працівника», вид «зайво виплачена зарплата».",
            fmt_amount(debt)
        ));
    }
    Ok(FieldError::new(format!("{T_PAYMENTS}[{i}].amount"), text))
}

/// An employee's payments without a month on a settlement account, posted after the first payroll
/// of the month and before `doc`: the debits of the account by documents other than an accrual of
/// the module or a payment «За місяць». Returns `(the amount, «number від date»)`.
fn unbound_payments(
    ctx: &dyn PostingReads,
    doc: &Document,
    m: &MonthSettlements,
    emp: Id,
    account: &str,
) -> Result<(Amount, Vec<String>)> {
    let Some(after) = m.accrued_at else {
        return Ok((Amount::ZERO, Vec::new()));
    };

    let list = ctx.movements(
        &MovementQuery::new(SETTLEMENTS, doc.org)
            .filter(
                DimFilter::new()
                    .eq("employee", emp.to_string())
                    .eq("account", account),
            )
            .after(MomentBound::Through(after))
            .through(before(doc))
            .exclude_recorder(doc.id),
    )?;

    let mut amount = Amount::ZERO;
    let mut numbers: Vec<String> = Vec::new();
    let mut seen: HashMap<Id, bool> = HashMap::new();
    for mv in list.iter().filter(|mv| mv.sign < 0) {
        let unbound = match seen.get(&mv.recorder_id) {
            Some(u) => *u,
            None => {
                let u = match ctx.document_opt(&mv.recorder_id)? {
                    Some(d) => {
                        let accrual = d.doc_type == ACCRUAL_DOC
                            || d.doc_type == GPH_ACT
                            || INTERIM_TYPES.contains(&d.doc_type.as_str());
                        let for_month = d.doc_type == PAYMENT_DOC && doc_period(&d)?.is_some();
                        if !accrual && !for_month {
                            numbers.push(format!(
                                "{} від {}",
                                d.number,
                                module_sdk_ledger::kernel::format_date_ua(d.date)
                            ));
                        }
                        !accrual && !for_month
                    }
                    None => false,
                };
                seen.insert(mv.recorder_id, u);
                u
            }
        };
        if unbound {
            amount += mv.row.amount(EmployeeSettlementMove::F.amount.name())?;
        }
    }
    Ok((amount, numbers))
}

/// What is due and what is paid for one month by employee and settlement account:
/// the documents of the month are the settlements by month.
#[derive(Default)]
pub(super) struct MonthSettlements {
    /// A monthly payroll of the month is posted: the month is accrued.
    accrued: bool,
    /// The moment of the first posted monthly payroll of the month: the payments without a
    /// month after it may pay this month ([`unbound_payments`]).
    accrued_at: Option<Moment>,
    /// The net to pay of the monthly payroll and the separate accruals of the month, by
    /// document.
    pub(super) due: BTreeMap<(Id, String), Vec<Net>>,
    /// What the other posted payments for the month paid, with their numbers.
    paid: BTreeMap<(Id, String), PaidFor>,
}

/// What the other posted payments for a month paid to an employee on a settlement account.
#[derive(Default)]
struct PaidFor {
    amount: Amount,
    numbers: Vec<String>,
    by: Vec<PaidBy>,
}

static NOTHING_PAID: PaidFor = PaidFor {
    amount: Amount::ZERO,
    numbers: Vec::new(),
    by: Vec::new(),
};

impl MonthSettlements {
    fn due(&self, emp: Id, account: &str) -> Amount {
        self.due
            .get(&(emp, account.to_string()))
            .into_iter()
            .flatten()
            .map(|n| n.net)
            .sum()
    }

    /// What the payments for the month paid above what is due for it.
    pub(super) fn paid_over_due(&self, emp: Id, account: &str) -> Amount {
        (self.paid(emp, account).amount - self.due(emp, account)).max(Amount::ZERO)
    }

    /// What the other posted payments for the month paid: no payment is [`NOTHING_PAID`].
    fn paid(&self, emp: Id, account: &str) -> &PaidFor {
        match self.paid.get(&(emp, account.to_string())) {
            Some(paid) => paid,
            None => &NOTHING_PAID,
        }
    }

    /// What the other posted payments for the month paid, by payment.
    pub(super) fn paid_by(&self, emp: Id, account: &str) -> &[PaidBy] {
        &self.paid(emp, account).by
    }
}

/// The posted monthly payrolls of `p` (`header.period`).
pub(super) fn month_accruals(ctx: &dyn PostingReads, org: &Id, p: Period) -> Result<Vec<Document>> {
    ctx.all_documents(&accruals_of(org, p))
}

/// The filter of the posted monthly payrolls of `p`.
pub(super) fn accruals_of(org: &Id, p: Period) -> DocFilter {
    let mut filter = DocFilter {
        org: Some(*org),
        types: Some(vec![ACCRUAL_DOC.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    };
    filter.where_.push(PayrollAccrualHeader::K.period.eq(&p));
    filter
}

/// The filter of the posted accruals of the first half of month `p`.
pub(super) fn first_halves_of(org: &Id, p: Period) -> DocFilter {
    DocFilter {
        org: Some(*org),
        types: Some(vec![ADVANCE_DOC.into()]),
        status: Some(DocStatus::Posted),
        from: Some(p.first_day()),
        to: Some(p.last_day()),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    }
}

/// The filter of the posted separate accruals of month `p` (the first half of the month, a
/// vacation, a dismissal): they belong to the month of their date (`interim::month_of`), as the
/// payment entered on their basis. `by_payment` leaves those made by the date of the payment `doc`.
pub(super) fn separate_accruals(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    p: Period,
    by_payment: bool,
) -> DocFilter {
    let types = INTERIM_TYPES
        .iter()
        .filter(|t| ctx.app().document_meta(t).is_some())
        .map(|t| t.to_string())
        .collect();
    let to = if by_payment {
        p.last_day().min(doc.date)
    } else {
        p.last_day()
    };
    DocFilter {
        types: Some(types),
        to: Some(to),
        ..first_halves_of(&doc.org, p)
    }
}

/// The settlements of month `p` for a payment `doc` (its own rows are not counted as paid). Without
/// the payroll of the month (`accruals`), only what is accrued by the date of the payment is due:
/// the salary of the first half of the month is paid before the month is accrued (ч. 1 ст. 115
/// КЗпП).
pub(super) fn settlements_of_month(
    ctx: &dyn PostingReads,
    doc: &Document,
    p: Period,
    accruals: &[Document],
) -> Result<MonthSettlements> {
    let mut out = MonthSettlements {
        accrued: !accruals.is_empty(),
        accrued_at: accruals.iter().map(|a| a.moment()).min(),
        ..Default::default()
    };

    let interim = ctx.all_documents(&separate_accruals(ctx, doc, p, accruals.is_empty()))?;

    let kinds = Kinds::load(ctx)?;
    for src in accruals.iter().chain(interim.iter()) {
        for n in accrual_nets(ctx, &kinds, src, p, true)? {
            let key = (n.employee, n.account.clone());
            out.due.entry(key).or_default().push(n);
        }
    }

    let mut filter = DocFilter {
        org: Some(doc.org),
        types: Some(vec![PAYMENT_DOC.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    };
    filter.where_.push(SalaryPaymentHeader::K.period.eq(&p));
    let payments = ctx.all_documents(&filter)?;
    for pay in payments.iter().filter(|x| x.id != doc.id) {
        for (i, row) in pay.rows(T_PAYMENTS).iter().enumerate() {
            // The acts are settled by the act (`paid_by_acts`).
            if row_act(ctx, pay, row)?.is_some() {
                continue;
            }
            let Some(emp) = pay::employee(row)? else {
                continue;
            };
            let e = out.paid.entry((emp, pay::account(row)?)).or_default();
            e.amount += pay::amount(row, PaymentLine::F.amount)?;
            if !e.numbers.contains(&pay.number) {
                e.numbers.push(pay.number.clone());
            }
            due::add_paid(&mut e.by, pay, i, row)?;
        }
    }
    Ok(out)
}

/// The settlements of the month of a payment whose payroll is posted. `None` means there is no
/// month, or the month is not accrued yet (a payment before the accrual is an advance).
fn month_settlements(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Option<(Period, MonthSettlements)>> {
    let Some(p) = doc_period(doc)? else {
        return Ok(None);
    };
    let accruals = month_accruals(ctx, &doc.org, p)?;
    if accruals.is_empty() {
        return Ok(None);
    }
    Ok(Some((p, settlements_of_month(ctx, doc, p, &accruals)?)))
}

/// A row paying beyond what is due for the month: the payroll of the month is posted, the other
/// payments for the month and this one exceed its net to pay.
fn month_overpayment(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    m: &MonthSettlements,
    p: Period,
    i: usize,
    emp: Id,
    account: &str,
    this: Amount,
) -> Result<Option<FieldError>> {
    if !m.accrued {
        return Ok(None);
    }
    let due = m.due(emp, account);
    let paid = m.paid(emp, account);
    let rest = (due - paid.amount).max(Amount::ZERO);
    if this <= rest {
        return Ok(None);
    }
    let name = person_name(ctx, Some(emp))?;
    let already = if paid.amount.is_positive() {
        format!(
            ", уже виплачено {} грн (документ {})",
            fmt_amount(paid.amount),
            paid.numbers.join(", ")
        )
    } else {
        String::new()
    };
    Ok(Some(FieldError::new(
        format!("{T_PAYMENTS}[{i}].amount"),
        format!(
            "Виплати, рядок {}: «{name}» за {} на рахунку {account} нараховано до виплати {} грн{already}, а виплачується {} грн — понад нараховане за місяць на {} грн. Перевірте, чи не виплачено цей місяць раніше",
            i + 1,
            p.label_ua(),
            fmt_amount(due),
            fmt_amount(this),
            fmt_amount(this - rest)
        ),
    )))
}
