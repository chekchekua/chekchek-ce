//! The rules of trade that a release changed and that a database of an earlier release takes up from
//! the first month neither closed nor filed ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed};

/// A legal entity that is not a VAT payer charges VAT on the services of a nonresident (ПКУ п.
/// 208.2). Formerly the receipt charged none and said nothing.
pub const RECIPIENT_VAT_OF_NON_PAYER: ChangedRule = ChangedRule {
    code: "trade.recipient_vat_of_non_payer",
    change: "на послуги нерезидента юридична особа — неплатник ПДВ нараховує ПДВ отримувача (п. 208.2 ПКУ)",
    given_in: &[GivenIn::Result],
};

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &RECIPIENT_VAT_OF_NON_PAYER);
}
