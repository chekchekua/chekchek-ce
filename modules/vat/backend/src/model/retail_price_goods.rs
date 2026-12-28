//! Goods sold at the maximum retail prices of their producers and importers (пп. 14.1.106 ПКУ): the
//! norm list `vat.retail_price_goods` holds the codes of УКТ ЗЕД of tobacco products, tobacco and its
//! industrial substitutes and liquids for electronic cigarettes. Their supply after the first one is
//! exempt from VAT (п. 197.27 ПКУ).

use module_sdk_ledger::norms::keys::{NormList, NormRow, NotInForce, def};
use module_sdk_ledger::norms::{NormColumn, NormKind, NormUnit};
use module_sdk_ledger::prelude::*;

/// The goods with maximum retail prices (пп. 14.1.106, 215.3.2, 215.3.3-1, п. 197.27 ПКУ).
pub const RETAIL_PRICE_GOODS: NormList<RetailPriceGoodsRow, NotInForce> = NormList::new(def(
    "vat.retail_price_goods",
    "Товари з максимальними роздрібними цінами, перепродаж яких звільнено від ПДВ: коди УКТ ЗЕД",
    NormKind::List,
    None,
))
.or_not_in_force();

/// A code of УКТ ЗЕД of the list: any goods whose code starts with it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetailPriceGoodsRow {
    pub code: String,
}

impl NormRow for RetailPriceGoodsRow {
    const COLUMNS: &'static [NormColumn] = &[NormColumn {
        name: "code",
        label: "Код товару згідно з УКТ ЗЕД",
        unit: NormUnit::Code,
    }];
}

/// Whether the goods with the code `uktzed` have a maximum retail price on `date`.
pub fn lists(r: &dyn BoundedReads, date: Date, uktzed: &str) -> Result<bool> {
    if uktzed.is_empty() {
        return Ok(false);
    }
    let rows = RETAIL_PRICE_GOODS.on(r, date)?;
    Ok(rows.is_some_and(|rows| rows.iter().any(|row| uktzed.starts_with(&row.code))))
}
