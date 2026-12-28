//! The module's model: the code and the section (the fields added to core catalogs in
//! `crate::extensions`), the documents of other modules it works with (by capability), the
//! accounting policy options, the legal norms, the VAT rate codes, the tax invoice reason types and
//! the module's own tables.

pub mod benefit_codes;
pub mod changed_rules;
pub mod codes;
pub mod norms;
pub mod policy;
pub mod rates;
pub mod reasons;
pub mod retail_price_goods;
pub(crate) mod schema;
pub mod settings;
pub mod sources;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::policy_checks::PolicyChecks;

/// Code of the module (the prefix of its methods and its section of the policy).
pub const MODULE: &str = "vat";

/// Registers the module's own tables, the policy options with their check, and the catalog
/// extensions.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.migrations(schema::MIGRATIONS);
    m.tables(schema::TABLES);
    m.dated_tables(schema::DATED);
    sources::register(m);
    policy::register_options(m);
    settings::register(m);
    // Checks the entered previous-year share (0–100 %, 2 decimals, with its year). A valid one that
    // changes the share of posted documents gives a warning (the program does not repost them).
    m.contribute_arc::<PolicyChecks>(std::sync::Arc::new(|ctx, req, issues| {
        // The errors of the section are refused by its reader: no warning from options that are not
        // saved.
        if policy::VatPolicy::from_policy(req.policy).is_err() {
            return Ok(());
        }
        if let Some(w) = crate::invoices::queries::compensating::share_change_warning(
            ctx,
            &req.org,
            req.valid_from,
            req.policy,
        )? {
            issues.notice(
                module_sdk_ledger::notice::Notice::new(
                    crate::rules::VatNotice::ShareChangePostedDocuments,
                    w,
                )
                .at(format!("policy.vat.{}", policy::SHARE_OPTION)),
            );
        }
        // Warns when an option that changes the figures of a return is dated into a filed month.
        if let Some(w) = crate::vat_return::documents::vat_correction::policy_change_warning(
            ctx,
            &req.org,
            req.valid_from,
            req.policy,
        )? {
            issues.notice(
                module_sdk_ledger::notice::Notice::new(
                    crate::rules::VatNotice::PolicyChangeInFiledMonths,
                    w,
                )
                .at("policy.vat"),
            );
        }
        Ok(())
    }));
    crate::extensions::register(m);
}
