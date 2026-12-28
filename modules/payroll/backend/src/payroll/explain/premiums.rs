//! The explanation of the premiums of a voluntary medical insurance paid for an employee or a gig
//! specialist: the sum paid and the part of it that is not taxed
//! ([`crate::payroll::documents::staff_insurance::premium`]).

use module_sdk_ledger::Basis;
use module_sdk_ledger::explain::{CalcRule, CalcRules, Tone};
use module_sdk_ledger::kernel::trace::Unit;
use module_sdk_ledger::prelude::*;

use crate::payroll::calc::ACCRUAL_DOC;
use crate::payroll::documents::gph_act::{GPH_ACT, GphActHeader};
use crate::payroll::documents::staff_insurance::premium::{
    FEE_OF_ACT, FEE_OF_OTHER_ACTS, INCOME_PARTS,
};
use crate::payroll::domain::rules::taxes::reasons as r;
use crate::payroll::model::catalogs::accrual_kind::standard::STANDARD_KINDS;
use crate::payroll::model::norms::INSURANCE_EXEMPT_SHARE;

/// The premium of a person and its tax-free part.
pub const INSURANCE_PREMIUM: &str = "payroll.insurance_premium";

/// Codes of the rules of this area.
pub const CODES: &[&str] = &[INSURANCE_PREMIUM];

const SINCE: &str = "0.24.4";

/// ПКУ, redaction 13.12.2026.
fn pku(article: &str) -> Basis {
    Basis::verified("ПКУ", article, 2026, 12, 13)
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<CalcRules>(insurance_premium());
}

/// The names of the parts of the income: the fees of a gig specialist and the standard kinds.
fn income_part_names() -> Vec<(&'static str, &'static str)> {
    let fees = [
        (FEE_OF_ACT, "Винагорода за цим актом"),
        (FEE_OF_OTHER_ACTS, "Винагорода за іншими актами місяця"),
    ];
    let kinds = STANDARD_KINDS.iter().map(|kind| (kind.code, kind.name));
    fees.into_iter().chain(kinds).collect()
}

fn insurance_premium() -> CalcRule {
    CalcRule::new(
        INSURANCE_PREMIUM,
        "Страховий платіж за працівника чи гіг-спеціаліста і його неоподатковувана частина",
    )
    .norm(pku("пп. 164.2.16 «в», «г»"))
    .norm(pku("пп. 164.1.2"))
    .norm(pku("пп. 14.1.48"))
    .operand(
        "premium",
        "Страховий платіж за особу («Страхування працівників»)",
        Unit::Money,
    )
    .operand(
        "income",
        "Зарплата (винагорода гіг-спеціаліста), нарахована за місяць сплати",
        Unit::Money,
    )
    .operand(
        "exemptShare",
        "Неоподатковувана частка зарплати (винагороди)",
        Unit::Rate,
    )
    .operand(
        "usedBefore",
        "Інші страхові платежі за особу того самого місяця",
        Unit::Money,
    )
    .operand(
        "exemptPart",
        "Неоподатковувана частина платежу",
        Unit::Money,
    )
    .operand("zero", "Нуль", Unit::Money)
    .reason(
        r::INSURANCE_LIMIT,
        Tone::Limit,
        "платіж {premium} перевищує частку {exemptShare} від нарахованої за місяць суми {income}: перевищення оподатковується",
    )
    .table(
        INCOME_PARTS,
        "Що взято в зарплату (винагороду) для межі",
        &[("part", "Нарахування"), ("amount", "Сума")],
    )
    .table_values(INCOME_PARTS, &income_part_names())
    .reads_norm(INSURANCE_EXEMPT_SHARE.code())
    .subject(ACCRUAL_DOC, "field:accruals/*/amount")
    .subject(ACCRUAL_DOC, "field:accruals/*/exempt")
    .subject(GPH_ACT, "field:accruals/*/amount")
    .subject(
        GPH_ACT,
        &format!("field:{}", GphActHeader::F.insurance_premium.name()),
    )
    .subject(
        GPH_ACT,
        &format!("field:{}", GphActHeader::F.insurance_exempt.name()),
    )
    .help("payroll", "doc-payroll.staff_insurance")
    .since(SINCE)
}
