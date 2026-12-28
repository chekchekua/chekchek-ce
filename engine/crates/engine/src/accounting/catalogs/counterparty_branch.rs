//! `counterparty_branch`: the branches of a counterparty that are a party of a contract on behalf
//! of their head company.
//!
//! A supply to such a branch names both in the tax invoice: the head company and, after a comma,
//! the branch in «Отримувач (покупець)» (Порядок заповнення ПН, наказ Мінфіну № 1307, п. 1), the
//! number of the branch in «Номер філії», and the ІПН and the tax number of the head company (п. 7;
//! ПКУ п. 201.1 «г»). The branch is no debtor of its own: the settlements stay with the
//! counterparty, whose code is one (ЄДРПОУ).

use kernel::Address;

use super::checks::{data_error, digits};
use crate::app::AppBuilder;
use crate::catalog::{CatalogItem, CatalogType};
use crate::document::Document;
use crate::document::requisites::PartyRequisites;
use crate::error::{FieldError, Result};
use crate::fields::Fields as _;
use crate::kinds::{Contract, Counterparty};
use crate::meta::{CatalogTypeMeta, ChoiceParam, FieldMeta};
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::{CardDraft, CatalogFields, CatalogInvariants, FieldSet, Kind, Ref, TypedRow};

/// The code of the catalog.
pub const COUNTERPARTY_BRANCH: &str = "counterparty_branch";

crate::catalog_kind!(
    /// «Філія контрагента».
    pub CounterpartyBranch = COUNTERPARTY_BRANCH
);
crate::typed_catalog!(CounterpartyBranch => CounterpartyBranchData);

/// The card of a branch (`counterparty_branch.data`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct CounterpartyBranchData {
    #[field(key, label = "Контрагент")]
    pub counterparty: Ref<Counterparty>,
    /// The number the head company gave the branch and reported to its tax office (Порядок № 1307,
    /// п. 1): `HFBUY` takes up to four digits.
    #[field(
        label = "Номер",
        hint = "Цифровий номер, який головне підприємство присвоїло філії: він стоїть у ПН, у рядку «Номер філії отримувача (покупця)»",
        summary
    )]
    pub number: String,
    #[field(
        label = "Адреса",
        hint = "Друкується в накладних, актах і рахунках. Порожня — адреса контрагента"
    )]
    pub address: Option<Address>,
}

pub(super) struct CounterpartyBranchCatalog;

impl CatalogType for CounterpartyBranchCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        let f = <CounterpartyBranchData as FieldSet>::F;
        CatalogTypeMeta::of(
            COUNTERPARTY_BRANCH,
            "Філія контрагента",
            "Філії контрагентів",
        )
        .owner(f.counterparty.name(), &[<Counterparty as Kind>::CODE])
        .search_by(&["name", f.number.name()])
        .data_of::<CounterpartyBranchData>()
    }
}

/// Invariants of the card: the number is one of the form, and the branches of a counterparty have
/// different numbers (п. 1 Порядку № 1307: «присвоїти окремий цифровий номер»).
impl CatalogInvariants for CounterpartyBranch {
    type Reading = CardDraft<CounterpartyBranch>;

    fn check(
        card: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = <CounterpartyBranchData as FieldSet>::F;
        let Some(number) = card.data.number.as_deref().map(str::trim) else {
            return Ok(());
        };
        if number.len() > 4 || !digits(number) || number.bytes().all(|b| b == b'0') {
            errors.push(data_error(
                f.number,
                "Номер філії — від 1 до 9999, лише цифри",
            ));
            return Ok(());
        }
        let Some(owner) = card.data.counterparty else {
            return Ok(());
        };
        for other in ctx.catalog_items_of_owner(COUNTERPARTY_BRANCH, &owner.id())? {
            if other.id != card.item.id && number_of(&other)? == number {
                errors.push(data_error(
                    f.number,
                    format!(
                        "Філія № {number} у цього контрагента вже є: «{}». Кожна філія має свій номер",
                        other.name
                    ),
                ));
                break;
            }
        }
        Ok(())
    }
}

/// The number of a branch as its card has it.
fn number_of(branch: &CatalogItem) -> Result<String> {
    let f = <CounterpartyBranchData as FieldSet>::F;
    Ok(branch.data.read_or_default(f.number)?.trim().to_string())
}

/// Declares what a document keeps of the card of a branch when it is drawn up.
pub(crate) fn register_requisites(app: &mut AppBuilder) {
    let f = <CounterpartyBranchData as FieldSet>::F;
    app.party_requisites(PartyRequisites {
        catalog: COUNTERPARTY_BRANCH,
        fixed: vec![f.number.name()],
        dated: Vec::new(),
        fillable: vec![vec![f.address.name()]],
    });
}

/// A branch as the forms name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchName {
    pub name: String,
    pub number: String,
    /// The address, blank if the card has none.
    pub address: String,
}

impl BranchName {
    /// The branch by its card.
    pub fn of(branch: &CatalogItem) -> Result<Self> {
        let f = <CounterpartyBranchData as FieldSet>::F;
        Ok(BranchName {
            name: branch.name.trim().to_string(),
            number: number_of(branch)?,
            address: super::address_text(&branch.data, f.address.name()),
        })
    }

    /// «Спочатку зазначається найменування головного підприємства … та через кому — найменування
    /// такої філії» (Порядок № 1307, п. 1).
    pub fn after(&self, company: &str) -> String {
        format!("{company}, {}", self.name)
    }
}

/// A field with a branch of the counterparty in `cp_field` of the same form.
pub fn branch_ref(name: &str, label: &str, cp_field: &str) -> FieldMeta {
    let f = <CounterpartyBranchData as FieldSet>::F;
    FieldMeta::reference(name, label, COUNTERPARTY_BRANCH).choice(
        ChoiceParam::field(f.counterparty.name(), cp_field)
            .message("Філія «{value}» належить іншому контрагенту"),
    )
}

/// The field of a document with a branch of the counterparty in `cp_field`, taken from the contract
/// in `contract_field` when that is chosen.
pub fn deal_branch_ref(name: &str, label: &str, cp_field: &str, contract_field: &str) -> FieldMeta {
    branch_ref(name, label, cp_field).fill_from(
        contract_field,
        <super::ContractData as FieldSet>::F.branch.name(),
    )
}

/// The branch that a new document of a deal takes while its field is blank: the one of the document
/// it is drawn up for, if that document can name a branch at all (none there means the head
/// company), else the branch that is the party of the contract.
pub fn branch_of_deal(
    ctx: &dyn BoundedReads,
    source: Option<&Document>,
    contract: Option<Ref<Contract>>,
) -> Result<Option<Ref<CounterpartyBranch>>> {
    if let Some(source) = source
        && let Some(field) = ctx.app().document_meta(&source.doc_type).and_then(|m| {
            m.fields
                .iter()
                .find(|f| f.ref_type.as_deref() == Some(COUNTERPARTY_BRANCH))
        })
    {
        return Ok(source.header.get_id(&field.name)?.map(Ref::new));
    }
    let Some(contract) = contract else {
        return Ok(None);
    };
    let card = ctx.catalog_item_of(<Contract as Kind>::CODE, &contract.id())?;
    card.data.read(<super::ContractData as FieldSet>::F.branch)
}
