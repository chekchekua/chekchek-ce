//! The posting of «Надходження необоротних активів»: the taxes withheld from a seller who is a natural
//! person, the cost of the assets and the VAT against the debt to the supplier, the offset of the
//! advance paid, the settlements and the VAT events.

use module_sdk_ledger::acc;
use module_sdk_ledger::fx::{DocumentValuation, RowCur, RowUah};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref};
use module_sdk_ledger::vat::math::LinesBase;
use module_sdk_ledger::vat::{VatEvent, VatRates};
use module_sdk_ledger::{movable_sale, movable_sale::SaleStatement};
use module_sdk_ledger::{
    settlements,
    settlements::{Deal, SettlementAccounts, SettlementMove, Side, with_cur},
};

use super::{ReceiptHeader, ReceiptLine, ReceiptTables};
use crate::documents::common::{
    UahLine, counterparty_is_vat_payer, line_vats, row_card, row_error, valuation_of,
    vat_events_by_rate,
};
use crate::model::AssetCard;
use crate::queries::state::{self, Usage};

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let purchase = Purchase::read(ctx, doc)?;

    let price = purchase.rows.iter().map(|r| r.total).sum();
    let withheld = purchase.withheld(ctx, doc, price)?;
    let valued = purchase.value(ctx, price - withheld.total)?;

    let mut set = MovementSet::new();
    purchase.post_rows(&mut set, &valued);
    for entry in withheld.entries {
        set.entry(entry);
    }
    purchase.post_settlements(&mut set, &valued);
    purchase.post_vat_events(&mut set, &valued);
    Ok(set)
}

/// The deal of the receipt.
struct Purchase {
    deal: Deal,
    accounts: SettlementAccounts,
    /// 631, or 632 for a nonresident supplier (Інструкція № 291, рах. 63).
    payable: Account,
    vat: Vat,
    rates: VatRates,
    cards: Vec<AssetCard>,
    /// The prices of the assets and their VAT in the currency of the contract.
    rows: Vec<RowCur>,
}

/// The VAT in the price. A supplier who is not a VAT payer puts none into it (п. 198.6 ПКУ; a
/// nonresident never is one, п. 201.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Vat {
    NotCharged,
    /// The organization is a VAT payer, so the VAT is a tax credit (п. 198.1 ПКУ).
    Credited,
    /// The VAT cannot be recovered and is part of the initial cost (П(С)БО 7 п. 8).
    InCost,
}

/// The deal in hryvnias.
struct Valued {
    valuation: DocumentValuation,
    rows: Vec<RowUah>,
}

/// The ПДФО and the military levy of a seller who is a natural person.
#[derive(Default)]
struct Withheld {
    entries: Vec<GlEntry>,
    total: Amount,
}

impl Purchase {
    fn read(ctx: &PostingCtx<'_>, doc: &Document) -> Result<Self> {
        let org = ctx.org();
        let header = ReceiptHeader::read(&doc.header)?;
        let lines = doc.table(ReceiptTables::F.assets)?;
        let charged = counterparty_is_vat_payer(ctx, Some(header.counterparty), doc.date)?;
        let vat = if !charged {
            Vat::NotCharged
        } else if ctx.is_vat_payer(&org, doc.date)? {
            Vat::Credited
        } else {
            Vat::InCost
        };
        let rates = VatRates::on(ctx, doc.date)?;

        let (counterparty, contract) = (header.counterparty.id(), header.contract.id());
        let accounts = SettlementAccounts::for_org(ctx, &org, doc.date)?;
        let contract_card = ctx.catalog_item_of(Contract::CODE, &contract)?;
        let deal = settlements::deal::deal_of(ctx, counterparty, &contract_card)?;
        let payable = Account::parse(
            accounts.supplier_account(deal.foreign_accounts()),
            &ctx.chart()?,
        )?;

        // The VAT of each rate is computed on the total cost without VAT at that rate (in the
        // contract currency; the VAT in hryvnias on the base in hryvnias,
        // `module_sdk_ledger::fx::DocumentValuation::rows`).
        let mut cards = Vec::with_capacity(lines.len());
        let mut rows = Vec::with_capacity(lines.len());
        for ((i, line), line_vat) in lines
            .iter()
            .enumerate()
            .zip(line_vats(&rates, &lines, charged))
        {
            let card = row_card(ctx, &org, i, line.asset)?;
            let usage = state::usage(ctx, &org, card.id, ctx.at())?;
            if let Some(message) = not_receivable(&card, &usage) {
                return Err(row_error(i, ReceiptLine::F.asset.name(), message));
            }
            cards.push(card);
            rows.push(RowCur {
                total: line.amount + line_vat,
                vat: line_vat,
                rate: Some(line.vat_rate),
            });
        }
        Ok(Purchase {
            deal,
            accounts,
            payable,
            vat,
            rates,
            cards,
            rows,
        })
    }

    fn parties(&self) -> [Id; 2] {
        [self.deal.counterparty, self.deal.contract]
    }

    /// The taxes of a seller who is a natural person (п. 173.3 ПКУ): Дт 631 (632 for a nonresident)
    /// Кт 641 / 642 on the date of the purchase. The debt to the seller is the price less these
    /// taxes (the contract is in hryvnias: the invariants reject a foreign-currency one).
    fn withheld(&self, ctx: &PostingCtx<'_>, doc: &Document, price: Amount) -> Result<Withheld> {
        let taxes = movable_sale::withholding(
            ctx,
            &ctx.org(),
            doc.date,
            Some(Ref::new(self.deal.counterparty)),
            &doc.header,
            price,
        )?;
        let taxes = match taxes {
            None => return Ok(Withheld::default()),
            Some(Err(incomplete)) => {
                let (field, message) = incomplete.field_message();
                return Err(Error::field(field, message));
            }
            Some(Ok(taxes)) => taxes,
        };
        let statement = SaleStatement::of_header(&doc.header)?
            .ok_or_else(|| Error::internal("the statement of the seller is gone"))?;
        Ok(Withheld {
            entries: movable_sale::entries(
                ctx,
                &taxes,
                self.payable.code(),
                self.parties(),
                statement.property,
                &doc.number,
            )?,
            total: taxes.pdfo + taxes.military_levy,
        })
    }

    /// The debt `due` in hryvnias: the part covered by an advance paid is at the hryvnias of that
    /// advance, the rest at the NBU rate of the date (НП(С)БО 21 п. 5, 6).
    fn value(&self, ctx: &PostingCtx<'_>, due: Amount) -> Result<Valued> {
        let balance = settlements::balance(
            ctx,
            Ref::new(self.deal.counterparty),
            Ref::new(self.deal.contract),
            Side::Supplier,
        )?;
        let valuation = valuation_of(ctx, (&self.deal, Side::Supplier), balance, due)?;
        let base = (self.vat != Vat::NotCharged).then_some(LinesBase::Net);
        let rows = valuation.rows(&self.rates, &self.rows, base)?;
        Ok(Valued { valuation, rows })
    }

    /// The initial cost of each asset, and its VAT if it is a tax credit.
    fn post_rows(&self, set: &mut MovementSet, valued: &Valued) {
        for ((card, row), uah) in self.cards.iter().zip(&self.rows).zip(&valued.rows) {
            let (cost, cost_cur) = match self.vat {
                Vat::Credited => (uah.net(), row.net()),
                Vat::NotCharged | Vat::InCost => (uah.total, row.total),
            };
            set.entry(with_cur(
                GlEntry::between(
                    card.class.capital_account.account(),
                    self.payable.clone(),
                    cost,
                )
                .dr_subs([card.id])
                .cr_subs(self.parties())
                .content(format!("Надходження {}", card.title())),
                false,
                valued.valuation.cur(cost_cur),
            ));
            if self.vat == Vat::Credited && !uah.vat.is_zero() {
                set.entry(with_cur(
                    GlEntry::between(acc::TAX_CREDIT.account(), self.payable.clone(), uah.vat)
                        .dr_subs(self.parties())
                        .cr_subs(self.parties())
                        .content(format!("ПДВ (податковий кредит) за {}", card.title())),
                    false,
                    valued.valuation.cur(row.vat),
                ));
            }
        }
    }

    /// The debt to the supplier, and the offset of an advance paid earlier: Dt 631 (632) Ct 371 for
    /// min(advance, amount due) at the hryvnias of the advance.
    fn post_settlements(&self, set: &mut MovementSet, valued: &Valued) {
        if let Some(offset) = settlements::offset_advance_valued(
            Side::Supplier,
            &self.accounts,
            &self.deal,
            valued.valuation.offset,
            "Залік авансу, виданого постачальнику",
        ) {
            set.entry(offset);
        }
        set.movement(
            SettlementMove::of(&self.deal, Side::Supplier)
                .valued(valued.valuation.valued())
                .vat(valued.rows.iter().map(|u| u.vat).sum())
                .movement(),
        );
    }

    fn post_vat_events(&self, set: &mut MovementSet, valued: &Valued) {
        if self.vat != Vat::Credited {
            return;
        }
        let bases: Vec<UahLine> = self
            .rows
            .iter()
            .zip(&valued.rows)
            .map(|(row, uah)| UahLine {
                net: uah.base,
                rate: row.rate,
            })
            .collect();
        for (rate, gross, vat) in vat_events_by_rate(&self.rates, &bases) {
            set.movement(
                VatEvent::credit("SHIPMENT")
                    .party(self.deal.counterparty, self.deal.contract)
                    .amounts(gross, vat)
                    .rate(&self.rates, &rate)
                    .movement(),
            );
        }
    }
}

/// Why nothing more can be received for the asset. An asset in use may receive capital investments
/// of its improvement (П(С)БО 7 п. 14): they are added to its cost by «Поліпшення (модернізація)
/// необоротних активів».
fn not_receivable(card: &AssetCard, usage: &Usage) -> Option<String> {
    if usage.held_for_sale.is_some() {
        return Some(format!("{} утримується для продажу", card.title()));
    }
    match (usage.in_use, usage.disposed) {
        (false, Some((on, _))) => Some(format!(
            "{} вибув {}; оприбуткуйте новий об'єкт окремою карткою",
            card.title(),
            module_sdk_ledger::kernel::format_date_ua(on)
        )),
        (true, _) | (false, None) => None,
    }
}
