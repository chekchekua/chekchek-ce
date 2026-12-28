//! The services of a natural person under a civil-law contract ([`crate::caps::Cap::ContractorAct`]:
//! «Акт виконаних робіт» of the payroll). When the performer is a nonresident and the place of
//! supply is Ukraine, the recipient charges VAT as for any other nonresident supplier: п. 180.2 and
//! 208.2 ПКУ name «нерезиденти», which пп. 14.1.122 «в» makes of natural persons too; only a gig
//! contract is outside ст. 208 (п. 208.7). The module of the type tells the VAT module what its act
//! supplies (a contribution to [`ContractorServices`]); the tax invoice of type 14 is entered «на
//! підставі» the act (`mod-vat`).

use kernel::{Amount, Date};

use crate::error::Result;
use crate::kinds::Counterparty;
use crate::platform::app::{
    BuildView, ByDocType, Contribution, Many, Point, by_doc_type_of, verify_doc_types,
};
use crate::platform::declare::Findings;
use crate::platform::document::Document;
use crate::posting::BoundedReads;
use crate::typed::Ref;

/// The services of a nonresident performer that an act accepts.
#[derive(Debug, Clone, PartialEq)]
pub struct NonresidentServices {
    /// The name of the performer.
    pub performer: String,
    /// The contract as the program shows it.
    pub contract: String,
    /// The card of the performer as a counterparty, which the contract names: the tax invoice takes
    /// the name and the country of the supplier from it (Порядок № 1307 п. 12). `None` when the
    /// contract names none.
    pub counterparty: Option<Ref<Counterparty>>,
    /// The contract says that the place of supply is outside Ukraine (п. 186.2, 186.3 ПКУ).
    pub abroad: bool,
    /// The services: the description and the contract value in hryvnias before the withholdings
    /// (п. 190.2 ПКУ).
    pub lines: Vec<(String, Amount)>,
    /// What was paid for them on an earlier date, before the withholdings: its first event is the
    /// payment, not the act (п. 187.8 ПКУ).
    pub prepaid: Amount,
    /// The date of the last of those payments.
    pub prepaid_on: Option<Date>,
}

impl NonresidentServices {
    /// The value of the services.
    pub fn total(&self) -> Amount {
        self.lines.iter().map(|(_, amount)| *amount).sum()
    }

    /// The part whose first event is the act.
    pub fn raised(&self) -> Amount {
        (self.total() - self.prepaid).max_of(Amount::ZERO)
    }
}

/// The services of an act of a nonresident performer (a contribution to [`ContractorServices`]);
/// `None` when п. 208.2 ПКУ does not apply: the performer is a resident or the contract is a gig
/// contract.
pub type ServicesOf = fn(&dyn BoundedReads, &Document) -> Result<Option<NonresidentServices>>;

/// The extension point for the services of a nonresident performer (`Many`): the [`ServicesOf`] of
/// a document type, one per type (a type given twice is D02).
pub struct ContractorServices;

// surface: the point ContractorServices — The extension point for the services of a nonresident performer (`Many`).
impl Point for ContractorServices {
    type Item = ByDocType<ServicesOf>;
    type Arity = Many;
    const NAME: &'static str = "contractor_services";

    fn verify(items: &[Contribution<Self::Item>], view: &BuildView<'_>, out: &mut Findings) {
        verify_doc_types(Self::NAME, items, view, out);
    }
}

/// The services of a nonresident performer in `doc`; `None` for another document, a resident and a
/// gig contract.
pub fn nonresident_services(
    ctx: &dyn BoundedReads,
    doc: &Document,
) -> Result<Option<NonresidentServices>> {
    let services = ctx.app().contributions::<ContractorServices>();
    match by_doc_type_of(services, &doc.doc_type) {
        Some(c) => c.run(|f| (f.item())(ctx, doc)),
        None => Ok(None),
    }
}
