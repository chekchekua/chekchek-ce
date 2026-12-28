//! What the appendix РІ says about its line 3.1.15 (пп. 140.5.17 ПКУ), in one place for the return on
//! the screen and for its package.

use module_sdk_ledger::kernel::format_date_ua;
use module_sdk_ledger::notice::Notice;

use super::profit_tax::SingleTaxPurchases;
use crate::domain::format::money;
use crate::rules::notices::{ClosingDeclarationNotice, ClosingNotice};

/// The purchases from single tax payers, the limit and where its expenses come from, the months the
/// program has no purchases of. Nothing without purchases.
pub(crate) fn single_tax_notices(st: &SingleTaxPurchases) -> Vec<Notice> {
    if !st.applies || st.purchases.is_zero() {
        return Vec::new();
    }
    let mut out = Vec::new();
    match (&st.warning, st.expenses, st.limit) {
        (Some(w), ..) => out.push(Notice::new(
            ClosingNotice::SingleTaxLimitUnknown,
            w.clone(),
        )),
        (None, Some(expenses), Some(limit)) => out.push(Notice::new(
            ClosingDeclarationNotice::SingleTaxPurchasesLimit,
            format!(
                "РІ 3.1.15 (пп. 140.5.17 ПКУ): придбано в платників єдиного податку {}; межа {} від {} ({}) = {}; перевищення {}",
                money(st.purchases),
                st.share.format_ua(),
                st.expenses_source.text(st.year),
                money(expenses),
                money(limit),
                money(st.excess)
            ),
        )),
        (None, ..) => {}
    }

    if let Some(day) = st.books_from {
        out.push(Notice::new(
            ClosingDeclarationNotice::SingleTaxPurchasesBeforeBooks,
            format!(
                "РІ 3.1.15: облік у програмі ведеться з {}: придбання в платників єдиного податку до цієї дати не враховано — різниця може бути заниженою. Внесіть їх рядком «РІ 3.1.15» вкладки «Податкові різниці» документа «Обороти до початку обліку»",
                format_date_ua(day)
            ),
        ));
    }
    out
}
