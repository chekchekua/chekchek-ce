//! What the report shows of the shops of the wholesaler itself. The Порядок has the column for the
//! goods passed to them (графа 9) but says nothing of the goods a supplier delivers right to a shop,
//! and lists no columns for section II. Both rules are here and nowhere else.

use super::columns::Column;

/// The columns of goods bought and delivered right to an own shop: received, then passed to the
/// shop. TEMPORARY: the report shows every purchase of the listed products, for the shops too.
pub fn delivered_to_shop(received: Column) -> [Column; 2] {
    [received, Column::OwnShops]
}

/// The column of goods an own shop gave back right to the supplier; then they are returned to the
/// supplier (графа 7).
pub const GIVEN_BACK: Column = Column::Returned;

/// Whether section II names the organization itself as the other side of the goods passed to its own
/// shops and taken back. TEMPORARY: it does, with the note [`OWN_SHOP_NOTE`].
pub const NAMED_IN_SECTION_II: bool = true;

/// Whether section II shows the volumes of a column of section I.
pub fn is_in_section_ii(column: Column) -> bool {
    match column {
        Column::Opening | Column::Lost => false,
        Column::OwnShops | Column::Returned => NAMED_IN_SECTION_II,
        Column::Imported
        | Column::Purchased
        | Column::SupplierReturn
        | Column::ToWholesale
        | Column::ToRetail
        | Column::ToOthers
        | Column::Exported
        | Column::Reimported => true,
    }
}

/// The note of such a row.
pub const OWN_SHOP_NOTE: &str = "власне місце роздрібної торгівлі";
