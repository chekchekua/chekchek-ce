//! Ties the salary payments to the accrual documents they pay ([`spread_payments`]).

use module_sdk_ledger::kernel::{Exact, Rounding};
use std::collections::HashMap;

use module_sdk_ledger::kinds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use super::{
    PaidPiece, PaidSources, SourcePart, act_part, act_row, bank_salary_payments, month_payments,
    paid_share,
};
use crate::payroll::calc::{accrual_rows, doc_period};
use crate::payroll::documents::gph_act::GPH_ACT;
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::documents::salary_payment::{PaymentLine, T_PAYMENTS};
use crate::payroll::domain::rules::pdfo_by_code;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::regforms::tax_calc::amount_of;
use crate::payroll::registers::payroll_taxes::posted_parts;

/// Spreads every posted salary payment dated from `from` to `to` (in the order of their moments)
/// over the accrual documents it pays and passes each piece to `visit`. This is the only place that
/// ties a payment to the accruals, both for 4ДФ графи 3, 4, 5 ([`paid_columns`]) and for the
/// average pay of Дія Сіті by payments (`diia::compliance`).
///
/// «Заповнити» of a payment for month M pays the monthly payroll of M and the separate accruals
/// dated in M (the first half, the vacation pay, the compensation on dismissal) in one row per
/// employee and settlement account (`payroll.salary_payment::fill`). So a row of a payment entered
/// «на підставі» a document pays that document first; what it paid beyond the document is the pay of
/// the other documents of the same month, posted before the payment or after it.
///
/// A row of a payment for a month pays the unpaid parts of all documents of the month
/// ([`SourcePart`]) by the same share (the net paid / the net still due), after the earlier
/// payments. What later payments entered on a document will pay ([`Grounded`]) it pays last: the
/// salary paid on the 5th and the vacation pay paid on the 9th by its own sheet are two incomes with
/// two dates. A part of the month storned by a later document (the first half of an employee who
/// went on maternity leave) nets out. A row of an act (civil-law, gig) pays the act.
pub(crate) fn spread_payments(
    ctx: &ReadCtx<'_>,
    org: &Id,
    kinds: &Kinds,
    from: Period,
    to: Period,
    visit: &mut dyn FnMut(PaidPiece<'_>) -> Result<()>,
) -> Result<()> {
    let payments = payments_of(ctx, org, from, to)?;
    let mut spread = Spread {
        ctx,
        org,
        kinds,
        sources: PaidSources::default(),
        grounded: Grounded::of(&payments)?,
        visit,
    };
    for payment in &payments {
        match payment {
            Payment::Bank {
                doc,
                employee,
                amount,
            } => spread.bank_payment(doc, *employee, *amount)?,
            Payment::Salary(doc) => {
                spread.grounded.settle(doc)?;
                spread.salary_payment(doc)?;
            }
        }
    }
    Ok(())
}

enum Payment {
    /// «Виплата зарплати».
    Salary(Document),
    /// Salary paid by a bank or cash document of another type.
    Bank {
        doc: Document,
        employee: Id,
        amount: Amount,
    },
}

impl Payment {
    fn doc(&self) -> &Document {
        match self {
            Payment::Salary(doc) | Payment::Bank { doc, .. } => doc,
        }
    }
}

/// The payments of the months `from..=to` in the order of their moments.
///
/// Salary paid to an employee by a bank or cash document without «Виплата зарплати» (an imported
/// statement, a cash order: Дт 661 Кт 30, 31, 33) is paid income too (Порядок № 4, розд. II,
/// підрозд. 2, п. 4, пп. 2: графа 3 — «сума фактично виплаченого доходу»; which document of the
/// program paid it does not matter). It pays the debt of up to two months before it, so the
/// payments of those months are processed first (each visitor takes the pieces of the payments of
/// its own months).
fn payments_of(ctx: &ReadCtx<'_>, org: &Id, from: Period, to: Period) -> Result<Vec<Payment>> {
    let two_before = from.prev().prev();
    let bank = bank_salary_payments(ctx, org, two_before, to)?;
    let from = if bank.iter().any(|(d, _, _)| Period::of(d.date) >= from) {
        two_before
    } else {
        from
    };
    let mut out: Vec<Payment> = bank
        .into_iter()
        .filter(|(doc, _, _)| Period::of(doc.date) >= from)
        .map(|(doc, employee, amount)| Payment::Bank {
            doc,
            employee,
            amount,
        })
        .collect();
    for m in from.through(to) {
        out.extend(
            month_payments(ctx, org, m)?
                .into_iter()
                .map(Payment::Salary),
        );
    }
    out.sort_by_key(|p| p.doc().moment());
    Ok(out)
}

/// What the payments not spread yet pay of the documents they are entered on, by the document, the
/// employee and the settlement account.
#[derive(Default)]
struct Grounded {
    sums: HashMap<(AnyDocRef, Ref<kinds::Employee>, String), Exact>,
}

impl Grounded {
    fn of(payments: &[Payment]) -> Result<Self> {
        let mut out = Grounded::default();
        for payment in payments {
            if let Payment::Salary(doc) = payment {
                out.add(doc, |sum, paid| sum + paid)?;
            }
        }
        Ok(out)
    }

    /// Takes off the payment that is spread now.
    fn settle(&mut self, pay: &Document) -> Result<()> {
        self.add(pay, |sum, paid| sum - paid)
    }

    /// Counts the rows of `pay` in by `count`; a payment without a ground pays no document of its own.
    fn add(&mut self, pay: &Document, count: fn(Exact, Exact) -> Exact) -> Result<()> {
        let Some(ground) = pay.based_on else {
            return Ok(());
        };
        for r in pay.rows(T_PAYMENTS) {
            let Some(employee) = r.read(PaymentLine::F.employee)? else {
                continue;
            };
            let key = (AnyDocRef(ground), employee, settlement_account(r)?);
            let amount = amount_of(r, PaymentLine::F.amount)?;
            let sum = self.sums.entry(key).or_default();
            *sum = count(*sum, amount.exact());
        }
        Ok(())
    }

    fn sum(&self, ground: Id, part: &SourcePart) -> Exact {
        let key = (
            AnyDocRef(ground),
            Ref::new(part.employee),
            part.account.clone(),
        );
        match self.sums.get(&key) {
            Some(sum) => *sum,
            None => Exact::ZERO,
        }
    }
}

/// The settlement account of a row of a payment; a row without its own pays the wages (661).
fn settlement_account(r: &Row) -> Result<String> {
    Ok(match r.opt_text_at(PaymentLine::F.account)? {
        Some(account) => account,
        None => module_sdk_ledger::acc::WAGES.code().into(),
    })
}

/// The payments being spread: `sources` keeps what of each accrual is still due.
struct Spread<'a> {
    ctx: &'a ReadCtx<'a>,
    org: &'a Id,
    kinds: &'a Kinds,
    sources: PaidSources,
    grounded: Grounded,
    visit: &'a mut dyn FnMut(PaidPiece<'_>) -> Result<()>,
}

/// A row of «Виплата зарплати».
struct PaymentRow<'a> {
    pay: &'a Document,
    row: usize,
    employee: Id,
    amount: Amount,
    account: String,
}

/// The parts a row of a payment may pay.
struct Owed {
    month: Period,
    /// The document it pays first (its index in [`PaidSources::docs`]).
    first: Option<usize>,
}

impl Spread<'_> {
    fn salary_payment(&mut self, pay: &Document) -> Result<()> {
        let f = PaymentLine::F;
        let based = match pay.based_on {
            Some(id) => self.ctx.document_opt(&id)?,
            None => None,
        };
        for (row, r) in pay.rows(T_PAYMENTS).iter().enumerate() {
            let Some(employee) = r.read(f.employee)?.map(|e| e.id()) else {
                continue;
            };
            let line = PaymentRow {
                pay,
                row,
                employee,
                amount: amount_of(r, f.amount)?,
                account: settlement_account(r)?,
            };
            let (own_act, foreign_act) = self.act_of(r, employee, based.as_ref())?;
            if let Some(act) = own_act {
                self.act_payment(&line, &act)?;
                continue;
            }

            // Taxes withheld by the payment itself, on a civil-law or gig fee (the payment rejects
            // them on 661), here without an act of the employee.
            let (pdfo, ml) = (amount_of(r, f.pdfo)?, amount_of(r, f.military_levy)?);
            if pdfo.is_positive() || ml.is_positive() {
                (self.visit)(PaidPiece::Fee {
                    pay,
                    row: line.row,
                    employee,
                    amount: line.amount,
                    pdfo,
                    ml,
                    account: &line.account,
                    foreign_act: foreign_act.as_ref(),
                })?;
                continue;
            }
            match self.owed_to(&line, based.as_ref())? {
                Ok(owed) => self.wages_payment(&line, &owed)?,
                Err(month) => (self.visit)(PaidPiece::Unsourced {
                    pay,
                    employee,
                    amount: line.amount,
                    account: &line.account,
                    month,
                })?,
            }
        }
        Ok(())
    }

    /// A row of a gig or civil-law act pays that act: the row's own act, or else the act the
    /// payment was entered on, and only an act made out to the row's employee. Another performer's
    /// act (the second value) does not tie the row: what the row paid and withheld belongs to its
    /// employee, with whom the settlement is booked (Дт 663 / 685 by the employee; Інструкція
    /// № 291, рах. 66: analytics by every employee), and 4ДФ reports it under that employee (ПКУ
    /// п. 176.2 «б»).
    fn act_of(
        &self,
        r: &Row,
        employee: Id,
        based: Option<&Document>,
    ) -> Result<(Option<Document>, Option<Document>)> {
        let act = match r.read(PaymentLine::F.act)?.map(|a| a.id()) {
            Some(id) => self.ctx.document_opt(&id)?,
            None => based.filter(|d| d.doc_type == GPH_ACT).cloned(),
        };
        Ok(match act {
            Some(a) if act_row(&a, employee)?.is_some() => (Some(a), None),
            other => (None, other),
        })
    }

    fn act_payment(&mut self, line: &PaymentRow<'_>, act: &Document) -> Result<()> {
        let month = doc_period(act)?.unwrap_or_else(|| Period::of(act.date));
        let Some((taxes, share)) = paid_share(act, line.employee, line.amount)? else {
            return Ok(());
        };
        let posted = posted_parts(self.ctx, &act.org, AnyDocRef(act.id))?.remove(&line.employee);
        let by_feature = match posted {
            Some(parts) => parts,
            None => pdfo_by_code(
                &[],
                amount_of(taxes, TaxLine::F.pdfo)?,
                amount_of(taxes, TaxLine::F.military_levy)?,
            ),
        };
        let rows = accrual_rows(act, month)?;
        let part = act_part(self.kinds, &by_feature, &rows, line.employee, taxes)?;
        (self.visit)(PaidPiece::Part {
            pay: line.pay,
            employee: line.employee,
            part: &part,
            src: act,
            src_month: month,
            share,
        })?;
        // Paid beyond the act: not income of the act (the share is at most 1).
        let due = amount_of(taxes, TaxLine::F.to_pay)?;
        if line.amount > due {
            self.excess(line, month, due, line.amount - due)?;
        }
        Ok(())
    }

    /// The row pays the parts of the document it is entered on, then those of the month of that
    /// document (another performer's act leaves the row to its month), or those of its month. `Err`: no accrual document to pay, with the month
    /// of the row.
    fn owed_to(
        &mut self,
        line: &PaymentRow<'_>,
        based: Option<&Document>,
    ) -> Result<std::result::Result<Owed, Option<Period>>> {
        if let Some(src) = based.filter(|d| d.doc_type != GPH_ACT) {
            let month = doc_period(src)?.unwrap_or_else(|| Period::of(src.date));
            self.sources
                .load_month(self.ctx, self.org, self.kinds, month)?;
            if self.sources.doc_index(&src.id).is_none() {
                self.sources
                    .add_doc(self.ctx, self.kinds, src.clone(), month)?;
            }
            let first = self.sources.doc_index(&src.id);
            if first.is_some() || self.sources.months[&month] {
                return Ok(Ok(Owed { month, first }));
            }
            return Ok(Err(Some(month)));
        }
        let Some(month) = doc_period(line.pay)? else {
            return Ok(Err(None));
        };
        self.sources
            .load_month(self.ctx, self.org, self.kinds, month)?;
        Ok(if self.sources.months[&month] {
            Ok(Owed { month, first: None })
        } else {
            Err(Some(month))
        })
    }

    /// Порядок № 4, розд. II, підрозд. 2, п. 4: графа 3 is the income paid, whatever document the
    /// payment names. What the row paid beyond its own document pays the other documents of the
    /// month: each part keeps what is left of it, so a later payment does not pay it again.
    fn wages_payment(&mut self, line: &PaymentRow<'_>, owed: &Owed) -> Result<()> {
        let mut left = line.amount.exact();
        let mut due = Exact::ZERO;
        if owed.first.is_some() {
            let own = self.parts_of(line.employee, &line.account, owed);
            due += self.pay_from(line.pay, &own, &mut left)?;
        }
        if owed.first.is_none() || left > Exact::ZERO {
            let month = Owed {
                month: owed.month,
                first: None,
            };
            let rest = self.parts_of(line.employee, &line.account, &month);
            due += self.pay_free(line.pay, &rest, &mut left)?;
            due += self.pay_from(line.pay, &rest, &mut left)?;
        }
        let rest = left.round(Rounding::Kopeck);
        if rest.is_positive() {
            self.excess(line, owed.month, due.round(Rounding::Kopeck), rest)?;
        }
        Ok(())
    }

    /// Pays from `left` what of `parts` no later payment entered on their document pays, each by the
    /// same share, and takes the money from `left`. Returns the net it paid. Nothing without such a
    /// payment: [`Spread::pay_from`] pays the parts whole.
    fn pay_free(&mut self, pay: &Document, parts: &[usize], left: &mut Exact) -> Result<Exact> {
        let kept: Vec<Exact> = parts.iter().map(|i| self.kept_for_grounded(*i)).collect();
        if kept.iter().all(|kept| kept.is_zero()) {
            return Ok(Exact::ZERO);
        }
        let free = self.due(parts) - kept.iter().sum::<Exact>();
        let take = (*left).min(free);
        if take <= Exact::ZERO {
            return Ok(Exact::ZERO);
        }

        for (i, kept) in parts.iter().zip(kept) {
            let due = self.due(&[*i]);
            // The share of the part that is free: all of it, unless its document has a payment.
            let open = if kept.is_zero() {
                Some(take)
            } else {
                (due - kept).checked_div(due).map(|open| open * take)
            };
            if let Some(share) = open.and_then(|open| open.checked_div(free)) {
                self.pay_parts(pay, &[*i], share)?;
            }
        }
        *left -= take;
        Ok(take)
    }

    /// What of the part the later payments entered on its document pay, at most what is due.
    fn kept_for_grounded(&self, part: usize) -> Exact {
        let part = &self.sources.parts[part];
        let due = part.net.exact() * Exact::new(part.left);
        let ground = self.sources.docs[part.doc].0.id;
        self.grounded.sum(ground, part).min(due).max(Exact::ZERO)
    }

    /// Pays `parts` from `left`, each by the same share, and takes the money from `left`. Returns
    /// the net that was due.
    fn pay_from(&mut self, pay: &Document, parts: &[usize], left: &mut Exact) -> Result<Exact> {
        let due = self.due(parts).max(Exact::ZERO);
        let take = (*left).min(due);
        if let Some(share) = take.checked_div(due) {
            self.pay_parts(pay, parts, share)?;
            *left -= take;
        }
        Ok(due)
    }

    fn excess(
        &mut self,
        line: &PaymentRow<'_>,
        month: Period,
        due: Amount,
        rest: Amount,
    ) -> Result<()> {
        (self.visit)(PaidPiece::Excess {
            pay: line.pay,
            employee: line.employee,
            amount: line.amount,
            account: &line.account,
            month,
            due,
            rest,
        })
    }

    /// A bank or cash salary payment without «Виплата зарплати» names no month and no document, so
    /// it pays the employee's unpaid parts on 661 from the earliest month (two months before the
    /// payment) to the payment's month, each month by the same share. Anything beyond the debt of
    /// those months (the salary of the opening balances, an advance) is not reported: the program
    /// does not know its income before taxes.
    fn bank_payment(&mut self, pay: &Document, employee: Id, amount: Amount) -> Result<()> {
        let last = Period::of(pay.date);
        let mut left = amount.exact();
        for month in last.prev().prev().through(last) {
            if left <= Exact::ZERO {
                break;
            }
            self.sources
                .load_month(self.ctx, self.org, self.kinds, month)?;
            let owed = Owed { month, first: None };
            let parts = self.parts_of(employee, module_sdk_ledger::acc::WAGES.code(), &owed);
            // The sums the parts took are in `left` already.
            let _paid =
                self.pay_free(pay, &parts, &mut left)? + self.pay_from(pay, &parts, &mut left)?;
        }
        if left > Exact::ZERO {
            (self.visit)(PaidPiece::BankRest {
                pay,
                employee,
                amount: left.round(Rounding::Kopeck),
            })?;
        }
        Ok(())
    }

    /// The parts owed to the employee on `account` (their indices in [`PaidSources::parts`]).
    fn parts_of(&self, employee: Id, account: &str, owed: &Owed) -> Vec<usize> {
        let is_owed = |s: &SourcePart| {
            s.employee == employee
                && s.account == account
                && match owed.first {
                    Some(doc) => s.doc == doc,
                    None => self.sources.docs[s.doc].1 == owed.month,
                }
        };
        (0..self.sources.parts.len())
            .filter(|i| is_owed(&self.sources.parts[*i]))
            .collect()
    }

    /// The net of `parts` still due.
    fn due(&self, parts: &[usize]) -> Exact {
        parts
            .iter()
            .map(|i| &self.sources.parts[*i])
            .map(|p| p.net.exact() * Exact::new(p.left))
            .sum()
    }

    /// Pays the share `share` of what is left of each part.
    fn pay_parts(&mut self, pay: &Document, parts: &[usize], share: Exact) -> Result<()> {
        for i in parts {
            let paid = share * Exact::new(self.sources.parts[*i].left);
            if paid.is_zero() {
                continue;
            }
            self.sources.parts[*i].left -= paid.decimal();
            let part = &self.sources.parts[*i];
            let (src, src_month) = &self.sources.docs[part.doc];
            (self.visit)(PaidPiece::Part {
                pay,
                employee: part.employee,
                part,
                src,
                src_month: *src_month,
                share: paid.decimal(),
            })?;
        }
        Ok(())
    }
}
