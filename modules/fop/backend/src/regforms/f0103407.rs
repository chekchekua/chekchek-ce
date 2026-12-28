//! The XML of the annual declaration of a FOP of groups 1–2, F0103407 with annex 1 F0134107, by the
//! official XSD (наказ Мінфіну від 19.06.2015 № 578 у ред. наказу від 31.01.2025 № 57; реєстр
//! електронних форм ДПС, ред. 01.10.2026: «1, 2 група — річна», the period is a year, the deadline
//! is 60 calendar days after the year, пп. 49.18.3 ПКУ, п. 296.2 ПКУ).
//!
//! It is the same form as the quarterly F0103309 (the XSD differ only in the period marks and the
//! flag 8.2): the rows come from the same computed declaration as the preview report, the
//! declaration document and its print form. Розд. II / III add the monthly advances of the single
//! tax by quarter (`R02G1…G4`, `R03G1…G4`).

use module_sdk_ledger::ports::MinimumTaxYear;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::PreStart;
use module_sdk_ledger::xml::forms::{
    Dec2, F0103407, F0103407Required, F0134107, F0134107Required, F0134207Code, Int,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{DocState, FillRequest, Filled, FormData, FormPackage, TaxPeriodKind};

use super::common::{
    ESV_CATEGORY, EsvAnnex, decl_period, ensure_single_tax, esv_annex, esv_annex_facts, filed_rows,
    fop_blank, fop_body, fop_filled, with_checks,
};
use super::minimum_tax;
use crate::documents::FOP_DECLARATION;
use crate::documents::fop_declaration::DeclForm;
use crate::domain::declaration::DeclRows;
use crate::queries::declaration::{self, Declaration};
use crate::queries::minimum_tax::of_declaration;
use crate::queries::opening;

pub const FORM: &str = "F0103407";
pub const ANNEX: &str = "F0134107";
/// Annex 2, the minimum tax liability of agricultural land.
pub const MINIMUM_TAX_ANNEX: &str = "F0134207";

/// The package of the form: annual periods only. The first year of the edition of наказ № 57 is
/// 2025 (the declaration for 2025 is filed in 2026).
pub fn package() -> FormPackage {
    let p = FormPackage::new(FORM).own_calendar()
        .title("Податкова декларація платника єдиного податку — фізичної особи — підприємця (групи 1, 2 — річна)")
        .norm("наказ Мінфіну від 19.06.2015 № 578 у ред. наказу від 31.01.2025 № 57; п. 296.2 ПКУ — річна, 60 днів після року (пп. 49.18.3 ПКУ)")
        .from_year_start(&[TaxPeriodKind::Year], PreStart::Include /* the income before the start of accounting comes from «Вступні дані єдиного податку» */)
        .valid_from(module_sdk_ledger::kernel::period!(2025, 12))
        .annex(ANNEX);
    let p = minimum_tax::blank(
        fop_blank(p, FORM, ANNEX),
        MINIMUM_TAX_ANNEX,
        minimum_tax::Payer::Entrepreneur,
    );
    with_checks(p)
}

/// The values of the form from a computed declaration — the same declaration that the preview
/// report, the declaration document and its print form show.
pub fn form_data(
    d: &Declaration,
    req: &FillRequest,
    filed: Option<&DeclRows>,
    annex: Option<&EsvAnnex>,
    liability: Option<&MinimumTaxYear>,
) -> Result<Filled> {
    let payable = d
        .rows
        .fop_rows()?
        .get(&crate::model::declaration_rows::fop::R14);
    let mut f = F0103407::new(F0103407Required {
        HNACTL: Int::from(d.employees),
        // Row 14 is «Підлягає обов'язковому заповненню» (примітка 7 of the form).
        R014G3: Dec2::from(payable),
    });
    // The annual form has only the mark of the year and no flag 8.2.
    f.HYP = fop_body!(f, d, req, filed);
    let liability = minimum_tax::attached(liability)
        .map(|l| minimum_tax::entrepreneur(l, F0134207Code::F0134207));
    f.HD2 = liability.is_some();
    let annex = match annex {
        Some(facts) => {
            let mut a = F0134107::new(F0134107Required {
                R081G1: Int::from(ESV_CATEGORY),
                // п. 8 «Період перебування … на спрощеній системі оподаткування» (blank-required.tsv)
                R08G1D: facts.from,
                R08G2D: facts.to,
            });
            esv_annex!(a, d, facts);
            Some(FormData::from(a))
        }
        None => None,
    };
    Ok(fop_filled(
        FormData::from(f),
        annex.into_iter().chain(liability),
        d,
    ))
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let p = decl_period(&req.period).map_err(|m| Error::field("period", m))?;
    let year = req.period.year_of();
    // The clarifying declaration takes all the data, the reporting one the data as of the period
    // end.
    let d =
        declaration::declaration_for(ctx, &req.org, year, p, req.state == DocState::Clarifying)?;
    if d.legal {
        return Err(Error::business(
            "Форма F0103407 — річна декларація фізичної особи — підприємця 1–2 груп. Юридична особа подає декларацію J0103509",
        ));
    }
    ensure_single_tax(ctx, &req.org, year, p)?;
    if d.form != DeclForm::F0103407 {
        return Err(Error::business(format!(
            "За {year} рік подається квартальна декларація F0103309: платник був у групі 3, змінював групу, перейшов на загальну систему чи припинив діяльність протягом року (п. 296.2, 296.3 ПКУ). Сформуйте F0103309 за рік"
        )));
    }
    let filed = filed_rows(ctx, FOP_DECLARATION, &req.org, year, p)?;
    let months: Vec<module_sdk_ledger::kernel::Period> = d.esv.iter().map(|e| e.period).collect();
    let annex = esv_annex_facts(ctx, &req.org, year, p, &months)?;
    let liability = of_declaration(ctx, &req.org, p, year)?;
    let mut filled = form_data(&d, req, filed.as_ref(), annex.as_ref(), liability.as_ref())?;
    for n in liability.into_iter().flat_map(|l| l.notices) {
        filled = filled.notice(n);
    }
    if let Some(n) = opening::missing_warning(ctx, &req.org, year)? {
        filled = filled.notice(n);
    }
    if let Some(gap) = opening::RateGap::of_year(ctx, &req.org, year)? {
        filled = filled.notice(gap.notice());
    }
    // Annex 1 with the months before the start of accounting taken by default.
    if !d.esv.is_empty()
        && let Some(n) = opening::esv_default_warning(ctx, &req.org, year)?
    {
        filled = filled.notice(n);
    }
    Ok(filled)
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        super::filed_by_single_tax_payers(package()).filed_for(super::files_annual),
        fill,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_matches_the_xsd() {
        let p = package();
        assert!(p.problems().is_empty(), "{:#?}", p.problems());
    }
}
