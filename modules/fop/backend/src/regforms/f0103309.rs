//! The XML of a FOP's declaration, F0103309 with annex 1 F0133109, by the official XSD (наказ
//! Мінфіну від 19.06.2015 № 578 у ред. наказу від 31.01.2025 № 57). The annual declaration of
//! groups 1–2 is [`super::f0103407`], and the declaration of a legal entity is [`super::j0103509`].

use module_sdk_ledger::calendar::FilingPeriod;
use module_sdk_ledger::ports::MinimumTaxYear;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::PreStart;
use module_sdk_ledger::xml::forms::{
    Dec2, F0103309, F0103309Required, F0133109, F0133109Required, F0134207Code, Int,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{
    DocState, FillRequest, Filled, FormData, FormPackage, TaxPeriodKind, Term,
};

use super::common::{
    EsvAnnex, decl_period, ensure_single_tax, esv_annex, esv_annex_facts, filed_rows, fop_blank,
    fop_body, fop_filled, with_checks,
};
use super::minimum_tax;
use crate::documents::FOP_DECLARATION;
use crate::documents::fop_declaration::DeclForm;
use crate::domain::decl_period::DeclPeriod;
use crate::domain::declaration::DeclRows;
use crate::queries::declaration::{self, Declaration};
use crate::queries::minimum_tax::of_declaration;

pub use super::common::ESV_CATEGORY;

pub const FORM: &str = "F0103309";
pub const ANNEX: &str = "F0133109";
/// Annex 2, the minimum tax liability of agricultural land.
pub const MINIMUM_TAX_ANNEX: &str = "F0133209";

/// The package of the form.
pub fn package() -> FormPackage {
    let p = FormPackage::new(FORM).own_calendar()
        .title("Податкова декларація платника єдиного податку — фізичної особи — підприємця (квартальна)")
        .norm("наказ Мінфіну від 19.06.2015 № 578 у ред. наказу від 31.01.2025 № 57")
        .from_year_start(&[
            TaxPeriodKind::Quarter,
            TaxPeriodKind::HalfYear,
            TaxPeriodKind::NineMonths,
            TaxPeriodKind::Year,
        ], PreStart::Include /* the income before the start of accounting comes from «Вступні дані єдиного податку» */)
        .valid_from(module_sdk_ledger::kernel::period!(2025, 3))
        // Under п. 296.3 ПКУ group 3 payers file within the deadlines of a quarterly period, for
        // the year too (пп. 49.18.2 ПКУ, the core norm `tax_filing_days_quarter`), not those of an
        // annual one.
        .deadline(
            &[
                TaxPeriodKind::Quarter,
                TaxPeriodKind::HalfYear,
                TaxPeriodKind::NineMonths,
                TaxPeriodKind::Year,
            ],
            Term::FilingDays(FilingPeriod::Quarter),
            "",
        )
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
    let mut f = F0103309::new(F0103309Required {
        HNACTL: Int::from(d.employees),
        // Row 14 is «Підлягає обов'язковому заповненню» (примітка 7 of the form).
        R014G3: Dec2::from(payable),
    });

    let clarifying = fop_body!(f, d, req, filed);
    // Flag 8.2 is only in the quarterly form (F0103407 has none).
    f.M082 = !d.termination && d.to_general;
    if clarifying {
        match d.period {
            DeclPeriod::Q1 => f.H1KVP = true,
            DeclPeriod::H1 => f.HHYP = true,
            DeclPeriod::M9 => f.H3KVP = true,
            DeclPeriod::Year => f.HYP = true,
        }
    }

    let liability = minimum_tax::attached(liability)
        .map(|l| minimum_tax::entrepreneur(l, F0134207Code::F0133209));
    f.HD2 = liability.is_some();
    let annex = match annex {
        Some(facts) => {
            let mut a = F0133109::new(F0133109Required {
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
            "Форма F0103309 — декларація фізичної особи — підприємця. Юридична особа подає декларацію J0103509",
        ));
    }
    ensure_single_tax(ctx, &req.org, year, p)?;
    if d.form == DeclForm::F0103407 {
        return Err(Error::business(format!(
            "За {year} рік ФОП груп 1–2 без зміни групи подає річну декларацію F0103407 (п. 296.2 ПКУ): сформуйте її"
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
    if let Some(n) = crate::queries::opening::missing_warning(ctx, &req.org, year)? {
        filled = filled.notice(n);
    }
    // Annex 1 with the months before the start of accounting taken by default.
    if !d.esv.is_empty()
        && let Some(n) = crate::queries::opening::esv_default_warning(ctx, &req.org, year)?
    {
        filled = filled.notice(n);
    }
    Ok(filled)
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        super::filed_by_single_tax_payers(package()).filed_for(super::files_quarterly),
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
