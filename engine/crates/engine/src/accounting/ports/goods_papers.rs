//! The port of the primary documents of goods: what «Облік товарних запасів» of an entrepreneur
//! (Порядок ведення обліку товарних запасів для ФОП, наказ Мінфіну від 03.09.2021 № 496, розд. II
//! п. 3) needs from the module that owns the document: its requisites and the value of the goods
//! on it. The register `stock` keeps the goods at cost and knows neither the supplier's document
//! nor its total.
//!
//! The arity is `Many`: the trade module answers for its receipts, sales and returns, the retail
//! module for the shops at sale prices, whose goods are outside `stock`. A document that no module
//! answers for is recorded with its own number and date, at the cost the register keeps.

use kernel::{Amount, Date, Id, Moment};

use crate::document::Document;
use crate::error::Result;
use crate::kinds::{Item, Warehouse};
use crate::posting::PostingReads;
use crate::typed::Ref;

/// The primary document of a movement of goods, as the form records it (графи 3–8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodsPaper {
    /// Графа 3: the kind of the primary document («Накладна постачальника»).
    pub kind: &'static str,
    /// Графа 4: the date the counterparty's document bears; `None` if it is that of the document.
    pub date: Option<Date>,
    /// Графа 5: the number the counterparty's document bears; `None` if it is that of the document.
    pub number: Option<String>,
    /// The goods of the document with their value on it, VAT included. `None` for a document in a
    /// foreign currency: the form is in hryvnias, so the cost of the register is taken.
    pub lines: Option<Vec<GoodsPaperLine>>,
}

/// A row of goods of a primary document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodsPaperLine {
    pub item: Ref<Item>,
    /// The value with VAT, грн.
    pub total: Amount,
}

/// A movement of the goods of a shop at sale prices (рахунок 282), valued at cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShopMove {
    pub recorder: Id,
    pub moment: Moment,
    pub warehouse: Option<Ref<Warehouse>>,
    /// `None` in a shop without item accounting.
    pub item: Option<Ref<Item>>,
    /// The cost received (positive) or issued (negative).
    pub cost: Amount,
    /// The opening balance of the shop.
    pub opening: bool,
}

/// The primary documents of goods.
#[engine_macros::scoped]
pub trait GoodsPapers: Send + Sync {
    /// The primary document of `doc`; `None` if the module does not own it.
    fn paper(&self, ctx: &dyn PostingReads, doc: &Document) -> Result<Option<GoodsPaper>>;

    /// The movements of goods in the shops at sale prices of `org` up to `to`, without the
    /// revaluations (the markup is not a value of a document).
    fn shop_moves(&self, ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<Vec<ShopMove>>;
}
