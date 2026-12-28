//! «Додаткові витрати на придбання» (`trade.additional_costs`): purchase costs that arrive after
//! the goods. Delivery, carriage insurance and forwarding (a supplier of the service), and the duty
//! and import VAT of a correction sheet of a customs declaration (the customs) are split between
//! the goods of one or several receipts and booked into the cost of their batches.
//!
//! **Basis.** НП(С)БО 9 п. 9: the first cost of stock bought for a fee includes «суми ввізного
//! мита» and «транспортно-заготівельні витрати (затрати на заготівлю запасів, оплата тарифів
//! (фрахту) за вантажно-розвантажувальні роботи і транспортування запасів усіма видами транспорту
//! до місця їх використання, включаючи витрати зі страхування ризиків транспортування запасів)» of
//! «тих запасів, яких вони стосуються». Costs that a receipt can no longer carry (its goods sold or
//! issued) follow the goods by the core rule [`module_sdk_ledger::stock::batch_split`] (the cost of
//! sales, the account of the issue, the stock of the warehouse the goods went to). The tax credit
//! for the VAT on the services comes from the supplier's registered tax invoice on the first event,
//! which this document writes (ПКУ п. 198.2, 198.6, 201.10); the credit for the VAT on import comes
//! from the declaration (п. 187.8, 198.2, 201.12).
//!
//! **The distribution** ([`Allocation`]): in proportion to the amounts of the received goods
//! (without VAT, in hryvnias, from their own batch movements), to the quantities or to the weights
//! entered in the rows. Each share is rounded to the kopeck, and the last row takes the rest
//! ([`module_sdk_ledger::stock::batch_split::allocate`]).
//!
//! **The currency** ([`valuation`]): the services are in the currency of the contract, valued like a
//! receipt (НП(С)БО 21 п. 5, 6: the part a paid advance covers at the hryvnias of the advance, the
//! rest at the NBU rate of the date), and the shares split those hryvnias. The exchange differences
//! of the debt are those of every settlement of the contract.
//!
//! **A nonresident's service** ([`service`]): the document has no VAT; where the service is
//! supplied decides whether the recipient draws up a tax invoice of type 14 on it (п. 208.2 ПКУ).
//!
//! **Limits** (the errors of [`commit_errors`]): a payment to the customs is in hryvnias only, and a
//! receipt into a shop at sale prices is rejected (its value is changed by «Переоцінка» of
//! «Роздріб»).

mod meta;
pub mod model;
mod posting;
mod service;
pub(crate) mod valuation;

pub mod print {
    pub mod allocation_note;
}

use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::kernel::{CurAmount, Exact, NetAmount, Rounding};
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{
    batch_split,
    batch_split::{BatchCostSource, BatchCosts},
};
use module_sdk_ledger::typed::{DocDraft, FieldSet, FromBasis, Ref, Remainder, Taken, TypedRow};

use super::codes::{ADDITIONAL_COSTS, PURCHASE_RECEIPT};
use super::common::{counterparty_vat_payer, put_currency, put_uah_vat};
use super::model::TradeTotals;
use super::purchase_receipt::{PurchaseReceipt, PurchaseReceiptHeader};
use crate::rules::TradeNotice;
pub use model::{
    AdditionalCosts, AdditionalCostsHeader, AdditionalCostsRow, AdditionalCostsTables, Allocation,
    CostKind, ServiceKind,
};
use module_sdk_ledger::notice::Notice;

pub(super) const H: <AdditionalCostsHeader as FieldSet>::Ids = AdditionalCostsHeader::F;
pub(super) const R: <AdditionalCostsRow as FieldSet>::Ids = AdditionalCostsRow::F;
const GOODS: &str = "goods";

/// Registers the document type and its costs typed to batches (the calculator «Частка ТЗВ
/// вибулих запасів» of the core follows them).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    use crate::documents::legal;
    use module_sdk_ledger::stock::MovesStock;
    m.document(AdditionalCostsType)
        .legal_paths(legal::DEAL)
        .moves_stock()
        .typed::<AdditionalCosts>()
        .based_on::<PurchaseReceipt>();
    m.contribute::<BatchCosts>(BatchCostSource {
        doc_type: ADDITIONAL_COSTS,
        rows: posting::batch_cost_rows,
    });
    m.derive_rule(
        service::SUPPLY_PLACE_RULE,
        module_sdk_ledger::meta::derived::or_gone(service::derive_supply_place),
    );
}

/// «Додаткові витрати» entered на підставі «Надходження»: one row per item of the receipt's goods.
/// The supplier of the service is a different party, so the accountant chooses it.
impl FromBasis<PurchaseReceipt> for AdditionalCosts {
    fn from_basis(
        basis: &DocDraft<PurchaseReceipt>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let mut seen = Vec::new();
        let mut rows = Vec::new();
        for r in &basis.tables.goods {
            let Some(item) = r.item else {
                continue;
            };
            if seen.contains(&item.id()) {
                continue;
            }
            seen.push(item.id());
            let mut row = Row::new();
            row.write(R.receipt, module_sdk_ledger::typed::Link::new(basis.doc.id));
            row.write(R.item, item);
            rows.push(row);
        }
        *doc.rows_mut(GOODS) = rows;
        Ok(taken.whole())
    }
}

/// The quantity and the amount (hryvnias) that the receipt brought to `(warehouse, item)` as its
/// own batch, from its own `stock` movements. The amount is that of the goods without VAT; the duty
/// of a declaration and other costs are not counted.
fn received(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    receipt: &Document,
    warehouse: Ref<Warehouse>,
    item: Ref<Item>,
) -> Result<(Qty, Amount)> {
    let f = module_sdk_ledger::stock::register::StockRecord::F;
    let (wh, it, own) = (
        warehouse.to_string(),
        item.to_string(),
        receipt.id.to_string(),
    );
    let (mut qty, mut amount) = (Qty::ZERO, Amount::ZERO);
    for m in ctx.recorder_movements(&receipt.id)?.iter().filter(|m| {
        m.register == module_sdk_ledger::stock::STOCK
            && m.sign > 0
            && m.row.dim(f.warehouse.name()) == Some(wh.as_str())
            && m.row.dim(f.item.name()) == Some(it.as_str())
            && m.row.dim(f.batch.name()) == Some(own.as_str())
    }) {
        qty += m.row.qty(f.qty.name())?;
        amount += m.row.amount(f.amount.name())?;
    }
    Ok((qty, amount))
}

/// The kind of the costs. A blank field means its default value, «Послуги» (`default_value` of the
/// field).
pub(super) fn kind_of(doc: &Document) -> Result<CostKind> {
    Ok(match doc.header.read(H.kind)? {
        Some(k) => k,
        None => CostKind::Services,
    })
}

/// The method of distribution. A blank field means its default value, «За сумою».
fn allocation_of(doc: &Document) -> Result<Allocation> {
    Ok(match doc.header.read(H.allocation)? {
        Some(a) => a,
        None => Allocation::ByAmount,
    })
}

/// A header amount of a draft. Blank means it is not typed yet, so there is nothing to distribute.
pub(super) fn typed_or_zero(v: Option<Amount>) -> Amount {
    match v {
        Some(a) => a,
        None => Amount::ZERO,
    }
}

/// The warehouse of a receipt.
fn warehouse_of(receipt: &Document) -> Result<Option<Ref<Warehouse>>> {
    receipt.header.read(PurchaseReceiptHeader::F.warehouse)
}

/// Whether the VAT of the document is a tax credit; otherwise it joins the cost of the goods
/// (НП(С)БО 9 п. 9: «непрямі податки», which are not reimbursed). It is a credit if the
/// organization is a VAT payer on the date and, for services, the supplier is not known to be a
/// non-payer (п. 198.6 ПКУ: a supplier who is not a payer issues no tax invoice).
pub(super) fn vat_is_credit(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    kind: CostKind,
) -> Result<bool> {
    if !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(false);
    }
    Ok(match kind {
        CostKind::Services => counterparty_vat_payer(ctx, doc)? != Some(false),
        CostKind::Customs => true,
    })
}

/// The supply events of VAT apply: services of a VAT payer bought by a VAT payer with a rate.
pub(super) fn writes_events(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<bool> {
    let kind = kind_of(doc)?;
    Ok(kind == CostKind::Services
        && doc.header.read(H.vat_rate)?.is_some()
        && vat_is_credit(ctx, doc, kind)?)
}

/// The VAT of the header: at the rate, on the services without VAT or on the VAT base of the
/// correction sheet.
fn vat_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    kind: CostKind,
    amount: Amount,
) -> Result<Amount> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let Some(percent) = doc.header.read(H.vat_rate)?.and_then(|r| rates.percent(r)) else {
        return Ok(Amount::ZERO);
    };
    let base = match kind {
        CostKind::Services => amount,
        CostKind::Customs => typed_or_zero(doc.header.read(H.vat_base)?),
    };
    Ok(NetAmount::from_amount(base)
        .with_vat(percent, Rounding::Kopeck)
        .vat())
}

/// The warehouse, the quantity and the amount of every row, from its receipt.
fn fill_rows(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    for row in doc.rows_mut(GOODS).iter_mut() {
        if let (Some(r), Some(item)) = (row.read(R.receipt)?, row.read(R.item)?)
            && let Some(receipt) = ctx.document_opt(&r.id())?
            && let Some(wh) = warehouse_of(&receipt)?
        {
            let (qty, sum) = received(ctx, &receipt, wh, item)?;
            row.write(R.warehouse, wh);
            row.write(R.qty, qty);
            row.write(R.received, sum);
        }
    }
    Ok(())
}

/// Every row's share of the costs in hryvnias ([`valuation::cost_uah`]) by the method of
/// distribution. A row whose receipt or weight is not entered yet takes no share (posting rejects
/// it).
fn put_shares(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let cost = valuation::cost_uah(ctx, doc)?;
    let allocation = allocation_of(doc)?;
    let mut weights = Vec::new();
    for row in doc.rows(GOODS) {
        let weight = match allocation {
            _ if row.blank_at(R.warehouse) => None,
            Allocation::ByAmount => row.read(R.received)?.map(Exact::from),
            Allocation::ByQty => row.read(R.qty)?.map(Exact::from),
            Allocation::ByWeight => row.read(R.weight)?.map(Exact::from),
        };
        weights.push(match weight {
            Some(w) => w,
            // A row without its base yet has no share.
            None => Exact::ZERO,
        });
    }

    let shares = batch_split::allocate(&weights, cost);
    for (row, share) in doc.rows_mut(GOODS).iter_mut().zip(shares) {
        row.write(R.cost_share, share);
    }
    Ok(())
}

/// «Додаткові витрати на придбання» — see the module documentation.
pub struct AdditionalCostsType;

impl DocumentType for AdditionalCostsType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            ADDITIONAL_COSTS,
            "Додаткові витрати на придбання",
            "Додаткові витрати на придбання",
        )
        .total_labels(&TradeTotals::LABELS)
        .moves(&["stock", "settlements", "vat_events", "trade.customs_vat"])
        // A purchase of services (акт отриманих послуг): paid to the supplier «на підставі» it, the
        // first event of the tax credit its tax invoice is registered on (п. 198.2 ПКУ).
        .capability(Cap::Supply(module_sdk_ledger::settlements::Side::Supplier))
        .capability(Cap::VatFirstEvent(module_sdk_ledger::settlements::Side::Supplier))
        // The rows are the goods the service joins, not what is bought.
        .capability(Cap::ServicesOnGoods)
        .number_prefix("ДВП-")
        .printable()
        .based_on(&[PURCHASE_RECEIPT])
        // The receipt only fills in the batches; the costs are settled with their own supplier
        // under its contract.
        .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
        // The costs join the cost of goods already received: not before them.
        .base_date(
            BaseDate::consumes("відносять витрати до вартості товарів, отриманих цим надходженням")
                .column(GOODS, R.receipt.name())
                .message("Документ «{base}» пізніший за дату додаткових витрат {date}. Оберіть надходження не пізніше {date} або змініть дату документа."),
        )
        // The side of the costs is their supplier (a carrier, an insurer, the customs), not the
        // supplier of the goods: the receipt only fills the rows.
        .base_side_none("the receipt only fills the rows (the batches); the side of the costs is the supplier of the service or the customs, another party than the supplier of the goods")
        .header_of::<AdditionalCostsHeader>()
        // The supplier, the service and the distribution are the document itself.
        .facet(
            "Підстава",
            &[
                H.supplier_number.name(),
                H.supplier_date.name(),
                H.declaration_number.name(),
            ],
        )
        .facet(
            "Сума",
            &[
                H.amount.name(),
                H.vat_rate.name(),
                H.vat_base.name(),
                H.vat.name(),
            ],
        )
        .facet(
            "Підстава",
            &[
                H.supplier_number.name(),
                H.supplier_date.name(),
                H.declaration_number.name(),
            ],
        )
        .tables_of::<AdditionalCostsTables>()
        .totals_of::<TradeTotals>()
    }

    /// «На підставі» a posted receipt of goods.
    fn based_on_check(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        if src.doc_type != PURCHASE_RECEIPT {
            return Ok(BasedOnCheck::available());
        }
        Ok(BasedOnCheck::available().needs_post().reason(
            "Спершу проведіть надходження товарів: додаткові витрати відносять до вартості вже оприбуткованої партії.",
        ))
    }

    /// Fills in the VAT of the header; the warehouse, quantity and amount of every row from its
    /// receipt; the totals with the currency of the contract; and every row's share of the costs
    /// ([`Allocation`]).
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let kind = kind_of(doc)?;
        if kind == CostKind::Services && service::of_nonresident(ctx, doc)? {
            // A nonresident charges no Ukrainian VAT (п. 208.2 ПКУ: the recipient does).
            doc.header.unset(H.vat_rate);
        }
        let amount = typed_or_zero(doc.header.read_number(H.amount)?);
        let vat = vat_of(ctx, doc, kind, amount)?;
        let currency = super::common::document_currency(ctx, doc)?;
        doc.header.write_cur(H.vat, CurAmount::new(vat, currency));
        fill_rows(ctx, doc)?;

        let t = TradeTotals::F;
        doc.totals
            .write_cur(t.amount, CurAmount::new(amount, currency));
        // The VAT of the totals is that of the supply events (the tax credit by the supplier's tax
        // invoice): the customs VAT and a VAT without a credit write none.
        if writes_events(ctx, doc)? {
            doc.totals.write_cur(t.vat, CurAmount::new(vat, currency));
        } else {
            doc.totals.unset(t.vat);
        }
        doc.totals
            .write_cur(t.total, CurAmount::new(amount + vat, currency));
        put_currency(ctx, doc, amount + vat)?;
        put_uah_vat(ctx, doc)?;
        put_shares(ctx, doc)
    }

    /// The hryvnias of a document in the currency of its contract follow the advance it offsets:
    /// they and the shares of the rows, which split them, are derived again before every posting.
    fn derive_totals(&self, ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
        if !valuation::in_currency(ctx, doc)? {
            return Ok(());
        }
        put_uah_vat(ctx, doc)?;
        put_shares(ctx, doc)
    }

    /// [`Phase::Edit`]: the warnings about the VAT of the service and about a missing rate of the
    /// NBU.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Edit {
            return Ok(());
        }
        out.notices(super::common::currency_rate_warning(ctx, doc)?);
        out.notices(service::vat_notices(ctx, doc)?);
        Ok(())
    }

    fn view(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        out.states(service::states(ctx, doc)?);
        Ok(())
    }

    /// On [`Phase::Commit`] checks the limits and the rows ([`commit_errors`]: the batches of the
    /// receipts, the shop of a warehouse) and the share of the goods gone in an earlier year or by
    /// an issue that cannot take it ([`share_warnings`], which follows the batch through the books
    /// of other documents). These are reads of the posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        commit_errors(ctx, doc, out)?;
        if out.shows_warnings() {
            share_warnings(ctx, doc, out)?;
            out.notices(service::recipient_invoice(ctx, doc)?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// The errors that refuse the document: the header (the amount, the declaration of a refined
/// customs payment) and the rows against their receipts.
fn commit_errors(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    let amount = doc.header.read_number(H.amount)?;
    if !amount.is_some_and(|a| a.is_positive()) {
        out.error(H.amount.error("Вкажіть суму витрат (більше нуля)"));
    }
    if kind_of(doc)? == CostKind::Customs {
        customs_errors(ctx, doc, out)?;
    }
    row_errors(ctx, doc, out)
}

/// The errors of a refined customs payment: a contract in a currency, the number of the declaration
/// and the base of the VAT.
fn customs_errors(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    if let Some(c) = doc.header.read(H.contract)?
        && module_sdk_ledger::fx::contract_is_foreign(ctx, &c.id())?
    {
        out.error(
            H.contract
                .error("Митні платежі сплачують у гривнях: оберіть договір з митницею у гривнях"),
        );
    }

    let number = doc.header.read(H.declaration_number)?;
    match number.as_deref().map(str::trim) {
        None | Some("") => {
            out.error(
                H.declaration_number
                    .error("Вкажіть номер митної декларації, до якої складено аркуш коригування"),
            );
        }
        Some(n) if !module_sdk_ledger::vat::customs_number_ok(n) => {
            out.error(
                H.declaration_number
                    .error(module_sdk_ledger::vat::CUSTOMS_NUMBER_FORMAT),
            );
        }
        Some(_) => {}
    }

    let has_base = doc
        .header
        .read(H.vat_base)?
        .is_some_and(|b| b.is_positive());
    if doc.header.read(H.vat_rate)?.is_some() && !has_base {
        out.error(H.vat_base.error(
            "Вкажіть базу ПДВ доплати за аркушем коригування (митна вартість з митом, п. 190.1 ПКУ)",
        ));
    }
    Ok(())
}

/// The errors of the rows against their receipts, and of the base of the distribution. The base is
/// judged only when the rows are valid.
fn row_errors(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    let goods = AdditionalCostsTables::F.goods;
    let rows = doc.rows(GOODS);
    if rows.is_empty() {
        out.error(super::common::no_rows(goods, false));
        return Ok(());
    }

    let allocation = allocation_of(doc)?;
    let mut seen: Vec<Batch> = Vec::new();
    let mut any_weight = false;
    let mut refused = false;
    for (i, row) in rows.iter().enumerate() {
        let (Some(receipt), Some(item)) = (row.read(R.receipt)?, row.read(R.item)?) else {
            continue;
        };
        let batch = Batch {
            receipt: receipt.id(),
            item,
        };
        if seen.contains(&batch) {
            refused = true;
            out.error(goods.row_error(i, R.item, "Цей товар цього надходження вже є в документі"));
            continue;
        }
        match share_base(ctx, doc, i, row, &batch, allocation)? {
            ShareBase::Refused(error) => {
                refused = true;
                out.error(*error);
            }
            ShareBase::Positive => any_weight = true,
            ShareBase::None => {}
        }
        seen.push(batch);
    }

    if !any_weight && !refused {
        out.error(FieldError::new(
            goods.name(),
            "Немає бази розподілу: суми (кількості, ваги) рядків нульові — оберіть інший спосіб розподілу",
        ));
    }
    Ok(())
}

/// What the costs of a row go to: the goods of one receipt.
#[derive(PartialEq)]
struct Batch {
    receipt: Id,
    item: Ref<Item>,
}

/// The base by which a row takes its share of the costs.
enum ShareBase {
    Positive,
    /// The row has nothing to be distributed by.
    None,
    /// The row does not fit its receipt.
    Refused(Box<FieldError>),
}

/// The base of the share of row `i`, or what is wrong with it.
fn share_base(
    ctx: &dyn PostingReads,
    doc: &Document,
    i: usize,
    row: &Row,
    batch: &Batch,
    allocation: Allocation,
) -> Result<ShareBase> {
    let goods = AdditionalCostsTables::F.goods;
    let refused_receipt = |message: String| {
        Ok(ShareBase::Refused(
            goods.row_error(i, R.receipt, message).into(),
        ))
    };

    let Some(receipt) = ctx.document_opt(&batch.receipt)? else {
        return refused_receipt("Надходження не знайдено".to_string());
    };
    let title = ctx
        .document_title(&receipt.id)?
        .unwrap_or_else(|| receipt.number.clone());
    if receipt.doc_type != PURCHASE_RECEIPT || receipt.org != doc.org {
        return refused_receipt(format!(
            "«{title}» не є надходженням товарів цієї організації"
        ));
    }
    if !receipt.is_posted() || receipt.deletion_mark {
        return refused_receipt(format!(
            "«{title}» не проведено. Проведіть надходження товарів, а потім додаткові витрати."
        ));
    }
    let Some(warehouse) = warehouse_of(&receipt)? else {
        return Ok(ShareBase::None);
    };
    if crate::ports::retail_pricing::sale_store(ctx, &doc.org, &warehouse)?.is_some() {
        return refused_receipt(format!(
            "«{title}» — надходження в магазин у цінах продажу; його вартість змінюють «Переоцінкою» (модуль «Роздріб»)"
        ));
    }

    // The batch is the receipt of this item on this warehouse.
    let (qty, sum) = received(ctx, &receipt, warehouse, batch.item)?;
    if !qty.is_positive() {
        return Ok(ShareBase::Refused(goods.row_error(
            i,
            R.item,
            format!(
                "«{title}» не приносило на склад товару «{}» — додаткові витрати відносять лише до партії цього надходження",
                ctx.repr(&batch.item.to_string())?
            ),
        ).into()));
    }

    let positive = match allocation {
        Allocation::ByAmount => sum.is_positive(),
        Allocation::ByQty => true,
        Allocation::ByWeight if row.read(R.weight)?.is_some_and(|w| w.is_positive()) => true,
        Allocation::ByWeight => {
            return Ok(ShareBase::Refused(
                goods
                    .row_error(
                        i,
                        R.weight,
                        "Для розподілу за вагою вкажіть вагу товару рядка",
                    )
                    .into(),
            ));
        }
    };
    Ok(if positive {
        ShareBase::Positive
    } else {
        ShareBase::None
    })
}

/// Warns about the share of the goods already gone in an earlier year or by an issue whose account
/// cannot take it: the share goes to other operating expenses (949), and the accountant moves it if
/// needed.
fn share_warnings(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    let lines = posting::cost_lines(ctx, doc)?;
    let accounts =
        module_sdk_ledger::register_side::RegisterAccounts::load(ctx, &doc.org, doc.date)?;
    for (i, line) in lines {
        if let Some(parts) = batch_split::cost_parts(ctx, doc, &accounts, &line)?
            && !batch_split::unfollowed(&parts).is_zero()
        {
            out.notice(Notice::on(TradeNotice::AdditionalCostsUnfollowed, AdditionalCostsTables::F.goods.row_error(
                i,
                R.cost_share,
                "Частина партії вибула в минулому році або так, що частку витрат не можна віднести на рахунок того вибуття (повернення постачальнику, передача на комісію чи в переробку): її віднесено на інші витрати (Дт 949); за потреби перенесіть її (НП(С)БО 9 п. 9)",
            )));
        }
    }
    Ok(())
}
