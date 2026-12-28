//! The columns of section I of the report № 1-ОП (Порядок, розд. III п. 1–12) and the formula of
//! its balance: графа 13 = 4 + 5 + 6 − 7 − 8 − 9 + 10 + 11 − 12. The columns of the goods in
//! custody (6, 13.1, 13.2) have no document in the program and are not here.

use std::collections::BTreeMap;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::typed::FieldEnum;

/// A column of section I that a movement or a balance goes to.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Column {
    #[value(code = "OPENING", label = "4 — залишок на початок")]
    Opening,
    #[value(code = "IMPORT", label = "5.1 — ввезено на митну територію")]
    Imported,
    #[value(code = "PURCHASED", label = "5.2 — придбано або отримано в Україні")]
    Purchased,
    #[value(code = "SUPPLIER_RETURN", label = "7 — повернуто постачальникам")]
    SupplierReturn,
    #[value(code = "TO_WHOLESALE", label = "8.1 — підприємствам оптової торгівлі")]
    ToWholesale,
    #[value(code = "TO_RETAIL", label = "8.2 — підприємствам роздрібної торгівлі")]
    ToRetail,
    #[value(code = "TO_OTHERS", label = "8.3 — іншим суб'єктам господарювання")]
    ToOthers,
    #[value(code = "EXPORT", label = "8.4 — вивезено за межі митної території")]
    Exported,
    #[value(code = "OWN_SHOPS", label = "9 — у власні місця роздрібної торгівлі")]
    OwnShops,
    #[value(code = "RETURNED", label = "10 — повернуто на внутрішньому ринку")]
    Returned,
    #[value(code = "REIMPORT", label = "11 — повернуто з вивезеного")]
    Reimported,
    #[value(code = "LOST", label = "12 — втрачено")]
    Lost,
}

impl Column {
    /// The number of the column on the form: «8.2» (its label starts with it).
    pub fn number(self) -> &'static str {
        let label = self.label();
        match label.split_once(" — ") {
            Some((number, _)) => number,
            None => label,
        }
    }

    /// Whether an operation may go to the column: a receipt to one that adds to the balance, an
    /// issue to one that does not. The opening balance is no operation.
    pub fn fits(self, is_received: bool) -> bool {
        self != Column::Opening && self.adds() == is_received
    }

    /// Whether the column adds to the balance.
    pub fn adds(self) -> bool {
        match self {
            Column::Opening
            | Column::Imported
            | Column::Purchased
            | Column::Returned
            | Column::Reimported => true,
            Column::SupplierReturn
            | Column::ToWholesale
            | Column::ToRetail
            | Column::ToOthers
            | Column::Exported
            | Column::OwnShops
            | Column::Lost => false,
        }
    }
}

/// The volumes of a kind of product by column; a column that is not here is zero.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cells(BTreeMap<Column, Exact>);

impl Cells {
    pub fn add(&mut self, column: Column, volume: Exact) {
        let cell = self.0.entry(column).or_insert(Exact::ZERO);
        *cell += volume;
    }

    pub fn set(&mut self, column: Column, volume: Exact) {
        self.0.insert(column, volume);
    }

    /// The volume of a column.
    pub fn get(&self, column: Column) -> Exact {
        match self.0.get(&column) {
            Some(volume) => *volume,
            None => Exact::ZERO,
        }
    }

    /// The same cells, each changed by `f`.
    pub fn map(&self, f: impl Fn(Exact) -> Exact) -> Cells {
        Cells(self.0.iter().map(|(c, v)| (*c, f(*v))).collect())
    }

    /// Adds every cell of `other`.
    pub fn add_all(&mut self, other: &Cells) {
        for (column, volume) in &other.0 {
            self.add(*column, *volume);
        }
    }

    /// Whether the kind had neither a balance nor a movement.
    pub fn is_empty(&self) -> bool {
        self.0.values().all(|v| v.is_zero())
    }

    /// The balance at the end by the formula of the form.
    pub fn closing(&self) -> Exact {
        self.0.iter().fold(Exact::ZERO, |sum, (column, volume)| {
            if column.adds() {
                sum + *volume
            } else {
                sum - *volume
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cells(of: &[(Column, &str)]) -> Cells {
        let mut out = Cells::default();
        for (column, volume) in of {
            out.add(*column, Exact::new(volume.parse().unwrap()));
        }
        out
    }

    #[test]
    fn every_column_has_its_number() {
        let numbers: Vec<_> = Column::ALL.iter().map(|c| c.number()).collect();
        assert_eq!(
            numbers,
            [
                "4", "5.1", "5.2", "7", "8.1", "8.2", "8.3", "8.4", "9", "10", "11", "12"
            ]
        );
    }

    #[test]
    fn balance_by_the_formula() {
        // 14,00 + 30,00 − 1,00 − 10,00 − 6,00 = 27,00
        let vodka = cells(&[
            (Column::Opening, "14.00"),
            (Column::Purchased, "30.00"),
            (Column::SupplierReturn, "1.00"),
            (Column::ToWholesale, "10.00"),
            (Column::OwnShops, "6.00"),
        ]);
        assert_eq!(vodka.closing(), Exact::new("27".parse().unwrap()));
        // 16,80 − 5,60 − 2,80 + 0,84 − 0,21 = 9,03
        let whisky = cells(&[
            (Column::Purchased, "16.80"),
            (Column::ToRetail, "5.60"),
            (Column::OwnShops, "2.80"),
            (Column::Returned, "0.84"),
            (Column::Lost, "0.21"),
        ]);
        assert_eq!(whisky.closing(), Exact::new("9.03".parse().unwrap()));
    }
}
