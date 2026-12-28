//! «Прийняття товарів на комісію» (`consignment.goods_receipt`): we are the commission agent, and
//! the committent hands us its goods for sale (ЦКУ ст. 1011; пп. 14.1.191 «е» ПКУ).
//!
//! * Дт 024 [номенклатура; комітент; договір] at the prices of the contract with VAT (Інструкція
//!   № 291, рах. 02), a one-sided entry. The goods are not ours: no account 28, no debt.
//! * The hand-over is a supply of the committent (`vat_events` IN SHIPMENT). Its registered tax
//!   invoice, entered on the basis of this document (`Cap::VatInput`), gives the credit of the
//!   whole batch (п. 198.2, 198.6 ПКУ). Without VAT on either side nothing of this happens.

/// Print forms of the document.
pub mod print {
    pub mod goods_receipt_act;
}

use module_sdk_ledger::app::ByDocType;
use module_sdk_ledger::caps::VatSide;
use module_sdk_ledger::core_catalogs::ContractVatMode;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TableSet,
    TypedRow,
};
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::input::{InputRows, VatInput, VatInputRows};

use super::codes::GoodsReceipt;
use super::committent::Committent;
use super::common::{
    A, G, GoodsItem, PricedAmounts, Prices, SHIPMENT, by_rate, check_goods, check_hryvnia,
    goods_line_draft, priced_lines, priced_row, recalc_priced,
};
use super::held_stock::Held;

module_sdk_ledger::typed_document!(
    GoodsReceipt => header = GoodsReceiptHeader, tables = GoodsReceiptTables, totals = GoodsReceiptTotals
);

/// The header of «Прийняття товарів на комісію».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsReceiptHeader {
    /// The committent, the deal party; filled from the contract while blank.
    #[field(
        label = "Комітент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::COMMITTENT, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = crate::documents::committent::committent_contract(Self::F.counterparty.name())
    )]
    pub contract: Ref<Contract>,
    /// The waybill of the committent that came with the goods.
    #[field(label = "Номер накладної комітента")]
    pub waybill_number: Option<String>,
    #[field(label = "Дата накладної комітента")]
    pub waybill_date: Option<Date>,
}

/// A row of goods at the price of the contract.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsReceiptLine {
    #[field(flatten)]
    pub goods: GoodsItem,
    #[field(
        label = "Ціна за договором комісії",
        hint = "Ціна товару з договору чи накладної комітента: за нею товар обліковують на 024; з ПДВ чи без — за полем договору «Ціни»"
    )]
    pub price: Option<Price>,
    #[field(flatten)]
    pub amounts: PricedAmounts,
    #[field(
        label = "Вживаний товар",
        default_value(json!(false)),
        hint = "Для вживаного товару, прийнятого від неплатника ПДВ, база ПДВ — лише винагорода комісіонера (п. 189.3 ПКУ)"
    )]
    pub used: bool,
}
priced_row!(GoodsReceiptLine);
goods_line_draft!(GoodsReceiptLineDraft);

/// The tables of «Прийняття товарів на комісію».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct GoodsReceiptTables {
    #[table(label = "Товари")]
    pub goods: Vec<GoodsReceiptLine>,
}

/// The totals of «Прийняття товарів на комісію».
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct GoodsReceiptTotals {
    #[field(label = "Сума за цінами договору", default)]
    pub total: Amount,
    #[field(label = "ПДВ", default)]
    pub vat: Amount,
}

/// «Прийняття товарів на комісію».
pub struct GoodsReceiptType;

impl DocumentType for GoodsReceiptType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            GoodsReceipt::CODE,
            "Прийняття товарів на комісію",
            "Прийняття товарів на комісію",
        )
        .moves(&[VatEventRecord::CODE])
        // The committent's tax invoice is entered on the basis of the receipt.
        .capability(Cap::VatInput)
        // The committent supplies the goods: the rate of the lines follows its status.
        .capability(Cap::VatSide(VatSide::SUPPLIER))
        .number_prefix("ПТК-")
        .printable()
        .header_of::<GoodsReceiptHeader>()
        .tables_of::<GoodsReceiptTables>()
        .totals_of::<GoodsReceiptTotals>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let prices = committent_prices(ctx, doc)?;
        let (total, vat) = recalc_priced(
            ctx,
            doc,
            prices,
            GoodsReceiptTables::F.goods,
            GoodsReceiptLine::F.price,
        )?;
        let t = GoodsReceiptTotals::F;
        doc.totals.write(t.total, total);
        doc.totals.write(t.vat, vat);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = GoodsReceiptHeader::read(&doc.header)?;
        let goods = GoodsReceiptTables::read(&doc.tables)?.goods;
        let committent = Committent::on(ctx, &doc.org, doc.date, h.counterparty, h.contract)?;
        let rates = VatRates::on(ctx, doc.date)?;
        let lines = priced_lines(ctx, &rates, committent_prices(ctx, doc)?, &goods)?;
        let mut set = MovementSet::new();
        for l in &lines {
            set.entry(
                committent
                    .owner
                    .received(Held::Goods, l.item, l.qty, l.gross)
                    .content(format!("Прийнято товари на комісію, {}", doc.number))
                    .line(l.line_no()),
            );
        }
        committent.supply_event(
            &mut set,
            &rates,
            (SHIPMENT, None),
            GoodsReceipt::CODE,
            by_rate(&lines),
        );
        Ok(set)
    }
}

/// The prices of the committent: those of the contract if it is a VAT payer on the date, otherwise
/// without VAT (its prices carry none).
fn committent_prices(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Prices> {
    let f = GoodsReceiptHeader::F;
    let pays_vat = match doc.header.read(f.counterparty)? {
        Some(cp) => match ctx.catalog_item_opt(&cp.id())? {
            Some(card) => module_sdk_ledger::vat::counterparty_vat_payer_on(&card.data, doc.date)?,
            None => false,
        },
        // A blank committent of a draft: the prices of the contract.
        None => true,
    };
    if !pays_vat {
        return Ok(Prices::Without);
    }
    match doc.header.read(f.contract)? {
        Some(contract) => match ctx.catalog_item_opt(&contract.id())? {
            Some(card) => Prices::of_card(&card),
            None => Ok(Prices::Included),
        },
        None => Ok(Prices::Included),
    }
}

/// The input VAT of a receipt: its goods, the supply of the committent (п. 198.2, 198.6 ПКУ).
fn input_vat(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<VatInput> {
    let rates = VatRates::on(ctx, doc.date)?;
    let excluded = committent_prices(ctx, doc)? == Prices::Excluded;
    let mut input = VatInput {
        rows: Vec::new(),
        gross: Amount::ZERO,
        vat: Amount::ZERO,
    };
    for source in doc.rows(GoodsReceiptTables::F.goods.name()) {
        let amount = source.read_or_default(A.amount)?;
        let vat = source.read_or_default(A.vat_amount)?;
        let net = if excluded { amount } else { amount - vat };
        let qty = source.read_or_default(G.qty)?;
        let (rate, _) = super::common::draft_rate(ctx, &rates, source, A.vat_rate, G.item)?;
        let row = super::common::InputVatRow {
            item: source.read(G.item)?,
            qty,
            price: match net.unit_price(qty) {
                Some(price) => price,
                // A row without a quantity has no price; the check of the rows refuses it.
                None => Price::ZERO,
            },
            amount: net,
            vat_rate: rate,
            vat_amount: vat,
        };
        let mut out = Row::new();
        row.write(&mut out);
        input.rows.push(out);
        input.gross += net + vat;
        input.vat += vat;
    }
    Ok(input)
}

/// Invariants of the receipt: a contract in hryvnias, at least one row, positive quantities, a
/// price, no services (the choice of the field).
impl DocInvariants for GoodsReceipt {
    type Reading = DocDraft<GoodsReceipt>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (h, table) = (GoodsReceiptHeader::F, GoodsReceiptTables::F.goods);
        check_hryvnia(ctx, doc.header.contract, h.contract, errors)?;
        if let Some(contract) = doc.header.contract
            && let Some(card) = ctx.catalog_item_opt(&contract.id())?
            && module_sdk_ledger::core_catalogs::vat_mode_of(&card)?
                .is_some_and(ContractVatMode::is_export)
        {
            errors.push(FieldError::new(
                h.contract.name(),
                "Договір «Експорт» не підтримується: прийняття товарів на комісію — внутрішня операція",
            ));
        }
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
                    super::common::path(table, i, GoodsReceiptLine::F.price),
                    super::common::row_msg(
                        super::common::GOODS_LABEL,
                        i,
                        "вкажіть ціну за договором комісії: за нею товар обліковують на 024",
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type with its print form and the rows of its input VAT.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(GoodsReceiptType)
        .print(print::goods_receipt_act::GoodsReceiptAct)
        .typed::<GoodsReceipt>()
        .invariants();
    let rows: InputRows = input_vat;
    m.contribute::<VatInputRows>(ByDocType::of::<GoodsReceipt>(rows));
}
