//! The budget accounts of the ПДФО withheld by a tax agent. A Treasury account is opened for a code
//! of the budget revenue classification, and the ПДФО of a tax agent has several codes, by the kind
//! of the income (наказ Мінфіну від 14.01.2011 № 11; the names of the codes as the tax service lists
//! them in ЗІР, категорія 103.07, № 34451; the order itself has not been read (unverified)). So
//! «Податки та збори» has a card for each code, with its own payee, and a payment names the card of
//! the income it is paid for.
//!
//! The debt to the budget is one: Інструкція № 291, рах. 64, keeps the analytics «за видами
//! податків», and the ПДФО is one tax. Every accrual credits [`Tax::PDFO`], and a payment by any of
//! the cards debits it ([`paid_settlement`]).

use crate::catalog::CatalogItem;
use crate::error::Result;
use crate::kinds::Tax;
use crate::posting::BoundedReads;
use crate::typed::TypedRow;

use super::tax_settlement::{TaxSettlement, require_tax_settlement, settlement_of};
use super::{Predefined, TaxData};

/// The kind of income by which the ПДФО of a tax agent is paid to its own budget account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IncomeTaxBudget {
    /// 11010100: the wages, also the sick pay of an employee (ЗІР № 44619).
    Wages,
    /// 11010400: the income other than wages, e.g. a fee under a civil law contract (ЗІР № 31923),
    /// dividends, rent, and the sick pay paid by a Дія Сіті resident (ЗІР № 43685).
    Other,
    /// 11010800: the income in the form of interest.
    Interest,
    /// 11011200: the income of the specialists of a Дія Сіті resident (ЗІР № 43736).
    DiiaCity,
}

impl IncomeTaxBudget {
    pub const ALL: [Self; 4] = [Self::Wages, Self::Other, Self::Interest, Self::DiiaCity];

    /// The card of the «Податки та збори» catalog.
    pub const fn tax(self) -> Predefined<Tax> {
        match self {
            Self::Wages => Tax::PDFO,
            Self::Other => Tax::PDFO_OTHER,
            Self::Interest => Tax::PDFO_INTEREST,
            Self::DiiaCity => Tax::PDFO_DIIA,
        }
    }

    /// The code of the budget revenue classification.
    pub const fn budget_code(self) -> &'static str {
        match self {
            Self::Wages => "11010100",
            Self::Other => "11010400",
            Self::Interest => "11010800",
            Self::DiiaCity => "11011200",
        }
    }

    /// The name of the seeded card.
    pub(crate) const fn card_name(self) -> &'static str {
        match self {
            Self::Wages => "ПДФО",
            Self::Other => "ПДФО з інших доходів",
            Self::Interest => "ПДФО з процентів",
            Self::DiiaCity => "ПДФО спеціалістів Дія Сіті",
        }
    }

    /// The budget of the tax card with `code`; `None` for a tax other than the ПДФО of an agent.
    pub fn of_tax(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.tax().code() == code)
    }

    /// The budget a payment by the card goes to: the one of its «Код бюджетної класифікації» (an
    /// enterprise whose only card was «ПДФО» may have put the code of its income there), otherwise
    /// the one of the card as seeded. `None` for a tax other than the ПДФО of an agent.
    pub fn of_card(item: &CatalogItem) -> Result<Option<Self>> {
        let Some(seeded) = Self::of_tax(&item.code) else {
            return Ok(None);
        };
        let entered: Option<String> = item.data.read(TaxData::F.budget_code)?;
        let named = entered.and_then(|code| {
            let code = code.trim();
            Self::ALL.into_iter().find(|b| b.budget_code() == code)
        });
        Ok(named.or(Some(seeded)))
    }
}

/// The settlement that a payment by the card `item` closes: the ПДФО for a card of
/// [`IncomeTaxBudget`], otherwise the tax of the card itself.
pub fn paid_settlement(ctx: &dyn BoundedReads, item: &CatalogItem) -> Result<TaxSettlement> {
    match IncomeTaxBudget::of_tax(&item.code) {
        Some(_) => require_tax_settlement(ctx, Tax::PDFO.code()),
        None => settlement_of(item),
    }
}

/// Whether the entries never name the card with `code`: it only holds the payee, and the debt is
/// kept by [`Tax::PDFO`].
pub fn holds_payee_only(code: &str) -> bool {
    IncomeTaxBudget::of_tax(code).is_some_and(|b| b != IncomeTaxBudget::Wages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_budget_has_its_card_and_its_code() {
        for b in IncomeTaxBudget::ALL {
            assert_eq!(IncomeTaxBudget::of_tax(b.tax().code()), Some(b));
        }
        assert_eq!(IncomeTaxBudget::of_tax("military_levy"), None);
        assert!(!holds_payee_only("pdfo"));
        assert!(holds_payee_only("pdfo_other"));
        assert!(!holds_payee_only("vat"));
    }

    #[test]
    fn the_code_entered_in_the_card_names_its_budget() {
        let card = |code: &str, budget: &str| {
            let mut item = CatalogItem {
                code: code.into(),
                ..CatalogItem::new("tax", "ПДФО")
            };
            item.data.write(TaxData::F.budget_code, budget.to_string());
            IncomeTaxBudget::of_card(&item).unwrap()
        };
        assert_eq!(card("pdfo", "11010100"), Some(IncomeTaxBudget::Wages));
        assert_eq!(card("pdfo", "11011200"), Some(IncomeTaxBudget::DiiaCity));
        assert_eq!(card("pdfo_other", ""), Some(IncomeTaxBudget::Other));
        assert_eq!(card("vat", "11010100"), None);
    }
}
