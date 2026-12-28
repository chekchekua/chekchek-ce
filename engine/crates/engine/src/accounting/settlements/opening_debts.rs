//! The dates of the debts entered with «Введення залишків». The movements and the entries of that
//! document all have the date of the balances, while a debt arose earlier and may have been overdue
//! for long. The accountant types both dates in the row of «Розрахунки з контрагентами»; this module
//! finds the row of a movement or of an entry and answers since when the debt is counted. The report
//! on settlements, the offset within the limitation period and the reserve for doubtful debts read
//! the dates here, so they agree on the age of a debt.
//!
//! | what the row says | the due date | the debt arose |
//! |---|---|---|
//! | both dates | as entered | as entered |
//! | only the day the debt arose | that day and the term of the contract | as entered |
//! | only «Оплатити до» | as entered | not later than that day, nor than the balances |
//! | neither | unknown: the day of the balances, without the term of the contract | the day of the balances |
//!
//! Law: ЦКУ ст. 530 ч. 1 (the obligation is performed in its term), ст. 261 ч. 5 (the limitation
//! period runs since the end of the term, and without a term since the right to demand arises);
//! НП(С)БО 10 п. 9 (the groups by the terms of non-payment). Without either date no norm gives an
//! assumption. Only one thing is certain: the debt was there on the day of the balances, so its age
//! is at least that. Adding the term of the contract to that day would take the latest day possible.

use kernel::{Amount, Date, Id};

use super::Side;
use crate::acc;
use crate::accounting::docs::opening_contributor::OPENING_BALANCE;
use crate::accounting::docs::{OpeningBalanceTables, SettlementLine};
use crate::document::Document;
use crate::error::Result;
use crate::gl::GlEntry;
use crate::kinds::{Contract, Counterparty};
use crate::typed::{Ref, TypedRow};

/// The due date of a debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// The day it had to be paid by.
    On(Date),
    /// Nobody entered it: the debt was there on this day already.
    Unknown { since: Date },
}

/// The dates of one opening debt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpeningDates {
    balances: Date,
    arose: Option<Date>,
    due: Option<Date>,
}

impl OpeningDates {
    /// The day the debt arose, or the latest day it could have arisen on.
    pub fn arose(&self) -> Date {
        match (self.arose, self.due) {
            (Some(arose), _) => arose,
            (None, Some(due)) => due.min(self.balances),
            // Neither date is entered: the debt was there on the day of the balances.
            (None, None) => self.balances,
        }
    }

    /// The due date; `term` gives the end of the term of the contract that began on a day.
    pub fn due(&self, term: impl Fn(Date) -> Date) -> Due {
        match (self.due, self.arose) {
            (Some(due), _) => Due::On(due),
            (None, Some(arose)) => Due::On(term(arose)),
            (None, None) => Due::Unknown {
                since: self.balances,
            },
        }
    }

    /// Whether the row has neither date.
    pub fn is_unknown(&self) -> bool {
        self.arose.is_none() && self.due.is_none()
    }
}

/// A row of «Розрахунки з контрагентами» with a balance.
#[derive(Debug, Clone, PartialEq)]
struct OpeningRow {
    side: Side,
    advance: bool,
    counterparty: Option<Ref<Counterparty>>,
    contract: Option<Ref<Contract>>,
    amount: Amount,
    /// The account typed in the row; blank is the typical one of the side.
    account: Option<String>,
    dates: OpeningDates,
}

/// The rows of a document «Введення залишків» that no movement has taken yet.
#[derive(Debug, Clone, PartialEq)]
pub struct OpeningDebts {
    balances: Date,
    rows: Vec<OpeningRow>,
}

impl OpeningDebts {
    /// The opening debts of `doc`; `None` for a document of another type.
    pub fn of(doc: &Document) -> Result<Option<Self>> {
        if doc.doc_type != OPENING_BALANCE {
            return Ok(None);
        }

        let f = SettlementLine::F;
        let mut rows = Vec::new();
        for row in doc.rows(OpeningBalanceTables::F.settlements.name()) {
            let (Some(side), Some(amount)) = (row.read(f.side)?, row.read(f.amount)?) else {
                continue;
            };
            rows.push(OpeningRow {
                side: side.side(),
                advance: amount.is_negative(),
                counterparty: row.read(f.counterparty)?,
                contract: row.read(f.contract)?,
                amount: amount.abs(),
                account: row.read(f.account)?.map(|a| a.code().to_string()),
                dates: OpeningDates {
                    balances: doc.date,
                    arose: row.read(f.arose_on)?,
                    due: row.read(f.due_date)?,
                },
            });
        }
        Ok(Some(OpeningDebts {
            balances: doc.date,
            rows,
        }))
    }

    /// The dates of the movement of the register «Розрахунки з контрагентами» with `amount`. A row
    /// answers for one movement: several unpaid documents of a contract are several rows. A movement
    /// of «Залишки по рахунках» has no row here, so nobody entered its dates.
    pub fn of_movement(
        &mut self,
        (side, advance): (Side, bool),
        counterparty: Option<Ref<Counterparty>>,
        contract: Option<Ref<Contract>>,
        amount: Amount,
    ) -> OpeningDates {
        self.take(|r| {
            r.side == side
                && r.advance == advance
                && r.counterparty == counterparty
                && r.contract == contract
                && r.amount == amount
        })
    }

    /// The dates of the debit `entry` of a receivable: the debt of a buyer or the advance to a
    /// supplier.
    pub fn of_receivable(&mut self, entry: &GlEntry) -> OpeningDates {
        let account = entry.dr.to_string();
        let to_supplier = account == acc::ADVANCES_ISSUED.code();
        let named = |id: Option<Id>, sub: &Option<String>| {
            // A blank subconto is stored as an empty value or as none.
            id.map(|id| id.to_string()).as_ref() == sub.as_ref().filter(|s| !s.is_empty())
        };
        self.take(|r| {
            let on_account = match &r.account {
                Some(own) => *own == account,
                None => r.advance == to_supplier,
            };
            on_account
                && r.advance == (r.side == Side::Supplier)
                && named(r.counterparty.map(|c| c.id()), &entry.dr_sub[0])
                && named(r.contract.map(|c| c.id()), &entry.dr_sub[1])
                && r.amount == entry.amount
        })
    }

    /// The receivables whose dates are entered: the counterparty, the contract, the sum and the day
    /// the debt arose. The entries do not show these dates, so a closing that reads them says so.
    pub fn dated_receivables(
        &self,
    ) -> impl Iterator<
        Item = (
            Option<Ref<Counterparty>>,
            Option<Ref<Contract>>,
            Amount,
            Date,
        ),
    > {
        self.rows
            .iter()
            .filter(|r| r.advance == (r.side == Side::Supplier) && !r.dates.is_unknown())
            .map(|r| (r.counterparty, r.contract, r.amount, r.dates.arose()))
    }

    /// Takes the first row that `is` it.
    fn take(&mut self, is: impl Fn(&OpeningRow) -> bool) -> OpeningDates {
        match self.rows.iter().position(is) {
            Some(i) => self.rows.remove(i).dates,
            None => OpeningDates {
                balances: self.balances,
                arose: None,
                due: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Date {
        s.parse().expect("date")
    }

    fn dates(arose: Option<&str>, due: Option<&str>) -> OpeningDates {
        OpeningDates {
            balances: d("2026-09-30"),
            arose: arose.map(d),
            due: due.map(d),
        }
    }

    /// The five rows of the table of the module, a term of 60 days.
    #[test]
    fn the_dates_a_debt_is_counted_from() {
        let term = |from: Date| kernel::dates::add_days(from, 60);
        let both = dates(Some("2025-09-15"), Some("2025-12-01"));
        assert_eq!(both.due(term), Due::On(d("2025-12-01")));
        assert_eq!(both.arose(), d("2025-09-15"));

        let arose = dates(Some("2025-09-15"), None);
        assert_eq!(arose.due(term), Due::On(d("2025-11-14")));
        assert_eq!(arose.due(|from| from), Due::On(d("2025-09-15")));

        let overdue = dates(None, Some("2025-11-14"));
        assert_eq!(overdue.arose(), d("2025-11-14"));
        // It was there on the day of the balances, though it is to be paid later.
        let later = dates(None, Some("2026-12-01"));
        assert_eq!(later.due(term), Due::On(d("2026-12-01")));
        assert_eq!(later.arose(), d("2026-09-30"));

        let neither = dates(None, None);
        assert!(neither.is_unknown());
        assert_eq!(
            neither.due(term),
            Due::Unknown {
                since: d("2026-09-30")
            }
        );
        assert_eq!(neither.arose(), d("2026-09-30"));
    }
}
