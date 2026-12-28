//! A price fixed in the equivalent of a foreign currency, for both sides of a deal: the contract
//! with a resident is in hryvnias (ЦКУ ст. 524, 533: the obligation is a hryvnia one, the currency
//! only measures it), and the payment is made at the rate of its day. The debt is a hryvnia one,
//! not a monetary item in a foreign currency, so it is not revalued at the balance date. The
//! difference between the supply and the payment is other operating income (719) or expense (949)
//! on the payment date.
//!
//! The prices after are the prices before × the rate of the payment / the rate of the supply. A
//! part of the debt paid as `paid` hryvnias closes `paid / rate of the payment` of the currency, so
//! its difference is `paid × (1 − rate of the supply / rate of the payment)`.

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kernel::{Currency, Exact};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldId, FieldSet, Kind, Ref, TypedRow};

/// The currency of the equivalent of the price in the contract («Валюта еквівалента ціни»; `None`:
/// the price of the contract is no equivalent).
pub(crate) fn currency_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: Option<Ref<Contract>>,
) -> Result<Option<Currency>> {
    let Some(contract) = contract else {
        return Ok(None);
    };
    let Some(card) = ctx.catalog_item_opt(&contract.id())? else {
        return Ok(None);
    };
    if card.catalog_type != <Contract as Kind>::CODE {
        return Ok(None);
    }
    card.data
        .read(<ContractData as FieldSet>::F.price_currency)?
        .map(|currency| module_sdk_ledger::fx::currency(ctx, Some(currency.id())))
        .transpose()
}

/// The rates the price is recalculated by: of the supply and of the payment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rates {
    pub supply: Rate,
    pub payment: Rate,
}

impl Rates {
    /// The rate of the payment is higher: more is paid than was supplied for.
    pub(crate) fn raises(self) -> bool {
        self.payment > self.supply
    }

    /// The price after / the price before: of the whole debt, or of a debt of `total` hryvnias
    /// `paid` of which are paid.
    pub(crate) fn factor(self, paid: Option<Amount>, total: Amount) -> Option<Exact> {
        let (supply, payment) = (
            Exact::new(self.supply.decimal()),
            Exact::new(self.payment.decimal()),
        );
        let Some(paid) = paid else {
            return payment.checked_div(supply);
        };
        // What was paid less what the same currency was supplied for.
        let (paid, total) = (Exact::from(paid), Exact::from(total));
        let difference = paid - paid * supply.checked_div(payment)?;
        (total + difference).checked_div(total)
    }
}

/// The rate of `currency` in the header field `field`, else the rate of the NBU on `on`. An error
/// names the field that lacks a rate.
pub(crate) fn rate<D>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    header: &Row,
    field: FieldId<Rate, D>,
    currency: Currency,
    on: Date,
) -> Result<std::result::Result<Rate, FieldError>> {
    if let Some(rate) = header.read(field)? {
        return Ok(if rate.is_positive() {
            Ok(rate)
        } else {
            Err(field.error("Курс має бути більший за нуль"))
        });
    }
    Ok(module_sdk_ledger::fx::rate_on(ctx, currency.as_str(), on)?
        .map(|r| r.rate)
        .ok_or_else(|| {
            field.error(format!(
                "Немає курсу НБУ {} на {}: завантажте курси або вкажіть курс за договором",
                currency.as_str(),
                module_sdk_ledger::format::date(on)
            ))
        }))
}
