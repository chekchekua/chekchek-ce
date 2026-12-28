//! The accelerated tax depreciation of п. 43-1 підрозд. 4 розд. XX ПКУ: the straight line over the
//! term the law gives the group (24 or 60 months), «незалежно від строків амортизації, визначених у
//! бухгалтерському обліку», until the asset leaves the conditions of the right. The month of the
//! breach is the last one depreciated by it; after it the tax depreciation goes by п. 138.3.

use module_sdk_ledger::prelude::*;

use crate::domain::method::Method;
use crate::domain::term::Months;
use crate::model::AssetCard;

/// The accelerated depreciation of an asset put into use with the mark of п. 43-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Acceleration {
    /// The term of the law for the group of the asset.
    pub term: Months,
    /// The month in which the card breaches the conditions while the asset stays on the books.
    pub broken_in: Option<Period>,
}

impl Acceleration {
    /// Whether the tax depreciation of `period` goes by п. 43-1.
    pub fn applies(&self, period: Period) -> bool {
        self.broken_in.is_none_or(|broken| period <= broken)
    }

    /// The card with the tax estimates of п. 43-1 in place of those of п. 138.3.
    pub fn of(&self, card: AssetCard) -> AssetCard {
        AssetCard {
            tax_method: Method::StraightLine,
            tax_life: self.term,
            ..card
        }
    }
}

/// What the breach of the conditions before the end of the term returns to the result of its
/// period: the depreciation by п. 43-1 since the commissioning (line 4.1.17.1 of the appendix РІ)
/// and the depreciation of the same months by п. 138.3 (line 4.2.16.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Breach {
    pub accelerated: Amount,
    pub regular: Amount,
}

impl Breach {
    /// The change of the accumulated tax depreciation: afterwards it is that of п. 138.3.
    pub fn change(&self) -> Amount {
        self.regular - self.accelerated
    }

    pub fn is_nothing(&self) -> bool {
        self.accelerated.is_zero() && self.regular.is_zero()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_month_of_the_breach_is_the_last_accelerated_one() {
        let march = Period::new(2027, 3).unwrap();
        let a = Acceleration {
            term: Months::new(24),
            broken_in: Some(march),
        };
        assert!(a.applies(march));
        assert!(!a.applies(march.next()));
        let b = Breach {
            accelerated: Amount::from_int(70_000),
            regular: Amount::from_int(28_000),
        };
        assert_eq!(b.change(), Amount::from_int(-42_000));
    }
}
