//! The amount of a past year that a step recognizes in an open month: a rule the program took up
//! with an update acts from the first month not closed, and the shares of a schedule may come late.
//! НП(С)БО 6 п. 4: an error of the statements of a past year corrects the balance of the retained
//! earnings (44) at the start of the year; п. 6: a change of an estimate stays in the current one.
//! What the policy and the state at the end of the past year required is an error, the rest is a
//! change of the estimate. The accountant decides: the program posts nothing to 44.

use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::domain::format::{money, period_title};

/// An amount of a past year in the entries of a month.
pub(super) struct PastYearAmount {
    pub amount: Amount,
    pub year: i32,
    /// The month that recognizes it.
    pub period: Period,
    /// What the amount is, in the nominative: «резерв сумнівних боргів, якого …».
    pub what: String,
    /// The side of the correction with 44, for example «Дт 44 Кт 38».
    pub entry: &'static str,
    /// How to recognize it in its own year while the statements of the year are not filed.
    pub before_filing: String,
}

impl PastYearAmount {
    /// The warning of the step; `None` when nothing belongs to the past year.
    pub fn warning(&self) -> Option<Diagnostic> {
        if !self.amount.is_positive() {
            return None;
        }
        let Self {
            year, what, entry, ..
        } = self;
        let amount = money(self.amount);
        Some(
            Diagnostic::from(Notice::new(
                ClosingNotice::PastYearAmount,
                format!(
                    "{}: {amount} належить до {year} року — це {what}. Програма закритих місяців і рахунку 44 не змінює, тому вся сума — у проводках цього місяця",
                    period_title(self.period)
                ),
            ))
            .cause(format!(
                "Якщо річну фінансову звітність за {year} рік ще не подано, {}. Якщо подано, це помилка минулого року: за НП(С)БО 6 п. 4 її виправляють коригуванням нерозподіленого прибутку на початок року — відкрийте цей місяць, проведіть бухгалтерською довідкою {entry} на {amount} і закрийте місяць знову. Перевірте також, чи треба уточнити декларацію з податку на прибуток за {year} рік. Чи є сума суттєвою, визначає ваша облікова політика",
                self.before_filing
            )),
        )
    }
}
