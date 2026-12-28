//! The hryvnias of the services of «Додаткові витрати на придбання» in the currency of their
//! contract. The document is valued like a receipt (НП(С)БО 21 п. 5, 6): the part of the debt that
//! a paid advance covers at the hryvnias of the advance, the rest at the NBU rate of the date. The
//! form, the posting and the shares of the rows take one valuation.

use module_sdk_ledger::fx::deal_rate_on;
use module_sdk_ledger::kernel::{CurAmount, FxRate};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Currencies, TypedRow, doc_in};
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::math::LinesBase;

use super::model::{AdditionalCosts, AdditionalCostsHeader, CostKind};
use super::{H, kind_of, typed_or_zero, vat_is_credit, writes_events};
use crate::documents::common::{
    Deal, DocumentValuation, Side, UahFigures, VatEvents, deal_balance, load_deal, supply_valuation,
};
use crate::documents::model::ContractCurrencyFields;
use module_sdk_ledger::fx::{RowCur, RowUah};

/// The services of a document in the currency of the contract and in hryvnias.
pub(super) struct Valuation {
    pub deal: Deal,
    pub header: AdditionalCostsHeader,
    pub v: DocumentValuation,
    /// The hryvnias of the services: the debt, the base of the VAT and the VAT.
    pub uah: RowUah,
    /// The VAT is a tax credit; otherwise it is a part of the cost.
    credit: bool,
}

impl Valuation {
    /// The hryvnias that join the cost of the goods.
    pub fn cost_uah(&self) -> Amount {
        if self.credit {
            self.uah.net()
        } else {
            self.uah.total
        }
    }

    /// The same cost in the currency of the contract.
    pub fn cost_cur(&self) -> CurAmount {
        let (net, vat) = (self.header.amount.amount(), self.header.vat.amount());
        self.v.cur(if self.credit { net } else { net + vat })
    }

    /// The tax credit that the posting books, zero without one.
    pub fn credit_uah(&self) -> Amount {
        if self.credit {
            self.uah.vat
        } else {
            Amount::ZERO
        }
    }
}

/// Values the services of the document.
pub(super) fn of(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Valuation> {
    let deal = load_deal(
        ctx,
        doc,
        Side::Supplier,
        H.counterparty.name(),
        H.contract.name(),
    )?;
    let rate = deal_rate_on(ctx, doc.date, &deal)?;
    let header = doc_in::<AdditionalCosts>(doc.clone(), &Currencies::of(ctx))?.header;
    let row = RowCur {
        total: header.amount.amount() + header.vat.amount(),
        vat: header.vat.amount(),
        rate: header.vat_rate,
    };

    let balance = deal_balance(ctx, doc, &deal, Side::Supplier)?;
    let total = CurAmount::new(row.total, rate.currency());
    let v = supply_valuation(ctx, doc, (&deal, Side::Supplier), balance, total, &rate)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let uah = v
        .rows(&rates, &[row], Some(LinesBase::Net))?
        .first()
        .copied()
        .ok_or_else(|| Error::internal("the valuation of one row gave no row"))?;
    Ok(Valuation {
        credit: vat_is_credit(ctx, doc, header.kind)?,
        deal,
        header,
        v,
        uah,
    })
}

/// Whether the services are in a foreign currency of their contract.
pub(super) fn in_currency(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    Ok(kind_of(doc)? == CostKind::Services
        && match doc.header.read(H.contract)? {
            Some(c) => module_sdk_ledger::fx::contract_is_foreign(ctx, &c.id())?,
            None => false,
        })
}

/// The hryvnias that join the cost of the goods, for the shares of the rows. A draft in a currency
/// that cannot be valued yet (a blank row) takes the rate of its date, and nothing without a rate.
pub(super) fn cost_uah(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Amount> {
    if in_currency(ctx, doc)?
        && let Some(valued) = module_sdk_ledger::unless_refused(of(ctx, doc))?
    {
        return Ok(valued.cost_uah());
    }

    // The VAT that is no tax credit is a part of the cost (НП(С)БО 9 п. 9).
    let net = typed_or_zero(doc.header.read_number(H.amount)?);
    let vat = typed_or_zero(doc.header.read_number(H.vat)?);
    let cost = if vat_is_credit(ctx, doc, kind_of(doc)?)? {
        net
    } else {
        net + vat
    };
    let f = ContractCurrencyFields::F;
    match (
        doc.header.read(f.currency_code)?,
        doc.header.read(f.currency_rate)?,
    ) {
        (None, _) => Ok(cost),
        (Some(_), None) => Ok(Amount::ZERO),
        (Some(code), Some(rate)) => {
            let rate = FxRate::entered(code, rate).map_err(|e| Error::validation(e.to_string()))?;
            Ok(rate.convert(CurAmount::new(cost, code))?)
        }
    }
}

/// The event of the tax credit of the services, by its rate.
pub(super) fn supply_event(valued: &Valuation) -> VatEvents {
    let mut events = VatEvents::default();
    if let Some(rate) = valued.header.vat_rate {
        events.add(rate.code(), valued.uah.base, valued.uah.vat);
    }
    events
}

/// The hryvnias that the posting books, for the form (`common::put_uah_vat`).
pub(crate) fn uah_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<UahFigures> {
    if kind_of(doc)? != CostKind::Services {
        return Ok(UahFigures::default());
    }
    let valued = of(ctx, doc)?;
    Ok(UahFigures {
        debt: (!valued.v.total.is_zero()).then_some(valued.v.total_uah),
        events: writes_events(ctx, doc)?.then(|| supply_event(&valued)),
    })
}
