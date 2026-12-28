//! We are the commission agent: the account of a buyer under one contract, as the debts and the
//! settlements of `settlements` in time order, with the sale of goods of a committent a debt is for.

use std::collections::BTreeMap;

use module_sdk_ledger::cash::NatureRecord;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::ports::BuyerPayment;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{SettlementRecord, Side};
use module_sdk_ledger::typed::{AnyDocRef, Currencies, Kind, Ref, RegisterRecord};

use super::proceeds_match::BuyerEvent;
use crate::documents::codes::GoodsSale;

/// A buyer and its contract.
pub type BuyerDeal = (Ref<Counterparty>, Ref<Contract>);

/// Where an event of the account comes from.
#[derive(Debug, Clone, Copy)]
struct Step {
    document: Id,
    moment: Moment,
    invoice: Option<AnyDocRef>,
}

/// The debts and the settlements of a buyer under one contract.
pub struct BuyerAccount {
    pub deal: BuyerDeal,
    pub events: Vec<BuyerEvent>,
    /// The source of each event.
    steps: Vec<Step>,
}

impl BuyerAccount {
    /// The document of an event.
    pub fn document(&self, event: usize) -> Id {
        self.steps[event].document
    }

    /// The moment of an event.
    pub fn moment(&self, event: usize) -> Moment {
        self.steps[event].moment
    }

    /// The invoice for payment that an event names.
    pub fn invoice(&self, event: usize) -> Option<AnyDocRef> {
        self.steps[event].invoice
    }

    /// The part `amount` of the settlement `event`.
    pub fn payment(
        &self,
        ctx: &dyn PostingReads,
        event: usize,
        amount: Amount,
    ) -> Result<BuyerPayment> {
        let Step {
            document, moment, ..
        } = self.steps[event];
        let (buyer, contract) = self.deal;
        Ok(BuyerPayment {
            document,
            moment,
            money: moves_money(ctx, &document)?,
            buyer,
            contract,
            amount,
        })
    }
}

/// The accounts of the buyers of `org`: of one contract, or all of them.
pub fn read(
    ctx: &dyn PostingReads,
    org: &Id,
    deal: Option<BuyerDeal>,
) -> Result<Vec<BuyerAccount>> {
    let f = SettlementRecord::F;
    let mut filter = DimFilter::new().dim(f.side, &Side::Customer);
    if let Some((buyer, contract)) = deal {
        filter = filter
            .dim(f.counterparty, &buyer)
            .dim(f.contract, &contract);
    }

    let currencies = Currencies::of(ctx);
    let mut out: BTreeMap<BuyerDeal, BuyerAccount> = BTreeMap::new();
    for m in ctx.movements(&MovementQuery::new(SettlementRecord::CODE, *org).filter(filter))? {
        let r = SettlementRecord::from_movement_in(&m, &currencies)?;
        let (Some(buyer), Some(contract)) = (r.counterparty, r.contract) else {
            continue;
        };
        let signed = if m.sign < 0 { -r.amount } else { r.amount };
        let event = if signed.is_negative() {
            BuyerEvent::Settled(-signed)
        } else {
            BuyerEvent::Debt {
                sale: sale_of_committents(ctx, m.recorder_id)?,
                amount: signed,
            }
        };

        let account = out
            .entry((buyer, contract))
            .or_insert_with(|| BuyerAccount {
                deal: (buyer, contract),
                events: Vec::new(),
                steps: Vec::new(),
            });
        account.events.push(event);
        account.steps.push(Step {
            document: m.recorder_id,
            moment: m.moment,
            invoice: r.invoice,
        });
    }
    Ok(out.into_values().collect())
}

/// The sale of goods of a committent that made a debt, if `document` is one.
fn sale_of_committents(ctx: &dyn PostingReads, document: Id) -> Result<Option<Id>> {
    let doc_type = ctx.document_type_of(&document)?;
    Ok((doc_type.as_deref() == Some(GoodsSale::CODE)).then_some(document))
}

/// Whether a document moves money (the register of the core `money_nature`).
pub fn moves_money(ctx: &dyn PostingReads, document: &Id) -> Result<bool> {
    Ok(ctx
        .recorder_movements(document)?
        .iter()
        .any(|m| m.register == NatureRecord::CODE))
}
