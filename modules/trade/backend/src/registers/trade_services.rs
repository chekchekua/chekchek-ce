//! Register `trade.services` «Придбання і постачання послуг (мінімальна база ПДВ)»: the
//! services bought and resold, read by the calculator `trade.min_base` (п. 188.1 ПКУ).

use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldEnum, Ref, RegisterRecord};
use serde::{Deserialize, Serialize};

use crate::documents::model::FreeServicePurpose;

/// The operation of a movement of `trade.services` (the dimension `side`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceSide {
    /// A purchase of a service, which sets the minimum base for its later sales.
    #[value(code = "PURCHASE", label = "Придбання")]
    Purchase,
    /// A sale of the service.
    #[value(code = "SALE", label = "Постачання")]
    Sale,
}

/// Turnover register of the services bought and resold (`side` = `PURCHASE` / `SALE`, the amount
/// without VAT in UAH). The purchase receipts and sales of a VAT payer write their service lines
/// into it, and the calculator `trade.min_base` watches it. So posting, unposting, editing or
/// redating a purchase of a service recalculates the minimum base of its later sales: the result
/// depends on the documents and their dates, not on the order they were entered in. The register
/// definition is generated from the record.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "trade.services",
    label = "Придбання і постачання послуг (мінімальна база ПДВ)",
    turnover
)]
pub struct ServiceMove {
    #[dim(label = "Послуга")]
    pub item: Ref<Item>,
    #[dim(label = "Операція")]
    pub side: ServiceSide,
    #[resource(label = "Кількість")]
    pub qty: Qty,
    #[resource(label = "Сума без ПДВ, грн")]
    pub amount: Amount,
}

/// Register code.
pub const SERVICES_REGISTER: &str = ServiceMove::CODE;

/// The data for the check that a sold service line keeps in the attributes of its movement
/// (`attrs`): the VAT rate of the line, its exemption from the minimum base and the purpose of a
/// free service (blank if none). All three keys are always written. The register attributes are
/// read as one structure: a key the structure does not know, or a rate that is not a rate, fails
/// the read with error 1008, so a line is never returned without the check.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceSaleData {
    #[serde(default, with = "module_sdk_ledger::vat::attrs::blank_rate")]
    pub rate: Option<module_sdk_ledger::vat::VatRate>,
    #[serde(default)]
    pub exempt: String,
    /// The purpose code of a service provided free of charge ([`FreeServicePurpose`]); blank if the
    /// service is not free. Read by [`ServiceSaleData::purpose`].
    #[serde(default)]
    purpose: String,
    /// The receipt a resold service was bought by, if the row names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purchase: Option<Id>,
}

impl ServiceSaleData {
    /// The purpose of the line's free service (none if the service is sold at its price). A code
    /// that names no purpose is an error, not a silent 949.
    pub fn purpose(&self) -> Result<Option<FreeServicePurpose>> {
        if self.purpose.is_empty() {
            return Ok(None);
        }
        FreeServicePurpose::parse(&self.purpose)
            .map(Some)
            .ok_or_else(|| {
                Error::internal(format!(
                    "рух послуги з невідомим призначенням безоплатного надання «{}»",
                    self.purpose
                ))
            })
    }

    /// The data of a stored movement (blank if it has none). Data that cannot be read give error
    /// 1008.
    pub fn of(attrs: Option<&Value>) -> Result<Self> {
        module_sdk_ledger::registers::attrs::register_attrs(attrs)
    }
}

impl module_sdk_ledger::registers::attrs::RegisterAttrs for ServiceSaleData {
    const REGISTER: &'static str = SERVICES_REGISTER;
}

/// Definition of [`SERVICES_REGISTER`].
pub fn def() -> RegisterDef {
    ServiceMove::register_def()
}

/// The movement of a purchased service line (its base for later sales of the service): the
/// amount without VAT in UAH.
pub fn service_purchase(item: Ref<Item>, qty: Qty, net: Amount) -> Option<RegMovement> {
    qty.is_positive().then(|| {
        ServiceMove {
            item,
            side: ServiceSide::Purchase,
            qty,
            amount: net,
        }
        .receipt()
    })
}

/// The movement of a sold service line with the data of the check (rate, exemption).
pub fn service_sale(
    item: Ref<Item>,
    qty: Qty,
    net: Amount,
    rate: Option<module_sdk_ledger::vat::VatRate>,
    exempt: &str,
    purpose: Option<FreeServicePurpose>,
    purchase: Option<Id>,
) -> RegMovement {
    let data = ServiceSaleData {
        rate,
        exempt: exempt.to_string(),
        purpose: match purpose {
            Some(p) => p.code().to_string(),
            None => String::new(),
        },
        purchase,
    };
    let mv = ServiceMove {
        item,
        side: ServiceSide::Sale,
        qty,
        amount: net,
    }
    .expense();
    mv.attrs(module_sdk_ledger::registers::attrs::to_value(&data))
}
