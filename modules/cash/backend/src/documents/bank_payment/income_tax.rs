//! The budget account of the ПДФО of a tax payment. The ПДФО of a tax agent goes to the account of
//! the kind of income it was withheld from ([`IncomeTaxBudget`]), while the debt is one (641
//! «ПДФО»). So a payment by the card of one kind may silently take in the tax of another: the money
//! is then credited to the wrong code, an overpayment there and a tax debt here (ПКУ п. 125¹.1,
//! пп. 129.1.3). This module follows what was withheld and paid by kind and warns when posting.
//!
//! It reads the month before the payment and the month of the payment: the ПДФО is paid with the
//! income (ПКУ пп. 168.1.2) or within the month after the month of the accrual (пп. 168.1.5). The
//! debt older than that, and an opening balance, name no income: [`Owed::unknown`] of it covers a
//! payment of any kind.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{IncomeTaxBudget, require_tax_settlement};
use module_sdk_ledger::kernel::{self, Period};
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::WithheldIncomeTax;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Currencies, FieldSet, Kind};

use super::model::{BankPaymentHeader, BankPaymentOp};
use crate::rules::notices::CashNotice;

/// The accounts of the expenses (class 9 of the chart, Інструкція № 291).
const EXPENSES: &str = "9";

/// The warning of a payment that exceeds the ПДФО of its kind of income while the tax of another
/// kind is not paid; `None` when the payment is not of the ПДФО or fits its kind.
pub(super) fn wrong_budget(
    ctx: &dyn PostingReads,
    doc: &Document,
    tax: &CatalogItem,
) -> Result<Option<Notice>> {
    let Some(budget) = IncomeTaxBudget::of_card(tax)? else {
        return Ok(None);
    };
    let header = BankPaymentHeader::read_draft_in(&doc.header, &Currencies::of(ctx)).strict()?;
    let Some(amount) = header.amount else {
        return Ok(None);
    };

    let owed = Owed::on(ctx, &doc.org, doc.date, Some(AnyDocRef(doc.id)))?;
    if amount.amount() <= owed.of(budget) + owed.unknown {
        return Ok(None);
    }

    let others = owed.of_other_income(ctx, budget)?;
    if others.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        Notice::new(
            CashNotice::PdfoOfOtherIncome,
            format!(
                "ПДФО з різних доходів сплачують на різні рахунки бюджету. За податком «{}» лишилося сплатити {}, а ще не сплачено: {}. Виберіть цей податок і сплатіть його окремим платежем",
                tax.name,
                kernel::format_amount_ua(owed.of(budget)),
                others.join(", ")
            ),
        )
        .at(BankPaymentOp::F.tax.name()),
    ))
}

/// The ПДФО withheld and not paid yet.
#[derive(Debug, Default)]
pub(crate) struct Owed {
    /// By kind of income: withheld less paid; negative when more was paid than withheld.
    left: BTreeMap<IncomeTaxBudget, Amount>,
    /// The debt whose income is not known: that of the earlier months and the opening balance.
    unknown: Amount,
}

impl Owed {
    /// What `org` owes on `date`, without the document `exclude`.
    pub(crate) fn on(
        ctx: &dyn PostingReads,
        org: &Id,
        date: Date,
        exclude: Option<AnyDocRef>,
    ) -> Result<Self> {
        let pdfo = require_tax_settlement(ctx, Tax::PDFO.code())?;
        let key = SubcontoKey::new(pdfo.account(), pdfo.id());
        let from = Period::of(date).prev().first_day();
        let before = ctx.account_net_of(org, &key, MomentBound::start_of_day(from))?;
        let mut owed = Owed {
            left: BTreeMap::new(),
            unknown: (-before).max_of(Amount::ZERO),
        };

        // The entries of a document stand together: they are sorted by its moment.
        let entries = ctx.key_entries(org, &key, Some(from), Some(date))?;
        let books = Books {
            ctx,
            org,
            chart: ctx.chart()?,
            account: pdfo.account(),
        };
        for of_document in entries.chunk_by(|a, b| a.recorder_id == b.recorder_id) {
            if of_document.first().map(|e| AnyDocRef(e.recorder_id)) != exclude {
                owed.add(&books, of_document)?;
            }
        }
        Ok(owed)
    }

    /// The ПДФО of `budget` left to pay.
    pub(crate) fn of(&self, budget: IncomeTaxBudget) -> Amount {
        match self.left.get(&budget) {
            Some(sum) => sum.max_of(Amount::ZERO),
            None => Amount::ZERO,
        }
    }

    /// The taxes left to pay of the kinds other than `budget`, for the text of the warning.
    fn of_other_income(
        &self,
        ctx: &dyn PostingReads,
        budget: IncomeTaxBudget,
    ) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for other in IncomeTaxBudget::ALL {
            let sum = self.of(other);
            if other == budget || !sum.is_positive() {
                continue;
            }
            let card = ctx.require_catalog_by_code(Tax::CODE, other.tax().code())?;
            out.push(format!(
                "«{}» (код {}) — {}",
                card.name,
                other.budget_code(),
                kernel::format_amount_ua(sum)
            ));
        }
        Ok(out)
    }

    /// Adds the entries of one document.
    fn add(&mut self, books: &Books<'_>, entries: &[StoredGlEntry]) -> Result<()> {
        let Some(first) = entries.first() else {
            return Ok(());
        };
        let (paid, withheld): (Vec<_>, Vec<_>) = entries.iter().partition(|e| books.is_transfer(e));
        if !withheld.is_empty() {
            let withheld: Vec<Withheld<'_>> =
                withheld.into_iter().map(|e| books.withheld(e)).collect();
            self.withhold(books, &first.recorder_id, &withheld)?;
        }
        if !paid.is_empty() {
            let sum = paid.iter().map(|e| e.entry.amount).sum();
            self.pay(budget_paid(books.ctx, &first.recorder_id)?, sum);
        }
        Ok(())
    }

    /// Adds the ПДФО that one document withheld. A document of the payroll knows the parts itself;
    /// the tax of any other is told by the account it is withheld from.
    fn withhold(
        &mut self,
        books: &Books<'_>,
        recorder: &Id,
        entries: &[Withheld<'_>],
    ) -> Result<()> {
        let parts = match books.ctx.port::<dyn WithheldIncomeTax>() {
            Some(payroll) => payroll.by_budget(books.ctx, books.org, AnyDocRef(*recorder))?,
            None => Vec::new(),
        };
        let Some((largest, _)) = parts.iter().max_by_key(|(_, sum)| *sum) else {
            for e in entries {
                match books.budget_of(e)? {
                    Some(budget) => *self.left.entry(budget).or_default() += e.amount,
                    None => self.unknown += e.amount,
                }
            }
            return Ok(());
        };

        // The entries may hold less than the parts: an act returns the tax its advance had
        // withheld.
        let posted: Amount = entries.iter().map(|e| e.amount).sum();
        let known: Amount = parts.iter().map(|(_, sum)| *sum).sum();
        *self.left.entry(*largest).or_default() += posted - known;
        for (budget, sum) in &parts {
            *self.left.entry(*budget).or_default() += *sum;
        }
        Ok(())
    }

    /// Takes a payment of `budget` off its debt, and what exceeds it off the debt of unknown
    /// income.
    fn pay(&mut self, budget: IncomeTaxBudget, sum: Amount) {
        let of_unknown = (sum - self.of(budget))
            .max_of(Amount::ZERO)
            .min_of(self.unknown);
        self.unknown -= of_unknown;
        *self.left.entry(budget).or_default() -= sum - of_unknown;
    }
}

/// An entry of a withheld tax: its amount is negative when it is returned (a correction, or the
/// tax of an advance that the act of the fee has withheld again).
struct Withheld<'a> {
    /// The account the tax is withheld from.
    from: &'a str,
    amount: Amount,
    date: Date,
}

/// What the entries of 641 «ПДФО» are read with.
struct Books<'a> {
    ctx: &'a dyn PostingReads,
    org: &'a Id,
    chart: Chart,
    /// The account of the ПДФО.
    account: &'a str,
}

impl Books<'_> {
    /// Whether the entry pays the tax to the budget: Дт of its account against money.
    fn is_transfer(&self, e: &StoredGlEntry) -> bool {
        let money = [acc::CASH.code(), acc::BANK_ACCOUNTS.code()];
        e.entry.dr == self.account && money.iter().any(|m| self.chart.is_under(&e.entry.cr, m))
    }

    fn withheld<'e>(&self, e: &'e StoredGlEntry) -> Withheld<'e> {
        let (from, amount) = if e.entry.cr == self.account {
            (&e.entry.dr, e.entry.amount)
        } else {
            (&e.entry.cr, -e.entry.amount)
        };
        Withheld {
            from,
            amount,
            date: e.moment.date,
        }
    }

    /// The kind of income of a tax withheld outside the payroll, by the account it is withheld
    /// from: 66 — the settlements with employees, 684 — accrued interest, an expense account — the
    /// ПДФО that a Дія Сіті resident adds at its own cost (ПКУ пп. 170.14¹.5), any other — other
    /// income (dividends 671, rent and fees 685, a purchase from an individual 63). `None` for an
    /// opening balance.
    fn budget_of(&self, e: &Withheld<'_>) -> Result<Option<IncomeTaxBudget>> {
        let under = |group: &str| self.chart.is_under(e.from, group);
        if under(acc::OPENING_BALANCES.code()) {
            return Ok(None);
        }
        if under(acc::ACCRUED_INTEREST.code()) {
            return Ok(Some(IncomeTaxBudget::Interest));
        }

        let of_staff = under(acc::EMPLOYEE_PAYMENTS.code());
        if !of_staff && !e.from.starts_with(EXPENSES) {
            return Ok(Some(IncomeTaxBudget::Other));
        }
        let resident = self.ctx.tax_regime(self.org, e.date)?.is_resident();
        Ok(Some(match (resident, of_staff) {
            (true, _) => IncomeTaxBudget::DiiaCity,
            (false, true) => IncomeTaxBudget::Wages,
            (false, false) => IncomeTaxBudget::Other,
        }))
    }
}

/// The budget that a payment of the ПДФО went to: the one of the tax chosen in «Списання з
/// банківського рахунку»; the wages for any other document, as the only card was before.
fn budget_paid(ctx: &dyn PostingReads, recorder: &Id) -> Result<IncomeTaxBudget> {
    let payment = ctx
        .document_opt(recorder)?
        .filter(|d| d.doc_type == super::BANK_PAYMENT.code);
    let tax = match payment {
        Some(d) => super::tax_payee::tax_of(ctx, &d)?,
        None => None,
    };
    let chosen = match tax {
        Some(tax) => IncomeTaxBudget::of_card(&tax)?,
        None => None,
    };
    Ok(match chosen {
        Some(budget) => budget,
        None => IncomeTaxBudget::Wages,
    })
}
