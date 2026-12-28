//! «Продаж товарів комітента» (`consignment.goods_sale`): we, the commission agent, sell the goods
//! of a committent in our own name (ЦКУ ст. 1011).
//!
//! * The proceeds: Дт 361 Кт 702 (an advance of the buyer is offset, Дт 681 Кт 361), and the VAT on
//!   them, Дт 702 Кт 641 / 643: we are the seller for the buyer (п. 189.4 ПКУ).
//! * They are not our income: what the committent gets goes off them, Дт 704 Кт 685 (Інструкція
//!   № 291, субрах. 704; НП(С)БО 15 п. 6.2), and its VAT, credited by its tax invoice, joins the
//!   debt, Дт 644 Кт 685 ([`super::committent`]).
//! * Кт 024 at the value the goods were taken for.
//! * A price other than that of the receipt changes the compensation of the committent's supply
//!   (`vat_events` IN `PRICE_INCREASE` / `RETURN`, п. 192.1 ПКУ): its adjustment follows.
//! * `consignment.committent_sales` keeps the goods until «Звіт комітентові».

/// Print forms of the document.
pub mod print {
    pub mod goods_sale_waybill;
}
mod posting;

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::PartyRole;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, Ref, TypedRow,
};

use module_sdk_ledger::settlements::register;
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::supply::{self, SellerCap};

use super::codes::GoodsSale;
use super::committent::{Committent, check_tax_system};
use super::common::{
    A, G, GoodsItem, PricedAmounts, Prices, check_goods, check_hryvnia, draft_rate,
    goods_line_draft, priced_row, prices_of_doc,
};
use crate::registers::committent_sales::CommittentSalesRecord;

module_sdk_ledger::typed_document!(
    GoodsSale => header = GoodsSaleHeader, tables = GoodsSaleTables, totals = GoodsSaleTotals
);

/// The header of «Продаж товарів комітента».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsSaleHeader {
    /// The buyer, the deal party; filled from the contract while blank.
    #[field(
        label = "Покупець",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = PartyRole::BUYER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = crate::documents::common::buyer_contract(Self::F.counterparty.name())
    )]
    pub contract: Ref<Contract>,
    /// The owner of the goods.
    #[field(
        label = "Комітент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.committent_contract.name()),
        party(role = crate::model::roles::COMMITTENT)
    )]
    pub committent: Ref<Counterparty>,
    #[field(
        label = "Договір комісії",
        ctor = crate::documents::committent::committent_contract(Self::F.committent.name())
    )]
    pub committent_contract: Ref<Contract>,
}

/// A row of goods sold at the price of the buyer.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsSaleLine {
    #[field(flatten)]
    pub goods: GoodsItem,
    #[field(
        label = "Ціна продажу",
        hint = "Ціна для покупця; з ПДВ чи без — за полем договору з покупцем «Ціни»"
    )]
    pub price: Option<Price>,
    #[field(flatten)]
    pub amounts: PricedAmounts,
    #[field(
        label = "Вживаний товар",
        derived(crate::documents::derived::USED_GOODS, &["item", "committentContract"]),
        hint = "Береться з прийняття на комісію. Для вживаного товару від неплатника ПДВ база ПДВ — лише винагорода комісіонера (п. 189.3 ПКУ)"
    )]
    pub used: bool,
}
priced_row!(GoodsSaleLine);
goods_line_draft!(GoodsSaleLineDraft);

/// The tables of «Продаж товарів комітента».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct GoodsSaleTables {
    #[table(label = "Товари")]
    pub goods: Vec<GoodsSaleLine>,
}

/// The totals of «Продаж товарів комітента».
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct GoodsSaleTotals {
    #[field(label = "Разом", default)]
    pub total: Amount,
    #[field(label = "ПДВ", default)]
    pub vat: Amount,
}

/// «Продаж товарів комітента».
pub struct GoodsSaleType;

impl DocumentType for GoodsSaleType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            GoodsSale::CODE,
            "Продаж товарів комітента",
            "Продажі товарів комітентів",
        )
        .moves(&[
            CommittentSalesRecord::CODE,
            "settlements",
            VatEventRecord::CODE,
        ])
        .capability(Cap::Supply(Side::Customer))
        .capability(Cap::VatFirstEvent(Side::Customer))
        .number_prefix("ПТМ-")
        .printable()
        .header_of::<GoodsSaleHeader>()
        .tables_of::<GoodsSaleTables>()
        .totals_of::<GoodsSaleTotals>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let (total, vat) = recalc(ctx, doc)?;
        let t = GoodsSaleTotals::F;
        doc.totals.write(t.total, total);
        doc.totals.write(t.vat, vat);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Whether our fee is the whole base of a used row: the committent of a draft without one pays VAT.
fn fee_is_the_base(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<bool> {
    let f = GoodsSaleHeader::F;
    let (Some(cp), Some(contract)) = (
        doc.header.read(f.committent)?,
        doc.header.read(f.committent_contract)?,
    ) else {
        return Ok(false);
    };
    Ok(Committent::on(ctx, &doc.org, doc.date, cp, contract)?.fee_is_the_base(true))
}

/// The rows with their VAT; a used row whose base is our fee bears none. Returns `(total with VAT,
/// VAT)`.
fn recalc(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
) -> Result<(Amount, Amount)> {
    let prices = prices_of_doc(ctx, doc, GoodsSaleHeader::F.contract)?;
    let without_vat = fee_is_the_base(ctx, doc)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let f = GoodsSaleLine::F;
    let mut rows = std::mem::take(doc.rows_mut(GoodsSaleTables::F.goods.name()));
    let mut lines = Vec::with_capacity(rows.len());
    for row in &rows {
        let (rate, _) = draft_rate(ctx, &rates, row, A.vat_rate, G.item)?;
        let price = row.read_or_default(f.price)?;
        let amount = price * row.read_or_default(G.qty)?;
        let bears_vat = !(without_vat && row.read_or_default(f.used)?);
        lines.push((amount, rate.filter(|_| bears_vat)));
    }
    let (mut total, mut vat_total) = (Amount::ZERO, Amount::ZERO);
    for ((row, (amount, _)), (vat, gross)) in rows
        .iter_mut()
        .zip(&lines)
        .zip(prices.vats_of(&rates, &lines))
    {
        row.write(A.amount, *amount);
        row.write(A.vat_amount, vat);
        total += gross;
        vat_total += vat;
    }
    *doc.rows_mut(GoodsSaleTables::F.goods.name()) = rows;
    Ok((total, vat_total))
}

/// Invariants of the sale: contracts in hryvnias, at least one row, positive quantities and prices,
/// an agent whose income takes only its fee.
impl DocInvariants for GoodsSale {
    type Reading = DocDraft<GoodsSale>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (h, table) = (GoodsSaleHeader::F, GoodsSaleTables::F.goods);
        check_hryvnia(ctx, doc.header.contract, h.contract, errors)?;
        check_hryvnia(
            ctx,
            doc.header.committent_contract,
            h.committent_contract,
            errors,
        )?;
        check_tax_system(
            ctx,
            &doc.doc.org,
            doc.doc.date,
            h.committent_contract,
            errors,
        )?;
        check_goods(
            ctx,
            (&doc.doc.org, doc.doc.date),
            table,
            &doc.tables.goods,
            None,
            errors,
        )?;
        for (i, row) in doc.tables.goods.iter().enumerate() {
            if !row.price.is_some_and(|p| p.is_positive()) {
                errors.push(FieldError::new(
                    super::common::path(table, i, GoodsSaleLine::F.price),
                    super::common::row_msg(super::common::GOODS_LABEL, i, "вкажіть ціну продажу"),
                ));
            }
        }
        Ok(())
    }
}

/// The lines of the sale for its tax invoice: the rows whose base is our fee are not on it (п. 189.3
/// ПКУ; the fee has its own, by «Звіт комітентові»).
impl supply::SupplyLines for GoodsSale {
    fn supply_lines(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<Vec<supply::SupplyLine>> {
        let lines = supply::item_lines(ctx, doc, &[])?;
        if !fee_is_the_base(ctx, doc)? {
            return Ok(lines);
        }
        let rows = doc.rows(GoodsSaleTables::F.goods.name());
        let mut out = Vec::with_capacity(lines.len());
        for line in lines {
            let used = match rows.get(line.row) {
                Some(row) => row.read_or_default(GoodsSaleLine::F.used)?,
                None => false,
            };
            if !used {
                out.push(line);
            }
        }
        Ok(out)
    }
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(GoodsSaleType)
        .print(print::goods_sale_waybill::GoodsSaleWaybill)
        .typed::<GoodsSale>()
        .supply_lines(&[SellerCap::Sells])
        .invariants()
        // The debt of the buyer moves the settlements of the core.
        .legal_paths(register::RULES);
}

/// The prices of the sale: those of the contract with the buyer.
fn sale_prices(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Prices> {
    prices_of_doc(ctx, doc, GoodsSaleHeader::F.contract)
}
