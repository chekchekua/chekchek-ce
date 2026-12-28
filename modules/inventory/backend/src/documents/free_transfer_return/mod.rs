//! «Повернення безоплатно переданих запасів» (`inventory.free_transfer_return`): the recipient
//! gives back goods that «Безоплатна передача запасів» handed over (bonus goods, a gift).
//!
//! * The goods come back at the cost of that very transfer: the returned share of what it wrote off
//!   (`returnOf` of the costing protocol, НП(С)БО 9 п. 16).
//! * In the year of the transfer the expense is reversed in red, Дт 93 (949) Кт 281 with a minus:
//!   the correspondence of the transfer itself stays, because by Інструкція № 291 account 93 is
//!   credited only to 79. The VAT the transfer charged on the returned share is reversed in the
//!   same way, Дт 93 Кт 643 with a minus: until the adjustment is registered, the decrease waits on
//!   643 (пп. 192.1.1 ПКУ).
//! * A transfer of an earlier year is in the statements of that year, and a return is a new event,
//!   not an error (НП(С)БО 6 п. 4): Дт 281 Кт 716 at cost and Дт 643 Кт 719 for the VAT.
//! * The event `MIN_BASE` with the sign −1 names the transfer: the VAT module draws up the
//!   adjustments of both tax invoices of the transfer, the one at the zero price and the one of
//!   type 15 (Порядок № 1307 п. 15).
//!
//! The transfer itself does not change.

/// Print forms of the document.
pub mod print {
    pub mod free_transfer_return_act;
}

use crate::rules::return_within_sale;
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::vat::liability;
use module_sdk_ledger::vat::min_base;
use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{IncomeItem, Warehouse};
use module_sdk_ledger::document::cost_columns;
use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::kinds::{Counterparty, Item};
use module_sdk_ledger::links::Returns;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{COSTING, CR_SUB, MovesStock, RETURN_OF};
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, Link, Ref,
    Remainder, TableSet, Taken, TypedRow,
};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates};

use super::common::{GOODS_LABEL, GoodsRow, IssueTotals, check_goods_rows, stock_item};
use super::free_returns::{self, BaseWords};
use super::free_transfer::{FreeTransfer, FreeTransferHeader, RecipientKind};
use crate::domain::costing::RED_ENTRY;
use crate::model::accounts::{StockAccounts, refuse_sale_store};
use crate::model::items;
use crate::rules::notices::InventoryNotice;

module_sdk_ledger::document_kind!(
    /// «Повернення безоплатно переданих запасів».
    pub FreeTransferReturn = "inventory.free_transfer_return"
);
module_sdk_ledger::typed_document!(
    FreeTransferReturn => header = FreeTransferReturnHeader, tables = FreeTransferReturnTables, totals = IssueTotals
);

/// The words of the checks against the transfer.
const WORDS: BaseWords = BaseWords {
    by: "за передачею",
    moved: "передано",
};

/// The header of «Повернення безоплатно переданих запасів».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct FreeTransferReturnHeader {
    /// The transfer whose goods come back.
    #[field(
        label = "Безоплатна передача",
        hint = "Документ, яким товар передано: за ним беруться собівартість і податок на додану вартість повернутої частини",
        choice(
            ChoiceParam::values(super::free_transfer::STATUS_PARAM, &[DocStatus::Posted.code()])
                .message("{value} не проведено. Проведіть документ або оберіть інший.")
        )
    )]
    pub transfer: Link<Returns, FreeTransfer>,
    #[field(
        label = "Одержувач",
        fill_from(Self::F.transfer, FreeTransferHeader::F.recipient),
        party(role = crate::model::roles::DONEE, extra)
    )]
    pub recipient: Ref<Counterparty>,
    #[field(
        label = "Склад",
        hint = "Куди повертаються запаси",
        fill_from(Self::F.transfer, FreeTransferHeader::F.warehouse)
    )]
    pub warehouse: Ref<Warehouse>,
    #[field(
        label = "Підтвердний документ",
        hint = "Накладна на повернення, акт, лист отримувача"
    )]
    pub supporting_document: Option<String>,
}

/// A goods row: the item, the quantity and its share of the cost of the transfer.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct FreeTransferReturnLine {
    #[field(label = "Номенклатура", meta = stock_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(
        label = "Сума за собівартістю",
        read_only,
        hint = "Частка собівартості, з якою передача списала ці запаси: за нею вони повертаються на склад"
    )]
    pub amount: Option<Amount>,
}

/// The tables of «Повернення безоплатно переданих запасів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct FreeTransferReturnTables {
    #[table(label = GOODS_LABEL)]
    pub goods: Vec<FreeTransferReturnLine>,
}

/// The warning for goods that a recipient who is not a VAT payer returns.
pub const NOT_PAYER_WARNING: &str = "Отримувач не платник ПДВ. Програма зменшує податкові зобов'язання безоплатної передачі на повернуту частину: оплати не було, тож повертати кошти не потрібно. Пункт 192.2 ПКУ пов'язує зменшення з повною грошовою компенсацією, і прямої відповіді про безоплатну передачу немає. Якщо зобов'язання вирішено не зменшувати, не складайте розрахунки коригування";

/// The warning for goods that a charity returns.
pub const CHARITY_WARNING: &str = "Передача благодійній організації — звільнене постачання, її податкові зобов'язання нараховано за пунктом 198.5 ПКУ у зведеній податковій накладній. Цей документ повертає запаси, а зобов'язань не зменшує: складіть розрахунок коригування до зведеної податкової накладної вручну";

/// «Повернення безоплатно переданих запасів».
pub struct FreeTransferReturnType;

/// What the transfer wrote off for an item: the quantity, the cost, and the request that names the
/// debit of the expense.
#[derive(Debug, Clone)]
struct Issued {
    qty: Qty,
    cost: Amount,
    rate: VatRate,
    request: CostingRequest,
}

/// The issues of the transfer `base` by item.
fn issued(ctx: &dyn PostingReads, base: &Document) -> Result<BTreeMap<Id, Issued>> {
    let rates = VatRates::on(ctx, base.date)?;
    let mut cost_by_line: BTreeMap<i64, Amount> = BTreeMap::new();
    for m in ctx.recorder_movements(&base.id)? {
        if m.register == StockRecord::CODE && m.sign < 0 && m.source == COSTING {
            *cost_by_line.entry(m.line_no).or_insert(Amount::ZERO) +=
                m.row.amount(StockRecord::F.amount.name())?;
        }
    }
    let mut out: BTreeMap<Id, Issued> = BTreeMap::new();
    for r in ctx.recorder_costing_requests(&base.id)? {
        let request = r.request;
        // An issue of goods without cost writes nothing off: it has no movement to add.
        let cost: Amount = cost_by_line.remove(&request.line_no).into_iter().sum();
        match out.get_mut(&request.item) {
            Some(x) => {
                x.qty += request.qty;
                x.cost += cost;
            }
            None => {
                let rate =
                    module_sdk_ledger::vat::item_rate_of(ctx, Ref::new(request.item), &rates)?;
                out.insert(
                    request.item,
                    Issued {
                        qty: request.qty,
                        cost,
                        rate,
                        request,
                    },
                );
            }
        }
    }
    Ok(out)
}

/// The base and the VAT that the transfer charged, by rate (its events of the minimum base).
fn charged(ctx: &dyn PostingReads, base: &Document) -> Result<BTreeMap<String, (Amount, Amount)>> {
    let mut out: BTreeMap<String, (Amount, Amount)> = BTreeMap::new();
    for m in ctx.recorder_movements(&base.id)? {
        if m.register != module_sdk_ledger::vat::VAT_EVENTS {
            continue;
        }
        let attrs = m.attrs_as::<VatEventAttrs>()?;
        let (Some(rate), Some(net), Some(true)) = (attrs.vat_rate, attrs.base, attrs.free) else {
            continue;
        };
        let vat = m.row.amount(VatEventRecord::F.vat_amount.name())?;
        let e = out
            .entry(rate.code().to_string())
            .or_insert((Amount::ZERO, Amount::ZERO));
        e.0 += net;
        e.1 += vat;
    }
    Ok(out)
}

/// The share of the charged VAT that falls on the returned goods, by rate: the liabilities of a
/// rate are divided by the cost of its goods, which was their base (п. 188.1 ПКУ).
fn returned_vat(
    issued: &BTreeMap<Id, Issued>,
    returned: &[(Id, Qty)],
    charged: &BTreeMap<String, (Amount, Amount)>,
) -> Vec<(VatRate, Amount, Amount)> {
    let mut whole: BTreeMap<&str, (VatRate, Amount, Amount)> = BTreeMap::new();
    for x in issued.values() {
        whole
            .entry(x.rate.code())
            .or_insert((x.rate, Amount::ZERO, Amount::ZERO))
            .1 += x.cost;
    }
    for (item, qty) in returned {
        if let Some(x) = issued.get(item)
            && let Some(w) = whole.get_mut(x.rate.code())
        {
            w.2 += qty.share_of(x.qty, x.cost);
        }
    }
    let mut out = Vec::new();
    for (code, (rate, cost, back)) in whole {
        let Some((net, vat)) = charged.get(code) else {
            continue;
        };
        if !cost.is_positive() || !back.is_positive() {
            continue;
        }
        let share = |a: Amount| liability::share(a, back, cost);
        out.push((rate, share(*net), share(*vat)));
    }
    out
}

/// The debit subconto of the transfer's own expense entry, as its request resolved them.
fn expense_subs(expense: &CostingRequest) -> Vec<String> {
    expense
        .dr_sub
        .iter()
        .map(|s| s.as_deref().map_or_else(String::new, str::to_string))
        .collect()
}

/// The predefined income item of 719 for the VAT of goods returned in a later year.
fn vat_income_item(ctx: &dyn PostingReads) -> Result<Ref<IncomeItem>> {
    items::RETURNED_FREE_TRANSFER_VAT.find(ctx)?.ok_or_else(|| {
        Error::internal("немає статті доходів «ПДВ безоплатно переданих і повернутих запасів»")
    })
}

/// The entry of `vat` on the expense of the transfer with a minus; `credit` carries the analytics
/// of 643.
fn red_expense(
    expense: &CostingRequest,
    chart: &Chart,
    vat: Amount,
    credit: GlEntry,
) -> Result<GlEntry> {
    let mut e = GlEntry::between(
        Account::parse(&expense.dr_account, chart)?,
        acc::TAX_LIABILITIES.account(),
        -vat,
    )
    .dr_subs(expense_subs(expense));
    e.cr_sub = credit.cr_sub;
    Ok(e)
}

/// The attributes of the event of the decrease of the base `net` at `rate`.
fn event_attrs(doc: &Document, base: &Document, rate: VatRate, net: Amount) -> VatEventAttrs {
    VatEventAttrs {
        vat_rate: Some(rate),
        doc_type: Some(doc.doc_type.to_string()),
        base: Some(net),
        sale: Some(base.id),
        free: Some(true),
        ..VatEventAttrs::default()
    }
}

/// Books the decrease of the liabilities of the transfer: the entry against 643 and the event of
/// the minimum base with the sign −1, by rate.
fn book_vat(
    ctx: &PostingCtx<'_>,
    set: &mut MovementSet,
    (doc, base): (&Document, &Document),
    recipient: Ref<Counterparty>,
    expense: &CostingRequest,
    shares: &[(VatRate, Amount, Amount)],
) -> Result<()> {
    use module_sdk_ledger::vat::{Kind643, balance_kind};
    let rates = VatRates::on(ctx, base.date)?;
    let chart = ctx.chart()?;
    let kind = balance_kind::kind_ref(ctx, Kind643::PendingAdjustment)?;
    let content = format!(
        "Зменшення податкових зобов'язань на повернуту частину безоплатної передачі (п. 188.1, 192.1 ПКУ), {}",
        doc.number
    );
    for (rate, net, vat) in shares {
        let waiting = || acc::TAX_LIABILITIES.with((Some(recipient), None, kind));
        let entry = if free_returns::of_past_year(base, doc) {
            let income = vat_income_item(ctx)?;
            acc::entry(
                waiting(),
                acc::OTHER_OPERATING_INCOME_ITEMS.with(Some(income)),
                *vat,
            )
        } else {
            // A zero entry gives the credit analytics of 643 in the order of the chart.
            let zero = acc::OTHER_OPERATING_EXPENSE_ITEMS.with(None);
            let credit = acc::entry(zero, waiting(), Amount::ZERO);
            red_expense(expense, &chart, *vat, credit)?
        };
        set.entry(entry.content(content.clone()));
        set.movement(
            VatEvent::out(min_base::EVENT)
                .sign(-1)
                .party(recipient.id(), None)
                .amounts(*net + *vat, *vat)
                .rate(&rates, rate.code())
                .attrs(event_attrs(doc, base, *rate, *net))
                .movement(),
        );
    }
    Ok(())
}

/// The return of a transfer of an earlier year: it debits the stock and credits 716 with the income
/// item `recovery`.
fn recovered(request: CostingRequest, recovery: Option<Id>) -> CostingRequest {
    request
        .cr(acc::WRITTEN_OFF_ASSETS_RECOVERED.account())
        .attr_value(CR_SUB, json!([recovery]))
}

/// The return of a transfer of this year: the cost leaves the expense of the issue in red.
fn red_of(request: CostingRequest, issue: &CostingRequest) -> CostingRequest {
    request
        .cr_account(&issue.dr_account)
        .attr_value(CR_SUB, json!(issue.dr_sub))
        .attr_value(RED_ENTRY, json!(true))
}

/// The error of row `i`: the transfer has not written its item off.
fn not_issued(i: usize) -> Error {
    let (table, item) = (
        FreeTransferReturnTables::F.goods,
        FreeTransferReturnLine::F.item,
    );
    Error::field(
        super::common::path(table, i, item),
        "цих запасів безоплатною передачею не списано",
    )
}

impl DocumentType for FreeTransferReturnType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            FreeTransferReturn::CODE,
            "Повернення безоплатно переданих запасів",
            "Повернення безоплатно переданих запасів",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&[StockRecord::CODE, VatEventRecord::CODE])
        .number_prefix("ПБП-")
        .printable()
        .based_on_type::<FreeTransfer>()
        .base_date(
            BaseDate::consumes("повертають запаси, передані цим документом")
                .field(FreeTransferReturnHeader::F.transfer.name())
                .message("Документ «{base}» пізніший за дату повернення {date}. Оберіть передачу не пізніше {date} або змініть дату повернення."),
        )
        .base_side(
            BaseSide::header(FreeTransferReturnHeader::F.recipient.name())
                .base_field(FreeTransferHeader::F.recipient.name())
                .fixed()
                .message("Запаси за документом «{base}» отримав «{expected}», а не «{value}»"),
        )
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        .header_of::<FreeTransferReturnHeader>()
        .tables_of::<FreeTransferReturnTables>()
    }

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
                .reason("Повернення складається за проведеною безоплатною передачею")
        })
    }

    /// The share of the cost of the transfer in the rows.
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let l = FreeTransferReturnLine::F;
        let costs = match doc.header.read(FreeTransferReturnHeader::F.transfer)? {
            Some(base) => costs(ctx, &base.id())?,
            None => BTreeMap::new(),
        };
        let mut total = Amount::ZERO;
        for row in doc.rows_mut(FreeTransferReturnTables::F.goods.name()) {
            let share = match (row.read(l.item)?, row.read(l.qty)?) {
                (Some(item), Some(qty)) => costs
                    .get(&item.id())
                    .filter(|(whole, _)| whole.is_positive())
                    .map(|(whole, cost)| qty.share_of(*whole, *cost)),
                _ => None,
            };
            match share {
                Some(cost) => {
                    row.write(l.amount, cost);
                    total += cost;
                }
                None => super::common::clear(row, l.amount),
            }
        }
        doc.totals.write(IssueTotals::F.total, total);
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
        let f = FreeTransferReturnHeader::F;
        let Some(base) = doc.header.read(f.transfer)? else {
            return Ok(());
        };
        let Some(base) = ctx.document_opt(&base.id())? else {
            return Ok(());
        };
        if !ctx.is_vat_payer(&doc.org, base.date)? {
            return Ok(());
        }
        match base.header.read(FreeTransferHeader::F.recipient_kind)? {
            Some(RecipientKind::Charity) => {
                out.notice(
                    Notice::new(InventoryNotice::FreeReturnOfCharity, CHARITY_WARNING)
                        .at(f.transfer.name()),
                );
            }
            Some(RecipientKind::Ordinary | RecipientKind::StateCommunity) => {
                if let Some(recipient) = doc.header.read(f.recipient)?
                    && let Some(card) = ctx.catalog_item_opt(&recipient.id())?
                    && !module_sdk_ledger::vat::counterparty_vat_payer_on(&card.data, base.date)?
                {
                    out.notice(
                        Notice::new(InventoryNotice::FreeReturnByNonPayer, NOT_PAYER_WARNING)
                            .at(f.recipient.name()),
                    );
                }
            }
            Some(RecipientKind::Defense) | None => {}
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = FreeTransferReturnHeader::read(&doc.header)?;
        let goods = FreeTransferReturnTables::read(&doc.tables)?.goods;
        let base = ctx.document(&h.transfer.id())?;
        let issued = issued(ctx, &base)?;
        let stock = StockAccounts::for_posting(ctx)?;
        let past = free_returns::of_past_year(&base, doc);
        let recovery = IncomeItem::LOSS_RECOVERY.find(ctx)?.map(|r| r.id());
        let recipient = ctx.repr(&h.recipient.id().to_string())?;
        let content = format!(
            "Повернення безоплатно переданих запасів {}: {recipient}",
            doc.number
        );
        let mut set = MovementSet::new();
        let mut returned: Vec<(Id, Qty)> = Vec::new();
        for (i, row) in goods.iter().enumerate() {
            let Some(source) = issued.get(&row.item.id()) else {
                return Err(not_issued(i));
            };
            let account = stock.of(ctx, &row.item.id())?;
            let request =
                CostingRequest::of_stock(h.warehouse, row.item, row.qty, account.into_account())
                    .content(content.clone())
                    .line(cost_columns::cost_line(goods.len(), i, 0)?)
                    .attr_value(RETURN_OF, json!(base.id));
            set.cost(if past {
                recovered(request, recovery)
            } else {
                red_of(request, &source.request)
            });
            returned.push((row.item.id(), row.qty));
        }
        let shares = returned_vat(&issued, &returned, &charged(ctx, &base)?);
        if let Some(first) = goods.first().and_then(|r| issued.get(&r.item.id())) {
            let docs = (doc, &base);
            book_vat(ctx, &mut set, docs, h.recipient, &first.request, &shares)?;
        }
        Ok(set)
    }
}

/// What the transfer wrote off by item: the quantity and the cost.
fn costs(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    base: &Id,
) -> Result<BTreeMap<Id, (Qty, Amount)>> {
    let s = StockRecord::F;
    let mut out: BTreeMap<Id, (Qty, Amount)> = BTreeMap::new();
    for m in ctx.recorder_movements(base)? {
        if m.register != StockRecord::CODE || m.sign >= 0 || m.source != COSTING {
            continue;
        }
        let Some(item) = m.row.dim(s.item.name()) else {
            continue;
        };
        let item = Id::parse(item)?;
        let e = out.entry(item).or_insert((Qty::ZERO, Amount::ZERO));
        e.0 += m.row.qty(s.qty.name())?;
        e.1 += m.row.amount(s.amount.name())?;
    }
    Ok(out)
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(FreeTransferReturnType)
        .print(print::free_transfer_return_act::FreeTransferReturnAct)
        .moves_stock()
        .legal_path(return_within_sale::CODE)
        .typed::<FreeTransferReturn>()
        .invariants()
        .based_on::<FreeTransfer>();
}

/// Invariants: the goods rows, a warehouse that is not a shop at sale prices, a posted transfer,
/// and no more of an item than the transfer has left.
impl DocInvariants for FreeTransferReturn {
    type Reading = DocDraft<FreeTransferReturn>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = FreeTransferReturnHeader::F;
        let l = FreeTransferReturnLine::F;
        let goods = FreeTransferReturnTables::F.goods;
        let rows: Vec<GoodsRow> = doc
            .tables
            .goods
            .iter()
            .map(|r| GoodsRow {
                item: r.item,
                qty: r.qty,
            })
            .collect();
        check_goods_rows(ctx, goods, (l.item, l.qty), &rows, errors)?;
        refuse_sale_store(ctx, &doc.doc.org, f.warehouse, doc.header.warehouse, errors)?;
        let Some(base) = doc.header.transfer else {
            return Ok(());
        };
        let base = ctx.document(&base.id())?;
        if !base.is_posted() {
            errors.push(
                f.transfer
                    .error("передачу не проведено: проведіть її або оберіть іншу"),
            );
            return Ok(());
        }
        free_returns::check_left(ctx, (&doc.doc, &base), goods, l.qty, &rows, &WORDS, errors)
    }
}

/// «Повернення» на підставі «Безоплатної передачі»: what the recipient has not returned yet.
impl FromBasis<FreeTransfer> for FreeTransferReturn {
    fn from_basis(
        basis: &DocDraft<FreeTransfer>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let f = FreeTransferReturnHeader::F;
        doc.header.write(f.transfer, Link::new(basis.doc.id));
        if let Some(r) = basis.header.recipient {
            doc.header.write(f.recipient, r);
        }
        if let Some(w) = basis.header.warehouse {
            doc.header.write(f.warehouse, w);
        }
        let left =
            taken.rest(|took| free_returns::left(&basis.doc, took, FreeTransferReturn::CODE))?;
        *doc.rows_mut(FreeTransferReturnTables::F.goods.name()) =
            free_returns::rows_left(&basis.doc, left.get())?;
        Ok(left.map(|_| ()))
    }
}
