//! The calculator `fop.tax_transition`: the settlements of a legal entity that moved from the
//! profit tax to the single tax ([`crate::domain::tax_transition`]). It follows the settlements with
//! the buyers and the tax statuses and writes the primary register of the income book
//! `fop.income_src`: on a payment, the money that is not income of the single tax; on a sale, the
//! income from an advance received before the transition. `fop.income` books them.

use std::collections::BTreeSet;

use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::typed::{Ref, RegisterRecord};

use crate::model::status::Timeline;
use crate::queries::customer_deals::buyer_deal;
use crate::queries::tax_transition::{What, contracts, moved_to_single, of_contract};
use crate::registers::fop_income::IncomeKind;
use crate::registers::fop_income_src::{INCOME_SRC, IncomeSrcRecord};
use crate::registers::fop_status_marks::StatusMarkRecord;

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.tax_transition";

/// The lines of the rows start here: a document has the rows of the other calculators too.
const FIRST_LINE: i64 = 2_000_000_000;

/// The lines of one line of a settlement: more than the advances one sale takes.
const ROWS_PER_LINE: i64 = 10_000;

/// The payment that the income of a sale was received by.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EarlierAdvance {
    pub payment: Id,
    pub paid: Date,
}

impl Attr for EarlierAdvance {
    const KEY: &'static str = "earlierAdvance";
}

/// The calculator.
pub struct TaxTransitionCalculator;

impl Calculator for TaxTransitionCalculator {
    fn code(&self) -> &str {
        CALC
    }

    fn label(&self) -> Option<&str> {
        Some("Борги й аванси покупців після переходу на єдиний податок")
    }

    fn watches(&self) -> &[&str] {
        &[SettlementRecord::CODE, StatusMarkRecord::CODE]
    }

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &["fop.tax_status", module_sdk_ledger::rule_start::RULE_START],
            // The contract is a dimension of `settlements`: its currency reads the amounts.
            cards: &["contract", "organization"],
            posted_cards: &["currency"],
            ..module_sdk_ledger::Reads::NOTHING
        }
    }

    fn writes(&self) -> Writes {
        Writes {
            registers: &[IncomeSrcRecord::CODE],
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        // A status changes the days of every contract.
        if keys.iter().any(|k| k.register == StatusMarkRecord::CODE) {
            return rebuild(tx, org, None, from);
        }
        let mut buyers = BTreeSet::new();
        for key in keys {
            buyers.extend(buyer_deal(key)?.map(|deal| deal.buyer.id()));
        }
        for buyer in buyers {
            rebuild(tx, org, Some(Ref::new(buyer)), from)?;
        }
        Ok(())
    }
}

/// Writes anew the rows of a buyer, or of all of them, from the moment on.
fn rebuild(
    tx: &mut DerivedTx<'_, '_>,
    org: &Id,
    buyer: Option<Ref<Counterparty>>,
    from: Moment,
) -> Result<()> {
    let mut own = MovementQuery::new(INCOME_SRC, *org)
        .after(MomentBound::Before(from))
        .source(CALC);
    if let Some(buyer) = buyer {
        own = own.filter(DimFilter::new().dim(IncomeSrcRecord::F.counterparty, &buyer));
    }
    for m in tx.movements(&own)? {
        tx.delete_movements(&m.recorder_id, Some(m.line_no))?;
    }

    let timeline = Timeline::load(&tx.read(), org)?;
    if !moved_to_single(&tx.read(), org, &timeline)? {
        return Ok(());
    }
    for key in contracts(&tx.read(), org, buyer)? {
        let mut last = None;
        let mut row = 0;
        for moved in of_contract(&tx.read(), org, &timeline, key)? {
            let at = (moved.at.recorder_id, moved.at.line_no);
            row = if last == Some(at) { row + 1 } else { 0 };
            last = Some(at);
            if moved.at.moment < from || moved.as_booked {
                continue;
            }
            let line = FIRST_LINE + moved.at.line_no * ROWS_PER_LINE + row;
            let movement = movement(moved.buyer, moved.what);
            tx.insert_movement(&moved.at.recorder(), &movement.line(line))?;
        }
    }
    Ok(())
}

fn movement(buyer: Ref<Counterparty>, what: What) -> RegMovement {
    let record = |kind, amount, vat| IncomeSrcRecord {
        kind,
        counterparty: Some(buyer),
        kved: None,
        violation: None,
        amount,
        vat,
    };
    match what {
        What::PaidForEarlier(money) | What::ReturnedNotIncome(money) => {
            record(IncomeKind::OtherTaxes, money.gross, Amount::ZERO).receipt()
        }
        What::Shipped {
            payment,
            paid,
            money,
        } => record(IncomeKind::EarlierAdvance, money.in_income(), money.vat)
            .receipt()
            .with(&EarlierAdvance { payment, paid }),
    }
}
