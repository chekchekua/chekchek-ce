//! Operations of an export or an import of goods under the currency supervision of their limit term
//! (Закон № 2473-VIII ст. 13; Постанова НБУ № 18 п. 14-2, 14-3, 14-6) that are not settled for the
//! bank on a date: the read model of the report `trade.fx_settlement_terms`, of the warning of a
//! debt offset with a nonresident and of the closing step `trade.settlements_check`.
//!
//! **What is under the term.** The settlements (`settlements`) of a contract with a nonresident:
//! * on the customer side, a sale that is an export of goods (`exportSale`, the customs declaration
//!   ЕК-10): the term runs from the date of the declaration (ст. 13 ч. 2);
//! * on the supplier side, an advance paid by money under a contract marked «Імпорт: аванс під
//!   граничним строком» (`crate::extensions::contract`), for an import of goods or of services
//!   alike (Інструкція НБУ № 7 розд. II п. 6 пп. 2, розд. III п. 9 пп. 3, 4): the term runs from
//!   the payment (ст. 13 ч. 3) until the delivery.
//!
//! A contract with a nonresident supplier written before the mark was derived has no value of it:
//! its advances are not supervised, but [`unmarked_advances`] names them, so that they do not stay
//! outside the control in silence. A mark that the accountant removed is a decision.
//!
//! An operation smaller in hryvnias than the norm `trade.fx_settlement_min_amount` on its date is
//! not under the term (п. 14-3 пп. 1); a date without a version of `trade.fx_settlement_term_days`
//! has no term. **The term** of an operation is that of the version on its date. A good in a row of
//! the list `trade.fx_settlement_special_terms` (Постанова НБУ № 67 п. 1-2 – 1-5, by the УКТ ЗЕД
//! code on the item card; for an advance, the code on the contract card) has that row's term; a
//! sale of goods with different terms takes the shortest.
//!
//! **What delivers an import.** A delivery by the supplier (the settlements grow) settles the
//! advances, the oldest first. A receipt with a posted customs declaration
//! (`trade.customs_declaration`) delivers at the moment of the latest of its declarations, earlier
//! or later than the receipt: the bank ends the supervision by the ІМ-40 declaration of the
//! register (п. 9 пп. 3). A receipt without one, and an act of services, deliver at their own
//! moment.
//!
//! **A minor remainder.** After a payment, a delivery or an offset that ends the supervision, an
//! operation whose unsettled remainder in hryvnias, at the rate of the day of that event, is less
//! than `trade.fx_settlement_min_amount` of that day is settled for the bank (Інструкція № 7
//! розд. III п. 9 пп. 1); a remainder equal to it stays, provisionally.
//!
//! **What settles it for the bank.** The movements of the contract are taken in their order, in the
//! contract currency (the revaluations change only the hryvnias and are skipped), the oldest debt
//! paid first. A decrease of the debt by an offset of mutual claims (`Cap::DebtOffset`) on a date
//! when the switch `trade.fx_offset_keeps_supervision` is in force settles the debt in the books
//! but not for the bank (п. 14-6): the operation stays unpaid, with that part as «погашено
//! заліком».

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::core_catalogs::{CONTRACT_KIND_PURCHASE, ContractData, ItemData};
use module_sdk_ledger::kernel::{CurAmount, Currency, Exact, Moment, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{AnyDocRef, FieldSet, RegisterRecord, TypedRow};
use module_sdk_ledger::{Names, format};

use crate::documents::codes::{CUSTOMS_DECLARATION, SALES_INVOICE};
use crate::documents::common::GOODS;
use crate::documents::model::SaleGoodsRow;
use crate::documents::sales_invoice::SalesInvoiceHeader;
use crate::domain::fx_term;
use crate::extensions::contract::ContractStats;
use crate::model::norms::{
    FX_MIN_AMOUNT, FX_OFFSET_KEEPS_SUPERVISION, FX_PENALTY_RATE, FX_SPECIAL_TERMS, FX_TERM_COUNT,
    FX_TERM_DAYS, FxDirection,
};
use crate::rules::TradeNotice;

/// The kind of the operation: an export of goods (the proceeds are due within the term from the
/// customs declaration) or an advance for an import of goods or of services (the delivery is due
/// within the term from the payment). The labels are those of the «Операція» column and of the
/// report's filter.
#[derive(module_sdk_ledger::typed::FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxKind {
    #[value(code = "EXPORT", label = "Експорт товарів")]
    Export,
    #[value(code = "IMPORT_ADVANCE", label = "Аванс за імпорт")]
    ImportAdvance,
}

/// An operation under the term that is not settled for the bank on the requested date.
#[derive(Debug, Clone, PartialEq)]
pub struct FxOperation {
    /// The document of the operation: the sale of the export, the payment of the advance.
    pub document: Id,
    pub kind: FxKind,
    pub counterparty: Id,
    pub contract: Id,
    /// The currency of the contract (`UAH` for a hryvnia contract).
    pub currency: Currency,
    /// The day the term runs from: the date of the customs declaration, of the payment.
    pub start: Date,
    /// «МД № … від …» for an export, the number of the payment for an advance.
    pub title: String,
    /// What is unpaid for the bank, in the contract currency.
    pub unpaid: Amount,
    /// The part of it settled in the books by offsets (п. 14-6).
    pub offset: Amount,
    /// The term in days, from the version on the date of the operation.
    pub term_days: u32,
    /// The last day of the term.
    pub deadline: Date,
}

/// An operation's penalty estimate on a date (ст. 13 ч. 5): the days overdue, the rate on the
/// violation day (`None` for a hryvnia contract or a rate not loaded) and the amount.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Penalty {
    pub days: i64,
    pub rate: Option<Rate>,
    pub amount: Amount,
}

/// The warning about an advance of [`unmarked_advances`], with the last day of its term.
pub fn unmarked_notice(names: &Names<'_>, op: &FxOperation) -> Notice {
    Notice::new(
        TradeNotice::FxImportUnmarked,
        format!(
            "{}, договір «{}»: аванс {} від {} на {} {} не під контролем граничного строку розрахунків, а строк спливає {} ({} днів, п. 14-2 Постанови НБУ № 18). Поставте в картці договору позначку «Імпорт: аванс під граничним строком»",
            names.get(&op.counterparty.to_string()),
            names.get(&op.contract.to_string()),
            op.title,
            format::date(op.start),
            format::amount(op.unpaid),
            op.currency.as_str(),
            format::date(op.deadline),
            op.term_days
        ),
    )
}

/// Estimates the penalty of `op` on `at`.
pub fn penalty(ctx: &dyn PostingReads, op: &FxOperation, at: Date) -> Result<Penalty> {
    let days = fx_term::days_overdue(op.deadline, at);
    if days == 0 {
        return Ok(Penalty {
            days,
            rate: None,
            amount: Amount::ZERO,
        });
    }
    let violation = fx_term::violation_day(op.deadline);
    let (rate, uah) = if op.currency.is_uah() {
        (None, op.unpaid)
    } else {
        match module_sdk_ledger::fx::fx_rate_on(ctx, op.currency, violation)? {
            Some(r) => (
                Some(r.rate()),
                module_sdk_ledger::kernel::FxRate::convert(
                    r,
                    CurAmount::new(op.unpaid, op.currency),
                )
                .map_err(|e| Error::internal(e.to_string()))?,
            ),
            None => (None, Amount::ZERO),
        }
    };
    let amount = match FX_PENALTY_RATE.on(ctx, violation)? {
        Some(p) => fx_term::penalty(uah, p, days),
        None => Amount::ZERO,
    };
    Ok(Penalty { days, rate, amount })
}

/// One open debt in the queue of a contract: the controlled operation it is (an index into the
/// operations), or a debt with no term, and its open amount in the currency.
struct Open {
    op: Option<usize>,
    open: Amount,
}

/// An operation being built.
struct Building {
    /// `None` for an operation that is not under the term (smaller than the norm, or an advance not
    /// paid in money): the deliveries still settle it in its turn, so they never reach a later
    /// advance.
    op: Option<FxOperation>,
    /// Not under the term because it is smaller than the norm.
    minor: bool,
    open: Amount,
    offset: Amount,
    /// The bank ended the supervision on a minor remainder. The remainder is still to be settled,
    /// so it keeps its place in the queue.
    ended: bool,
}

impl Building {
    fn new(found: Found, open: Amount) -> Building {
        let minor = matches!(found, Found::Minor);
        let op = match found {
            Found::Under(op) => Some(op),
            Found::Minor | Found::Outside => None,
        };
        Building {
            op,
            minor,
            open,
            offset: Amount::ZERO,
            ended: false,
        }
    }
}

/// How the supervision treats a debt or an advance.
enum Found {
    Under(FxOperation),
    /// Smaller than `trade.fx_settlement_min_amount` on its date.
    Minor,
    /// Not an operation of the supervision at all.
    Outside,
}

/// The unsettled operations of the organization with nonresidents on a date.
#[derive(Debug, Default)]
pub struct Supervised {
    /// The operations under the term.
    pub operations: Vec<FxOperation>,
    /// The kinds of the operations the bank does not watch, one for each: smaller than the minor
    /// amount, or with a smaller remainder.
    pub minor: Vec<FxKind>,
}

/// The operations under the term that are not settled for the bank at `at`; `exclude` is a document
/// whose own movements are left out (a debt offset judging the debts before it).
pub fn open_operations(
    ctx: &dyn PostingReads,
    org: Id,
    at: MomentBound,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<FxOperation>> {
    Ok(supervised(ctx, org, at, exclude)?.operations)
}

/// [`open_operations`] together with the operations below the minor amount.
pub fn supervised(
    ctx: &dyn PostingReads,
    org: Id,
    at: MomentBound,
    exclude: Option<AnyDocRef>,
) -> Result<Supervised> {
    operations(ctx, org, at, exclude, Contracts::Supervised)
}

/// The import advances that would be under the term at `at`, under the contracts with a nonresident
/// supplier whose card does not say whether they are.
pub fn unmarked_advances(
    ctx: &dyn PostingReads,
    org: Id,
    at: MomentBound,
) -> Result<Vec<FxOperation>> {
    Ok(operations(ctx, org, at, None, Contracts::Unmarked)?.operations)
}

/// Which contracts are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Contracts {
    /// The exports, and the imports marked «Імпорт: аванс під граничним строком».
    Supervised,
    /// The purchases whose card has no value of the mark.
    Unmarked,
}

impl Contracts {
    /// Whether the side of the contract `card` is read.
    fn take(self, card: &CatalogItem, customer: bool) -> Result<bool> {
        if customer {
            return Ok(self == Contracts::Supervised);
        }
        let mark = card.data.read(ContractStats::F.import_goods)?;
        Ok(match self {
            Contracts::Supervised => mark == Some(true),
            Contracts::Unmarked => {
                let kind = card.data.read(<ContractData as FieldSet>::F.kind)?;
                mark.is_none() && kind.as_deref() == Some(CONTRACT_KIND_PURCHASE)
            }
        })
    }
}

/// The open operations of the contracts `of`.
fn operations(
    ctx: &dyn PostingReads,
    org: Id,
    at: MomentBound,
    exclude: Option<AnyDocRef>,
    of: Contracts,
) -> Result<Supervised> {
    // Reads all movements, not only those through `at`: a receipt after `at` whose customs
    // declaration is before it has delivered for the bank (Інструкція № 7 п. 9 пп. 3).
    let mut query = MovementQuery::new(SettlementRecord::CODE, org);
    if let Some(doc) = exclude {
        query = query.exclude_recorder(doc.id());
    }
    let declared = declarations(ctx, org)?;
    let mut by_contract: BTreeMap<ContractSide, Vec<Move>> = BTreeMap::new();
    // A record's amount in the contract currency is read with the currency of the contract card.
    let currencies = module_sdk_ledger::typed::Currencies::of(ctx);
    for m in ctx.movements(&query)? {
        let r = SettlementRecord::from_movement_in(&m, &currencies)?;
        let (Some(cp), Some(contract)) = (r.counterparty, r.contract) else {
            continue;
        };
        let customer = r.side == Side::Customer;
        // A delivery by the supplier through a receipt with a customs declaration counts at the
        // moment of the declaration.
        let delivery = !customer && signed(&m, &r).is_positive();
        let moment = match declared.get(&m.recorder_id) {
            Some(d) if delivery => *d,
            Some(_) | None => m.moment,
        };
        if !at.includes(moment) {
            continue;
        }
        by_contract
            .entry(ContractSide {
                counterparty: cp.id(),
                contract: contract.id(),
                customer,
            })
            .or_default()
            .push(Move { moment, m, r });
    }
    let mut out = Supervised::default();
    for (key, mut moves) in by_contract {
        let ContractSide {
            counterparty: cp,
            contract,
            customer,
        } = key;
        if !module_sdk_ledger::settlements::accounts::is_nonresident(ctx, &cp)? {
            continue;
        }
        let card = ctx.catalog_item(&contract)?;
        let currency = Currency::parse(&module_sdk_ledger::fx::currency_of(ctx, &card)?)
            .map_err(|e| Error::internal(e.to_string()))?;
        if !of.take(&card, customer)? {
            continue;
        }
        let import_code = card.data.read(ContractStats::F.import_uktzed)?;
        moves.sort_by_key(|mv| (mv.moment, mv.m.id));
        let deal = Deal {
            counterparty: cp,
            contract,
            currency,
            import_code,
        };
        contract_operations(ctx, &deal, customer, &moves, &mut out)?;
    }
    out.operations.sort_by_key(|o| (o.start, o.document));
    Ok(out)
}

/// One side of a contract, in the order the operations are read.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ContractSide {
    counterparty: Id,
    contract: Id,
    customer: bool,
}

/// A settlement movement with the moment at which it counts for the bank.
struct Move {
    moment: Moment,
    m: StoredMovement,
    r: SettlementRecord,
}

/// The contract of the operations: its counterparty, its currency and the УКТ ЗЕД code of the goods
/// it imports (from the contract card).
struct Deal {
    counterparty: Id,
    contract: Id,
    currency: Currency,
    import_code: Option<String>,
}

/// The amount of a movement in the contract currency, signed (+ the debt grows).
fn signed(m: &StoredMovement, r: &SettlementRecord) -> Amount {
    if m.sign < 0 {
        -r.cur_amount.amount()
    } else {
        r.cur_amount.amount()
    }
}

/// The organization's receipts with a posted customs declaration, each with the moment of its
/// latest declaration.
fn declarations(ctx: &dyn PostingReads, org: Id) -> Result<HashMap<Id, Moment>> {
    // Loads the tables too, because the receipt is a field of the declaration's rows.
    let docs = ctx.all_documents(&DocFilter {
        org: Some(org),
        types: Some(vec![CUSTOMS_DECLARATION.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut out: HashMap<Id, Moment> = HashMap::new();
    for d in docs {
        let at = Moment::new(d.date, d.seq);
        for receipt in crate::documents::customs_declaration::receipt_ids(&d)? {
            out.entry(receipt)
                .and_modify(|m| *m = (*m).max(at))
                .or_insert(at);
        }
    }
    Ok(out)
}

/// Whether the remainder `open`, in the operation's currency, is less than the minor amount on
/// `date` (the day of the last event, at that day's rate), so the bank ends the supervision
/// (Інструкція № 7 розд. III п. 9 пп. 1). Provisionally, an equal remainder is not less. Without a
/// version of the norm or without a rate it is not known to be minor.
fn minor_rest(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    currency: Currency,
    open: Amount,
    date: Date,
) -> Result<bool> {
    let Some(min) = FX_MIN_AMOUNT.on(ctx, date)? else {
        return Ok(false);
    };
    let uah = if currency.is_uah() {
        open
    } else {
        let Some(rate) = module_sdk_ledger::fx::fx_rate_on(ctx, currency, date)? else {
            return Ok(false);
        };
        module_sdk_ledger::kernel::FxRate::convert(rate, CurAmount::new(open, currency))
            .map_err(|e| Error::internal(e.to_string()))?
    };
    Ok(uah < min)
}

/// Ends the supervision of those operations in `touched` whose remainder became minor on `date`.
fn end_minor(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    ops: &mut [Building],
    touched: &[usize],
    currency: Currency,
    date: Date,
) -> Result<()> {
    for &i in touched {
        if let Some(b) = ops.get_mut(i)
            && b.open.is_positive()
            && minor_rest(ctx, currency, b.open, date)?
        {
            b.ended = true;
        }
    }
    Ok(())
}

/// Adds to `out` the operations of one contract and side, from its movements in order.
fn contract_operations(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    deal: &Deal,
    customer: bool,
    moves: &[Move],
    out: &mut Supervised,
) -> Result<()> {
    let mut supervision = Supervision {
        ctx,
        deal,
        ops: Vec::new(),
        queue: Vec::new(),
        surplus: Amount::ZERO,
    };
    for mv in moves {
        let cur = signed(&mv.m, &mv.r);
        if cur.is_zero() {
            // A revaluation or an exchange difference: hryvnias only.
            continue;
        }
        match (customer, cur.is_positive()) {
            (true, true) => supervision.export(mv)?,
            (true, false) => supervision.receipt(mv)?,
            (false, true) => supervision.delivery(mv)?,
            (false, false) => supervision.payment(mv)?,
        }
    }

    let kind = if customer {
        FxKind::Export
    } else {
        FxKind::ImportAdvance
    };
    for b in supervision.ops {
        if !b.open.is_positive() {
            continue;
        }
        if b.minor || (b.ended && b.op.is_some()) {
            out.minor.push(kind);
        } else if let Some(op) = b.op {
            out.operations.push(FxOperation {
                unpaid: b.open,
                offset: b.offset.min(b.open),
                ..op
            });
        }
    }
    Ok(())
}

/// The operations of one contract and side as its movements are read in order.
struct Supervision<'a> {
    ctx: &'a dyn module_sdk_ledger::BoundedReads,
    deal: &'a Deal,
    ops: Vec<Building>,
    queue: Vec<Open>,
    /// What the other side owes after the queue is covered: the advance received from a customer.
    /// The advances paid to a supplier are the operations themselves.
    surplus: Amount,
}

impl Supervision<'_> {
    /// Whether the document of the movement has the capability `cap`.
    fn has(&self, mv: &Move, cap: Cap) -> Result<bool> {
        let doc_type = self.ctx.document_type_of(&mv.m.recorder_id)?;
        Ok(doc_type.is_some_and(|t| self.ctx.app().document_has(&t, cap)))
    }

    fn end_minor(&mut self, touched: &[usize], mv: &Move) -> Result<()> {
        let currency = self.deal.currency;
        end_minor(self.ctx, &mut self.ops, touched, currency, mv.moment.date)
    }

    /// A new debt of the customer: first covered by an advance received.
    fn export(&mut self, mv: &Move) -> Result<()> {
        let cur = signed(&mv.m, &mv.r);
        let covered = cur.min(self.surplus);
        self.surplus -= covered;
        let open = cur - covered;
        let op = match export_operation(self.ctx, &mv.m, &mv.r, self.deal)? {
            Found::Outside => None,
            found @ (Found::Under(_) | Found::Minor) => {
                self.ops.push(Building::new(found, open));
                Some(self.ops.len() - 1)
            }
        };
        if open.is_positive() {
            self.queue.push(Open { op, open });
        }
        Ok(())
    }

    /// A payment of the customer or another decrease of its debt.
    fn receipt(&mut self, mv: &Move) -> Result<()> {
        let cur = signed(&mv.m, &mv.r);
        let keeps = self.has(mv, Cap::DebtOffset)?
            && FX_OFFSET_KEEPS_SUPERVISION.in_force(self.ctx, mv.m.moment.date)?;
        let (rest, touched) = cover(&mut self.queue, &mut self.ops, -cur, keeps);
        self.surplus += rest;
        if keeps {
            return Ok(());
        }
        self.end_minor(&touched, mv)
    }

    /// A delivery of the supplier: first settles the advances paid (the oldest first).
    fn delivery(&mut self, mv: &Move) -> Result<()> {
        let cur = signed(&mv.m, &mv.r);
        let mut left = cur;
        let mut touched = Vec::new();
        for (i, b) in self.ops.iter_mut().enumerate() {
            if !left.is_positive() {
                break;
            }
            let take = left.min(b.open);
            if take.is_positive() {
                b.open -= take;
                left -= take;
                touched.push(i);
            }
        }
        self.end_minor(&touched, mv)?;
        if left.is_positive() {
            self.queue.push(Open {
                op: None,
                open: left,
            });
        }
        Ok(())
    }

    /// A payment to the supplier: first pays the deliveries, the rest is an advance.
    fn payment(&mut self, mv: &Move) -> Result<()> {
        let cur = signed(&mv.m, &mv.r);
        let (rest, _) = cover(&mut self.queue, &mut self.ops, -cur, false);
        let money = self.has(
            mv,
            Cap::MoneyPayment(module_sdk_ledger::cash::HolderKind::Bank),
        )? || self.has(
            mv,
            Cap::MoneyPayment(module_sdk_ledger::cash::HolderKind::Cash),
        )?;
        if rest.is_positive() {
            let found = if money {
                advance_operation(self.ctx, &mv.m, &mv.r, rest, self.deal)?
            } else {
                Found::Outside
            };
            self.ops.push(Building::new(found, rest));
        }
        Ok(())
    }
}

/// Covers the queue with a decrease of `amount`, the oldest debt first; returns what is left and
/// the controlled operations it settled. An offset that keeps the supervision (`keeps`) settles a
/// controlled operation only in the books: its open amount stays, and the part is its «погашено
/// заліком».
fn cover(
    queue: &mut Vec<Open>,
    ops: &mut [Building],
    amount: Amount,
    keeps: bool,
) -> (Amount, Vec<usize>) {
    let mut left = amount;
    let mut touched = Vec::new();
    for q in queue.iter_mut() {
        if !left.is_positive() {
            break;
        }
        let take = left.min(q.open);
        q.open -= take;
        left -= take;
        if let Some(i) = q.op
            && let Some(b) = ops.get_mut(i)
        {
            if keeps && !b.minor {
                b.offset += take;
            } else {
                b.open -= take;
            }
            touched.push(i);
        }
    }
    queue.retain(|q| q.open.is_positive());
    (left, touched)
}

/// The term of an operation dated `start`, worth `uah`, with goods of the УКТ ЗЕД codes `codes`
/// (`None` for an unknown code). `Term::None` without a version of the term on the date,
/// `Term::Minor` for a sum smaller than the norm. A good in a row of the special terms on the date has that
/// row's term; the operation takes the shortest of its goods' terms.
fn term_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    start: Date,
    uah: Amount,
    direction: FxDirection,
    codes: &[Option<String>],
) -> Result<Term> {
    let Some(days) = FX_TERM_DAYS.on(ctx, start)? else {
        return Ok(Term::None);
    };
    if let Some(min) = FX_MIN_AMOUNT.on(ctx, start)?
        && uah < min
    {
        return Ok(Term::Minor);
    }
    // The counting under Закон № 2473-VIII. Before 07.02.2019 it is «не діє»: another law
    // (№ 185/94-ВР) applied, and its terms are not controlled (`FX_TERMS_BEFORE_2019`).
    let Some(count) = FX_TERM_COUNT.on(ctx, start)? else {
        return Ok(Term::None);
    };
    let general = u32::try_from(days.get())
        .map_err(|_| Error::internal(format!("строк ЗЕД {} днів поза межами", days.get())))?;
    let special = match FX_SPECIAL_TERMS.version(ctx, start)? {
        Some((rows, _)) => rows
            .into_iter()
            .filter(|r| r.direction == direction)
            .collect(),
        None => Vec::new(),
    };
    let terms = codes.iter().map(|code| {
        code.as_deref().and_then(|c| {
            fx_term::special_days(special.iter().map(|r| (r.code.as_str(), r.days)), c)
        })
    });
    let days = fx_term::operation_days(terms, general);
    let cal = module_sdk_ledger::calendar::NormCalendar::load(ctx)?;
    Ok(match fx_term::deadline(&cal, start, days, count) {
        Some(deadline) => Term::Until(days, deadline),
        None => Term::None,
    })
}

/// The limit term of an operation.
enum Term {
    /// The days and the last day.
    Until(u32, Date),
    /// The operation is smaller than the norm.
    Minor,
    None,
}

/// A debt of the customer made by a sale that is an export of goods with a customs declaration.
fn export_operation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    m: &StoredMovement,
    r: &SettlementRecord,
    deal: &Deal,
) -> Result<Found> {
    let Some(doc) = ctx.document_opt(&m.recorder_id)? else {
        return Ok(Found::Outside);
    };
    let h = SalesInvoiceHeader::F;
    if doc.doc_type != SALES_INVOICE
        || doc.header.read(h.export_sale)? != Some(true)
        || doc.rows(GOODS).is_empty()
    {
        return Ok(Found::Outside);
    }
    // A blank declaration date means the date of the document (as the field hint says).
    let start = match doc.header.read(h.customs_declaration_date)? {
        Some(d) => d,
        None => doc.date,
    };
    let mut codes = Vec::new();
    for row in doc.rows(GOODS) {
        let code = match row.read(SaleGoodsRow::F.item)? {
            Some(item) => ctx
                .catalog_item_opt(&item.id())?
                .map(|card| card.data.read(ItemData::F.uktzed))
                .transpose()?
                .flatten(),
            None => None,
        };
        codes.push(code);
    }
    let (term_days, deadline) = match term_of(ctx, start, r.amount, FxDirection::Export, &codes)? {
        Term::Until(days, deadline) => (days, deadline),
        Term::Minor => return Ok(Found::Minor),
        Term::None => return Ok(Found::Outside),
    };
    let title = match doc.header.read(h.customs_declaration_number)? {
        Some(n) if !n.trim().is_empty() => {
            format!(
                "МД № {} від {}",
                n.trim(),
                module_sdk_ledger::format::date(start)
            )
        }
        Some(_) | None => format!("МД від {}", module_sdk_ledger::format::date(start)),
    };
    Ok(Found::Under(FxOperation {
        document: doc.id,
        kind: FxKind::Export,
        counterparty: deal.counterparty,
        contract: deal.contract,
        currency: deal.currency,
        start,
        title,
        unpaid: Amount::ZERO,
        offset: Amount::ZERO,
        term_days,
        deadline,
    }))
}

/// An advance paid for an import of goods: the part `rest` of a money payment above the debt of
/// the contract.
fn advance_operation(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    m: &StoredMovement,
    r: &SettlementRecord,
    rest: Amount,
    deal: &Deal,
) -> Result<Found> {
    let start = m.moment.date;
    // The advance's hryvnias are the share of the payment above the debt.
    let cur = r.cur_amount.amount();
    let uah = if rest == cur || cur.is_zero() {
        r.amount
    } else {
        (Exact::from(r.amount) * Exact::new(rest.decimal() / cur.decimal())).round(Rounding::Kopeck)
    };
    let codes = [deal.import_code.clone()];
    let (term_days, deadline) = match term_of(ctx, start, uah, FxDirection::Import, &codes)? {
        Term::Until(days, deadline) => (days, deadline),
        Term::Minor => return Ok(Found::Minor),
        Term::None => return Ok(Found::Outside),
    };
    let title = match ctx.document_opt(&m.recorder_id)? {
        Some(d) => format!(
            "платіж № {} від {}",
            d.number,
            module_sdk_ledger::format::date(d.date)
        ),
        None => format!("платіж від {}", module_sdk_ledger::format::date(start)),
    };
    Ok(Found::Under(FxOperation {
        document: m.recorder_id,
        kind: FxKind::ImportAdvance,
        counterparty: deal.counterparty,
        contract: deal.contract,
        currency: deal.currency,
        start,
        title,
        unpaid: Amount::ZERO,
        offset: Amount::ZERO,
        term_days,
        deadline,
    }))
}
