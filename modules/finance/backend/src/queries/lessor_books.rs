//! What the documents recorded under the operating lease of a lessor: the acts of the services on
//! the account of the buyers (a sale, Дт 361 Кт 713) and the rent received (Дт 311 Кт 377). The
//! ledger is read by the contract, so a document of any type counts by what it booked. A manual
//! operation on the account of the contract corrects the closing and is no act.

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kernel::dates::{next_day, prev_day};
use module_sdk_ledger::ports::ServiceIncome;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::rule_start::fixed_through;
use module_sdk_ledger::typed::RegisterRecord;
use module_sdk_ledger::vat::liability;

use crate::closing::LEASE_STEP;
use crate::domain::lessor_income::TaxedReceipt;
use crate::model::changed_rules::{LEASE_INCOME_ONCE, OPERATING_LEASE_VAT};
use crate::model::contract::FinContract;
use crate::queries::balances::{contract_key, gl_net};

/// «Ручна операція».
const MANUAL_OPERATION: &str = "manual_operation";

/// The rent that a document recognized as income of the contract. A return or a decrease is negative.
#[derive(Debug, Clone, Copy)]
pub struct Act {
    pub date: NaiveDate,
    /// The amount of the document in the currency of the contract, with VAT.
    pub gross: Amount,
    /// The same without VAT.
    pub net: Amount,
}

/// The rent received on a day.
#[derive(Debug, Clone, Copy)]
pub struct Receipt {
    pub date: NaiveDate,
    pub moment: Moment,
    /// The whole payment in the currency of the contract.
    pub paid: Amount,
    /// The part that charged liabilities; blank for a payment without VAT.
    pub taxed: Option<TaxedReceipt>,
}

/// The ledger of one contract.
pub struct LessorBooks<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    c: &'a FinContract,
    chart: Chart,
}

impl<'a> LessorBooks<'a> {
    pub fn of(
        ctx: &'a dyn module_sdk_ledger::BoundedReads,
        c: &'a FinContract,
    ) -> Result<LessorBooks<'a>> {
        Ok(LessorBooks {
            ctx,
            c,
            chart: ctx.chart()?,
        })
    }

    /// The account of the income of the rent: the contract's, or 713 if it names none.
    pub fn income_account(c: &FinContract) -> &str {
        match c.terms.income_account.as_str() {
            "" => acc::OPERATING_LEASE_INCOME.code(),
            named => named,
        }
    }

    /// The last day of the former rule by which the closing recognized the rent whatever the acts
    /// recognized; `None` if it never acted. A day inside a month counts from the first day of that
    /// month: the closing recognizes whole months.
    pub fn counted_after(&self) -> Result<Option<NaiveDate>> {
        Ok(
            fixed_through(self.ctx, &self.c.org, &LEASE_INCOME_ONCE)?.map(|day| {
                let month = Period::of(day);
                if day == month.last_day() {
                    day
                } else {
                    prev_day(month.first_day())
                }
            }),
        )
    }

    /// The entries of the contract on `account` within the days given, without those of the step.
    fn entries(
        &self,
        account: &str,
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
    ) -> Result<Vec<StoredGlEntry>> {
        let key = contract_key(self.c, &self.chart, account)?;
        let mut entries = self.ctx.key_entries(&self.c.org, &key, from, to)?;
        entries.retain(|e| e.source != LEASE_STEP);
        Ok(entries)
    }

    /// Whether `account` can keep the income of the rent. Formerly an act booked it as the revenue of
    /// services.
    fn is_income(&self, account: &str) -> bool {
        self.is_of_lease(account) || self.chart.is_under(account, acc::REVENUE_SERVICES.code())
    }

    /// Whether `account` is that of the income of a lease.
    fn is_of_lease(&self, account: &str) -> bool {
        [
            Self::income_account(self.c),
            acc::OPERATING_LEASE_INCOME.code(),
        ]
        .iter()
        .any(|a| self.chart.is_under(account, a))
    }

    /// Whether `document` booked rent on `account`. A row that names 703 itself is of another service,
    /// like the utilities paid by the tenant.
    fn is_rent(&self, account: &str, document: &Id) -> Result<bool> {
        if self.is_of_lease(account) || !self.is_income(account) {
            return Ok(self.is_of_lease(account));
        }
        match self.ctx.port::<dyn ServiceIncome>() {
            Some(sales) => Ok(!sales.names_account(self.ctx, document, account)?),
            None => Ok(true),
        }
    }

    fn is_vat(&self, account: &str) -> bool {
        [acc::TAXES.code(), acc::TAX_LIABILITIES.code()]
            .iter()
            .any(|a| self.chart.is_under(account, a))
    }

    /// The first act that the present rule counts: a contract with one keeps the debt of the tenant
    /// on the account of the buyers.
    pub fn first_act(&self) -> Result<Option<Act>> {
        Ok(self.acts(self.counted_after()?, None)?.first().copied())
    }

    /// The acts dated after `after` (all of them if blank) and through `to`, in the order of the
    /// ledger.
    pub fn acts(&self, after: Option<NaiveDate>, to: Option<NaiveDate>) -> Result<Vec<Act>> {
        let from = after.map(next_day);
        let own = self.c.account();

        let mut documents: Vec<(Id, Act, Amount)> = Vec::new();
        for e in self.entries(acc::CUSTOMERS.code(), from, to)? {
            let g = &e.entry;
            let (debtor, cur, uah) = if self.is_rent(&g.cr, &e.recorder_id)? {
                (&g.dr, g.dr_cur, g.amount)
            } else if self.is_rent(&g.dr, &e.recorder_id)? {
                (&g.cr, g.cr_cur, -g.amount)
            } else {
                continue;
            };
            if *debtor == own && self.ctx.document(&e.recorder_id)?.doc_type == MANUAL_OPERATION {
                continue;
            }
            // The debt of a currency contract is in its currency; a hryvnia one has only hryvnias.
            let gross = match cur.filter(|_| self.c.is_foreign()) {
                Some(cur) if uah.is_negative() => -cur.amount().abs(),
                Some(cur) => cur.amount(),
                None => uah,
            };
            match documents.iter_mut().find(|(id, ..)| *id == e.recorder_id) {
                Some((_, act, hryvnias)) => {
                    act.gross += gross;
                    *hryvnias += uah;
                }
                None => {
                    let act = Act {
                        date: e.moment.date,
                        gross,
                        net: gross,
                    };
                    documents.push((e.recorder_id, act, uah));
                }
            }
        }

        let mut out = Vec::with_capacity(documents.len());
        for (id, mut act, uah) in documents {
            let vat = self.vat_of_income(&id)?;
            act.net = act.gross - vat_of_act(act.gross, vat, uah);
            out.push(act);
        }
        out.sort_by_key(|a| a.date);
        Ok(out)
    }

    /// The VAT that the document `id` took out of the income of the rent (Дт 713 Кт 641 / 643).
    fn vat_of_income(&self, id: &Id) -> Result<Amount> {
        let mut vat = Amount::ZERO;
        for e in self.ctx.recorder_entries(id)? {
            let g = &e.entry;
            if self.is_vat(&g.cr) && self.is_rent(&g.dr, id)? {
                vat += g.amount;
            } else if self.is_vat(&g.dr) && self.is_rent(&g.cr, id)? {
                vat -= g.amount;
            }
        }
        Ok(vat)
    }

    /// The rent received on the account of the contract after `after` and through `to`, without the
    /// document `except`.
    pub fn receipts(
        &self,
        after: Option<NaiveDate>,
        to: Option<NaiveDate>,
        except: Option<&Id>,
    ) -> Result<Vec<Receipt>> {
        let from = after.map(next_day);
        let account = self.c.account();
        let mut out = Vec::new();
        for e in self.entries(&account, from, to)? {
            let g = &e.entry;
            let money = [acc::CASH.code(), acc::BANK_ACCOUNTS.code()]
                .iter()
                .any(|a| self.chart.is_under(&g.dr, a));
            if !money || !self.chart.is_under(&g.cr, &account) || except == Some(&e.recorder_id) {
                continue;
            }
            out.push(Receipt {
                date: e.moment.date,
                moment: e.moment,
                paid: self.own(g.amount, g.cr_cur),
                taxed: self.liabilities_of(&e.recorder_id)?,
            });
        }
        Ok(out)
    }

    /// The payment that the document `id` charged liabilities on (Дт 643 Кт 641): its event.
    fn liabilities_of(&self, id: &Id) -> Result<Option<TaxedReceipt>> {
        let mut out: Option<TaxedReceipt> = None;
        for m in self.ctx.recorder_movements(id)? {
            if m.register != module_sdk_ledger::vat::VAT_EVENTS {
                continue;
            }
            let e = VatEventRecord::from_movement(&m)?;
            if e.contract.map(|r| r.id()) != Some(self.c.id) || !e.vat_amount.is_positive() {
                continue;
            }
            let of = out.get_or_insert(TaxedReceipt {
                gross: Amount::ZERO,
                vat: Amount::ZERO,
            });
            of.gross += e.amount_with_vat;
            of.vat += e.vat_amount;
        }
        Ok(out)
    }

    /// The amount of a side of an entry in the currency of the contract.
    fn own(&self, uah: Amount, cur: Option<CurAmount>) -> Amount {
        match cur {
            Some(cur) if self.c.is_foreign() => cur.amount(),
            Some(_) | None => uah,
        }
    }

    /// The day after which the VAT of the rent is counted: the last day of the former rule or, if it is
    /// later, the last day of the month before the books started. The rent of the months before and its
    /// liabilities are in the balances of that day ([`Self::brought_forward`], [`Self::paid_ahead`]).
    pub fn vat_counted_after(&self) -> Result<Option<NaiveDate>> {
        let fixed = fixed_through(self.ctx, &self.c.org, &OPERATING_LEASE_VAT)?;
        Ok(fixed.max(self.before_books()?))
    }

    /// The last day of the month before the books of the organization started. The rent is counted by
    /// whole months, so books started inside a month count it whole.
    pub fn before_books(&self) -> Result<Option<NaiveDate>> {
        let start = accounting_start(self.ctx, &self.c.org)?;
        Ok(start.map(|day| prev_day(Period::of(day).first_day())))
    }

    /// What the tenant owed (positive) or had paid ahead (negative) when the present rule of VAT
    /// began: at the end of the former rule, or by the opening balances. The liabilities of a debt
    /// belong to the periods before.
    pub fn brought_forward(&self) -> Result<Amount> {
        self.began_with(&self.c.account())
    }

    /// The rent paid ahead when the present rule of VAT began, with its VAT that waits on 643.
    pub fn paid_ahead(&self) -> Result<TaxedReceipt> {
        let gross = (-self.brought_forward()?).max_of(Amount::ZERO);
        let waiting = self.began_with(acc::TAX_LIABILITIES.code())?;
        Ok(TaxedReceipt {
            gross,
            vat: waiting.max_of(Amount::ZERO).min_of(gross),
        })
    }

    /// The debit balance of the contract on `account` when the present rule of VAT began.
    fn began_with(&self, account: &str) -> Result<Amount> {
        let fixed = fixed_through(self.ctx, &self.c.org, &OPERATING_LEASE_VAT)?;
        let started = self.before_books()?;
        if let Some(day) = fixed.filter(|day| started.is_none_or(|start| *day > start)) {
            let at = MomentBound::end_of_day(day);
            return Ok(gl_net(self.ctx, self.c, account, at)?.owed().amount());
        }
        let opening = acc::OPENING_BALANCES.code();
        Ok(self
            .entries(account, None, None)?
            .iter()
            .map(|e| &e.entry)
            .map(|g| {
                if g.cr == opening {
                    self.own(g.amount, g.dr_cur)
                } else if g.dr == opening {
                    -self.own(g.amount, g.cr_cur)
                } else {
                    Amount::ZERO
                }
            })
            .sum())
    }

    /// What the step recognized through `to`: the income with whatever VAT it held.
    pub fn recognized_by_step(&self, to: NaiveDate) -> Result<Vec<(NaiveDate, Amount)>> {
        let key = contract_key(self.c, &self.chart, &self.c.account())?;
        Ok(self
            .ctx
            .key_entries(&self.c.org, &key, None, Some(to))?
            .into_iter()
            .filter(|e| e.source == LEASE_STEP && self.is_income(&e.entry.cr))
            .map(|e| (e.moment.date, e.entry.amount))
            .collect())
    }
}

/// The VAT of an act of `gross` in the currency of the contract, by its `vat` and `uah` hryvnias. A
/// return has them all negative.
fn vat_of_act(gross: Amount, vat: Amount, uah: Amount) -> Amount {
    if uah.is_negative() {
        -liability::share(-vat, -gross, -uah)
    } else {
        liability::share(vat, gross, uah)
    }
}
