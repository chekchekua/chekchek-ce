//! «Списання товарів» (`inventory.stock_writeoff`): goods are written off at cost to the account of
//! the row. Dt 947 / 949 / 23 / 24 / 91 / 92 / 93 / 80x / 84 (expense item; for 23 and 24 also the
//! division and the product, for 91 the division), 151–153 (the object of capital investments) or
//! 473 / 474 (the use of a provision); Ct the stock account of the item's kind (281 goods, 201
//! materials, 22 low-value items, 25 / 26 own products; [`WriteoffAccount`]).
//!
//! The reason in the header suggests the account and the expense item of new rows. The document can
//! be entered «на підставі» an inventory count: its shortages become the rows.
//!
//! For a VAT payer, a shortage or spoilage beyond the norms of natural loss can be a conditional
//! supply (п. 198.5 ПКУ): with «Нараховувати ПЗ (п. 198.5 ПКУ)» the calculator
//! [`crate::calculators::inventory_conditional`] books Dt <the row account> Ct 643 for the VAT on
//! the cost written off (not lower than the base entered in the row, п. 189.1 ПКУ) and writes the
//! event of the consolidated tax invoice of type 13.
//!
//! The mark follows the reason ([`WriteoffReason::marked_by_default`]). A shortage beyond the norms
//! without a documented cause gets it automatically when the rows are entered (the reason
//! «Нестача», пп. «г» п. 198.5 ПКУ with пп. 14.1.36; абз. 10 of п. 198.5 says this literally only
//! of a shortage found by a count made at the demand of the tax service during an audit, so it is
//! applied here by analogy). The accountant may clear it, and the document then warns. Spoilage
//! confirmed by an act stays without the mark, with a warning about the position of the tax service
//! (ЗІР 101.04 № 31344). The natural loss within the norms ([`WriteoffReason::NaturalLoss`]) bears
//! neither VAT nor 072, and the mark of its document applies to the part beyond the norms only. A
//! shortage charged to a culpable person is marked like a shortage without one (handled this way
//! temporarily, the question is open). The mark is filled once ([`DocumentType::fill`] fills a
//! blank one) and is reset when the reason changes ([`DocumentType::fields_changed`]); the posting
//! reads only the stored mark.
//!
//! When a shortage or spoilage is charged to a culpable person (Інструкція 291, рахунки 375 і 716),
//! the loss is still written off at cost, and the amount the person is to repay (usually the market
//! value) is booked Dt 375 (the person) Ct 716 (income item «Відшкодування раніше списаних
//! активів»).
//!
//! A shortage or spoilage without a culpable person (also a shortage of a count written off «на
//! підставі» it) is kept off-balance until the culprits are found or the case is closed: Dt 072 of
//! the cost written off (П(С)БО 9 п. 27, Положення № 879 розд. IV п. 4 абз. 5, Інструкція № 291
//! субрах. 072; the calculator [`crate::calculators::inventory_off_balance`]). The natural loss
//! within the norms never goes to 072.
//!
//! Natural loss ([`natural_loss`]): goods are written off with the reason «Природний убуток у межах
//! норм» only «на підставі» a count (Положення № 879, розд. IV п. 4), and only as much as the norms
//! of the catalog «Норма природного убутку» allow for the warehouse on the date of the count: a
//! percentage of the quantity issued between the previous count and this one (наказ Мінторгу СРСР
//! № 88, дод. 4 п. 4). The rest of each row, and the whole row of an item without a norm, is a
//! shortage beyond the norms: the expense item «Нестачі», the VAT of the conditional supply by the
//! mark (set automatically) and 072. The table «Розрахунок природного убутку» of the document shows
//! the calculation (`fill`).
//!
//! The document is a structure: the header [`StockWriteoffHeader`] and the rows [`WriteoffLine`]
//! ([`model`]). The reason and the account of a row are enums ([`WriteoffReason`],
//! [`WriteoffAccount`]) matched without `_ =>`.

/// Print forms of the document.
pub mod print {
    pub mod writeoff_act;
}

mod meta;
pub mod model;
pub mod natural_loss;
mod posting;
mod validate;

pub use model::{
    IssueTotals, NaturalLossLine, StockWriteoff, StockWriteoffHeader, StockWriteoffTables,
    WriteoffAccount, WriteoffLine, WriteoffReason,
};

use std::sync::Arc;

use crate::rules::notices::InventoryNotice;
use module_sdk_ledger::analytics::{DraftAddress, LineRef};
use module_sdk_ledger::app::ByDocType;
use module_sdk_ledger::core_catalogs::{IncomeItem, Predefined};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::MovesStock;
use module_sdk_ledger::typed::{DocDraft, FromBasis, Kind, Remainder, Taken, TypedRow};
use module_sdk_ledger::vat::compensated::{LossRow, REDUCED_RATE_RISK, loss_rows};
use module_sdk_ledger::vat::conditional::{ConditionalSupplyRows, SupplyRows};

use super::common::estimate_issue_amounts;
use super::inventory_count::{self, CountLine, InventoryCount, InventoryCountTables, count_lines};
use crate::model::items;

/// Accounts a write-off may debit (the values of [`WriteoffAccount`], the options of the field).
pub const WRITEOFF_ACCOUNTS: &[(&str, &str)] = WriteoffAccount::OPTIONS;

impl WriteoffReason {
    /// The account and expense item that a reason suggests; an unknown code (`None`) gets those of
    /// a shortage.
    ///
    /// A warranty repair is paid by the provision (473); without one it is a selling expense
    /// ([`WriteoffReason::repair_without_provision`]).
    fn defaults(
        reason: Option<WriteoffReason>,
    ) -> (WriteoffAccount, Option<Predefined<ExpenseItem>>) {
        let (account, item) = match reason {
            Some(WriteoffReason::WarrantyRepair) => {
                return (WriteoffAccount::WarrantyProvision, None);
            }
            Some(WriteoffReason::Capital) => return (WriteoffAccount::CapitalConstruction, None),
            Some(WriteoffReason::Admin) => (
                WriteoffAccount::AdministrativeExpenses,
                ExpenseItem::MATERIALS,
            ),
            Some(WriteoffReason::Selling) => {
                (WriteoffAccount::SellingExpenses, ExpenseItem::ADVERTISING)
            }
            Some(WriteoffReason::Production) => {
                (WriteoffAccount::Production, items::PRODUCTION_MATERIALS)
            }
            Some(WriteoffReason::Overhead) => {
                (WriteoffAccount::Overheads, items::OVERHEAD_MATERIALS)
            }
            Some(WriteoffReason::NaturalLoss) => (
                WriteoffAccount::ShortagesAndSpoilage,
                ExpenseItem::NATURAL_LOSS,
            ),
            Some(WriteoffReason::Shortage | WriteoffReason::Spoilage) | None => {
                (WriteoffAccount::ShortagesAndSpoilage, ExpenseItem::SHORTAGE)
            }
            Some(WriteoffReason::MartialDestruction) => {
                (WriteoffAccount::ShortagesAndSpoilage, items::MARTIAL_LOSS)
            }
            Some(WriteoffReason::DefenseTransfer) => (
                WriteoffAccount::OtherOperatingExpenses,
                items::DEFENSE_TRANSFER,
            ),
        };
        (account, Some(item))
    }

    /// The account and the expense item of a warranty repair that no provision covers (НП(С)БО 16
    /// п. 19).
    fn repair_without_provision() -> (WriteoffAccount, Option<Predefined<ExpenseItem>>) {
        (
            WriteoffAccount::SellingExpenses,
            Some(items::WARRANTY_REPAIR),
        )
    }

    /// Shortages and spoilage of goods whose input VAT was credited can be a conditional supply. So
    /// can the part of a natural loss beyond the norms (Положення № 879, розд. IV п. 4: without a
    /// norm a loss is a shortage beyond the norm), but never the natural loss within them.
    pub(crate) fn conditional_supply(reason: Option<WriteoffReason>) -> bool {
        match reason {
            Some(
                WriteoffReason::Shortage | WriteoffReason::Spoilage | WriteoffReason::NaturalLoss,
            ) => true,
            // п. 32-1 підрозд. 2 розд. XX ПКУ, абз. 5: п. 198.5 does not apply to the goods
            // destroyed by the hostilities nor to the transfer to the Defence Forces
            Some(
                WriteoffReason::Admin
                | WriteoffReason::Selling
                | WriteoffReason::Production
                | WriteoffReason::Overhead
                | WriteoffReason::WarrantyRepair
                | WriteoffReason::Capital
                | WriteoffReason::MartialDestruction
                | WriteoffReason::DefenseTransfer,
            )
            | None => false,
        }
    }

    /// Whether the reason marks the conditional supply automatically. A shortage beyond the norms
    /// without a documented cause is use outside the business activity (пп. «г» п. 198.5,
    /// пп. 14.1.36 ПКУ; абз. 10 п. 198.5 by analogy), also when a culpable person is found
    /// (temporarily), and so is the part of a natural loss beyond the norms of the count. Spoilage
    /// confirmed by an act is not marked (a warning states the position of the tax service).
    pub(crate) fn marked_by_default(reason: Option<WriteoffReason>) -> bool {
        matches!(
            reason,
            Some(WriteoffReason::Shortage | WriteoffReason::NaturalLoss)
        )
    }

    /// Only shortages and spoilage can be charged to a culpable person (the part of a natural
    /// loss beyond the norms goes to 072: charge it with a write-off «Нестача»).
    pub(crate) fn chargeable(reason: Option<WriteoffReason>) -> bool {
        match reason {
            Some(WriteoffReason::Shortage | WriteoffReason::Spoilage) => true,
            Some(
                WriteoffReason::NaturalLoss
                | WriteoffReason::Admin
                | WriteoffReason::Selling
                | WriteoffReason::Production
                | WriteoffReason::Overhead
                | WriteoffReason::WarrantyRepair
                | WriteoffReason::Capital
                | WriteoffReason::MartialDestruction
                | WriteoffReason::DefenseTransfer,
            )
            | None => false,
        }
    }

    /// A loss rather than an issue of goods: a shortage, spoilage, natural loss or destruction by
    /// hostilities (the base of a warehouse norm leaves them out).
    pub(crate) fn is_loss(reason: Option<WriteoffReason>) -> bool {
        match reason {
            Some(
                WriteoffReason::Shortage
                | WriteoffReason::Spoilage
                | WriteoffReason::NaturalLoss
                | WriteoffReason::MartialDestruction,
            ) => true,
            Some(
                WriteoffReason::Admin
                | WriteoffReason::Selling
                | WriteoffReason::Production
                | WriteoffReason::Overhead
                | WriteoffReason::WarrantyRepair
                | WriteoffReason::Capital
                | WriteoffReason::DefenseTransfer,
            )
            | None => false,
        }
    }
}

/// The label of a reason; «Списання» for a blank or unknown one.
pub(crate) fn reason_label(reason: Option<WriteoffReason>) -> &'static str {
    // saturate: a draft without a reason is titled by the document kind
    reason.map_or("Списання", WriteoffReason::label)
}

/// Income item of the recovered losses (Ct 716), seeded by the module (the code is the core's,
/// shared with `mod-retail` and `mod-fuel`).
pub const RECOVERY_INCOME_ITEM: Predefined<IncomeItem> = IncomeItem::LOSS_RECOVERY;

/// «Списання товарів».
pub struct StockWriteoffType;

impl DocumentType for StockWriteoffType {
    fn meta(&self) -> DocumentTypeMeta {
        meta::meta()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = StockWriteoffHeader::F;
        // The reason is «Нестача» by `default_value`; an unknown code is the error of the field.
        let reason = doc.header.read(f.reason)?;
        // The cost address of a row is derived from the reason ([`ROW_ADDRESS`]).
        let goods = StockWriteoffTables::F.goods;
        // The conditional supply mark and the income item of the recovery are derived
        // ([`crate::documents::derived`]). A reason that is not a conditional supply has no mark,
        // even one set by hand.
        if !WriteoffReason::conditional_supply(reason) {
            doc.header
                .insert(f.conditional_supply.name().to_string(), Value::Bool(false));
        }
        let warehouse = doc.header.read(f.warehouse)?;
        let total = estimate_issue_amounts(ctx, doc, goods, WriteoffLine::F.amount, warehouse)?;
        doc.totals.write(IssueTotals::F.total, total.estimate());
        // Fills the calculation of the natural loss by the norms of the count.
        natural_loss::fill_table(ctx, doc)
    }

    /// A new reason resets the mark of the conditional supply: the next [`DocumentType::fill`] sets
    /// the mark of the new reason. The cost addresses of the rows the accountant did not change
    /// follow the new reason by their rule ([`ROW_ADDRESS`]).
    fn fields_changed(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        let f = StockWriteoffHeader::F;
        if changed.iter().any(|c| f.reason == c.as_str()) {
            // Derives the mark of the new reason again, even after a change by hand.
            doc.header
                .insert(f.conditional_supply.name().to_string(), Value::Null);
            derived::release(&mut doc.header, f.conditional_supply.name());
        }
        Ok(())
    }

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
        out.notices(edit_warnings(ctx, doc)?);
        Ok(())
    }

    /// The warnings of a natural loss read the norms of the catalog and the warehouse turnover in
    /// the period (other documents), so they are shown when the document is posted, not in its
    /// form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        out.notices(inventory_count::results_warning(ctx, doc)?);
        // The reason of a posted document was checked before posting.
        if doc.header.read(StockWriteoffHeader::F.reason)? == Some(WriteoffReason::NaturalLoss) {
            out.notices(natural_loss_warnings(ctx, doc)?);
        }
        out.notices(reduced_rate_warnings(ctx, doc)?);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// The warnings of the document ([`Phase::Edit`]).
fn edit_warnings(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = martial_warnings(doc)?;
    out.extend(free_transfer_warnings(doc)?);
    out.extend(vat_warnings(ctx, doc)?);
    Ok(out)
}

/// The reasons of п. 32-1 підрозд. 2 розд. XX ПКУ without the document that confirms the
/// destruction or the transfer: without it п. 198.5 ПКУ applies as to a shortage.
fn martial_warnings(doc: &Document) -> Result<Vec<Notice>> {
    let f = StockWriteoffHeader::F;
    let text = match doc.header.read(f.reason)? {
        Some(WriteoffReason::MartialDestruction) => {
            "Не вказано підтвердний документ: знищення внаслідок бойових дій підтверджують акт комісії й документ органу, що зафіксував подію (ДСНС, поліція, військова адміністрація). Без нього ДПС розгляне втрату як нестачу — ПЗ за п. 198.5 ПКУ; п. 32-1 підрозд. 2 розд. XX ПКУ звільняє від них лише знищене внаслідок бойових дій"
        }
        Some(WriteoffReason::DefenseTransfer) => {
            "Не вказано підтвердний документ: безоплатну передачу Силам оборони підтверджують акт приймання-передачі й запит (лист) отримувача. Без нього передача — постачання з ПЗ (п. 188.1 ПКУ) або використання не в господарській діяльності (п. 198.5 ПКУ)"
        }
        Some(
            WriteoffReason::Shortage
            | WriteoffReason::Spoilage
            | WriteoffReason::NaturalLoss
            | WriteoffReason::Admin
            | WriteoffReason::Selling
            | WriteoffReason::Production
            | WriteoffReason::Overhead
            | WriteoffReason::WarrantyRepair
            | WriteoffReason::Capital,
        )
        | None => return Ok(Vec::new()),
    };
    if !doc.header.blank_at(f.supporting_document) {
        return Ok(Vec::new());
    }
    Ok(vec![
        Notice::new(InventoryNotice::WriteoffNoDocument, text).at(f.supporting_document.name()),
    ])
}

/// Warns about a row written off to 949 «Інші витрати операційної діяльності» for a reason other
/// than the transfer to the Defence Forces: if the goods went to another person free of charge (a
/// gift, charitable aid), that is a supply (пп. 14.1.191 ПКУ) with liabilities on a base not lower
/// than the purchase price (п. 188.1), and it is recorded with the document «Безоплатна передача
/// запасів».
fn free_transfer_warnings(doc: &Document) -> Result<Vec<Notice>> {
    let reason = doc.header.read(StockWriteoffHeader::F.reason)?;
    if reason == Some(WriteoffReason::DefenseTransfer) {
        return Ok(Vec::new());
    }
    let l = WriteoffLine::F;
    let goods = StockWriteoffTables::F.goods;
    Ok(doc
        .rows(goods.name())
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            r.address_account(l.expense).and_then(WriteoffAccount::parse)
                == Some(WriteoffAccount::OtherOperatingExpenses)
        })
        .map(|(i, _)| {
            Notice::new(
                InventoryNotice::WriteoffFreeTransfer949,
                "Списання на 949: якщо запаси передано іншій особі безоплатно (дарування, благодійна допомога), це постачання (пп. 14.1.191 ПКУ) — ПЗ з ПДВ від бази, не нижчої за ціну придбання (п. 188.1 ПКУ), або ПЗ за пп. «б» п. 198.5 ПКУ для звільненого постачання. Оформіть документ «Безоплатна передача запасів»",
            )
            .at(LineRef::new(goods.name(), i).path(&format!(
                "{}.{}",
                l.expense.name(),
                module_sdk_ledger::meta::ADDRESS_ACCOUNT
            )))
        })
        .collect())
}

/// Returns the VAT warnings of a shortage or spoilage without the mark. Those of a natural loss
/// come with the posting (`check_books`).
fn vat_warnings(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    let f = StockWriteoffHeader::F;
    let reason = doc.header.read(f.reason)?;
    if reason == Some(WriteoffReason::NaturalLoss) {
        // Its warnings come at posting (`check_books`).
        return Ok(Vec::new());
    }
    if !WriteoffReason::conditional_supply(reason)
        || doc.header.read(f.conditional_supply)? == Some(true)
        || !ctx.is_vat_payer(&doc.org, doc.date)?
        || doc.rows(StockWriteoffTables::F.goods.name()).is_empty()
    {
        return Ok(Vec::new());
    }
    Ok(vec![
        unmarked_notice(WriteoffReason::marked_by_default(reason)).at(f.conditional_supply.name()),
    ])
}

/// The warnings for a natural loss write-off: rows whose item has no norm on the date of the count
/// (a shortage beyond the norm), and a mark of the conditional supply that was cleared while a part
/// of the shortage is beyond the norms.
fn natural_loss_warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let f = StockWriteoffHeader::F;
    let mut out = natural_loss::no_norm_warnings(ctx, doc)?;
    let marked = doc.header.read(f.conditional_supply)? == Some(true);
    if marked || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(out);
    }
    let Some(warehouse) = doc.header.read(f.warehouse)? else {
        return Ok(out);
    };
    let rows = natural_loss::goods_rows(doc)?;
    if let Some(calc) = natural_loss::calculate(ctx, doc, warehouse, &rows)?
        && calc.split(&rows).iter().any(|s| s.beyond.is_positive())
    {
        out.push(unmarked_notice(true).at(f.conditional_supply.name()));
    }
    Ok(out)
}

/// The rows of the posted document charged on goods bought at a reduced rate: the tax service names
/// the basic one for written-off stock.
fn reduced_rate_warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    for row in loss_rows(ctx, doc)?.into_iter().flatten() {
        if !row.has_reduced_rate() {
            continue;
        }
        let name = ctx.repr(&row.item.to_string())?;
        out.push(
            Notice::new(
                InventoryNotice::LossReducedRate,
                format!("«{name}» куплено за зниженою ставкою ПДВ — {REDUCED_RATE_RISK}"),
            )
            .at(StockWriteoffHeader::F.conditional_supply.name()),
        );
    }
    Ok(out)
}

/// The goods of the consolidated tax invoice of type 13: what was bought with VAT, a row for each
/// rate. A document of the former rule gives all its rows.
fn supply_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Row>> {
    Ok(match loss_rows(ctx, doc)? {
        Some(rows) => rows.iter().flat_map(LossRow::supply_rows).collect(),
        None => doc.rows(StockWriteoffTables::F.goods.name()).to_vec(),
    })
}

/// The warning text for a shortage or spoilage without the mark of the conditional supply. For a
/// shortage, it says that the accountant took the mark off; for spoilage, it states the position of
/// the tax service (ЗІР, категорія 101.04, № 31344: the liabilities apply to spoiled stock too).
pub(crate) fn unmarked_warning(shortage: bool) -> &'static str {
    if shortage {
        "Позначку «Нараховувати ПЗ з ПДВ» знято. Нестача понад норми природного убутку без документів про знищення, крадіжку чи форс-мажор — використання не в господарській діяльності (пп. «г» п. 198.5 ПКУ): ПЗ з ПДВ і зведена ПН типу 13. Без позначки — лише якщо причину нестачі підтверджено документами; природний убуток у межах норм списуйте з підставою «Природний убуток у межах норм»"
    } else {
        "Псування за актом списується без ПЗ з ПДВ. ДПС вважає, що ПЗ за п. 198.5 ПКУ нараховуються і на зіпсовані запаси (ЗІР, категорія 101.04, № 31344): щоб дотриматися цієї позиції, позначте «Нараховувати ПЗ з ПДВ»"
    }
}

/// The notice for a shortage (`true`) or spoilage without the mark of the conditional supply, with
/// its text ([`unmarked_warning`]).
fn unmarked_notice(shortage: bool) -> Notice {
    let code = if shortage {
        InventoryNotice::ShortageWithoutVat
    } else {
        InventoryNotice::SpoilageWithoutVat
    };
    Notice::new(code, unmarked_warning(shortage))
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(StockWriteoffType)
        .print(print::writeoff_act::WriteoffAct)
        .moves_stock()
        .typed::<StockWriteoff>()
        .invariants()
        .based_on::<InventoryCount>();
    let rows: SupplyRows = supply_rows;
    m.contribute::<ConditionalSupplyRows>(ByDocType::of::<StockWriteoff>(rows));
}

/// What the posted offsets of a regrading and the write-offs among `docs` took from the shortages of
/// their count, by item.
pub(crate) fn recorded_in(
    docs: &[Document],
) -> Result<crate::documents::regrading_offset::Offsets> {
    let (mut done, _) = crate::documents::regrading_offset::offsets_in(docs)?;
    let l = WriteoffLine::F;
    for d in docs.iter().filter(|d| d.doc_type == StockWriteoff::CODE) {
        for r in d.rows(StockWriteoffTables::F.goods.name()) {
            if let (Some(item), Some(q)) = (r.read(l.item)?, r.read(l.qty)?) {
                *done.entry(item).or_insert(Qty::ZERO) += q;
            }
        }
    }
    Ok(done)
}

/// «Списання товарів» на підставі «Інвентаризація товарів»: takes the shortages of the count: its
/// warehouse and date, and one row per item short.
impl FromBasis<InventoryCount> for StockWriteoff {
    fn from_basis(
        count: &DocDraft<InventoryCount>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        // The lines read the count strictly (a count without a warehouse is an error).
        let lines = count_lines(ctx, &count.doc)?;
        inventory_count::refuse_changed(ctx, &count.doc)?;
        let shortages: Vec<&CountLine> = lines.iter().filter(|l| l.diff.is_negative()).collect();
        if shortages.is_empty() {
            return Err(Error::business(format!(
                "В інвентаризації {} немає нестач — списувати нічого",
                count.doc.number
            )));
        }
        let f = StockWriteoffHeader::F;
        doc.date = count.doc.date;
        doc.header.write_opt(f.warehouse, count.header.warehouse);
        doc.header.write(f.reason, WriteoffReason::Shortage);
        doc.comment = format!("Нестачі за інвентаризацією {}", count.doc.number);
        // The commission of the count draws up the act of its shortages.
        let commission = count.doc.table(InventoryCountTables::F.commission)?;
        doc.set_table(StockWriteoffTables::F.commission, &commission);
        // What the documents of the count took is no longer a shortage: the offsets of a regrading
        // (Положення № 879, розд. IV п. 5) and the write-offs already posted on it, of any date
        // (otherwise a second «на підставі» would offer the same shortages).
        let l = WriteoffLine::F;
        let left = taken.rest(|docs| {
            // What the offsets of the regrading and the other posted write-offs took, by item.
            let done = recorded_in(docs)?;
            Ok(shortages
                .iter()
                .map(|c| {
                    // saturate: an item nothing took has nothing taken
                    let took = done.get(&c.item).copied().unwrap_or(Qty::ZERO);
                    (c.item, -c.diff - took)
                })
                .collect::<Vec<_>>())
        })?;
        let rows = doc
            .tables
            .entry(StockWriteoffTables::F.goods.name().to_string())
            .or_default();
        rows.clear();
        for (item, qty) in left.get() {
            if !qty.is_positive() {
                continue;
            }
            let mut row = Row::new();
            row.write(l.item, *item);
            row.write(l.qty, *qty);
            rows.push(row);
        }
        Ok(left.map(|_| ()))
    }
}

/// The rule of «Рахунок витрат» of a write-off row: the account and expense item that the reason
/// suggests ([`WriteoffReason::defaults`]; an account without an item, 15x, 24 or 47x, gets none),
/// until the accountant changes the address. A write-off «на підставі» a count gets the rows of
/// «Нестача»; choosing the reason «Природний убуток у межах норм» next gives them 947 «Природний
/// убуток у межах норм»; a row the accountant set otherwise stays.
pub const ROW_ADDRESS: &str = "inventory.writeoffRowAddress";

/// The rule [`ROW_ADDRESS`]. The account of a warranty repair depends on what is left of the
/// provision today, so it is offered to a new row only: the document that spends the provision keeps
/// it.
pub(crate) fn row_address_rule() -> derived::DeriveFn {
    Arc::new(
        |ctx: &module_sdk_ledger::ReadCtx<'_>, scope: &derived::DeriveScope<'_>| {
            let Some(address) = derive_row_address(ctx, scope)? else {
                return Ok(derived::Derived::Gone);
            };
            Ok(match reason_of(scope) {
                Some(WriteoffReason::WarrantyRepair) => derived::Derived::Offer(address),
                _ => derived::Derived::Value(address),
            })
        },
    )
}

/// The reason of the write-off whose row is derived.
fn reason_of(scope: &derived::DeriveScope<'_>) -> Option<WriteoffReason> {
    scope
        .value(StockWriteoffHeader::F.reason)
        .and_then(Value::as_str)
        .and_then(WriteoffReason::parse)
}

/// Whether anything is left of the provision for warranty obligations (473) at the end of `date`.
fn has_warranty_provision(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    org: &Id,
    date: chrono::NaiveDate,
) -> Result<bool> {
    let provision = AccountQuery::new(module_sdk_ledger::acc::WARRANTY_PROVISION.code());
    let at = MomentBound::end_of_day(date);
    Ok(ctx.account_net(org, &provision, at)?.is_negative())
}

/// The address of a new row by the reason of the write-off.
pub(crate) fn derive_row_address(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let reason = reason_of(scope);
    let (account, item) = match (reason, scope.org, scope.date) {
        (Some(WriteoffReason::WarrantyRepair), Some(org), Some(date))
            if !has_warranty_provision(ctx, &org, date)? =>
        {
            WriteoffReason::repair_without_provision()
        }
        _ => WriteoffReason::defaults(reason),
    };
    let l = WriteoffLine::F;
    let mut r = Row::new();
    r.set_address_account(l.expense, Some(account.code()));
    if account.needs_expense_item()
        && let Some(item) = item
        && let Some(it) = item.find(ctx)?
    {
        r.set_address_value(l.expense, ExpenseItem::CODE, Some(it.id()));
    }
    // The analytics the accountant added (a division of 23) are kept with the address of the
    // reason.
    Ok(r.into_iter().next().map(|(_, v)| {
        derived::with_added_analytics(v, scope.value(l.expense), &[ExpenseItem::CODE])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons_suggest_accounts_from_the_allowed_list() {
        for reason in WriteoffReason::ALL {
            let (account, item) = WriteoffReason::defaults(Some(*reason));
            assert!(
                WRITEOFF_ACCOUNTS.iter().any(|(a, _)| *a == account.code()),
                "{reason:?} → {account:?}"
            );
            assert_eq!(item.is_some(), account.needs_expense_item(), "{reason:?}");
            assert_eq!(reason_label(Some(*reason)), reason.label());
        }
        let shortage = Some(WriteoffReason::Shortage);
        let code = |r: Option<WriteoffReason>| {
            let (a, i) = WriteoffReason::defaults(r);
            (a.code(), i.map_or("", |i| i.code()))
        };
        assert_eq!(code(shortage), ("947", "shortage"));
        assert_eq!(
            code(Some(WriteoffReason::Production)),
            ("23", "production_materials")
        );
        assert_eq!(code(None), ("947", "shortage"));
        assert_eq!(code(Some(WriteoffReason::WarrantyRepair)), ("473", ""));
        assert_eq!(code(Some(WriteoffReason::Capital)), ("151", ""));
        assert_eq!(reason_label(None), "Списання");
        let natural = Some(WriteoffReason::NaturalLoss);
        assert!(WriteoffReason::conditional_supply(shortage));
        assert!(WriteoffReason::conditional_supply(Some(
            WriteoffReason::Spoilage
        )));
        assert!(!WriteoffReason::conditional_supply(Some(
            WriteoffReason::Admin
        )));
        assert!(!WriteoffReason::conditional_supply(Some(
            WriteoffReason::Production
        )));
        // The part of a natural loss beyond the norms is a shortage: a conditional supply, marked
        // automatically, and never charged to a culpable person in this document.
        assert!(
            WriteoffReason::conditional_supply(natural) && !WriteoffReason::chargeable(natural)
        );
        assert_eq!(code(natural), ("947", "natural_loss"));
        // The shortage (and the natural loss beyond the norms) is marked by itself.
        assert!(WriteoffReason::marked_by_default(shortage));
        assert!(!WriteoffReason::marked_by_default(Some(
            WriteoffReason::Spoilage
        )));
        assert!(WriteoffReason::marked_by_default(natural));
        assert!(WriteoffReason::is_loss(natural) && WriteoffReason::is_loss(shortage));
        assert!(!WriteoffReason::is_loss(Some(WriteoffReason::Admin)));
        assert!(WriteoffReason::chargeable(shortage));
        assert!(WriteoffReason::chargeable(Some(WriteoffReason::Spoilage)));
        for r in [
            WriteoffReason::Admin,
            WriteoffReason::Selling,
            WriteoffReason::Overhead,
        ] {
            assert!(!WriteoffReason::chargeable(Some(r)));
        }
    }
}
