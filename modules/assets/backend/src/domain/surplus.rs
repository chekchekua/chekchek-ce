//! The income of an asset found by an inventory count. It is received against deferred income
//! (Положення № 879, наказ Мінфіну від 02.09.2014, розд. IV п. 4), and the income follows the
//! depreciation: «дохід … визначається у сумі, пропорційній сумі амортизації відповідних активів
//! одночасно з її нарахуванням» (Інструкція № 291, субрахунок 745; НП(С)БО 15 п. 21, applied to a
//! surplus by analogy: no norm sets a schedule for it).

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;

/// What is known of a surplus at the end of a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surplus {
    /// The fair value it was received at.
    pub value: Amount,
    /// The initial cost it was put into use at: the fair value and the costs of bringing it to use.
    pub cost: Amount,
    /// The depreciation accrued since.
    pub accrued: Amount,
    pub disposed: bool,
}

impl Surplus {
    /// The income recognised by the end of the month: the part of the depreciation that falls on
    /// the fair value; the whole fair value once the asset is disposed of.
    pub fn income(&self) -> Amount {
        if self.disposed {
            return self.value;
        }
        let part = (self.accrued.exact() * self.value.exact()).checked_div(self.cost.exact());
        match part {
            Some(part) => part
                .round(Rounding::Kopeck)
                .min_of(self.value)
                .max_of(Amount::ZERO),
            // Not put into use yet: no cost and no depreciation.
            None => Amount::ZERO,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(units: i64) -> Amount {
        Amount::from_int(units)
    }

    #[test]
    fn the_income_follows_the_depreciation() {
        let mut s = Surplus {
            value: a(60_000),
            cost: a(60_000),
            accrued: Amount::ZERO,
            disposed: false,
        };
        assert_eq!(s.income(), Amount::ZERO);
        // 12 × 60 000 / 60
        s.accrued = a(12_000);
        assert_eq!(s.income(), a(12_000));
        // an improvement adds depreciation: the income stops at the fair value
        s.accrued = a(70_000);
        assert_eq!(s.income(), a(60_000));
        // 6 000 of delivery: 11 000 × 60 000 / 66 000
        s.cost = a(66_000);
        s.accrued = a(11_000);
        assert_eq!(s.income(), a(10_000));
        s.disposed = true;
        assert_eq!(s.income(), a(60_000));
    }

    #[test]
    fn an_asset_not_in_use_brings_no_income() {
        let s = Surplus {
            value: a(60_000),
            cost: Amount::ZERO,
            accrued: Amount::ZERO,
            disposed: false,
        };
        assert_eq!(s.income(), Amount::ZERO);
    }
}
