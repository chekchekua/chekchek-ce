//! The difference between the balance by the formula of the report and the goods in stock. The
//! cells are rounded one by one, so a bottle of 0,75 l may leave a hundredth of a decalitre between
//! them. The program changes no cell itself: it names the cell to change and by how much, and the
//! accountant confirms it.

use module_sdk_ledger::kernel::Exact;

use super::columns::{Cells, Column};
use super::volume::VolumeUnit;

/// A change of one cell that closes the difference.
#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub column: Column,
    pub calculated: Exact,
    pub corrected: Exact,
}

/// Whether the rounding of the cells alone can leave `difference`: half a step for each cell that
/// is not zero and for the balance itself.
pub fn by_rounding(cells: &Cells, unit: VolumeUnit, difference: Exact) -> bool {
    let of_cells: Exact = Column::ALL
        .iter()
        .filter(|c| !cells.get(**c).is_zero())
        .map(|_| unit.step())
        .sum();
    difference.abs() + difference.abs() <= of_cells + unit.step()
}

/// The cell to change so that the formula gives `in_stock`: the losses, then the goods passed to the
/// own shops, then the largest movement. A cell of a counterparty is the last choice, because the
/// other side reports it too. `None` when there is nothing to close, when the difference is more
/// than the rounding explains, or when no cell can take it.
pub fn proposal(cells: &Cells, unit: VolumeUnit, in_stock: Exact) -> Option<Proposal> {
    let difference = in_stock - cells.closing();
    if difference.is_zero() || !by_rounding(cells, unit, difference) {
        return None;
    }
    let corrected = |column: Column| {
        let now = cells.get(column);
        let then = if column.adds() {
            now + difference
        } else {
            now - difference
        };
        (!now.is_zero() && then >= Exact::default()).then_some(Proposal {
            column,
            calculated: now,
            corrected: unit.round(then),
        })
    };
    let largest = Column::ALL
        .iter()
        .copied()
        .filter(|c| *c != Column::Opening)
        .max_by_key(|c| cells.get(*c).decimal())?;
    [Column::Lost, Column::OwnShops, largest]
        .into_iter()
        .find_map(corrected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exact(s: &str) -> Exact {
        Exact::new(s.parse().unwrap())
    }

    /// Wine of 0,75 l: 16,65 − 3,68 − 6,75 − 0,08 = 6,14 against 82 bottles = 6,15.
    fn wine() -> Cells {
        let mut cells = Cells::default();
        cells.add(Column::Opening, exact("16.65"));
        cells.add(Column::ToRetail, exact("3.68"));
        cells.add(Column::OwnShops, exact("6.75"));
        cells.add(Column::Lost, exact("0.08"));
        cells
    }

    #[test]
    fn the_losses_take_the_hundredth() {
        assert_eq!(wine().closing(), exact("6.14"));
        assert_eq!(
            proposal(&wine(), VolumeUnit::Decalitre, exact("6.15")),
            Some(Proposal {
                column: Column::Lost,
                calculated: exact("0.08"),
                corrected: exact("0.07"),
            })
        );
    }

    #[test]
    fn no_proposal_without_a_difference_or_for_a_large_one() {
        assert_eq!(
            proposal(&wine(), VolumeUnit::Decalitre, exact("6.14")),
            None
        );
        assert_eq!(
            proposal(&wine(), VolumeUnit::Decalitre, exact("6.94")),
            None
        );
    }

    #[test]
    fn without_losses_the_own_shops_take_it() {
        let mut cells = wine();
        cells.set(Column::Lost, Exact::ZERO);
        // 16,65 − 3,68 − 6,75 = 6,22
        let p = proposal(&cells, VolumeUnit::Decalitre, exact("6.23")).unwrap();
        assert_eq!((p.column, p.corrected), (Column::OwnShops, exact("6.74")));
    }
}
