//! Posting of «Митна декларація (імпорт)»: the duty and excise (and, for a non-payer, the VAT) go
//! into the cost of the receipt's batch; for a VAT payer the import VAT is Dt 641 Ct 377 with its
//! movements of `trade.customs_vat` by rate (see the documentation of the type).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::kernel::FxRate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Currencies, Doc, Ref, RegisterRecord, doc_in};
use module_sdk_ledger::vat::VatRates;

use super::model::{CustomsDeclaration, CustomsDeclarationHeader, CustomsGoodsRow};
use super::{
    RowValues, basis, customs_account, fx_rate, missing_rate_text, row_amounts, row_vat_rate,
};
use crate::documents::common::{Deal, GOODS, Side, line_no, load_deal};
use crate::domain::customs::CustomsAmounts;
use crate::model::items::Resolver;
use crate::registers::customs_vat::CustomsVatMove;

/// Code of the VAT in the `tax` catalog (subconto of 641).
const VAT_TAX: &str = "vat";

/// Where the duty and the excise of the rows of a receipt go: the warehouse of its batch.
struct Place {
    warehouse: Id,
    /// The currency of the contract of the receipt — one for the declaration.
    currency: String,
    /// The duty and the excise join the cost of the batch when both the goods and the declaration
    /// are there — on the date of the receipt when the declaration is earlier, for each receipt
    /// of the declaration its own (the tax credit stays on the date of the declaration, п. 187.8,
    /// 198.2 ПКУ).
    capitalized_at: Option<Moment>,
}

impl Place {
    fn of(ctx: &PostingCtx<'_>, doc: &Document, receipt: &Id, field: &str) -> Result<Place> {
        let b = basis(ctx, ctx.document(receipt)?)?;
        let warehouse = b
            .warehouse
            .map(|w| w.id())
            .ok_or_else(|| Error::field(field, "У документі надходження не вказано склад"))?;
        let at = b.receipt.moment();
        Ok(Place {
            warehouse,
            currency: b.currency,
            capitalized_at: (at > doc.moment()).then_some(at),
        })
    }
}

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let typed = doc_in::<CustomsDeclaration>(doc.clone(), &Currencies::of(ctx))?;
    let rows = &typed.tables.goods;
    let posting = Posting::of(ctx, doc, &typed)?;
    let mut set = MovementSet::new();

    let mut by_rate: BTreeMap<String, CustomsAmounts> = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let vat_rate = row_vat_rate(&posting.rates, row.vat_rate)?;
        let amounts = row_amounts(
            &posting.rates,
            RowValues::of_row(row),
            posting.rate,
            &vat_rate,
        )?;
        posting.goods_cost(&mut set, row, &amounts, line_no(i))?;
        *by_rate.entry(vat_rate).or_default() += amounts;
    }
    if posting.payer {
        posting.import_vat(&mut set, &by_rate)?;
    }

    Ok(set)
}

/// The places of the receipts of the rows: the goods of several of one foreign contract (the
/// invariants).
fn places(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    rows: &[CustomsGoodsRow],
) -> Result<BTreeMap<Id, Place>> {
    let mut places = BTreeMap::new();
    for (i, row) in rows.iter().enumerate() {
        let id = row.receipt.id();
        if let Entry::Vacant(slot) = places.entry(id) {
            let field = format!("{GOODS}[{i}].{}", CustomsGoodsRow::F.receipt.name());
            slot.insert(Place::of(ctx, doc, &id, &field)?);
        }
    }
    Ok(places)
}

/// The posting of a declaration: what its rows share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    places: BTreeMap<Id, Place>,
    /// The rate of the currency of the receipts.
    rate: FxRate,
    /// The settlements with the customs.
    deal: Deal,
    account: Account,
    res: Resolver,
    chart: Chart,
    /// The organization is a VAT payer on the date of the declaration.
    payer: bool,
    /// The number of the declaration.
    number: String,
    rates: VatRates,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(
        ctx: &'a PostingCtx<'c>,
        doc: &Document,
        typed: &Doc<CustomsDeclaration>,
    ) -> Result<Self> {
        let rows = &typed.tables.goods;
        let places = places(ctx, doc, rows)?;
        let currency = rows
            .first()
            .and_then(|r| places.get(&r.receipt.id()))
            .map(|p| p.currency.clone())
            .ok_or_else(|| Error::field(GOODS, "Додайте рядок товарів"))?;
        // With no rate at all, this is the error of the field «Курс» (the invariants report it
        // first, with the other errors of the declaration).
        let rate = fx_rate(ctx, &currency, doc.date)?.ok_or_else(|| {
            Error::field(
                CustomsDeclarationHeader::F.rate.name(),
                missing_rate_text(&currency, doc.date),
            )
        })?;
        let deal = load_deal(
            ctx,
            doc,
            Side::Supplier,
            CustomsDeclarationHeader::F.counterparty.name(),
            "contract",
        )?;
        Ok(Posting {
            ctx,
            places,
            rate,
            deal,
            account: customs_account(typed.header.customs_account.as_ref()),
            res: Resolver::for_posting(ctx)?,
            chart: ctx.chart()?,
            payer: ctx.is_vat_payer(&doc.org, doc.date)?,
            number: typed.header.declaration_number.trim().to_string(),
            rates: VatRates::on(ctx, doc.date)?,
        })
    }

    /// The payments of a row that go into the cost of the batch of its receipt: the duty and the
    /// excise, and for a non-payer the VAT.
    fn goods_cost(
        &self,
        set: &mut MovementSet,
        row: &CustomsGoodsRow,
        a: &CustomsAmounts,
        line: i64,
    ) -> Result<()> {
        let item = row.item.id();
        let receipt = row.receipt.id();
        let Place {
            warehouse,
            capitalized_at,
            ..
        } = &self.places[&receipt];
        // The duty joins the cost of the batch on the stock account of the item's kind.
        let stock = match self.res.accounts(self.ctx, &item)?.stock {
            Some(code) => Account::parse(&code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };

        let mut payments = vec![
            (a.duty, "Ввізне мито"),
            (a.excise, "Акцизний податок при ввезенні товарів"),
        ];
        if !self.payer {
            payments.push((
                a.vat,
                "ПДВ при ввезенні товарів (неплатник ПДВ — у собівартість)",
            ));
        }
        for (sum, what) in &payments {
            let e = GlEntry::between(stock.clone(), self.account.clone(), *sum)
                .dr_by_kind(&self.chart, [("item", item), ("warehouse", *warehouse)])
                .cr_subs(self.deal.parties())
                .content(format!("{what}, МД {}", self.number));
            set.entry(match capitalized_at {
                Some(m) => e.at(*m),
                None => e,
            });
        }

        let capitalized: Amount = payments.iter().map(|(sum, _)| *sum).sum();
        if !capitalized.is_zero() {
            let mv = RegMovement::receipt("stock")
                .dim("warehouse", *warehouse)
                .dim("item", item)
                .dim("batch", receipt)
                .amount("amount", capitalized)
                .line(line);
            set.movement(match capitalized_at {
                Some(m) => mv.at(*m),
                None => mv,
            });
        }
        Ok(())
    }

    /// The import VAT of a payer by rate: the tax credit of the declaration.
    fn import_vat(
        &self,
        set: &mut MovementSet,
        by_rate: &BTreeMap<String, CustomsAmounts>,
    ) -> Result<()> {
        let vat_tax = self.ctx.require_catalog_by_code("tax", VAT_TAX)?;
        for (rate, a) in by_rate {
            set.entry(
                GlEntry::between(
                    module_sdk_ledger::acc::TAXES.account(),
                    self.account.clone(),
                    a.vat,
                )
                .dr_subs([vat_tax.id])
                .cr_subs(self.deal.parties())
                .content(format!("ПДВ при ввезенні товарів, МД {}", self.number)),
            );
            set.movement(
                CustomsVatMove {
                    customs: Ref::new(self.deal.counterparty),
                    declaration: self.number.clone(),
                    rate: rate.clone(),
                    customs_value: a.customs_value,
                    duty: a.duty,
                    base: a.base,
                    vat: a.vat,
                }
                .receipt(),
            );
        }
        Ok(())
    }
}
