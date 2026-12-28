//! The port of the nature of a movement of goods: what a document that moved goods of the register
//! `stock` did with them. The monthly report № 1-ОП of a wholesaler of excisable goods (Закон
//! № 3817-IX, ст. 72 ч. 3; наказ Мінфіну від 22.12.2025 № 641) puts every movement of a warehouse in
//! its own column: bought, sold, passed to the own shops, lost. The register keeps the quantity but
//! not the reason.
//!
//! The arity is `Many`: a module answers for its own documents. A purchase, a sale and their returns
//! need no answer: their capabilities ([`crate::meta::capabilities`]) say it. A document that no
//! module answers for has no column of its own, and the reader must show it, never drop it.

use crate::document::Document;
use crate::error::Result;
use crate::posting::BoundedReads;

/// What a document did with the goods; the sign of its movement says in which direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoodsFlow {
    /// Received from the party of the document, or given back to it.
    Bought,
    /// Sold or handed over for sale to the party of the document, or taken back from it.
    Sold,
    /// Passed between a warehouse and a shop of the organization.
    OwnShop,
    /// Lost in storage or in transit, with the circumstances of the loss.
    Lost { circumstances: String },
    /// Found by a stocktaking and entered as a surplus.
    Surplus,
    /// None of these: an own use, a regrading, an assembly. The text says which.
    Other { what: String },
}

/// The nature of the movements of goods.
#[engine_macros::scoped]
pub trait GoodsFlows: Send + Sync {
    /// What `doc` did with the goods; `None` if the module does not own the document.
    fn flow(&self, ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<GoodsFlow>>;
}
