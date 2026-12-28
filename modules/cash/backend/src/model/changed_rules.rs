//! The rules of the money documents that a release changed and that a database of an earlier release
//! takes up from the first period not closed and not declared ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::TaxSystem;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kernel::dates::{next_day, prev_day};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{
    ChangedRule, GivenIn, acts_on, changed, changed_after, given_through,
};

/// The rent received from a tenant contains VAT at the rate of its contract, whatever the status of
/// the tenant, so it is in the income of a single tax payer without that VAT. Formerly the rent from
/// a tenant that is no VAT payer was in the income whole.
const RENT_WITHOUT_VAT: ChangedRule = ChangedRule {
    code: "cash.rent_without_vat",
    change: "орендна плата, яку платник ПДВ одержує від орендаря – неплатника ПДВ, іде в дохід єдиного податку без ПДВ",
    given_in: &[GivenIn::Form("F0103309"), GivenIn::Form("J0103509")],
};

/// [`RENT_WITHOUT_VAT`] in the income of an entrepreneur on the general system. It is a rule of its
/// own: its income is declared by the year and leaves a trace in other reports.
const RENT_WITHOUT_VAT_GENERAL: ChangedRule = ChangedRule {
    code: "cash.rent_without_vat_general",
    change: "орендна плата, яку платник ПДВ одержує від орендаря – неплатника ПДВ, іде в книгу доходів підприємця на загальній системі без ПДВ",
    given_in: &[GivenIn::Form("F0500111")],
};

/// A row of an advance report that pays a supplier settles its whole amount and gives no VAT.
/// Formerly the VAT entered in the row was recorded once more, and the debt was settled without it.
pub const SUPPLIER_PAYMENT_WITHOUT_VAT: ChangedRule = ChangedRule {
    code: "cash.supplier_payment_without_vat",
    change: "оплата постачальнику в авансовому звіті гасить борг повною сумою рядка й не дає другого ПДВ",
    given_in: &[GivenIn::VatReturn],
};

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &RENT_WITHOUT_VAT);
    changed_after(m, &RENT_WITHOUT_VAT_GENERAL, last_year_given);
    changed(m, &SUPPLIER_PAYMENT_WITHOUT_VAT);
}

/// Whether the rent `org` receives on `date` is without the VAT at the rate of its contract: by the
/// rule of the tax system on that day.
pub(crate) fn rent_is_without_vat(ctx: &dyn BoundedReads, org: &Id, date: Date) -> Result<bool> {
    let rule = match ctx.tax_profile(org, date)?.tax_system {
        TaxSystem::SingleTax { .. } => &RENT_WITHOUT_VAT,
        TaxSystem::General => &RENT_WITHOUT_VAT_GENERAL,
    };
    acts_on(ctx, org, rule, date)
}

/// The end of the last year that the entrepreneur is done with. The program makes no annual return
/// of the general system, so its trace is the unified report given for the last quarter of the year.
fn last_year_given(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    let given = given_through(ctx, org, RENT_WITHOUT_VAT_GENERAL.given_in)?;
    Ok(given.map(|day| prev_day(Year::of(next_day(day)).first_day())))
}
