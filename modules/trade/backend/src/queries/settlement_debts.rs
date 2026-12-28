//! Debts and advances of the settlements by contract on a date, with each debt split into portions
//! by the documents that created it and their due dates. This is the read model of the report «Стан
//! розрахунків з контрагентами» (`trade.settlements`) and of the signals «Прострочена
//! заборгованість покупців» and «Прострочена заборгованість постачальникам», so the report and the
//! signals share the rule in one place.
//!
//! **A debt and an advance under one contract.** An invoice for payment is a separate deal
//! (`module_sdk_ledger::settlements::invoice_key_of`), so the debt of one deal and the advance of
//! another stay apart, as on 361 and 681 (631 and 371): they are offset by an offset, not by a
//! report (П(С)БО 1, Закон № 996-XIV ст. 4 — повне висвітлення). What is settled without an invoice
//! is one more deal of the contract. A contract settled in full is left out.
//!
//! **The due date** of a portion is «Оплатити до» of the document, otherwise the end of «Строк
//! оплати, днів» of the contract ([`crate::documents::common::term_end`]), otherwise the date of the document itself: goods are paid «після
//! його прийняття» (ЦК ст. 692 ч. 1), and work «після остаточної здачі роботи» (ст. 854 ч. 1). For
//! services without a term the law counts seven days from the demand (ст. 903 ч. 1 → ст. 530 ч. 2).
//! chekchek does not know about the demand and counts from the date of the act here too, which is
//! earlier than the law; the help names this limitation. A debt of «Введення залишків» has the dates
//! of its row (`module_sdk_ledger::settlements::opening_debts`); without them its term is unknown,
//! and the report shows it apart. **Covering**: a return or a price decrease
//! lowers the delivery it was made from; a payment and an offset cover the oldest debt first (FIFO;
//! [`crate::domain::aging`]).

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::settlements::opening_debts::{Due, OpeningDebts};
use module_sdk_ledger::typed::{Ref, RegisterRecord, TypedRow};

use crate::documents::common::{Side, contract_currency, term_end};
use crate::documents::sales_invoice::SalesInvoiceHeader;
use crate::domain::aging::{
    DebtPortion, Decrease, Increase, age_contract_debt, decrease_base, net_of_linked_decreases,
};

/// The settlements of one contract (or of a counterparty without a contract) on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractDebt {
    pub side: Side,
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
    /// The debt in hryvnias: the positive balances of the deals.
    pub debt: Amount,
    /// The advance in hryvnias: the negative balances of the deals, as a positive number.
    pub advance: Amount,
    /// The portions of the debt by the documents that created it, deal by deal, newest first in
    /// each.
    pub portions: Vec<DebtPortion>,
}

/// The settlements of `org` at the end of `on` by side, counterparty and contract, in that order;
/// `side` and `counterparty` filter them.
pub fn contract_debts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    on: Date,
    side: Option<Side>,
    counterparty: Option<Ref<Counterparty>>,
) -> Result<Vec<ContractDebt>> {
    let rf = SettlementRecord::F;
    let mut filter = DimFilter::new();
    if let Some(cp) = counterparty {
        filter = filter.dim(rf.counterparty, &cp);
    }
    if let Some(s) = side {
        filter = filter.dim(rf.side, &s);
    }
    let at = MomentBound::end_of_day(on);
    let currencies = ctx.currencies();
    let rows = ctx
        .balance(
            SettlementRecord::CODE,
            org,
            at,
            &filter,
            &[
                rf.side.name(),
                rf.counterparty.name(),
                rf.contract.name(),
                rf.invoice.name(),
            ],
        )?
        .iter()
        .map(|r| SettlementRecord::from_reg_row_in(r, &currencies))
        .collect::<Result<Vec<_>>>()?;
    let rows = with_exchange_differences(rows)?;
    let debtors: Vec<&SettlementRecord> = rows.iter().filter(|r| !r.amount.is_negative()).collect();
    let movements = Movements::of(ctx, org, at, filter, &debtors)?;
    let mut heads = heads_of(ctx, org, &movements, &debtors)?;

    let calendar = NormCalendar::load(ctx)?;
    let mut terms: HashMap<Id, Terms> = HashMap::new();
    let mut out: Vec<ContractDebt> = Vec::with_capacity(rows.len());
    for r in rows {
        // The rows come in the order of the dimensions, the deals of a contract one after another.
        let d = contract_of(&mut out, &r);
        if r.amount.is_negative() {
            d.advance -= r.amount;
            continue;
        }

        d.debt += r.amount;
        let terms = match d.contract {
            Some(c) => match terms.get(&c) {
                Some(known) => *known,
                None => {
                    let read = Terms::of(ctx, c)?;
                    terms.insert(c, read);
                    read
                }
            },
            None => Terms::default(),
        };
        let due = |date| term_end(&calendar, date, terms.payment_days);
        let increases = increases(movements.of_deal(&r), &mut heads, due)?;
        let portions = age_contract_debt(r.amount, terms.foreign.map(|_| r.cur_amount), increases)?;
        d.portions.extend(portions);
    }
    // A contract settled in full may keep other resources of the register (the VAT of a debt that
    // was written off without it).
    out.retain(|d| !d.debt.is_zero() || !d.advance.is_zero());
    Ok(out)
}

/// The deals with the exchange differences of their contract inside. A revaluation of a debt in a
/// foreign currency moves the hryvnias of the contract without naming a deal, so the register keeps
/// them on the deal without an invoice with no currency amount. They belong to the debts in the
/// currency, which alone are revalued (П(С)БО 21 п. 7, 8; an advance is no monetary item), in
/// proportion to them; without such a debt, to the advances. The hryvnias left on an invoice settled
/// in full in the currency are the other side of the same difference, so the two make one sum for
/// the contract: it is zero when the contract is settled.
fn with_exchange_differences(rows: Vec<SettlementRecord>) -> Result<Vec<SettlementRecord>> {
    let (tails, mut deals): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|r| r.cur_amount.is_zero() && !r.amount.is_zero());

    let mut differences: Vec<SettlementRecord> = Vec::new();
    for tail in tails {
        let same = |d: &&mut SettlementRecord| {
            (d.side, d.counterparty, d.contract) == (tail.side, tail.counterparty, tail.contract)
        };
        match differences.iter_mut().find(same) {
            Some(known) => known.amount += tail.amount,
            None => differences.push(tail),
        }
    }
    for difference in differences.into_iter().filter(|d| !d.amount.is_zero()) {
        let of_contract = |r: &SettlementRecord| {
            (r.side, r.counterparty, r.contract)
                == (
                    difference.side,
                    difference.counterparty,
                    difference.contract,
                )
        };
        let open = |debt: bool| -> Vec<usize> {
            let is_open = |r: &SettlementRecord| {
                let cur = r.cur_amount.amount();
                if debt {
                    cur.is_positive()
                } else {
                    cur.is_negative()
                }
            };
            (0..deals.len())
                .filter(|i| of_contract(&deals[*i]) && is_open(&deals[*i]))
                .collect()
        };
        let mut taking = open(true);
        if taking.is_empty() {
            taking = open(false);
        }
        if taking.is_empty() {
            deals.push(difference);
            continue;
        }

        let weights: Vec<_> = taking
            .iter()
            .map(|i| deals[*i].cur_amount.amount().abs().decimal())
            .collect();
        let shares = Amount::allocate(difference.amount, &weights).map_err(Error::internal)?;
        for (i, share) in taking.into_iter().zip(shares) {
            deals[i].amount += share;
        }
    }
    Ok(deals)
}

/// The contract of the deal `r` in `out`: the last one, or a new one without debts and advances.
fn contract_of<'o>(out: &'o mut Vec<ContractDebt>, r: &SettlementRecord) -> &'o mut ContractDebt {
    let (side, counterparty, contract) = (
        r.side,
        r.counterparty.as_ref().map(Ref::id),
        r.contract.as_ref().map(Ref::id),
    );
    let same = |d: &ContractDebt| {
        d.side == side && d.counterparty == counterparty && d.contract == contract
    };
    let at = match out.iter().rposition(same) {
        Some(at) => at,
        None => {
            out.push(ContractDebt {
                side,
                counterparty,
                contract,
                debt: Amount::ZERO,
                advance: Amount::ZERO,
                portions: Vec::new(),
            });
            out.len() - 1
        }
    };
    &mut out[at]
}

/// What the aging takes from a document.
#[derive(Default)]
struct Head {
    /// The due date entered in the document.
    due: Option<Date>,
    /// The delivery that a return or a price decrease was made from.
    decreases: Option<Id>,
    /// The dates of the debts of a document «Введення залишків».
    opening: Option<OpeningDebts>,
}

/// The headers of the documents that made the movements of `debtors`, read all at once.
fn heads_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    movements: &Movements,
    debtors: &[&SettlementRecord],
) -> Result<HashMap<Id, Head>> {
    let recorders: HashSet<Id> = debtors
        .iter()
        .flat_map(|r| movements.of_deal(r))
        .filter(|(m, _)| m.sign != 0)
        .map(|(m, _)| m.recorder_id)
        .collect();
    let mut heads = HashMap::new();
    if recorders.is_empty() {
        return Ok(heads);
    }
    // The recorders of the organization's movements are its documents. Reading them with this
    // filter keeps a remembered read of a signal (Memo) scoped to the organization.
    for d in ctx.all_document_heads(&DocFilter {
        ids: Some(recorders),
        org: Some(*org),
        ..Default::default()
    })? {
        let head = Head {
            // The due date of a trade document (`dueDate`) (a document of another module has no
            // such field, or one that does not read as a date: due by the contract).
            due: d.header.read(SalesInvoiceHeader::F.due_date)?,
            decreases: decrease_base(&d)?,
            // The dates of the opening debts are in its rows, which the header does not have.
            opening: match d.doc_type == OPENING_BALANCE {
                true => OpeningDebts::of(&ctx.document(&d.id)?)?,
                false => None,
            },
        };
        heads.insert(d.id, head);
    }
    Ok(heads)
}

/// What the aging takes from a contract; without a contract a debt is in hryvnias and due on the
/// document date.
#[derive(Clone, Copy, Default)]
struct Terms {
    payment_days: i64,
    foreign: Option<Currency>,
}

impl Terms {
    fn of(ctx: &ReadCtx<'_>, contract: Id) -> Result<Self> {
        // The contract gives the payment term and the currency of the aging (ЦКУ ст. 692 ч. 1:
        // without a term, the day of delivery). So a dimension that points to no contract means a
        // damaged database, not a contract in hryvnias without a term.
        let Some(item) = ctx.catalog_item_opt(&contract)? else {
            return Err(Error::internal(format!(
                "у збережених облікових даних аналітика «{}» розрахунків з контрагентами посилається на «{contract}», якого в базі немає. Перевірте базу або відновіть її з резервної копії",
                SettlementRecord::F.contract.label()
            )));
        };
        Ok(Terms {
            // saturate: without «Строк оплати, днів» in the contract the debt is due on the
            // document date (ЦК ст. 692 ч. 1)
            payment_days: item.data.read(ContractData::F.payment_days)?.unwrap_or(0),
            foreign: foreign_currency(&contract_currency(ctx, &item)?)?,
        })
    }
}

/// The debt increases among the movements of a contract, less the returns and the price decreases of
/// their own deliveries. `term` is the last day to pay a debt of a day by the contract.
fn increases(
    movements: Vec<&(StoredMovement, SettlementRecord)>,
    heads: &mut HashMap<Id, Head>,
    term: impl Fn(Date) -> Date,
) -> Result<Vec<Increase>> {
    let mut increases = Vec::new();
    let mut linked: HashMap<Id, Decrease> = HashMap::new();
    for (m, mr) in movements {
        // A recorder that is not a document is due by the contract and lowers nothing.
        let mut head = heads.get_mut(&m.recorder_id);
        let (uah, cur) = (mr.amount, mr.cur_amount);
        if m.sign > 0 {
            let opening = head.as_mut().and_then(|h| h.opening.as_mut()).map(|debts| {
                debts.of_movement((mr.side, false), mr.counterparty, mr.contract, uah)
            });
            let (arose, due) = match opening {
                Some(dates) => (dates.arose(), dates.due(&term)),
                None => {
                    let entered = head.and_then(|h| h.due);
                    let date = m.moment.date;
                    let due = match entered {
                        Some(due) => due,
                        // Without «Оплатити до» the debt is due by the contract.
                        None => term(date),
                    };
                    (date, Due::On(due))
                }
            };
            increases.push(Increase {
                recorder: m.recorder_id,
                moment: Moment::new(arose, m.moment.seq),
                uah,
                cur,
                due,
            });
        } else if m.sign < 0
            && let Some(delivery) = head.and_then(|h| h.decreases)
        {
            match linked.entry(delivery) {
                Entry::Vacant(e) => {
                    e.insert(Decrease { uah, cur });
                }
                Entry::Occupied(mut e) => {
                    let decrease = e.get_mut();
                    decrease.uah += uah;
                    decrease.cur = decrease.cur.checked_add(cur)?;
                }
            }
        }
    }
    Ok(net_of_linked_decreases(increases, &linked))
}

/// The settlement key of a movement: a deal of a contract.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct DebtKey {
    side: Side,
    counterparty: Option<Ref<Counterparty>>,
    contract: Option<Ref<Contract>>,
    invoice: Option<Id>,
}

impl DebtKey {
    fn of(r: &SettlementRecord) -> Self {
        DebtKey {
            side: r.side,
            counterparty: r.counterparty,
            contract: r.contract,
            invoice: r.invoice.as_ref().map(|i| i.id()),
        }
    }
}

/// The settlement movements up to a moment, in register order.
struct Movements {
    all: Vec<(StoredMovement, SettlementRecord)>,
    by_key: HashMap<DebtKey, Vec<usize>>,
}

impl Movements {
    /// Reads the movements of every contract with a debt in one statement (not one per contract)
    /// and groups them by deal.
    fn of(
        ctx: &ReadCtx<'_>,
        org: &Id,
        at: MomentBound,
        filter: DimFilter,
        debtors: &[&SettlementRecord],
    ) -> Result<Self> {
        let all = if debtors.is_empty() {
            Vec::new()
        } else {
            ctx.movements_of::<SettlementRecord>(
                MovementQuery::new(SettlementRecord::CODE, *org)
                    .filter(filter)
                    .through(at),
            )?
        };
        let mut by_key: HashMap<DebtKey, Vec<usize>> = HashMap::new();
        for (i, (_, r)) in all.iter().enumerate() {
            by_key.entry(DebtKey::of(r)).or_default().push(i);
        }
        Ok(Movements { all, by_key })
    }

    /// The movements of the balance row `r`: those of its side, counterparty, contract and invoice.
    /// It applies the dimension filter of one statement, so a row without a counterparty takes every
    /// counterparty, and a row without a contract takes the movements without one.
    fn of_deal(&self, r: &SettlementRecord) -> Vec<&(StoredMovement, SettlementRecord)> {
        let key = DebtKey::of(r);
        if key.counterparty.is_some() {
            return self
                .by_key
                .get(&key)
                .into_iter()
                .flatten()
                .map(|i| &self.all[*i])
                .collect();
        }
        self.all
            .iter()
            .filter(|(_, mr)| {
                mr.side == key.side
                    && mr.contract == key.contract
                    && mr.invoice.as_ref().map(|i| i.id()) == key.invoice
            })
            .collect()
    }
}

/// How many days a portion due on `due` is overdue on `on` (zero or less: not yet overdue).
pub fn overdue_days(on: Date, due: Date) -> i64 {
    (on - due).num_days()
}

/// The portions of `d` that are overdue on `on` by more than `days` (the first aging interval): the
/// debts counted by the «Прострочена заборгованість …» signals and by the report's filter «Лише
/// прострочені понад перший інтервал».
///
/// An opening debt with an unknown term counts from the day of the balances: it is at least that
/// old, and the accountant is to find its dates.
pub fn overdue_over(d: &ContractDebt, on: Date, days: i64) -> impl Iterator<Item = &DebtPortion> {
    d.portions
        .iter()
        .filter(move |p| overdue_days(on, p.due) > days)
}

/// The currency of a foreign currency contract, or `None` for a hryvnia one.
fn foreign_currency(code: &str) -> Result<Option<Currency>> {
    if code == module_sdk_ledger::info::UAH {
        return Ok(None);
    }
    Currency::parse(code)
        .map(Some)
        .map_err(|e| Error::validation(e.to_string()))
}
