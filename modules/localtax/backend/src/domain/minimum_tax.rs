//! Which taxes of the year reduce the minimum tax liability, and by how much (пп. 141.9.2, 141.9.3,
//! п. 177.15, п. 297-1.2 – 297-1.5 ПКУ, пп. 1.14 п. 16-1 підрозд. 10 розд. XX ПКУ).

use module_sdk_ledger::TaxSystem;
use module_sdk_ledger::kernel::{Amount, Percent, Rounding};
use module_sdk_ledger::ports::PaidTax;

/// The payer by whose rule the taxes are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Payer {
    /// The tax system on the last day of the year.
    pub system: TaxSystem,
    /// A natural person entrepreneur.
    pub entrepreneur: bool,
    /// The payer moved between the general system and the single tax during the year.
    pub changed_system: bool,
}

/// How a paid tax reduces the liability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Treatment {
    InFull,
    /// In full when the share of agricultural production is at least the threshold, otherwise in
    /// proportion to the share.
    ByShare,
    /// The rule of the payer does not name the tax.
    NotCounted,
}

impl Payer {
    /// Whether the rule depends on the share of agricultural production: a legal entity on the
    /// general system (пп. 141.9.2, 141.9.3) and a payer of group 3 (п. 297-1.3, 297-1.4).
    pub fn needs_share(&self) -> bool {
        match self.system {
            TaxSystem::General => !self.entrepreneur,
            TaxSystem::SingleTax { group } => group == 3,
        }
    }

    /// The rule of the payer for a paid tax.
    pub fn treatment(&self, tax: PaidTax) -> Treatment {
        let general = self.system.is_general();
        let by_share = if self.needs_share() {
            Treatment::ByShare
        } else {
            Treatment::InFull
        };
        // A tax of the other system is counted only in the year of the change.
        let of_change = |rule: Treatment| {
            if self.changed_system {
                rule
            } else {
                Treatment::NotCounted
            }
        };
        match tax {
            PaidTax::ProfitTax if self.entrepreneur => Treatment::NotCounted,
            PaidTax::ProfitTax if general => by_share,
            PaidTax::ProfitTax => of_change(by_share),
            PaidTax::SingleTax if general => of_change(by_share),
            PaidTax::SingleTax => by_share,
            PaidTax::OwnIncomeTax if !self.entrepreneur => Treatment::NotCounted,
            PaidTax::OwnIncomeTax if general => Treatment::InFull,
            PaidTax::OwnIncomeTax => of_change(Treatment::InFull),
            // The levy of a payer of the single tax counts in full whatever the share (пп. 1.14).
            PaidTax::OwnMilitaryLevy if general && !self.entrepreneur => {
                of_change(Treatment::InFull)
            }
            PaidTax::OwnMilitaryLevy => Treatment::InFull,
            PaidTax::StaffIncomeTax | PaidTax::StaffMilitaryLevy | PaidTax::WaterRent => by_share,
            PaidTax::LandLeaseIncomeTax | PaidTax::LandLeaseMilitaryLevy | PaidTax::LandRent => {
                Treatment::InFull
            }
            // A payer of the single tax owes no land tax for the land used in the business (пп. 4
            // п. 297.1 ПКУ), so its law names the tax only for the year of the change.
            PaidTax::LandTax if general => Treatment::InFull,
            PaidTax::LandTax => of_change(Treatment::InFull),
        }
    }

    /// The part of `paid` that reduces the liability; `None` when it depends on a `share` that is
    /// not known. `threshold` is the share from which the taxes count in full (75 %). `in_full` of
    /// the tax counts whatever the share: the single tax paid in group 2 before the move to group 3
    /// (п. 297-1.4 ПКУ).
    pub fn counted(
        &self,
        tax: PaidTax,
        (paid, in_full): (Amount, Amount),
        share: Option<Percent>,
        threshold: Percent,
    ) -> Option<Amount> {
        match self.treatment(tax) {
            Treatment::InFull => Some(paid),
            Treatment::NotCounted => Some(Amount::ZERO),
            Treatment::ByShare => share.map(|share| {
                if share >= threshold {
                    paid
                } else {
                    in_full + (paid - in_full).percent(share, Rounding::Kopeck)
                }
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: i64) -> Amount {
        Amount::from_int(n)
    }

    fn payer(system: TaxSystem, entrepreneur: bool, changed_system: bool) -> Payer {
        Payer {
            system,
            entrepreneur,
            changed_system,
        }
    }

    fn counted(p: Payer, tax: PaidTax, share: Option<i64>) -> Option<Amount> {
        p.counted(
            tax,
            (a(1000), a(0)),
            share.map(Percent::from_int),
            Percent::from_int(75),
        )
    }

    /// Пп. 141.9.2: with a share of 75 % everything counts; пп. 141.9.3: with 60 % the profit tax,
    /// the taxes of the staff and the rent for water count as 600 of 1 000, the land tax, the
    /// leases and 20 % of the rent in full.
    #[test]
    fn a_legal_entity_on_the_general_system() {
        let p = payer(TaxSystem::General, false, false);
        assert_eq!(counted(p, PaidTax::ProfitTax, Some(75)), Some(a(1000)));
        for tax in [
            PaidTax::ProfitTax,
            PaidTax::StaffIncomeTax,
            PaidTax::StaffMilitaryLevy,
            PaidTax::WaterRent,
        ] {
            assert_eq!(counted(p, tax, Some(60)), Some(a(600)), "{tax:?}");
            assert_eq!(counted(p, tax, None), None, "{tax:?}");
        }
        for tax in [
            PaidTax::LandTax,
            PaidTax::LandRent,
            PaidTax::LandLeaseIncomeTax,
            PaidTax::LandLeaseMilitaryLevy,
        ] {
            assert_eq!(counted(p, tax, None), Some(a(1000)), "{tax:?}");
        }
        assert_eq!(counted(p, PaidTax::SingleTax, Some(60)), Some(a(0)));
        let moved = payer(TaxSystem::General, false, true);
        assert_eq!(counted(moved, PaidTax::SingleTax, Some(60)), Some(a(600)));
    }

    /// П. 297-1.4: group 3 with a share of 60 % counts 600 of 1 000 of the single tax; its military
    /// levy counts in full (пп. 1.14 п. 16-1); the land tax only in the year of a change of the
    /// system.
    #[test]
    fn the_single_tax_of_group_3() {
        let p = payer(TaxSystem::SingleTax { group: 3 }, true, false);
        assert_eq!(counted(p, PaidTax::SingleTax, Some(60)), Some(a(600)));
        assert_eq!(counted(p, PaidTax::OwnMilitaryLevy, None), Some(a(1000)));
        assert_eq!(counted(p, PaidTax::LandTax, Some(60)), Some(a(0)));
        assert_eq!(counted(p, PaidTax::OwnIncomeTax, Some(60)), Some(a(0)));
        let moved = payer(TaxSystem::SingleTax { group: 3 }, true, true);
        assert_eq!(counted(moved, PaidTax::LandTax, Some(60)), Some(a(1000)));
        assert_eq!(
            counted(moved, PaidTax::OwnIncomeTax, Some(60)),
            Some(a(1000))
        );
    }

    /// П. 297-1.4: 10 000 paid in group 2 before the move count in full, 5 000 of group 3 by the
    /// share of 60 %; with 80 % (п. 297-1.3) everything counts.
    #[test]
    fn the_single_tax_of_group_2_before_the_move_counts_in_full() {
        let p = payer(TaxSystem::SingleTax { group: 3 }, true, false);
        let counted = |share| {
            p.counted(
                PaidTax::SingleTax,
                (a(15_000), a(10_000)),
                Some(Percent::from_int(share)),
                Percent::from_int(75),
            )
        };
        assert_eq!(counted(60), Some(a(13_000)));
        assert_eq!(counted(80), Some(a(15_000)));
    }

    /// П. 297-1.2 and п. 177.15: group 2 and an entrepreneur on the general system need no share.
    #[test]
    fn payers_without_the_share() {
        let second = payer(TaxSystem::SingleTax { group: 2 }, true, false);
        assert!(!second.needs_share());
        assert_eq!(
            counted(second, PaidTax::StaffIncomeTax, None),
            Some(a(1000))
        );
        let general = payer(TaxSystem::General, true, false);
        assert!(!general.needs_share());
        assert_eq!(counted(general, PaidTax::OwnIncomeTax, None), Some(a(1000)));
        assert_eq!(counted(general, PaidTax::ProfitTax, None), Some(a(0)));
    }
}
