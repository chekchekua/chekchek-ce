//! Where a non-current asset is and who is responsible for it: the division and the materially
//! responsible person of its commissioning, changed by every «Переміщення необоротних активів»
//! since. The ledger does not hold it, and there is no register of it: the documents themselves are
//! its history, read by the index of the references.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref};

use super::state;
use crate::documents::asset_commissioning::CommissioningHeader;
use crate::documents::asset_transfer::TransferHeader;
use crate::documents::{ASSET_ROW, COMMISSIONING, TRANSFER};

/// The place of an asset on a moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Location {
    /// The division where the asset is used.
    pub division: Option<Ref<Division>>,
    /// The materially responsible person.
    pub responsible: Option<Ref<Employee>>,
}

impl Location {
    /// The place after a transfer: a blank field of it leaves the place as it was.
    pub fn moved(self, to: &Location) -> Location {
        Location {
            division: to.division.or(self.division),
            responsible: to.responsible.or(self.responsible),
        }
    }

    /// The name of the division; empty if there is none.
    pub fn division_name(&self, ctx: &ReadCtx<'_>) -> Result<String> {
        match self.division {
            Some(d) => ctx.repr(&d.id().to_string()),
            None => Ok(String::new()),
        }
    }

    /// The name of the responsible person; empty if there is none.
    pub fn responsible_name(&self, ctx: &ReadCtx<'_>) -> Result<String> {
        match self.responsible {
            Some(e) => ctx.repr(&e.id().to_string()),
            None => Ok(String::new()),
        }
    }
}

/// The place of `asset` at `at`.
pub fn location(
    ctx: &dyn BoundedReads,
    org: &Id,
    asset: Ref<FixedAsset>,
    at: MomentBound,
) -> Result<Location> {
    let mut place = Location::default();
    if let Some(id) = state::usage(ctx, org, asset, at)?.commissioned_by
        && let Some(doc) = ctx.document_opt(&id)?
        && doc.doc_type == COMMISSIONING
    {
        let h = CommissioningHeader::read_draft(&doc.header).strict()?;
        place = Location {
            division: h.location,
            responsible: h.responsible,
        };
    }

    let mut transfers: Vec<Document> = ctx
        .documents_naming(org, asset.into(), TRANSFER, ASSET_ROW)?
        .into_iter()
        .filter(|d| d.status == DocStatus::Posted && at.includes(d.moment()))
        .collect();
    transfers.sort_by_key(Document::moment);
    for doc in transfers {
        place = place.moved(&TransferHeader::place_of(&doc)?);
    }
    Ok(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_field_of_a_transfer_leaves_the_place_as_it_was() {
        let (office, shop) = (Ref::new(Id::new()), Ref::new(Id::new()));
        let person = Ref::new(Id::new());
        let at_office = Location {
            division: Some(office),
            responsible: Some(person),
        };
        let to_shop = Location {
            division: Some(shop),
            responsible: None,
        };
        assert_eq!(
            at_office.moved(&to_shop),
            Location {
                division: Some(shop),
                responsible: Some(person),
            }
        );
    }
}
