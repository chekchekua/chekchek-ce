//! What a module reads from a payment to a supplier: the target of an extension of the money
//! documents (`mod-fop`: what the payment is for, which decides whether and when it is an expense
//! of an entrepreneur on the general system).

use crate::accounting::caps::Cap;
use crate::accounting::cash::HolderKind;
use crate::typed::{DocFields, FieldEnum};

/// The operation of a payment as [`SupplierPaymentView`] reads it: only «Оплата постачальнику»;
/// any other operation reads as blank.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SupplierPaymentOp {
    #[value(code = "SUPPLIER_PAYMENT", label = "Оплата постачальнику")]
    SupplierPayment,
}

/// Whether a payment pays a supplier.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SupplierPaymentView {
    #[field(label = "Вид операції")]
    pub operation: Option<SupplierPaymentOp>,
}

crate::cap_kind!(
    /// A bank payment seen through [`SupplierPaymentView`].
    pub SupplierPaymentBank = Cap::MoneyPayment(HolderKind::Bank), view = SupplierPaymentView
);

crate::cap_kind!(
    /// A cash payment seen through [`SupplierPaymentView`].
    pub SupplierPaymentCash = Cap::MoneyPayment(HolderKind::Cash), view = SupplierPaymentView
);
