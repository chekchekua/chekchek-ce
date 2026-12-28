//! Which of the paid taxes is an expense of an entrepreneur on the general system (пп. 177.4.3
//! ПКУ): «суми податків, зборів, пов'язаних з проведенням господарської діяльності такої фізичної
//! особи - підприємця (крім податку на додану вартість для фізичної особи - підприємця,
//! зареєстрованого як платник податку на додану вартість, та акцизного податку, податку на доходи
//! фізичних осіб з доходу від господарської діяльності, податку на нерухоме майно, відмінне від
//! земельної ділянки, з об'єктів житлової нерухомості)».
//!
//! ПДФО and the military levy withheld from the employees are a part of their pay (пп. 177.4.2),
//! so the exception for ПДФО is not about them. The entrepreneur's own taxes are in [`FopTax`]:
//! ЄСВ за себе is an expense by its own rule (`queries::general::esv_expense`).
//!
//! The items of the catalog «Податки та збори» belong to several modules and to the accountant, so
//! a tax is known by the code of the budget classification on its card (Класифікація доходів
//! бюджету, наказ Мінфіну від 14.01.2011 № 11), and ПДВ by its predefined item as well.

use module_sdk_ledger::kinds::Tax;

use crate::model::taxes::FopTax;

/// ПДВ: 14060000 on the goods and services of Ukraine, 14070000 on the imported goods.
const VAT: [&str; 2] = ["1406", "1407"];

/// The excise: 14020000 on the goods made in Ukraine, 14030000 on the imported ones, 14040000 on
/// the retail sales.
const EXCISE: [&str; 3] = ["1402", "1403", "1404"];

/// The real estate tax on housing: of the legal entities and of the individuals.
const HOUSING: [&str; 2] = ["18010100", "18010200"];

/// ПДФО that an individual pays by the annual return.
const OWN_INCOME_TAX: [&str; 1] = ["11010500"];

/// A tax of the catalog.
#[derive(Debug, Clone, Copy)]
pub struct PaidTax<'a> {
    pub code: &'a str,
    /// The code of the budget classification; blank if the card has none.
    pub budget_code: &'a str,
}

impl PaidTax<'_> {
    fn is_of(&self, groups: &[&str]) -> bool {
        groups.iter().any(|g| self.budget_code.starts_with(g))
    }

    /// What the exceptions of the norm say of the tax.
    pub fn standing(&self) -> Standing {
        if self.code == Tax::VAT.code() || self.is_of(&VAT) {
            Standing::Vat
        } else if FopTax::of_code(self.code).is_some()
            || self.is_of(&EXCISE)
            || self.is_of(&HOUSING)
            || self.is_of(&OWN_INCOME_TAX)
        {
            Standing::Never
        } else {
            Standing::Expense
        }
    }
}

/// A paid tax by the exceptions of пп. 177.4.3 ПКУ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Expense,
    Never,
    /// An expense only if it is not the ПДВ of a registered payer ([`VatOf`]).
    Vat,
}

/// Whose ПДВ a payment is, by the period it is paid for and not by the day of the payment: the last
/// return of a payer whose registration is annulled is always paid after the annulment (п. 184.6
/// ПКУ), and that ПДВ was never in the income (п. 177.3 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VatOf {
    /// Of a registered payer: no expense.
    Payer,
    /// Of one who is not registered (the services of a nonresident, п. 208.2 ПКУ): an expense.
    NonPayer,
    /// The payment does not name its period, and the registration changed: no expense until the
    /// accountant names the period.
    Unclear,
}

impl VatOf {
    /// `named`: whether the entrepreneur was a payer in the period that the payment names; `None`:
    /// it names none.
    pub fn of(named: Option<bool>, registered: Registered) -> Self {
        match (named, registered) {
            (Some(true), _) | (None, Registered::Lately) => VatOf::Payer,
            (Some(false), _) | (None, Registered::Never) => VatOf::NonPayer,
            (None, Registered::Once) => VatOf::Unclear,
        }
    }
}

/// The registration as a payer of ПДВ through the day of the payment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registered {
    /// On every day since the start of the month before.
    Lately,
    /// On some day, but not on every one of those.
    Once,
    Never,
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn standing(code: &str, budget_code: &str) -> Standing {
        PaidTax { code, budget_code }.standing()
    }

    /// пп. 177.4.3 ПКУ: the exceptions, and the taxes next to them.
    #[test]
    fn the_exceptions_of_the_norm_are_no_expense() {
        for (code, budget_code) in [("vat", "14060100"), ("vat", ""), ("vat_import", "14070100")] {
            assert_eq!(standing(code, budget_code), Standing::Vat, "{code}");
        }
        for (code, budget_code) in [
            ("retail_excise", "14040200"),
            ("fuel_excise", "14021900"),
            ("housing", "18010200"),
            ("housing_legal", "18010100"),
            ("own_pdfo", "11010500"),
            ("pdfo_fop", ""),
        ] {
            assert_eq!(standing(code, budget_code), Standing::Never, "{code}");
        }
        for (code, budget_code) in [
            ("pdfo", "11010100"),
            ("military_levy", "11011000"),
            ("esv", "71040000"),
            ("offices", "18010300"),
            ("eco_tax", "19010100"),
            ("customs", "15010100"),
        ] {
            assert_eq!(standing(code, budget_code), Standing::Expense, "{code}");
        }
    }

    #[test]
    fn the_period_of_the_vat_decides_and_not_the_day_of_the_payment() {
        assert_eq!(VatOf::of(Some(true), Registered::Once), VatOf::Payer);
        assert_eq!(VatOf::of(Some(false), Registered::Lately), VatOf::NonPayer);
        assert_eq!(VatOf::of(None, Registered::Never), VatOf::NonPayer);
        assert_eq!(VatOf::of(None, Registered::Lately), VatOf::Payer);
        assert_eq!(VatOf::of(None, Registered::Once), VatOf::Unclear);
    }
}
