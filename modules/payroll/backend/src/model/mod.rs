//! The parts of the model shared by the areas: the module code, the party roles ([`roles`]), the section `payroll` of the
//! accounting policy and who files the regulated forms of both areas.

pub mod changed_rules;
pub mod policy;
pub mod roles;
pub mod settings;

use module_sdk_ledger::xml::FormPackage;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::{ModuleBuilder, Visibility};

/// The code of the module (`payroll`, «Зарплата і кадри»).
pub const MODULE: &str = "payroll";

/// Registers the check of the policy section `payroll` and the catalogue of the notices.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // Registers the module's catalogue of notices.
    m.notices::<crate::payroll::rules::notices::PayrollNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollClosingNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollDocNotice>();
    m.notices::<crate::hr::rules::notices::HrClosingNotice>();
    m.notices::<crate::hr::rules::notices::HrDocNotice>();
    m.notices::<crate::hr::rules::notices::HrCardNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollCardNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollFormNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollStatNotice>();
    m.notices::<crate::payroll::rules::notices::PayrollReportNotice>();
    m.notices::<crate::hr::rules::notices::HrReportNotice>();
    policy::register(m);
    settings::register(m);
}

/// Who files a payroll or HR form: an employer (ПКУ пп. 168.1.1, Закон № 2464-VI ст. 4) of the kind
/// its code implies. A legal entity files the J-forms monthly and the forms of Держстат (S…); a
/// ФОП-роботодавець files the individual's form F0500111 quarterly, with the months (пп. «б»
/// п. 176.2 ПКУ; наказ № 4 у ред. наказу № 243). This is declared for `regforms`
/// ([`module_sdk_ledger::xml::audience`]).
pub fn filed_by_employers(package: FormPackage) -> FormPackage {
    let kind = PayerKind::of_code(&package.code);
    package.for_payer(kind).filed_when(
        Visibility::flag(module_sdk_ledger::ProfileFlag::HasEmployees),
        "Організація не має найманих працівників (профіль організації)",
    )
}

/// The organizations the module applies to: those with employees. A ФОП of the 1st group has none
/// (пп. 1 п. 291.4 ПКУ), so «Є наймані працівники» switches nothing on for it.
pub fn applies() -> Visibility {
    Visibility::all([
        Visibility::flag(module_sdk_ledger::ProfileFlag::HasEmployees),
        Visibility::flag(module_sdk_ledger::ProfileFlag::SingleTax1).not(),
    ])
}

/// The reason of [`applies`] shown to the accountant.
pub const APPLIES_REASON: &str = "наймані працівники";
