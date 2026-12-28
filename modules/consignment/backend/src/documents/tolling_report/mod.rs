//! «Звіт переробника» (`consignment.tolling_report`): we are the processor and report to the
//! customer how its raw materials were used and hand over the products and the unused rest (ЦКУ
//! ст. 840 ч. 1, 2).
//!
//! * Кт 022 [номенклатура; замовник; договір] of the used and, apart, of the returned raw
//!   materials: a part of the contract value that 022 has under the contract
//!   ([`super::held_stock`]).
//! * The products belong to the customer from the start, so they have no entry of their own.
//! * The income is the fee for the service: «Реалізація товарів і послуг» with a service under the
//!   same contract (Дт 361 Кт 703, Дт 703 Кт 641). The report does not repeat it.

/// Print forms of the document.
pub mod print {
    pub mod tolling_report_form;
}

use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, NoFields, Ref,
    Remainder, TableSet, Taken, TypedRow,
};

use super::codes::{TollingReceipt, TollingReport};
use super::common::{G, GoodsItem, check_hryvnia, line_no, path, row_msg, stock_item};
use super::held_stock::{Held, HeldStock, Owner, held_of_rows};
use super::remainder::{self, TakingRows};
use crate::rules::notices::ConsignmentNotice;

/// The label of the raw materials in the texts of row errors.
const MATERIALS_LABEL: &str = "Витрачена сировина";

module_sdk_ledger::typed_document!(
    TollingReport => header = TollingReportHeader, tables = TollingReportTables, totals = NoFields
);

/// The header of «Звіт переробника».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TollingReportHeader {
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
}

/// A row of raw materials: the norm, the use and the return.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TollingMaterialLine {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(
        label = "За нормою",
        min(0),
        hint = "Скільки сировини йде на цю продукцію за нормами договору (ЦКУ ст. 840 ч. 2). Порожнє — норму не порівнюють"
    )]
    pub qty_by_norm: Option<Qty>,
    #[field(label = "Використано", default, min(0))]
    pub used_qty: Qty,
    #[field(
        label = "Повернуто замовникові",
        default,
        min(0),
        hint = "Невикористаний лишок, який віддано разом зі звітом"
    )]
    pub returned_qty: Qty,
}

/// The tables of «Звіт переробника».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TollingReportTables {
    #[table(label = "Продукція")]
    pub products: Vec<GoodsItem>,
    #[table(label = "Витрачена сировина")]
    pub materials: Vec<TollingMaterialLine>,
}

/// «Звіт переробника».
pub struct TollingReportType;

impl DocumentType for TollingReportType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(TollingReport::CODE, "Звіт переробника", "Звіти переробника")
        .keywords(&["давальницька сировина", "сировина замовника", "послуги з переробки"])
            // The materials of the customer are kept on 022 without a register.
        .writes_entries()
        .number_prefix("ЗПС-")
            .printable()
            .based_on_type::<TollingReceipt>()
            // The receipt only fills the rows: the raw materials of a customer are one pool per
            // contract, and the posting refuses more than is on 022.
            .base_date(BaseDate::may_precede("the receipt only fills the rows: the raw materials on 022 are kept by the customer and the contract, not by the receipt, and the posting refuses more than is there"))
            .base_side_none("the receipt only fills the customer, the contract and the raw materials; 022 is credited by the customer and the contract of the report")
            .header_of::<TollingReportHeader>()
            .tables_of::<TollingReportTables>()
    }

    /// «На підставі» a posted receipt: the rows are what is left of it in the books.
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
                .reason("Звіт переробника складається за проведеним прийняттям сировини")
        })
    }

    /// Warns about raw materials used above the norm: the processor answers for them (ЦКУ ст. 840
    /// ч. 1).
    fn check(
        &self,
        _ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let (materials, f) = (TollingReportTables::F.materials, TollingMaterialLine::F);
        for (i, row) in doc.rows(materials.name()).iter().enumerate() {
            let (Some(norm), Some(used)) = (row.read(f.qty_by_norm)?, row.read(f.used_qty)?) else {
                continue;
            };
            if used > norm {
                let text = format!(
                    "використано на {} більше за норму ({})",
                    format::qty(used - norm),
                    format::qty(norm)
                );
                out.notice(
                    Notice::new(
                        ConsignmentNotice::TollingOverNorm,
                        row_msg(MATERIALS_LABEL, i, &text),
                    )
                    .at(path(materials, i, f.used_qty)),
                );
            }
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = TollingReportHeader::read(&doc.header)?;
        let materials = TollingReportTables::read(&doc.tables)?.materials;
        let owner = Owner {
            counterparty: h.counterparty,
            contract: h.contract,
        };
        let mut held = HeldStock::before(ctx, doc, Held::Materials, owner);
        let mut set = MovementSet::new();
        let mut messages = Vec::new();
        for (i, row) in materials.iter().enumerate() {
            let (taken, left) = (row.used_qty + row.returned_qty, held.qty(row.item)?);
            if taken > left {
                messages.push(short(ctx, i, row.item, taken, left)?);
                continue;
            }
            for (qty, what) in [
                (row.used_qty, "Використано сировину замовника"),
                (row.returned_qty, "Повернуто сировину замовникові"),
            ] {
                if !qty.is_positive() {
                    continue;
                }
                let amount = held.take(row.item, qty)?;
                set.entry(
                    owner
                        .released(Held::Materials, row.item, qty, amount)
                        .content(format!("{what}, {}", doc.number))
                        .line(line_no(i)),
                );
            }
        }
        if messages.is_empty() {
            Ok(set)
        } else {
            Err(Error::Validation { messages })
        }
    }
}

/// The error of a row that takes more than the contract has on 022.
fn short(
    ctx: &PostingCtx<'_>,
    row: usize,
    item: Ref<Item>,
    taken: Qty,
    left: Qty,
) -> Result<FieldError> {
    let text = format!(
        "«{}» — списується {}, а на 022 за цим договором {}",
        ctx.catalog_item_of(Item::CODE, &item.id())?.name,
        format::qty(taken),
        format::qty(left)
    );
    Ok(FieldError::new(
        path(
            TollingReportTables::F.materials,
            row,
            TollingMaterialLine::F.used_qty,
        ),
        row_msg(MATERIALS_LABEL, row, &text),
    ))
}

/// Invariants of the report: a contract in hryvnias, at least one row of raw materials, each with a
/// quantity used or returned, and products with a quantity.
impl DocInvariants for TollingReport {
    type Reading = DocDraft<TollingReport>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let t = TollingReportTables::F;
        check_hryvnia(
            ctx,
            doc.header.contract,
            TollingReportHeader::F.contract,
            errors,
        )?;
        if doc.tables.materials.is_empty() {
            errors.push(FieldError::new(
                t.materials.name(),
                "Додайте хоча б один рядок сировини",
            ));
        }

        for (i, row) in doc.tables.materials.iter().enumerate() {
            let moved = [row.used_qty, row.returned_qty]
                .into_iter()
                .flatten()
                .any(Qty::is_positive);
            if !moved {
                errors.push(FieldError::new(
                    path(t.materials, i, TollingMaterialLine::F.used_qty),
                    row_msg(
                        MATERIALS_LABEL,
                        i,
                        "вкажіть, скільки сировини використано або повернуто",
                    ),
                ));
            }
        }

        for (i, row) in doc.tables.products.iter().enumerate() {
            if !row.qty.is_some_and(Qty::is_positive) {
                errors.push(FieldError::new(
                    path(t.products, i, G.qty),
                    row_msg("Продукція", i, "кількість має бути більшою за нуль"),
                ));
            }
        }
        Ok(())
    }
}

/// «Звіт переробника» на підставі «Прийняття сировини в переробку»: the customer, the contract and
/// the raw materials still on 022 as used in full.
impl FromBasis<TollingReceipt> for TollingReport {
    fn from_basis(
        basis: &DocDraft<TollingReceipt>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let (h, f) = (TollingReportHeader::F, TollingMaterialLine::F);
        doc.header
            .write_opt(h.counterparty, basis.header.counterparty);
        doc.header.write_opt(h.contract, basis.header.contract);

        let left = taken.rest(|took| materials_left(ctx, basis, doc, took))?;
        let rows = remainder::rows_left(&basis.tables.goods, left.get(), |line, qty| {
            let mut row = Row::new();
            row.write_opt(f.item, line.goods.item);
            row.write(f.used_qty, qty);
            row
        });
        *doc.rows_mut(TollingReportTables::F.materials.name()) = rows;
        Ok(left.map(|_| ()))
    }
}

/// What is left of every row of the receipt `basis` for the report `doc`: the receipt less what the
/// posted reports on it used and returned, and no more than 022 has under the contract.
fn materials_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    basis: &DocDraft<TollingReceipt>,
    doc: &Document,
    took: &[Document],
) -> Result<Vec<Qty>> {
    let f = TollingMaterialLine::F;
    let taken = remainder::taken_items(
        took,
        &[TakingRows {
            doc_type: TollingReport::CODE,
            table: TollingReportTables::F.materials.name(),
            item: f.item.any(),
            qty: &[f.used_qty.any(), f.returned_qty.any()],
        }],
    )?;
    let rows = || {
        basis
            .tables
            .goods
            .iter()
            .map(|r| (r.goods.item, r.goods.qty))
    };
    let deal = (basis.header.counterparty, basis.header.contract);
    let held = held_of_rows(ctx, doc, Held::Materials, deal, rows().filter_map(|r| r.0))?;
    Ok(remainder::left_of_rows(rows(), taken, held))
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(TollingReportType)
        .print(print::tolling_report_form::TollingReportForm)
        .typed::<TollingReport>()
        .invariants()
        .based_on::<TollingReceipt>();
}
