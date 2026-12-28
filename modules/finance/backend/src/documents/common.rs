//! What several documents share: the contract field of the two lease documents, the lease
//! contract of a document and the check of its kind (an organization that is the lessee).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

use crate::extensions::contract::ContractTerms;
use crate::model::contract::{self, FinContract};
use crate::model::fin_kind::FinKind;

/// Why a stake cannot be paid back to a nonresident: the payment above the contribution is equated to
/// dividends (ПКУ пп. 14.1.49), and the company is the tax agent (п. 141.4).
pub(crate) const NONRESIDENT_STAKE: &str = "учасник — нерезидент: податок на доходи нерезидента з виплати частки (пп. 14.1.49, п. 141.4 ПКУ) програма не рахує, введіть операцію «Ручною операцією»";

/// The field «Договір оренди»: a lease where the organization is the lessee. The operating lease
/// comes first, so a contract created from the field gets it (`catalog.new` takes the first allowed
/// value), which suits the common case of a rented office or warehouse.
pub(crate) fn lease_contract(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(
            ContractTerms::F.fin_kind.name(),
            &[
                FinKind::LeaseInOperating.code(),
                FinKind::LeaseInFinance.code(),
            ],
        )
        .message(
            "Договір «{value}» не є договором оренди, де організація — орендар: оберіть вид «Фінансова оренда (лізинг) — орендар» або «Операційна оренда — орендар»",
        ),
    )
}

/// The document's contract with financial terms, `None` if it has none.
pub(crate) fn lease(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: Option<Ref<module_sdk_ledger::kinds::Contract>>,
) -> Result<Option<FinContract>> {
    match contract {
        Some(r) => contract::load(ctx, &r.id()),
        None => Ok(None),
    }
}

/// A lease document needs a lease where the organization is the lessee.
pub(crate) fn check_kind(c: Option<&FinContract>, field: &str, errors: &mut Vec<FieldError>) {
    let Some(c) = c else { return };
    match c.kind {
        FinKind::LeaseInFinance | FinKind::LeaseInOperating => {}
        FinKind::LoanReceived
        | FinKind::AidReceived
        | FinKind::LoanIssued
        | FinKind::AidIssued
        | FinKind::Deposit
        | FinKind::LeaseOutOperating => errors.push(FieldError::new(
            field,
            format!(
                "Договір «{}» — {}: визнання й повернення оренди оформлюють за договором оренди, де організація — орендар",
                c.name,
                c.kind.label_lower()
            ),
        )),
    }
}
