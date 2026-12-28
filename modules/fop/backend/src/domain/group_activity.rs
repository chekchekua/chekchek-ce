//! What a payer of groups 1–2 may do, by the codes of КВЕД. Group 1: only retail from market stalls
//! and the household services of п. 291.7 ПКУ (пп. 1 п. 291.4 ПКУ). Some activities belong to group 3
//! only (пп. 2 п. 291.4 ПКУ, its last paragraph). The Code names the activities in words, not by
//! codes, so the classes of КВЕД below are the program's reading of the lists: a match is a warning.

/// The codes of КВЕД-2010 (ДК 009:2010), by their beginnings, that can hold the activities of
/// group 1: retail, then the services in the order of the classifier.
const ALLOWED: &[&str] = &[
    "01.6", "02.4", "13.", "14.", "15.", "16.2", "25.", "31.", "32.1", "33.19", "45.2", "45.4",
    "47.", "74.2", "77.2", "81.2", "95.", "96.", "97.",
];

/// Retail by mail and on the internet, not from a market stall.
const REMOTE_RETAIL: &str = "47.91";

/// The codes of КВЕД-2010, by their beginnings, that can hold the activities of group 3 only, and
/// what they are.
const GROUP_3_ONLY: &[(&str, &str)] = &[
    (
        "68.31",
        "посередництво в купівлі, продажу, оренді чи оцінюванні нерухомості",
    ),
    ("61.", "надання доступу до Інтернету"),
    ("32.12", JEWELLERY),
    ("46.48", JEWELLERY),
    ("47.77", JEWELLERY),
];

const JEWELLERY: &str =
    "виробництво чи продаж ювелірних і побутових виробів з дорогоцінних металів і каміння";

/// Whether the activity with the КВЕД `code` can be one of group 1.
pub fn possible_in_group_1(code: &str) -> bool {
    ALLOWED.iter().any(|class| code.starts_with(class)) && code != REMOTE_RETAIL
}

/// The activity of group 3 only that the КВЕД `code` can mean.
pub fn of_group_3_only(code: &str) -> Option<&'static str> {
    GROUP_3_ONLY
        .iter()
        .find(|(class, _)| code.starts_with(class))
        .map(|(_, what)| *what)
}

#[cfg(test)]
mod tests {
    use super::{of_group_3_only, possible_in_group_1};

    #[test]
    fn a_market_and_household_services_fit_group_1() {
        for code in [
            "47.81", "47.11", "96.02", "95.23", "74.20", "81.21", "45.20",
        ] {
            assert!(possible_in_group_1(code), "{code}");
        }
        for code in [
            "46.31", "47.91", "56.10", "62.01", "49.41", "68.20", "45.11",
        ] {
            assert!(!possible_in_group_1(code), "{code}");
        }
    }

    #[test]
    fn estate_agents_internet_providers_and_jewellers_are_of_group_3_only() {
        for code in ["68.31", "61.10", "61.90", "32.12", "46.48", "47.77"] {
            assert!(of_group_3_only(code).is_some(), "{code}");
        }
        for code in ["68.20", "62.01", "63.11", "32.13", "46.49", "47.91"] {
            assert!(of_group_3_only(code).is_none(), "{code}");
        }
    }

    /// Group 1 trades and makes things too, but not jewellery.
    #[test]
    fn jewellery_is_not_for_group_1_though_its_classes_are() {
        for code in ["32.12", "47.77"] {
            assert!(possible_in_group_1(code), "{code}");
            assert!(of_group_3_only(code).is_some(), "{code}");
        }
    }
}
