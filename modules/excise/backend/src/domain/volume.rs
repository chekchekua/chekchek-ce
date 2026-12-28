//! The units of the report and the volume of goods in them (Порядок заповнення, розд. I п. 5):
//! decalitres and litres with two decimals, millions of pieces and tonnes with six.

use module_sdk_ledger::kernel::{Exact, Qty, ROUNDING};
use module_sdk_ledger::typed::FieldEnum;
use rust_decimal_macros::dec;

/// A unit of a kind of product.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VolumeUnit {
    #[value(code = "DAL", label = "дал")]
    Decalitre,
    #[value(code = "LITRE", label = "л")]
    Litre,
    #[value(code = "MILLION_PIECES", label = "млн шт.")]
    MillionPieces,
    #[value(code = "TONNE", label = "т")]
    Tonne,
}

/// What one unit of an item holds, by the unit of its kind: litres, pieces or kilograms net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    Litres,
    Pieces,
    NetKilograms,
}

impl VolumeUnit {
    /// The decimals of a volume.
    pub fn places(self) -> u32 {
        match self {
            VolumeUnit::Decalitre | VolumeUnit::Litre => 2,
            VolumeUnit::MillionPieces | VolumeUnit::Tonne => 6,
        }
    }

    /// What the card of an item states for the unit.
    pub fn content(self) -> Content {
        match self {
            VolumeUnit::Decalitre | VolumeUnit::Litre => Content::Litres,
            VolumeUnit::MillionPieces => Content::Pieces,
            VolumeUnit::Tonne => Content::NetKilograms,
        }
    }

    /// How many litres, pieces or kilograms make one unit.
    fn divisor(self) -> Exact {
        Exact::new(match self {
            // not-a-norm: technical: litres in a decalitre
            VolumeUnit::Decalitre => dec!(10),
            VolumeUnit::Litre => dec!(1),
            // not-a-norm: technical: pieces in a million
            VolumeUnit::MillionPieces => dec!(1000000),
            // not-a-norm: technical: kilograms in a tonne
            VolumeUnit::Tonne => dec!(1000),
        })
    }

    /// The volume of `qty` units of an item that holds `content` each, not rounded.
    pub fn volume(self, qty: Qty, content: Exact) -> Exact {
        Exact::new(qty.decimal() * content.decimal() / self.divisor().decimal())
    }

    /// A volume as the report shows it.
    pub fn round(self, volume: Exact) -> Exact {
        let mut shown = volume
            .decimal()
            .round_dp_with_strategy(self.places(), ROUNDING);
        shown.rescale(self.places());
        Exact::new(shown)
    }

    /// A volume as a text names it: «6,14 дал».
    pub fn text(self, volume: Exact) -> String {
        let shown = self.round(volume).decimal().to_string().replace('.', ",");
        format!("{shown} {}", self.label())
    }

    /// The smallest volume the report shows.
    pub fn step(self) -> Exact {
        Exact::new(match self {
            // not-a-norm: form: the two decimals of the report, as in [`VolumeUnit::places`]
            VolumeUnit::Decalitre | VolumeUnit::Litre => dec!(0.01),
            // not-a-norm: form: the six decimals of the report, as in [`VolumeUnit::places`]
            VolumeUnit::MillionPieces | VolumeUnit::Tonne => dec!(0.000001),
        })
    }
}

/// The capacity in the name of goods, in litres: «0,5 л», «0.7л», «500 мл», «30 мл». `None` when the
/// name has none or several, or a number that cannot be read («1.2.3»).
pub fn capacity_in(name: &str) -> Option<Exact> {
    let text = name.to_lowercase().replace(',', ".");
    let mut found = None;
    let words = text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '/' | ';'));
    let mut before: Option<Exact> = None;
    for word in words.filter(|w| !w.is_empty()) {
        let word = word.trim_matches('.');
        let digits = word.trim_end_matches(char::is_alphabetic);
        let unit = word.strip_prefix(digits)?;
        let is_number =
            !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
        let number = if is_number {
            Some(Exact::new(digits.parse().ok()?))
        } else {
            None
        };
        let value = if digits.is_empty() { before } else { number };
        let litres = match unit {
            "л" => value,
            // not-a-norm: technical: millilitres in a litre
            "мл" => value.and_then(|v| v.checked_div(Exact::new(dec!(1000)))),
            _ => None,
        };
        if let Some(litres) = litres {
            if found.is_some() {
                return None;
            }
            found = Some(litres);
        }
        before = if unit.is_empty() { number } else { None };
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(s: &str) -> Exact {
        Exact::new(s.parse().unwrap())
    }

    fn shown(unit: VolumeUnit, qty: i64, content: &str) -> String {
        unit.round(unit.volume(Qty::from_int(qty), exact(content)))
            .decimal()
            .to_string()
    }

    #[test]
    fn volumes_of_the_goods() {
        // 600 bottles of 0,5 l; 49 bottles of 0,75 l = 3,675; 1 bottle = 0,075
        assert_eq!(shown(VolumeUnit::Decalitre, 600, "0.5"), "30.00");
        assert_eq!(shown(VolumeUnit::Decalitre, 49, "0.75"), "3.68");
        assert_eq!(shown(VolumeUnit::Decalitre, 1, "0.75"), "0.08");
        assert_eq!(shown(VolumeUnit::Litre, 50, "0.03"), "1.50");
        assert_eq!(shown(VolumeUnit::MillionPieces, 500, "20"), "0.010000");
        assert_eq!(shown(VolumeUnit::Tonne, 40, "0.05"), "0.002000");
    }

    #[test]
    fn capacity_from_the_name() {
        assert_eq!(capacity_in("Горілка «Полісся» 0,5 л"), Some(exact("0.5")));
        assert_eq!(capacity_in("Віскі 0.7л, Шотландія"), Some(exact("0.7")));
        assert_eq!(capacity_in("Рідина 30 мл"), Some(exact("0.03")));
        assert_eq!(capacity_in("Коньяк 5 зірок"), None);
        assert_eq!(capacity_in("Партія 1.2.3, 0,5 л"), None);
        assert_eq!(capacity_in("Набір 0,5 л і 0,7 л"), None);
    }
}
