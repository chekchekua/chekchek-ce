//! «Комплектація» (`inventory.kit_assembly`): several inventories are put together into a kit, which
//! is received at their cost plus the direct costs of the assembly (НП(С)БО 9 п. 9 абз. 7).
//!
//! * Дт <рахунок набору> Кт <рахунок комплектуючої>: every component at cost by the inventory
//!   method (`Valuation::ReceiptOfIssues`; the batch of the kit is the document);
//! * Дт <рахунок набору> Кт 631, Дт 644 Кт 631: the services of a contractor, packing for example
//!   ([`services`]).

mod services;

/// Print forms of the document.
pub mod print {
    pub mod kit_assembly_act;
}

use module_sdk_ledger::Cap;
use module_sdk_ledger::app::ByDocType;
use module_sdk_ledger::caps::VatSide;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::document::cost_columns;
use module_sdk_ledger::fx::contract_is_foreign;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::item_sets::{part_of_other_vat, parts_of};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::settlements::register::{self as settlements, SettlementRecord};
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{Input, MovesStock, StockPlace, Valuation, ValueExt};
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref, TypedRow,
};
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::input::{InputRows, VatInputRows};

use super::common::{GoodsRow, check_goods_rows, clear, estimate_issue_amounts, path, stock_item};
use crate::model::accounts::{StockAccounts, refuse_sale_store};
use crate::rules::notices::InventoryNotice;

module_sdk_ledger::document_kind!(
    /// «Комплектація».
    pub KitAssembly = "inventory.kit_assembly"
);
module_sdk_ledger::typed_document!(
    KitAssembly => header = KitAssemblyHeader, tables = KitAssemblyTables, totals = KitAssemblyTotals
);

/// The kinds of a contract for the services of the assembly.
const CONTRACT_KINDS: &[&str] = &["PURCHASE"];

/// The header of «Комплектація».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct KitAssemblyHeader {
    #[field(
        label = "Склад",
        hint = "Звідки беруть комплектуючі й куди надходить набір"
    )]
    pub warehouse: Ref<Warehouse>,
    #[field(label = "Набір", meta = stock_item)]
    pub kit: Ref<Item>,
    #[field(label = "Кількість", default_value(json!("1")))]
    pub qty: Qty,
    /// The contractor that packs the kits; none when the organization does it itself.
    #[field(
        label = "Підрядник",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::CONTRACTOR, settles),
        hint = "Лише якщо комплектує чи пакує інше підприємство"
    )]
    pub counterparty: Option<Ref<Counterparty>>,
    #[field(
        label = "Договір",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.counterparty.name(), CONTRACT_KINDS)
    )]
    pub contract: Option<Ref<Contract>>,
}

/// A component put into the kits.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct KitComponentLine {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість", hint = "На всі набори документа")]
    pub qty: Qty,
    #[field(
        label = "Сума за собівартістю",
        read_only,
        hint = "Оцінка за даними обліку на дату документа; остаточну собівартість розраховує проведення"
    )]
    pub amount: Option<Amount>,
}

/// A service of the contractor.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct KitServiceLine {
    #[field(label = "Послуга", meta = services::service_item)]
    pub item: Ref<Item>,
    #[field(
        label = "Сума",
        hint = "За договором: з ПДВ або без нього — за полем «Ціни і ПДВ» договору"
    )]
    pub amount: Amount,
    /// The rate of the service: derived from the item and the VAT status of the contractor
    /// (п. 198.6 ПКУ).
    #[field(
        label = "Ставка ПДВ",
        hint = "Береться з картки послуги й статусу підрядника; змінену вручну програма не перезаписує",
        derived(module_sdk_ledger::vat::LINE_RATE_RULE, &["item", "counterparty", "contract"])
    )]
    pub vat_rate: Option<VatRate>,
    #[field(label = "ПДВ", default, read_only)]
    pub vat_amount: Amount,
}

/// The tables of «Комплектація».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct KitAssemblyTables {
    #[table(label = "Комплектуючі")]
    pub components: Vec<KitComponentLine>,
    #[table(label = "Послуги")]
    pub services: Vec<KitServiceLine>,
}

/// The totals: the cost of the kits and what of it the services make.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct KitAssemblyTotals {
    /// The components and the services.
    #[field(no_meta)]
    pub total: Option<Amount>,
    #[field(label = "Комплектуючі")]
    pub components: Option<Amount>,
    #[field(label = "Послуги")]
    pub services: Option<Amount>,
}

/// «Комплектація».
pub struct KitAssemblyType;

impl DocumentType for KitAssemblyType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(KitAssembly::CODE, "Комплектація", "Комплектації")
            .total_labels(&[total_labels::TOTAL])
            .moves(&[
                StockRecord::CODE,
                SettlementRecord::CODE,
                VatEventRecord::CODE,
            ])
            .capability(Cap::VatInput)
            // The contractor sells its services: the rate of the lines follows its status.
            .capability(Cap::VatSide(VatSide::SUPPLIER))
            .number_prefix("КМ-")
            .printable()
            .header_of::<KitAssemblyHeader>()
            .tables_of::<KitAssemblyTables>()
            .totals_of::<KitAssemblyTotals>()
            // The components of a posted document cost what their entries show.
            .cost_column(
                KitAssemblyTables::F.components.name(),
                KitComponentLine::F.amount.name(),
                KitAssemblyTotals::F.components.name(),
                module_sdk_ledger::stock::COSTING,
            )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let warehouse = doc.header.read(KitAssemblyHeader::F.warehouse)?;
        let components = estimate_issue_amounts(
            ctx,
            doc,
            KitAssemblyTables::F.components,
            KitComponentLine::F.amount,
            warehouse,
        )?
        .estimate();
        let services = services::services(ctx, doc)?;
        let rows = doc
            .tables
            .entry(KitAssemblyTables::F.services.name().to_string())
            .or_default();
        for (row, amounts) in rows.iter_mut().zip(&services.rows) {
            match amounts {
                Some(amounts) => row.write(KitServiceLine::F.vat_amount, amounts.vat),
                None => clear(row, KitServiceLine::F.vat_amount),
            }
        }
        let t = KitAssemblyTotals::F;
        doc.totals.write(t.components, components);
        doc.totals.write(t.services, services.cost());
        doc.totals.write(t.total, components + services.cost());
        Ok(())
    }

    /// A kit whose components are sold under another VAT: what rate the kit has depends on its own
    /// УКТ ЗЕД code, which the accountant decides (ПКУ п. 30.4, 194.1).
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let f = KitAssemblyHeader::F;
        let Some(kit) = doc.header.read(f.kit)? else {
            return Ok(());
        };
        if !ctx.is_vat_payer(&doc.org, doc.date)? {
            return Ok(());
        }
        let parts: Vec<Ref<Item>> = doc
            .table_draft(KitAssemblyTables::F.components)
            .strict()?
            .into_iter()
            .filter_map(|r| r.item)
            .collect();
        if let Some(part) = part_of_other_vat(ctx, kit, parts)? {
            out.notice(
                Notice::new(
                    InventoryNotice::KitOfOtherVat,
                    format!(
                        "Ставка ПДВ або код пільги «{}» інші, ніж у набору. Набір продають за ставкою з його картки: перевірте код УКТ ЗЕД і ставку набору",
                        ctx.repr(&part.id().to_string())?
                    ),
                )
                .at(f.kit.name()),
            );
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = KitAssemblyHeader::read(&doc.header)?;
        let components = doc.table(KitAssemblyTables::F.components)?;
        let chart = ctx.chart()?;
        let stock = StockAccounts::for_posting(ctx)?;
        let account = stock.of(ctx, &h.kit.id())?.into_account();
        let mut set = MovementSet::new();
        let plus = services::post(ctx, doc, &h, &account, &mut set)?;
        let mut inputs = Vec::with_capacity(components.len());
        for (i, row) in components.iter().enumerate() {
            inputs.push(Input {
                from: StockPlace::stock(
                    h.warehouse.id(),
                    stock.of(ctx, &row.item.id())?.into_account().as_ref(),
                ),
                item: row.item.id(),
                qty: row.qty,
                less: Vec::new(),
                line: cost_columns::cost_line(components.len(), i, 0)?,
            });
        }
        set.value(
            &chart,
            Valuation::ReceiptOfIssues {
                to: StockPlace::stock(h.warehouse.id(), account.as_ref()),
                item: h.kit.id(),
                qty: h.qty,
                plus,
                inputs,
                content: format!("Комплектація {}", doc.number),
            },
        );
        Ok(set)
    }
}

/// The invariants: components other than the kit itself, a positive number of kits, services only
/// with a contractor and its contract, a warehouse that is not a shop at sale prices.
impl DocInvariants for KitAssembly {
    type Reading = DocDraft<KitAssembly>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = KitAssemblyHeader::F;
        let h = &doc.header;
        refuse_sale_store(ctx, &doc.doc.org, f.warehouse, h.warehouse, errors)?;
        if !h.qty.is_some_and(Qty::is_positive) {
            errors.push(f.qty.error("Кількість наборів має бути більшою за нуль"));
        }
        if let Some(kit) = h.kit
            && !parts_of(ctx, kit)?.is_empty()
        {
            errors.push(f.kit.error(
                "У картці набору заповнено його склад, тож реалізація списує складові, а не набір. Щоб збирати набір наперед, приберіть склад з картки",
            ));
        }
        let table = KitAssemblyTables::F.components;
        let l = KitComponentLine::F;
        let rows: Vec<GoodsRow> = doc
            .tables
            .components
            .iter()
            .map(|r| GoodsRow {
                item: r.item,
                qty: r.qty,
            })
            .collect();
        check_goods_rows(ctx, table, (l.item, l.qty), &rows, errors)?;
        for (i, row) in doc.tables.components.iter().enumerate() {
            if row.item.is_some() && row.item == h.kit {
                errors.push(FieldError::new(
                    path(table, i, l.item),
                    "Набір не може складатися із самого себе: оберіть комплектуючу",
                ));
            }
        }

        let services = &doc.tables.services;
        if !services.is_empty() {
            if h.counterparty.is_none() {
                errors.push(
                    f.counterparty
                        .error("Оберіть підрядника, який надав послуги"),
                );
            }
            if h.contract.is_none() {
                errors.push(f.contract.error("Оберіть договір з підрядником"));
            }
            if let Some(contract) = h.contract
                && contract_is_foreign(ctx, &contract.id())?
            {
                errors.push(f.contract.error(
                    "Договір у валюті не підтримується: послуги комплектації програма рахує в гривнях",
                ));
            }
        }
        for (i, row) in services.iter().enumerate() {
            if !row.amount.is_some_and(|a| a.is_positive()) {
                errors.push(FieldError::new(
                    path(KitAssemblyTables::F.services, i, KitServiceLine::F.amount),
                    "Сума послуги має бути більшою за нуль",
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type with its print form and the rows of its input VAT.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(KitAssemblyType)
        .print(print::kit_assembly_act::KitAssemblyAct)
        .typed::<KitAssembly>()
        .invariants()
        .moves_stock()
        // The services of the contractor (631) move the settlements of the core.
        .legal_paths(settlements::RULES);
    let rows: InputRows = services::input_vat;
    m.contribute::<VatInputRows>(ByDocType::of::<KitAssembly>(rows));
}
