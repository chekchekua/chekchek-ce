//! The typical price of an item card in the currency and with the VAT of a document.
//!
//! The card holds one number (`item.defaultPrice`) with its currency (`priceCurrency`, blank: the
//! hryvnia) and whether it contains VAT (`priceVat`). A document states its prices in the currency
//! of its contract and with or without VAT, so a price put into it as it stands turns 1 000 hryvnias
//! into 1 000 dollars or charges VAT on a price that has it (ЦКУ ст. 632: the price is the one the
//! parties agreed; п. 188.1 ПКУ: the base is the price without VAT). [`item_price`] is the only
//! conversion; the price is an offer, the accountant may type another one.

use chrono::NaiveDate;
use kernel::{Currency, Exact, Percent, Price};

use super::item::ItemData;
use crate::accounting::fx;
use crate::accounting::vat::{VatRates, item_rate};
use crate::catalog::CatalogItem;
use crate::error::Result;
use crate::posting::BoundedReads;
use crate::typed::{FieldEnum, TypedRow};

/// Whether the typical price of a card contains VAT (`item.priceVat`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PriceVat {
    #[value(code = "INCLUDED", label = "Ціна з ПДВ")]
    Included,
    #[value(code = "EXCLUDED", label = "Ціна без ПДВ")]
    Excluded,
}

/// The prices a caller needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceTerms {
    /// The date of the NBU rate and of the VAT rate.
    pub date: NaiveDate,
    pub currency: Currency,
    /// Whether the prices contain VAT; `None` if the seller charges none, and then the price is the
    /// one of the card.
    pub vat: Option<PriceVat>,
}

/// The typical price of the card on the terms of the document (`None` if the card has no price, or
/// there is no NBU rate to convert it). A card that does not say whether its price contains VAT
/// gives it as it stands.
pub fn item_price(
    ctx: &dyn BoundedReads,
    card: &CatalogItem,
    terms: PriceTerms,
) -> Result<Option<Price>> {
    let f = ItemData::F;
    let Some(price) = card.data.read(f.default_price)? else {
        return Ok(None);
    };

    let mut value = Exact::from(price);
    let of_card = fx::currency(
        ctx,
        card.data.read(f.typical_price_currency)?.map(|c| c.id()),
    )?;
    if of_card != terms.currency {
        let Some(converted) = in_currency(ctx, value, of_card, terms)? else {
            return Ok(None);
        };
        value = converted;
    }

    let vat = (card.data.read(f.price_vat)?, terms.vat);
    let Some(converted) = with_vat(ctx, card, value, vat, terms.date)? else {
        return Ok(None);
    };
    Ok(Some(converted.to_price()))
}

/// The value in another currency through the hryvnia, at the NBU rates of the date.
fn in_currency(
    ctx: &dyn BoundedReads,
    value: Exact,
    from: Currency,
    terms: PriceTerms,
) -> Result<Option<Exact>> {
    let (Some(from), Some(to)) = (
        fx::fx_rate_on(ctx, from, terms.date)?,
        fx::fx_rate_on(ctx, terms.currency, terms.date)?,
    ) else {
        return Ok(None);
    };
    Ok((value * Exact::from(from.rate())).checked_div(Exact::from(to.rate())))
}

/// The value with or without VAT at the rate of the item (`vat`: of the card, of the document).
fn with_vat(
    ctx: &dyn BoundedReads,
    card: &CatalogItem,
    value: Exact,
    vat: (Option<PriceVat>, Option<PriceVat>),
    date: NaiveDate,
) -> Result<Option<Exact>> {
    let (Some(of_card), Some(of_document)) = vat else {
        return Ok(Some(value));
    };
    if of_card == of_document {
        return Ok(Some(value));
    }
    let rates = VatRates::on(ctx, date)?;
    // An exempt item bears no VAT: its price is the same with it and without it.
    let Some(rate) = rates.percent(item_rate(card, &rates)?) else {
        return Ok(Some(value));
    };
    // The price with VAT as a multiple of the one without it: 1,2 at 20 %.
    let factor = Exact::from(Percent::HUNDRED) + Exact::from(rate);
    Ok(match of_document {
        PriceVat::Included => Some(value * factor),
        PriceVat::Excluded => value.checked_div(factor),
    })
}
