//! «Повернення товарів комітентові» (`consignment.goods_return`): we, the commission agent, give
//! back the goods we did not sell.
//!
//! * Кт 024 at the value the goods were taken for.
//! * The return decreases the compensation of the committent's supply (`vat_events` IN RETURN,
//!   пп. «б» пп. 192.1.1 ПКУ): our credit of the batch goes down in the period of the return, by
//!   the adjustment of the committent or, until it is registered, by the accountant's statement
//!   (line 15 of the return), Дт 644 Кт 641. The VAT area books both.

/// Print forms of the document.
pub mod print {
    pub mod goods_return_act;
}

use module_sdk_ledger::caps::{BasisDeal, VatSide};
use module_sdk_ledger::document::BasedOnCheck;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, FromBasis, Kind, Ref,
    Remainder, TableSet, Taken, TypedRow,
};
use module_sdk_ledger::vat::attrs::AdjustmentReason;
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::codes::{GoodsReceipt, GoodsReturn};
use super::committent::{Committent, not_enough};
use super::common::{
    A, G, GoodsItem, PricedAmounts, Prices, RETURN, check_goods, check_hryvnia, goods_line_draft,
    line_no, row_rate,
};
use super::held_stock::{Held, HeldStock, held_of_rows};
use super::remainder::{self, TakingRows};

module_sdk_ledger::typed_document!(
    GoodsReturn => header = GoodsReturnHeader, tables = GoodsReturnTables, totals = GoodsReturnTotals
);

/// The header of «Повернення товарів комітентові».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsReturnHeader {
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
}

/// A row of goods returned, at the value they were taken for (with VAT).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct GoodsReturnLine {
    #[field(flatten)]
    pub goods: GoodsItem,
    #[field(flatten)]
    pub amounts: PricedAmounts,
}
goods_line_draft!(GoodsReturnLineDraft);

/// The tables of «Повернення товарів комітентові».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct GoodsReturnTables {
    #[table(label = "Товари")]
    pub goods: Vec<GoodsReturnLine>,
}

/// The totals of «Повернення товарів комітентові».
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct GoodsReturnTotals {
    #[field(label = "Сума за цінами договору", default)]
    pub total: Amount,
    #[field(label = "ПДВ", default)]
    pub vat: Amount,
}

/// «Повернення товарів комітентові».
pub struct GoodsReturnType;

impl DocumentType for GoodsReturnType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = GoodsReturnHeader::F;
        DocumentTypeMeta::of(
            GoodsReturn::CODE,
            "Повернення товарів комітентові",
            "Повернення товарів комітентам",
        )
        .moves(&[VatEventRecord::CODE])
        // The committent's adjustment is entered on the basis of the return.
        .capability(Cap::SupplyReturn(Side::Supplier))
        .capability(Cap::VatSide(VatSide::SUPPLIER))
        .number_prefix("ПТО-")
        .printable()
        .based_on_type::<GoodsReceipt>()
        .base_date(BaseDate::may_precede("the receipt only fills the rows: the goods on 024 are kept by the committent and the contract, not by the receipt, and the posting refuses more than is there"))
        .base_side_none("the receipt only fills the committent, the contract and the goods; 024 is credited by the committent and the contract of the return")
        .capability(Cap::Basis(BasisDeal::Fills))
        .header_of::<GoodsReturnHeader>()
        .command(
            DocumentCommand::new(crate::usecases::GOODS_FILL, "Заповнити непроданим")
                .hint("Рядки — залишок товарів комітента на 024 за договором на дату документа")
                .needs(&[f.counterparty.name(), f.contract.name()]),
        )
        .tables_of::<GoodsReturnTables>()
        .totals_of::<GoodsReturnTotals>()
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
            BasedOnCheck::available().needs_post().reason(
                "Повернення комітентові складається за проведеним прийняттям товарів на комісію",
            )
        })
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let lines = returned(ctx, doc)?;
        let (mut total, mut vat) = (Amount::ZERO, Amount::ZERO);
        for (row, line) in doc
            .rows_mut(GoodsReturnTables::F.goods.name())
            .iter_mut()
            .zip(&lines)
        {
            row.write(A.amount, line.value);
            row.write(A.vat_amount, line.vat);
            total += line.value;
            vat += line.vat;
        }
        let t = GoodsReturnTotals::F;
        doc.totals.write(t.total, total);
        doc.totals.write(t.vat, vat);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = GoodsReturnHeader::read(&doc.header)?;
        let goods = GoodsReturnTables::read(&doc.tables)?.goods;
        let committent = Committent::on(ctx, &doc.org, doc.date, h.counterparty, h.contract)?;
        let mut set = MovementSet::new();
        let mut messages = Vec::new();
        let mut by_rate = Vec::new();
        for (i, (row, line)) in goods.iter().zip(returned(ctx, doc)?).enumerate() {
            if row.goods.qty > line.left {
                messages.push(not_enough(
                    ctx,
                    GoodsReturnTables::F.goods,
                    i,
                    row.goods.item,
                    (row.goods.qty, line.left),
                )?);
                continue;
            }
            set.entry(
                committent
                    .owner
                    .released(Held::Goods, row.goods.item, row.goods.qty, line.value)
                    .content(format!("Повернуто товари комітентові, {}", doc.number))
                    .line(line_no(i)),
            );
            by_rate.push((line.rate, line.value, line.vat));
        }
        if !messages.is_empty() {
            return Err(Error::Validation { messages });
        }
        committent.supply_event(
            &mut set,
            &VatRates::on(ctx, doc.date)?,
            (RETURN, Some(AdjustmentReason::Qty)),
            GoodsReturn::CODE,
            by_rate,
        );
        Ok(set)
    }
}

/// A row of goods returned, valued.
struct Returned {
    /// What the contract has on 024 before the row.
    left: Qty,
    /// The value of the row on 024, with VAT.
    value: Amount,
    rate: Option<VatRate>,
    /// The VAT of the committent in it; zero when it gave no credit.
    vat: Amount,
}

/// The rows of the return at the value of 024. A row with more goods than are left takes all of
/// them (the posting refuses it).
fn returned(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Returned>> {
    let f = GoodsReturnHeader::F;
    let (Some(counterparty), Some(contract)) = (
        doc.header.read(f.counterparty)?,
        doc.header.read(f.contract)?,
    ) else {
        return Ok(Vec::new());
    };
    let committent = Committent::on(ctx, &doc.org, doc.date, counterparty, contract)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let mut held = HeldStock::before(ctx, doc, Held::Goods, committent.owner);
    let mut out = Vec::new();
    for row in doc.rows(GoodsReturnTables::F.goods.name()) {
        let Some(item) = row.read(G.item)? else {
            out.push(Returned {
                left: Qty::ZERO,
                value: Amount::ZERO,
                rate: None,
                vat: Amount::ZERO,
            });
            continue;
        };
        let left = held.qty(item)?;
        let qty = row.read_or_default(G.qty)?;
        let value = held.take(item, qty.min_of(left.max_of(Qty::ZERO)))?;
        let rate = if committent.gives_credit() {
            Some(row_rate(ctx, &rates, row.read(A.vat_rate)?, Some(item))?)
        } else {
            None
        };
        out.push(Returned {
            left,
            value,
            rate,
            vat: Prices::vat_in(&rates, value, rate),
        });
    }
    Ok(out)
}

/// Invariants of the return: a contract in hryvnias, at least one row, positive quantities.
impl DocInvariants for GoodsReturn {
    type Reading = DocDraft<GoodsReturn>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        check_hryvnia(
            ctx,
            doc.header.contract,
            GoodsReturnHeader::F.contract,
            errors,
        )?;
        check_goods(
            ctx,
            (&doc.doc.org, doc.doc.date),
            GoodsReturnTables::F.goods,
            &doc.tables.goods,
            None,
            errors,
        )
    }
}

/// «Повернення товарів комітентові» на підставі «Прийняття товарів на комісію»: the committent, the
/// contract and the goods of the receipt still on 024.
impl FromBasis<GoodsReceipt> for GoodsReturn {
    fn from_basis(
        basis: &DocDraft<GoodsReceipt>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let h = GoodsReturnHeader::F;
        doc.header
            .write_opt(h.counterparty, basis.header.counterparty);
        doc.header.write_opt(h.contract, basis.header.contract);

        let left = taken.rest(|took| goods_left(ctx, basis, doc, took))?;
        let rows = remainder::rows_left(&basis.tables.goods, left.get(), |line, qty| {
            let mut row = Row::new();
            row.write_opt(G.item, line.goods.item);
            row.write(G.qty, qty);
            row
        });
        *doc.rows_mut(GoodsReturnTables::F.goods.name()) = rows;
        Ok(left.map(|_| ()))
    }
}

/// What is left of every row of the receipt `basis` for the return `doc`: the receipt less what the
/// posted returns on it gave back, and no more than 024 has under the contract (what is sold is
/// there no more).
fn goods_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    basis: &DocDraft<GoodsReceipt>,
    doc: &Document,
    took: &[Document],
) -> Result<Vec<Qty>> {
    let taken = remainder::taken_items(
        took,
        &[TakingRows {
            doc_type: GoodsReturn::CODE,
            table: GoodsReturnTables::F.goods.name(),
            item: G.item.any(),
            qty: &[G.qty.any()],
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
    let held = held_of_rows(ctx, doc, Held::Goods, deal, rows().filter_map(|r| r.0))?;
    Ok(remainder::left_of_rows(rows(), taken, held))
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(GoodsReturnType)
        .print(print::goods_return_act::GoodsReturnAct)
        .typed::<GoodsReturn>()
        .invariants()
        .based_on::<GoodsReceipt>();
}
