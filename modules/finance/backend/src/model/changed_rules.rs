//! The rules of the module that a release changed and that a database of an earlier release takes up
//! from the first period neither closed nor filed ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed};

/// The ПДФО and the military levy are withheld from the interest accrued to an individual (ПКУ
/// пп. 170.4.1, 170.4.3). Formerly the interest was accrued without them: the months closed that
/// way are not changed, and `finance.loan_interest_taxed_on_accrual` names what is missing there.
pub const LOAN_INTEREST_TAXED: ChangedRule = ChangedRule {
    code: "finance.loan_interest_taxed",
    change: "із процентів, нарахованих фізичній особі, утримуються ПДФО й військовий збір",
    given_in: &[GivenIn::TaxCalculation],
};

/// Annex 4ДФ shows the contributions of individuals to the authorized capital (ознака 178) entered by a
/// bank receipt or a manual operation. Formerly it did not: the months filed that way stay.
pub const CAPITAL_IN_DF4: ChangedRule = ChangedRule {
    code: "finance.capital_in_df4",
    change: "внески фізичних осіб до статутного капіталу потрапляють у додаток 4ДФ (ознака 178)",
    given_in: &[GivenIn::TaxCalculation],
};

/// Annex 4ДФ shows the principal of a loan paid back to an individual (ознака 153) or lent to one
/// (ознака 197). Formerly it did not: the months filed that way stay.
pub const LOAN_PRINCIPAL_IN_DF4: ChangedRule = ChangedRule {
    code: "finance.loan_principal_in_df4",
    change: "основна сума позики, повернена фізичній особі або видана їй, потрапляє в додаток 4ДФ (ознаки 153 і 197)",
    given_in: &[GivenIn::TaxCalculation],
};

/// The rent under an operating lease of a lessor that is a VAT payer is recognized without VAT
/// ([`crate::queries::lease_vat`]): the lessee's VAT waits on 644 for the tax invoice, the lessor's
/// liabilities follow the payment or the act. Formerly the whole payment was an expense, or an
/// income.
pub const OPERATING_LEASE_VAT: ChangedRule = ChangedRule {
    code: "finance.operating_lease_vat",
    change: "оренда від платника ПДВ іде у витрати без ПДВ, а її ПДВ чекає податкової накладної на рахунку 644",
    given_in: &[GivenIn::Form("J0200126")],
};

/// The closing recognizes the income of a lessor beside the acts of the services, so the rent is an
/// income once ([`crate::queries::lessor_month`]). Formerly it recognized the whole rent whatever the
/// acts recognized: the months closed that way are not changed.
pub const LEASE_INCOME_ONCE: ChangedRule = ChangedRule {
    code: "finance.lease_income_once",
    change: "орендна плата, уже визнана актом, не стає доходом удруге під час закриття місяця",
    given_in: &[GivenIn::Result],
};

/// The closing accrues the interest of a contract taken over with the opening balances from the day
/// after them ([`crate::queries::opening_day`]). Formerly it also accrued the days up to the
/// balances that they did not hold, for a finance lease from its start: the contracts whose first
/// month is closed that way stay.
pub const INTEREST_AFTER_OPENING: ChangedRule = ChangedRule {
    code: "finance.interest_after_opening",
    change: "проценти за договором, узятим із вступних залишків, нараховуються з дня після цих залишків",
    given_in: &[GivenIn::Result],
};

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &LOAN_INTEREST_TAXED);
    changed(m, &CAPITAL_IN_DF4);
    changed(m, &LOAN_PRINCIPAL_IN_DF4);
    changed(m, &OPERATING_LEASE_VAT);
    changed(m, &LEASE_INCOME_ONCE);
    changed(m, &INTEREST_AFTER_OPENING);
}
