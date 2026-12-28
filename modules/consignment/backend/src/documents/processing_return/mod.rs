//! «Повернення матеріалів з переробки» (`consignment.processing_return`):
//! the processor returns the unused materials (ЦКУ ст. 840 ч. 1; МР № 2 п. 3.6).
//!
//! * Дт 20х [номенклатура; склад] Кт 206 [номенклатура; переробник; договір] at the cost of the
//!   layers at the processor, with their batches (`Valuation::Transfer` back). No VAT.

/// Print forms of the document.
pub mod print {
    pub mod processing_return_waybill;
}

use module_sdk_ledger::document::BasedOnCheck;
use module_sdk_ledger::kinds::{Contract, Counterparty, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::MovesStock;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{StockAccounts, StockPlace, Valuation, ValueExt};
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, NoFields, Ref,
    Remainder, TableSet, Taken,
};

use super::codes::{ProcessingReturn, ProcessingTransfer};
use super::common::{DealDraft, GoodsItem, check_agent, check_goods, line_no, load_agent};
use crate::model::AgentKind;
use crate::registers::AgentStockRecord;

module_sdk_ledger::typed_document!(
    ProcessingReturn => header = ProcessingReturnHeader, tables = ProcessingReturnTables, totals = NoFields
);

/// The header of «Повернення матеріалів з переробки».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ProcessingReturnHeader {
    /// The processor, the deal party; filled from the contract while blank.
    #[field(
        label = "Переробник",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::PROCESSOR, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = crate::documents::common::contract_of(Self::F.counterparty.name(), &[AgentKind::Processing])
    )]
    pub contract: Ref<Contract>,
    #[field(label = "Склад", hint = "Куди повертаються матеріали")]
    pub warehouse: Ref<Warehouse>,
}

/// The tables of «Повернення матеріалів з переробки».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ProcessingReturnTables {
    #[table(label = "Матеріали")]
    pub goods: Vec<GoodsItem>,
}

/// «Повернення матеріалів з переробки».
pub struct ProcessingReturnType;

impl DocumentType for ProcessingReturnType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = ProcessingReturnHeader::F;
        DocumentTypeMeta::of(
            ProcessingReturn::CODE,
            "Повернення матеріалів з переробки",
            "Повернення матеріалів з переробки")
        .moves(&[StockRecord::CODE, AgentStockRecord::CODE])
        .number_prefix("ПМП-")
        .printable()
        .based_on_type::<ProcessingTransfer>()
        // The transfer only fills the rows: the goods at the processor form one pool per contract,
        // so a document may take goods of an earlier transfer. Stock control rejects taking more
        // than is there on the document's date.
        .base_date(BaseDate::may_precede("the transfer only fills the rows: the goods at the processor are kept by the counterparty and the contract, not by the transfer, and the stock control refuses more than is there on the date"))
        // The transfer only fills the processor, the contract and the materials; the stock at the
        // processor is kept by the counterparty and contract of the return.
        .base_side_none("the transfer only fills the processor, the contract and the materials; the stock at the processor is booked by the counterparty and the contract of the return")
        .header_of::<ProcessingReturnHeader>()
        .command(
            DocumentCommand::new(
                crate::usecases::GOODS_FILL,
                "Заповнити залишком у контрагента",
            )
            .hint("Рядки — залишок запасів у контрагента за договором на дату документа")
            .needs(&[f.counterparty.name(), f.contract.name()]),
        )
        .tables_of::<ProcessingReturnTables>()
    }

    /// «На підставі» a posted transfer: the rows are what is left of it in the books.
    fn based_on_check(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        Ok(if src.is_posted() {
            BasedOnCheck::available()
        } else {
            BasedOnCheck::available()
                .needs_post()
                .reason("Повернення матеріалів складається за проведеною передачею в переробку")
        })
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = ProcessingReturnHeader::read(&doc.header)?;
        let goods = ProcessingReturnTables::read(&doc.tables)?.goods;
        let agent = load_agent(ctx, h.counterparty, h.contract, doc.date)?;
        let stock = StockAccounts::for_posting(ctx)?;
        let content = format!("Повернення матеріалів з переробки, {}", doc.number);
        let chart = ctx.chart()?;
        let mut set = MovementSet::new();
        for (i, row) in goods.iter().enumerate() {
            let account = stock.of(ctx, &row.item.id())?;
            set.value(
                &chart,
                Valuation::Transfer {
                    from: agent.place(),
                    to: StockPlace::stock(h.warehouse.id(), &account),
                    item: row.item.id(),
                    qty: row.qty,
                    content: content.clone(),
                    line: line_no(i),
                },
            );
        }
        Ok(set)
    }
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(ProcessingReturnType)
        .print(print::processing_return_waybill::ProcessingReturnWaybill)
        .typed::<ProcessingReturn>()
        .invariants()
        .based_on::<ProcessingTransfer>()
        // The stock of the core leaves for the agent (or returns from it), so this is a legal
        // operation of the stock mirror.
        .moves_stock();
}

/// Invariants of a return from processing on its structure
/// (`module_sdk_ledger::typed::DocInvariants`): the processing contract and the production stock
/// that a processor keeps. The document is read as a draft, so these errors come together with the
/// generic ones.
impl DocInvariants for ProcessingReturn {
    type Reading = DocDraft<ProcessingReturn>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = ProcessingReturnHeader::F;
        let deal = DealDraft {
            contract: doc.header.contract,
            counterparty: doc.header.counterparty,
        };
        let kinds = [AgentKind::Processing];
        check_agent(ctx, doc.doc.date, deal, f.contract, &kinds, errors)?;
        check_goods(
            ctx,
            (&doc.doc.org, doc.doc.date),
            ProcessingReturnTables::F.goods,
            &doc.tables.goods,
            Some(AgentKind::Processing),
            errors,
        )?;
        Ok(())
    }
}

/// «Повернення матеріалів з переробки» на підставі «Передачі в переробку»: the processor, the
/// contract, the warehouse and what the processor still has of the materials.
impl FromBasis<ProcessingTransfer> for ProcessingReturn {
    fn from_basis(
        basis: &DocDraft<ProcessingTransfer>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let f = ProcessingReturnHeader::F;
        super::processing_transfer::copy_deal(basis, doc, f.counterparty, f.contract, f.warehouse);
        super::processing_transfer::copy_materials_left(
            ctx,
            basis,
            taken,
            doc,
            ProcessingReturnTables::F.goods,
            |_| {},
        )
    }
}
