//! What a payment to a supplier is for: the field of an entrepreneur on the general system on a
//! payment from a bank account and from the cash desk (`ByCap<SupplierPaymentBank>`,
//! `ByCap<SupplierPaymentCash>`). The expenses of the book follow it
//! (`crate::calculators::supplier_expense`): an advance is no expense while nothing says what it
//! is for, and a payment for a fixed asset never is (пп. 177.4.5 ПКУ).

use std::marker::PhantomData;

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::extension::{Anchor, Draft, Extension, Read, States};
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::ports::{SupplierPaymentOp, SupplierPaymentView};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{ByCap, CapKind, DocFields, FieldEnum, NoTables};

use crate::domain::payment_matching::Purpose;
use crate::model::status::{Timeline, org_kind};

/// What a payment to a supplier is for.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaidFor {
    #[value(code = "SERVICES", label = "Послуги, роботи, оренда")]
    Services,
    #[value(code = "GOODS", label = "Товари, матеріали")]
    Goods,
    #[value(
        code = "ASSETS",
        label = "Основні засоби, нематеріальні активи, їх поліпшення"
    )]
    Assets,
    #[value(
        code = "UPKEEP",
        label = "Ремонт, страхування, утримання землі, житла, легкового автомобіля"
    )]
    Upkeep,
}

impl PaidFor {
    /// The purpose the payment is matched with.
    pub fn purpose(self) -> Purpose {
        match self {
            PaidFor::Services => Purpose::Services,
            PaidFor::Goods => Purpose::Goods,
            PaidFor::Assets => Purpose::Assets,
            PaidFor::Upkeep => Purpose::Upkeep,
        }
    }
}

/// The module's field on a payment to a supplier.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SupplierPaymentFields {
    #[field(
        label = "За що оплата",
        hint = "Для витрат ФОП на загальній системі. Аванс за послуги — витрата датою оплати; аванс без призначення чекає на надходження; основний засіб, а також ремонт і страхування землі, житла чи легкового автомобіля витратою не є (пп. 177.4.5 ПКУ)",
        visible_when(Condition::field_in(
            SupplierPaymentView::F.operation,
            &[SupplierPaymentOp::SupplierPayment.code()]
        ))
    )]
    pub paid_for: Option<PaidFor>,
}

/// What the payment `doc` is for by the accountant's word.
pub fn purpose_of(doc: &Document) -> Result<Option<Purpose>> {
    Ok(doc
        .ext_draft::<SupplierPaymentFields>()
        .strict()?
        .paid_for
        .map(PaidFor::purpose))
}

/// The extension on the payments of the capability `C`.
pub struct PurposeOfSupplierPayment<C>(PhantomData<fn() -> C>);

impl<C: CapKind<View = SupplierPaymentView>> Extension for PurposeOfSupplierPayment<C> {
    type On = ByCap<C>;
    type Fields = SupplierPaymentFields;
    type Tables = NoTables;
    const ANCHOR: Anchor = Anchor::After(SupplierPaymentView::F.operation.name());

    /// The field is for an entrepreneur on the general system on the date of the payment.
    fn states(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        out: &mut States<Self>,
    ) -> Result<()> {
        if on.view.operation != Some(SupplierPaymentOp::SupplierPayment) {
            return Ok(());
        }
        let timeline = Timeline::load(r, &on.doc.org)?;
        let general = timeline.general_on(on.doc.date);
        let fop = org_kind(r, &on.doc.org)? != OrgKind::Legal;
        if !(general && fop) {
            out.state(
                SupplierPaymentFields::F.paid_for.name(),
                FieldState::hidden(),
            );
        }
        Ok(())
    }
}
