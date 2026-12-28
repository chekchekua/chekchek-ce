//! The settlements with the buyers of a legal entity that moved from other taxes to the single tax,
//! read as the events of [`crate::domain::tax_transition`], and what they change in its income.

use std::collections::{BTreeMap, HashMap, HashSet};

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::kernel::{CurAmount, OnDate};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{AnyDocRef, DocFields, FieldSet, Ref};

use crate::domain::agent_income::{AgentPayments, Committents, Payment};
use crate::domain::income_split::vat_part;
use crate::domain::tax_transition::{Day, Event, Step, transition};
use crate::model::changed_rules::TAX_TRANSITION;
use crate::model::overrides;
use crate::model::status::{Timeline, org_kind};
use crate::queries::customer_deals::{BuyerKey, buyer_key_of, sale_money};

/// What of the document of a return says whose sale comes back.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct ReturnView {
    #[field(label = "Реалізація")]
    sale: Option<AnyDocRef>,
}

/// A change of the income of the single tax by a document of the settlements with a buyer.
pub struct Moved {
    pub buyer: Ref<Counterparty>,
    /// The settlement of the document.
    pub at: StoredMovement,
    /// The day keeps the book made before the program knew the rule: the change is not in it.
    pub as_booked: bool,
    pub what: What,
}

pub enum What {
    /// Of the money received: paid for what was sold under the other taxes.
    PaidForEarlier(Money),
    /// Of the money returned: it was no income.
    ReturnedNotIncome(Money),
    /// Sold for an advance received under the other taxes.
    Shipped {
        payment: Id,
        paid: Date,
        money: Money,
    },
}

impl What {
    pub fn money(&self) -> Money {
        match self {
            What::PaidForEarlier(money)
            | What::ReturnedNotIncome(money)
            | What::Shipped { money, .. } => *money,
        }
    }
}

/// Money with VAT in it.
#[derive(Debug, Clone, Copy)]
pub struct Money {
    pub gross: Amount,
    pub vat: Amount,
}

impl Money {
    /// What of it the book of income counts: the VAT of its payer is no income.
    pub fn in_income(self) -> Amount {
        self.gross - self.vat
    }
}

/// The last day whose book stays as it was made before the program knew the rule.
pub fn former_rule_through(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    rule_start::fixed_through(ctx, org, &TAX_TRANSITION)
}

/// Whether the settlements with buyers may hold sales or advances of the other taxes.
pub fn moved_to_single(ctx: &ReadCtx<'_>, org: &Id, timeline: &Timeline) -> Result<bool> {
    Ok(timeline.moved_to_single_tax() && org_kind(ctx, org)? == OrgKind::Legal)
}

/// The contracts with buyers; of one buyer when it is given.
pub fn contracts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    buyer: Option<Ref<Counterparty>>,
) -> Result<Vec<BuyerKey>> {
    let f = SettlementRecord::F;
    let mut filter = DimFilter::new().dim(f.side, &Side::Customer);
    if let Some(buyer) = buyer {
        filter = filter.dim(f.counterparty, &buyer);
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for m in ctx.movements(&MovementQuery::new(SettlementRecord::CODE, *org).filter(filter))? {
        if let Some(key) = buyer_key_of(&m)?
            && seen.insert(key)
        {
            out.push(key);
        }
    }
    Ok(out)
}

/// The change of the settlements of one deal by a document at one moment.
struct Change {
    at: StoredMovement,
    /// The invoice for payment that the settlements are kept by.
    deal: Option<AnyDocRef>,
    /// By the opening balances: a debt and an advance are two changes.
    opening: bool,
    cur: CurAmount,
    uah: Amount,
    vat: Amount,
    /// The money of the buyer in the document and the VAT in it.
    money: Amount,
    money_vat: Amount,
}

/// What the whole history of a contract changes in the income, in time order.
pub fn of_contract(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    key: BuyerKey,
) -> Result<Vec<Moved>> {
    let kept = former_rule_through(ctx, org)?;
    let mut changes = changes(ctx, org, key)?;
    let mut steps: Vec<Step> = Vec::with_capacity(changes.len());
    for i in 0..changes.len() {
        let event = event(ctx, key, &mut changes, i)?;
        let date = changes[i].at.moment.date;
        let day = if timeline.other_taxes_on(date) {
            Day::OtherTaxes
        } else if kept.is_some_and(|last| date <= last) {
            Day::AsBooked
        } else {
            Day::SingleTax
        };
        steps.push(Step {
            day,
            document: document_of(&changes, i),
            deal: changes[i].deal.map(|deal| deal.id()),
            opening: changes[i].opening,
            event,
        });
    }

    let mut out = Vec::new();
    // What the sales have taken of each payment: the last one takes the rest of its VAT.
    let mut taken: HashMap<usize, Amount> = HashMap::new();
    for (i, found) in transition(&steps).into_iter().enumerate() {
        let Step { day, event, .. } = steps[i];
        let change = &changes[i];
        let status = timeline
            .on(change.at.moment.date)
            .map(OnDate::into_value)
            .filter(|s| s.is_single());
        let Some(status) = status else {
            continue;
        };
        let mut push = |what| {
            out.push(Moved {
                buyer: key.buyer,
                at: change.at.clone(),
                as_booked: day == Day::AsBooked,
                what,
            });
        };
        if found.not_income.is_positive() {
            let money = Money {
                gross: change.uah_of(found.not_income),
                vat: if status.vat_payer {
                    change.vat_of(found.not_income)
                } else {
                    Amount::ZERO
                },
            };
            push(if matches!(event, Event::Back(_)) {
                What::ReturnedNotIncome(money)
            } else {
                What::PaidForEarlier(money)
            });
        }
        for part in found.shipped {
            let advance = &changes[part.paid];
            let before = taken.entry(part.paid).or_insert(Amount::ZERO);
            let after = *before + part.amount;
            let gross = advance.uah_of(after) - advance.uah_of(*before);
            let vat = if !advance.money_vat.is_zero() {
                advance.vat_of(after) - advance.vat_of(*before)
            } else if advance.money.is_zero() {
                // An advance of the opening balances without its VAT: the sale tells it.
                vat_part(change.vat.abs(), part.amount, change.cur.abs().amount())
            } else {
                Amount::ZERO
            };
            *before = after;
            push(What::Shipped {
                payment: advance.at.recorder_id,
                paid: advance.at.moment.date,
                money: Money { gross, vat },
            });
        }
    }
    Ok(out)
}

impl Change {
    /// The change of a row of the register.
    fn of(m: StoredMovement, r: &SettlementRecord, opening: bool) -> Change {
        let less = m.sign < 0;
        let signed = |v: Amount| if less { -v } else { v };
        Change {
            cur: if less { -r.cur() } else { r.cur() },
            uah: signed(r.amount),
            vat: signed(r.vat_amount),
            at: m,
            deal: r.invoice,
            opening,
            money: Amount::ZERO,
            money_vat: Amount::ZERO,
        }
    }

    fn of_document(&self, m: &StoredMovement) -> bool {
        self.at.recorder_id == m.recorder_id && self.at.moment == m.moment
    }

    fn add(&mut self, other: &Change) -> Result<()> {
        self.cur = self.cur.checked_add(other.cur)?;
        self.uah += other.uah;
        self.vat += other.vat;
        Ok(())
    }

    /// The hryvnias of a part of the change.
    fn uah_of(&self, part: Amount) -> Amount {
        vat_part(self.uah.abs(), part, self.cur.abs().amount())
    }

    /// The VAT of a part of a payment by its document.
    fn vat_of(&self, part: Amount) -> Amount {
        vat_part(self.money_vat, self.uah_of(part), self.money)
    }
}

/// The changes in time order; an exchange difference moves hryvnias only and is none. The rows of
/// the register say what deal the document settled.
fn changes(ctx: &ReadCtx<'_>, org: &Id, key: BuyerKey) -> Result<Vec<Change>> {
    let f = SettlementRecord::F;
    let filter = DimFilter::new()
        .dim(f.counterparty, &key.buyer)
        .dim(f.contract, &key.contract)
        .dim(f.side, &Side::Customer);
    let mut out: Vec<Change> = Vec::new();
    // The changes of the document being read.
    let mut own: Vec<Change> = Vec::new();
    let q = MovementQuery::new(SettlementRecord::CODE, *org).filter(filter);
    for (m, r) in ctx.movements_of::<SettlementRecord>(q)? {
        if r.cur().is_zero() {
            continue;
        }
        if own.first().is_some_and(|c| !c.of_document(&m)) {
            close_document(&mut out, &mut own)?;
        }
        let opening = match own.first() {
            Some(c) => c.opening,
            None => ctx.document_type_of(&m.recorder_id)?.as_deref() == Some(OPENING_BALANCE),
        };
        let change = Change::of(m, &r, opening);
        let same = own
            .iter_mut()
            .find(|c| c.deal == change.deal && c.cur.is_positive() == change.cur.is_positive());
        match same {
            Some(c) => c.add(&change)?,
            None => own.push(change),
        }
    }
    close_document(&mut out, &mut own)?;
    Ok(out)
}

/// Adds the changes of a document. A debt and an advance of the opening balances are two; any other
/// document that moves both ways only moves the sum between the deals: what is left is its change.
fn close_document(out: &mut Vec<Change>, own: &mut Vec<Change>) -> Result<()> {
    let both_ways =
        own.iter().any(|c| c.cur.is_positive()) && own.iter().any(|c| !c.cur.is_positive());
    let mut own = own.drain(..);
    if both_ways && let Some(mut whole) = own.next() {
        if whole.opening {
            out.push(whole);
        } else {
            for change in own.by_ref() {
                whole.add(&change)?;
            }
            out.extend(Some(whole).filter(|c| !c.cur.is_zero()));
        }
    }
    out.extend(own);
    Ok(())
}

/// The first change of the document of the change `at`.
fn document_of(changes: &[Change], at: usize) -> usize {
    let own = &changes[at].at;
    let before = changes[..at].iter().rev();
    at - before.take_while(|c| c.of_document(own)).count()
}

/// The event of the change `at`; notes the money of the document in it.
fn event(ctx: &ReadCtx<'_>, key: BuyerKey, changes: &mut [Change], at: usize) -> Result<Event> {
    let recorder = changes[at].at.recorder_id;
    let amount = changes[at].cur.abs().amount();
    let more = changes[at].cur.is_positive();
    let money = sale_money(ctx, &recorder, key.buyer)?;
    if more {
        return Ok(if money.back {
            changes[at].money = money.back_amount;
            changes[at].money_vat = money.back_vat;
            Event::Back(amount)
        } else {
            Event::Sale(amount)
        });
    }
    if money.received {
        changes[at].money = money.amount;
        changes[at].money_vat = money.vat;
        return Ok(Event::Paid {
            amount,
            money: true,
        });
    }

    let Some(doc) = ctx.document_opt(&recorder)? else {
        return Ok(Event::Paid {
            amount,
            money: false,
        });
    };
    let of_sale = |sale: Id| {
        changes
            .iter()
            .position(|c| c.at.recorder_id == sale && c.cur.is_positive())
            .map(|sale| document_of(changes, sale))
    };
    let returned = ctx
        .app()
        .documents_with(Cap::SupplyReturn(Side::Customer))
        .contains(&doc.doc_type);
    if returned {
        let named = ReturnView::read_draft(&doc.header).strict()?.sale;
        let of = named
            .map(|sale| sale.id())
            .or(doc.based_on)
            .and_then(of_sale);
        return Ok(Event::Return { of, amount });
    }
    // A lower price of a sale: the document made on its basis.
    if let Some(of) = doc.based_on.and_then(of_sale) {
        return Ok(Event::Return {
            of: Some(of),
            amount,
        });
    }
    // An advance of the opening balances is money received before the program.
    let opening = changes[at].opening;
    if opening && !changes[at].vat.is_zero() {
        changes[at].money = changes[at].uah.abs();
        changes[at].money_vat = changes[at].vat.abs();
    }
    Ok(Event::Paid {
        amount,
        money: opening,
    })
}

/// What the book of income of a range should have by the rule.
#[derive(Default)]
pub struct InBook {
    /// The money in the payments and refunds that is not the income of the single tax.
    pub payments: AgentPayments,
    /// The income of the sales for the advances of the other taxes, with VAT as the book has it.
    pub shipped: Amount,
}

/// The changes of the income of the days `(from, to)` that the program books.
pub fn in_book(
    ctx: &ReadCtx<'_>,
    org: &Id,
    timeline: &Timeline,
    (from, to): (Date, Date),
) -> Result<InBook> {
    let mut out = InBook::default();
    if !moved_to_single(ctx, org, timeline)? {
        return Ok(out);
    }
    let mut payments: BTreeMap<Payment, Amount> = BTreeMap::new();
    for key in contracts(ctx, org, None)? {
        for moved in of_contract(ctx, org, timeline, key)? {
            let date = moved.at.moment.date;
            if moved.as_booked || date < from || to < date {
                continue;
            }
            match moved.what {
                What::PaidForEarlier(money) | What::ReturnedNotIncome(money) => {
                    let payment = Payment {
                        document: moved.at.recorder_id,
                        buyer: moved.buyer,
                    };
                    *payments.entry(payment).or_insert(Amount::ZERO) += money.gross;
                }
                What::Shipped { money, .. } => {
                    let vat_payer = timeline.on(date).is_some_and(|s| s.value().vat_payer);
                    out.shipped += if vat_payer {
                        money.gross
                    } else {
                        money.in_income()
                    };
                }
            }
        }
    }
    for (payment, amount) in payments {
        out.payments.insert(payment, not_income(amount));
    }
    Ok(out)
}

/// Money that is no income of the payer at all.
pub fn not_income(amount: Amount) -> Committents {
    Committents {
        amount,
        fee: Amount::ZERO,
    }
}

/// Whether the accountant decided on the payment: the program changes nothing in it.
pub fn decided_by_hand(ctx: &ReadCtx<'_>, payment: &Id) -> Result<bool> {
    Ok(overrides::get(ctx, payment)?.is_some())
}
