//! «Прийняття сировини в переробку» (`consignment.tolling_receipt`): we are the processor, and the
//! customer hands us its raw materials (давальницька сировина, пп. 14.1.41 ПКУ; ЦКУ ст. 840).
//!
//! * Дт 022 [номенклатура; замовник; договір] at the prices of the contract (Інструкція № 291,
//!   рах. 02), a one-sided entry. The raw materials are not ours: no account 20, no debt, no VAT.

/// Print forms of the document.
pub mod print {
    pub mod tolling_receipt_act;
}

use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TableSet,
    TypedRow,
};

use super::codes::TollingReceipt;
use super::common::{G, GoodsItem, check_goods, check_hryvnia, goods_line_draft, line_no};
use super::held_stock::{Held, Owner};

module_sdk_ledger::typed_document!(
    TollingReceipt => header = TollingReceiptHeader, tables = TollingReceiptTables, totals = TollingReceiptTotals
);

/// The header of «Прийняття сировини в переробку».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TollingReceiptHeader {
    /// The customer, the deal party; filled from the contract while blank.
    #[field(
        label = "Замовник переробки",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::TOLLING_CUSTOMER, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = crate::documents::common::buyer_contract(Self::F.counterparty.name())
    )]
    pub contract: Ref<Contract>,
    /// The waybill of the customer that came with the raw materials.
    #[field(label = "Номер накладної замовника")]
    pub customer_waybill_number: Option<String>,
    #[field(label = "Дата накладної замовника")]
    pub customer_waybill_date: Option<Date>,
}

/// A row of raw materials at the price of the contract.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TollingReceiptLine {
    #[field(flatten)]
    pub goods: GoodsItem,
    #[field(
        label = "Ціна",
        min(0),
        hint = "Ціна сировини з договору переробки чи накладної замовника: за нею сировину обліковують на 022"
    )]
    pub price: Price,
    #[field(label = "Сума", default, read_only, hint = "Кількість × ціна")]
    pub amount: Amount,
}
goods_line_draft!(TollingReceiptLineDraft);

/// The tables of «Прийняття сировини в переробку».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TollingReceiptTables {
    #[table(label = "Сировина")]
    pub goods: Vec<TollingReceiptLine>,
}

/// The totals of «Прийняття сировини в переробку».
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct TollingReceiptTotals {
    #[field(label = "Сума за цінами договору", default)]
    pub total: Amount,
}

/// «Прийняття сировини в переробку».
pub struct TollingReceiptType;

impl DocumentType for TollingReceiptType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            TollingReceipt::CODE,
            "Прийняття сировини в переробку",
            "Прийняття сировини в переробку",
        )
        .keywords(&[
            "давальницька сировина",
            "сировина замовника",
            "матеріали замовника",
            "тканина замовника",
        ])
        // The materials of the customer are kept on 022 without a register.
        .writes_entries()
        .number_prefix("ПСЗ-")
        .printable()
        .header_of::<TollingReceiptHeader>()
        .tables_of::<TollingReceiptTables>()
        .totals_of::<TollingReceiptTotals>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let mut total = Amount::ZERO;
        for row in doc.rows_mut(TollingReceiptTables::F.goods.name()) {
            let price = row.read_or_default(TollingReceiptLine::F.price)?;
            let amount = price * row.read_or_default(G.qty)?;
            row.write(TollingReceiptLine::F.amount, amount);
            total += amount;
        }
        doc.totals.write(TollingReceiptTotals::F.total, total);
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = TollingReceiptHeader::read(&doc.header)?;
        let goods = TollingReceiptTables::read(&doc.tables)?.goods;
        let owner = Owner {
            counterparty: h.counterparty,
            contract: h.contract,
        };
        let content = format!("Прийнято сировину замовника в переробку, {}", doc.number);
        let mut set = MovementSet::new();
        for (i, row) in goods.iter().enumerate() {
            let amount = row.price * row.goods.qty;
            set.entry(
                owner
                    .received(Held::Materials, row.goods.item, row.goods.qty, amount)
                    .content(content.clone())
                    .line(line_no(i)),
            );
        }
        Ok(set)
    }
}

/// Invariants of the receipt: a contract in hryvnias, at least one row, positive quantities, no
/// services (the choice of the field).
impl DocInvariants for TollingReceipt {
    type Reading = DocDraft<TollingReceipt>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        check_hryvnia(
            ctx,
            doc.header.contract,
            TollingReceiptHeader::F.contract,
            errors,
        )?;
        check_goods(
            ctx,
            (&doc.doc.org, doc.doc.date),
            TollingReceiptTables::F.goods,
            &doc.tables.goods,
            None,
            errors,
        )
    }
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(TollingReceiptType)
        .print(print::tolling_receipt_act::TollingReceiptAct)
        .typed::<TollingReceipt>()
        .invariants();
}
