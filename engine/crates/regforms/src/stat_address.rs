//! The address of a respondent by the parts that the templates of Держстат ask for («Місцезнаходження
//! (юридична адреса)», `FIRM_OBL` … `FIRM_KVART`, and «Адреса здійснення діяльності», `OBL_FACT` …
//! `KVART_FACT`). The card gives them ready when the address is entered by parts; an address kept as
//! one line is split by the types of its units.

use kernel::values::address::{Address, AddressParts, PremisesKind};

/// The parts of the respondent's address; an empty part is not written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatAddress {
    pub region: String,
    pub district: String,
    /// The territorial community: known only from an address by parts.
    pub community: String,
    pub city: String,
    pub city_district: String,
    pub street: String,
    pub house: String,
    pub block: String,
    pub premises: String,
}

const CITY: &[&str] = &["м.", "місто", "с.", "село", "смт", "селище", "с-ще"];
const STREET: &[&str] = &[
    "вул.",
    "вулиця",
    "просп.",
    "проспект",
    "пров.",
    "провулок",
    "бульв.",
    "бульвар",
    "пл.",
    "площа",
    "наб.",
    "набережна",
    "шосе",
    "узвіз",
    "проїзд",
];
const PREMISES: &[&str] = &["кв.", "квартира", "оф.", "офіс", "прим.", "приміщення"];
const HOUSE: &[&str] = &["буд.", "будинок"];
const REGION: &[&str] = &["обл.", "область"];
const DISTRICT: &[&str] = &["р-н", "район"];

impl StatAddress {
    pub fn of(address: &Address) -> Self {
        match address {
            Address::Text(line) => Self::from_line(line),
            Address::Parts(parts) => Self::from_parts(parts),
        }
    }

    fn from_parts(p: &AddressParts) -> Self {
        let text = |s: &str| s.trim().to_string();
        // An organization without the kind of its premises has an office.
        let kind = match p.premises_kind {
            Some(kind) => kind,
            None => PremisesKind::Office,
        };
        Self {
            region: text(&p.region),
            district: text(&p.district),
            community: text(&p.community),
            city: text(&p.locality),
            city_district: text(&p.city_district),
            street: text(&p.street),
            house: text(&p.building),
            block: text(&p.block),
            premises: match p.premises.trim() {
                "" => String::new(),
                number => format!("{} {number}", kind.abbreviation()),
            },
        }
    }

    /// «01001, Київська обл., Бучанський р-н, м. Буча, вул. Прикладна, 21, корп. 2, оф. 5»: each
    /// unit is known by its type, the house may be a bare number after the street. A district before
    /// the settlement is that of the oblast, after it — of the city.
    fn from_line(line: &str) -> Self {
        let mut a = Self::default();
        for unit in line.split(',').map(str::trim) {
            let lower = unit.to_lowercase();
            let starts = |types: &[&str]| types.iter().any(|t| lower.starts_with(t));
            let named = |types: &[&str]| {
                types
                    .iter()
                    .any(|t| lower.starts_with(t) || lower.ends_with(t))
            };
            let place = if named(REGION) {
                &mut a.region
            } else if named(DISTRICT) && a.city.is_empty() {
                &mut a.district
            } else if named(DISTRICT) {
                &mut a.city_district
            } else if starts(CITY) {
                &mut a.city
            } else if starts(STREET) {
                &mut a.street
            } else if starts(&["корп.", "корпус"]) {
                a.block = without_type(unit, &["корп.", "корпус"]);
                continue;
            } else if starts(PREMISES) {
                &mut a.premises
            } else if a.house.is_empty()
                && !a.street.is_empty()
                && (starts(HOUSE) || unit.starts_with(|c: char| c.is_ascii_digit()))
            {
                a.house = without_type(unit, HOUSE);
                continue;
            } else {
                continue;
            };
            if place.is_empty() {
                *place = unit.to_string();
            }
        }
        a
    }

    /// The parts of the address of the legal seat that every template requires and that are not
    /// known, by their names.
    pub fn missing(&self) -> Vec<&'static str> {
        [
            ("населений пункт", &self.city),
            ("вулиця", &self.street),
            ("номер будинку", &self.house),
        ]
        .into_iter()
        .filter(|(_, part)| part.is_empty())
        .map(|(name, _)| name)
        .collect()
    }

    /// The parts in the order of the templates: oblast, district, community, settlement, district of
    /// the city, street, house, block, premises.
    pub(crate) fn in_order(&self) -> [&str; 9] {
        [
            &self.region,
            &self.district,
            &self.community,
            &self.city,
            &self.city_district,
            &self.street,
            &self.house,
            &self.block,
            &self.premises,
        ]
    }
}

/// The number of a unit without its type: «буд. 7» is «7».
fn without_type(unit: &str, types: &[&str]) -> String {
    let number = match types.iter().find_map(|t| unit.strip_prefix(t)) {
        Some(rest) => rest,
        None => unit,
    };
    number.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_split_by_the_types_of_its_units() {
        let a = StatAddress::from_line("01001, м. Київ, вул. Прикладна, 21, оф. 5");
        assert_eq!(
            a.in_order(),
            [
                "",
                "",
                "",
                "м. Київ",
                "",
                "вул. Прикладна",
                "21",
                "",
                "оф. 5"
            ]
        );
        let b = StatAddress::from_line(
            "08292, Київська обл., Бучанський р-н, м. Буча, вул. Прикладна, буд. 7, корп. 2, кв. 10",
        );
        assert_eq!(
            b.in_order(),
            [
                "Київська обл.",
                "Бучанський р-н",
                "",
                "м. Буча",
                "",
                "вул. Прикладна",
                "7",
                "2",
                "кв. 10"
            ]
        );
        let c = StatAddress::from_line("04070, м. Київ, Подільський р-н, вул. Прикладна, буд. 1");
        assert_eq!(
            (c.district.as_str(), c.city_district.as_str()),
            ("", "Подільський р-н")
        );
        assert_eq!(StatAddress::from_line("Київ").missing().len(), 3);
    }

    #[test]
    fn an_address_by_parts_gives_the_community_too() {
        let a = StatAddress::of(&Address::from_parts(AddressParts {
            community: "Бучанська міська територіальна громада".into(),
            locality: "м. Буча".into(),
            street: "вул. Прикладна".into(),
            building: "7".into(),
            premises: "5".into(),
            ..Default::default()
        }));
        assert_eq!(a.community, "Бучанська міська територіальна громада");
        assert_eq!(a.premises, "офіс 5");
        assert!(a.missing().is_empty());
    }
}
