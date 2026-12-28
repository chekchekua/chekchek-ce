//! The pure rule of dividends: the years that the exemption of пп. 170.5.5 ПКУ looks at
//! ([`exemption_years`]). Which payments settle which accrued dividends is [`super::payouts`]: a
//! participant is paid what is left after the ПДФО and the military levy withheld at the accrual
//! (пп. 170.5.4 ПКУ). For a resident of Дія Сіті on the special conditions, the tax on withdrawn
//! capital is due on the date of the payment, from the dividends paid before the taxes
//! (пп. 135.2.1.1, 137.10.4.1, 170.5.4 ПКУ).

/// The accepted reading (ІПК ГУ ДПС у м. Києві від 12.03.2026 № 1425 за переказом, (unverified)):
/// the «два календарні роки поспіль» of пп. 170.5.5 ПКУ are full calendar years in the status of a
/// payer on the special conditions, so the years before the transition are not counted. `false`
/// means any two calendar years without payments of dividends before the year of the accrual.
pub const FULL_YEARS_IN_SPECIAL_STATUS: bool = true;

/// The two calendar years before the year of the accrual that пп. 170.5.5 ПКУ looks at («не
/// здійснювалася виплата дивідендів … протягом двох календарних років поспіль»):
/// `(year − 2, year − 1)`.
pub fn exemption_years(accrual_year: i32) -> (i32, i32) {
    (accrual_year - 2, accrual_year - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_years_of_170_5_5() {
        assert_eq!(exemption_years(2027), (2025, 2026));
    }
}
