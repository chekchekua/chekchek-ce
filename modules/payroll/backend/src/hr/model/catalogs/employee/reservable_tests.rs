use super::*;

/// The condition of «Бронювання працівника» lists exactly the reservable kinds.
#[test]
fn the_reservable_codes_are_the_reservable_kinds() {
    let all = [
        EmploymentType::Main,
        EmploymentType::InternalCombo,
        EmploymentType::ExternalCombo,
        EmploymentType::Gph,
        EmploymentType::Gig,
    ];
    assert_eq!(all.len(), EMPLOYMENT_TYPES.len());
    let codes: Vec<&str> = all
        .iter()
        .filter(|t| t.reservable())
        .map(|t| t.code())
        .collect();
    assert_eq!(codes, RESERVABLE_EMPLOYMENT);
}
