//! The calculator `fop.agent_money`: what of the money of the buyers of a commission agent on the
//! single tax is not its income (п. 292.4 ПКУ; [`crate::domain::agent_income`]). It follows the
//! settlements and the sales of the goods of committents and writes the primary register of the
//! income book `fop.income_src`: on a payment, the money of the committents; on the document that
//! later showed whose the money was, the correction of the income of the payment. `fop.income` books
//! them.

use std::collections::HashMap;

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::ports::CommittentProceeds;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::attrs::Attr;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::typed::RegisterRecord;

use crate::domain::agent_income::{Committents, Correction, Payment};
use crate::model::status::org_kind;
use crate::queries::agent_money::{agent_income, former_rule_through};
use crate::registers::fop_income::IncomeKind;
use crate::registers::fop_income_src::{INCOME_SRC, IncomeSrcRecord};

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.agent_money";

/// The lines of the rows start here: a document of money has the rows of `fop.commission_income`
/// too, and those have the numbers of its settlements.
const FIRST_LINE: i64 = 1_000_000_000;

/// The money of committents in a payment or a refund, VAT included.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommittentsMoney {
    pub amount: Amount,
    /// The fee in it: the income of the agent.
    pub fee: Amount,
}

impl Attr for CommittentsMoney {
    const KEY: &'static str = "committentsMoney";
}

/// The payment whose income a row corrects.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CorrectedPayment {
    pub payment: Id,
    pub paid: Date,
    /// The changes of the income from the goods and of the fee, VAT included.
    pub goods: Amount,
    pub fee: Amount,
}

impl Attr for CorrectedPayment {
    const KEY: &'static str = "correctedPayment";
}

/// The calculator.
pub struct AgentMoneyCalculator;

impl Calculator for AgentMoneyCalculator {
    fn code(&self) -> &str {
        CALC
    }

    fn label(&self) -> Option<&str> {
        Some("Кошти комітентів у платежах покупців")
    }

    fn watches(&self) -> &[&str] {
        &[SettlementRecord::CODE]
    }

    /// The sales of the goods of committents and the reports.
    fn watches_of_ports(&self, app: &module_sdk_ledger::App) -> Vec<&'static str> {
        app.port::<dyn CommittentProceeds>()
            .map(|p| p.sales_register())
            .into_iter()
            .collect()
    }

    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[module_sdk_ledger::rule_start::RULE_START],
            // The contract tells the fee and that we are the agent; the item, its account.
            cards: &["contract", "item", "organization"],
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
        _keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        if org_kind(&tx.read(), org)? == OrgKind::Legal {
            return Ok(());
        }
        let own = MovementQuery::new(INCOME_SRC, *org)
            .after(MomentBound::Before(from))
            .source(CALC);
        for m in tx.movements(&own)? {
            tx.delete_movements(&m.recorder_id, Some(m.line_no))?;
        }

        let income = agent_income(&tx.read(), org)?;
        let kept = former_rule_through(&tx.read(), org)?;
        let written = |at: Moment| at >= from && kept.is_none_or(|last| at.date > last);
        let mut rows = Rows::default();
        for (payment, (at, money)) in &income.committents {
            if written(*at) {
                rows.write(tx, (payment.document, *at), committents(payment, money))?;
            }
        }
        for correction in &income.corrections {
            if written(correction.at) {
                let at = (correction.document, correction.at);
                rows.write(tx, at, corrected(correction))?;
            }
        }
        Ok(())
    }
}

/// The rows of a run: the next line of each document.
#[derive(Default)]
struct Rows {
    lines: HashMap<Id, i64>,
}

impl Rows {
    fn write(
        &mut self,
        tx: &mut DerivedTx<'_, '_>,
        (document, at): (Id, Moment),
        row: RegMovement,
    ) -> Result<()> {
        let recorder = Recorder::of(&tx.read().document(&document)?).at(at);
        let line = self.lines.entry(document).or_insert(FIRST_LINE);
        tx.insert_movement(&recorder, &row.line(*line))?;
        *line += 1;
        Ok(())
    }
}

/// The money of the committents in a payment: what is not the income of the agent.
fn committents(payment: &Payment, money: &Committents) -> RegMovement {
    record(payment, IncomeKind::Committent, money.not_income()).with(&CommittentsMoney {
        amount: money.amount,
        fee: money.fee,
    })
}

fn corrected(c: &Correction) -> RegMovement {
    record(&c.payment, IncomeKind::Correction, c.goods + c.fee).with(&CorrectedPayment {
        payment: c.payment.document,
        paid: c.paid.date,
        goods: c.goods,
        fee: c.fee,
    })
}

fn record(payment: &Payment, kind: IncomeKind, amount: Amount) -> RegMovement {
    IncomeSrcRecord {
        kind,
        counterparty: Some(payment.buyer),
        kved: None,
        violation: None,
        amount,
        vat: Amount::ZERO,
    }
    .receipt()
}
