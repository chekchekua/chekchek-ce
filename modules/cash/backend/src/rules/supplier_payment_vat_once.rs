//! `cash.supplier_payment_vat_once` (a document rule, a warning): a row of an advance report that pays
//! a supplier (631 / 632 / 371) settles the debt with its whole amount.
//!
//! **Basis.** ПКУ п. 198.2: the events of the buyer's tax credit are the money written off an account
//! in a bank and the receipt of the goods or services. The document that received them has already
//! recorded the VAT, so the VAT entered in the row gives no second credit and does not lessen the
//! payment.
//!
//! **What is judged.** The program no longer posts such a report
//! ([`crate::model::changed_rules::SUPPLIER_PAYMENT_WITHOUT_VAT`]), so the rule finds the reports
//! posted earlier: per supplier and contract, the amount of the rows against the payment recorded in
//! `settlements`. The difference is the VAT recorded twice. An entry by hand that settles it later
//! (Дт 631 / 632 / 371 Кт 641 or 644 with the same contract) takes it away, the earliest report
//! first. A report in a currency is not judged.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::DraftAddress;
use module_sdk_ledger::format;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::settlements::{self, SettlementRecord, Side};
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::{
    Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RecorderData,
    RuleMeta,
};
use serde::Serialize;

use crate::documents::advance_report::model::{AdvanceReportTables, ExpenseLine};
use crate::documents::advance_report::{currency, is_supplier_settlement};
use crate::model::changed_rules::SUPPLIER_PAYMENT_WITHOUT_VAT;

/// Code of the rule.
pub const CODE: &str = "cash.supplier_payment_vat_once";

/// The document of an entry by hand.
const MANUAL_OPERATION: &str = "manual_operation";

const ADVANCE_REPORT: &str = "cash.advance_report";

/// See the module documentation.
pub struct SupplierPaymentVatOnce;

/// A contract with a supplier: the key of a finding.
#[derive(Serialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    counterparty: Id,
    contract: Id,
}

/// The details of a finding.
#[derive(Serialize)]
struct Details {
    counterparty: Id,
    contract: Id,
    vat: Amount,
}

/// The part of the rows of `report` that pay a supplier and its `movements` of `settlements` did not
/// take, per contract.
fn unpaid<'m>(
    report: &Document,
    movements: impl IntoIterator<Item = &'m StoredMovement>,
) -> Result<BTreeMap<Key, Amount>> {
    let line = ExpenseLine::F;
    let mut out: BTreeMap<Key, Amount> = BTreeMap::new();
    for row in report.rows(AdvanceReportTables::F.expenses.name()) {
        let pays = row
            .address_account(line.expense)
            .is_some_and(is_supplier_settlement);
        if let (true, Some(party), Some(contract), Some(amount)) = (
            pays,
            row.read(line.counterparty)?,
            row.read(line.contract)?,
            row.read(line.amount)?,
        ) {
            *out.entry(Key {
                counterparty: party.id(),
                contract: contract.id(),
            })
            .or_default() += amount;
        }
    }

    for m in movements
        .into_iter()
        .filter(|m| m.register == SettlementRecord::CODE && m.source.is_primary())
    {
        let field = SettlementRecord::F;
        if let (Some(counterparty), Some(contract)) = (
            m.row.ref_id(field.counterparty)?,
            m.row.ref_id(field.contract)?,
        ) && let Some(left) = out.get_mut(&Key {
            counterparty,
            contract,
        }) {
            let amount = m.row.amount(field.amount.name())?;
            *left += if m.sign < 0 { -amount } else { amount };
        }
    }
    out.retain(|_, left| left.is_positive());
    Ok(out)
}

/// What is left of the VAT `vat` of `report` under a contract after the entries by hand: they settle
/// the reports of the contract from the earliest one.
fn uncorrected(ctx: &CheckCtx<'_>, report: &Document, of: Key, vat: Amount) -> Result<Amount> {
    let mut earlier: BTreeMap<Id, Vec<StoredMovement>> = BTreeMap::new();
    for m in ctx.read.key_movements(
        SettlementRecord::CODE,
        &report.org,
        &settlements::queries::key(of.counterparty, of.contract, Side::Supplier),
        None,
        Some(MomentBound::Before(report.moment())),
    )? {
        if m.recorder_id != report.id {
            earlier.entry(m.recorder_id).or_default().push(m);
        }
    }

    let (mut before, mut from) = (Amount::ZERO, report.date);
    for (id, movements) in &earlier {
        let Some(other) = ctx.read.document_opt(id)? else {
            continue;
        };
        if other.doc_type == ADVANCE_REPORT
            && let Some(vat) = unpaid(&other, movements)?.get(&of)
        {
            before += *vat;
            from = from.min(other.date);
        }
    }
    let corrections = corrected(ctx, report, from, of)?;
    Ok(vat - (corrections - before).max_of(Amount::ZERO))
}

/// What the entries by hand since `from` have taken from the VAT with the contract `of`: Дт 631 / 632 /
/// 371 Кт 641 / 644.
fn corrected(ctx: &CheckCtx<'_>, report: &Document, from: Date, of: Key) -> Result<Amount> {
    let supplier = Side::Supplier;
    let mut sum = Amount::ZERO;
    for debit in [
        supplier.debt_account(false),
        supplier.debt_account(true),
        supplier.advance_account(),
    ] {
        for credit in [acc::TAXES.code(), acc::TAX_CREDIT.code()] {
            let entries = ctx.read.gl_entries(&EntryQuery {
                org: Some(report.org),
                from: Some(from),
                account: Some(debit.to_string()),
                sub_filter: [None, Some(of.contract.to_string()), None],
                dr: Some(debit.to_string()),
                cr: Some(credit.to_string()),
                ..Default::default()
            })?;
            for e in entries {
                let by_hand = ctx
                    .read
                    .document_opt(&e.recorder_id)?
                    .is_some_and(|d| d.doc_type == MANUAL_OPERATION);
                if by_hand {
                    sum += e.entry.amount;
                }
            }
        }
    }
    Ok(sum)
}

impl Invariant for SupplierPaymentVatOnce {
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> &str {
        "Оплата постачальнику в авансовому звіті гасить борг повною сумою, ПДВ удруге не рахується"
    }

    fn norm(&self) -> &str {
        "ПКУ п. 198.2 (податковий кредит покупця — за списанням коштів з рахунку в банку або отриманням товарів чи послуг)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::Document
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified("ПКУ", "п. 198.2", 2026, 11, 16))
            .area("cash")
            .level(Level::L2)
            .gate(Gate::Commit)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(Cost::PerRecorder)
            .registers(&[SettlementRecord::CODE])
            .legal_paths(&[ADVANCE_REPORT])
    }

    fn check_document(
        &self,
        ctx: &CheckCtx<'_>,
        doc: &RecorderData,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        if doc.doc_type != ADVANCE_REPORT {
            return Ok(());
        }
        let Some(report) = ctx.read.document_opt(&doc.id)? else {
            return Ok(());
        };
        if currency::of_report(&ctx.read, &report)?.is_some() {
            return Ok(());
        }

        for (key, vat) in unpaid(&report, &doc.movements)? {
            let vat = uncorrected(ctx, &report, key, vat)?;
            if !vat.is_positive() {
                continue;
            }
            let sum = format::amount(vat);
            let reposts = acts_on(&ctx.read, &doc.org, &SUPPLIER_PAYMENT_WITHOUT_VAT, doc.date)?;
            let fix = if reposts {
                "Перепроведіть цей звіт: рядок погасить борг повною сумою, а другого ПДВ не буде. ПДВ за надходженням чекатиме податкової накладної на рахунку 644. Якщо постачальник її не дає, скасуйте проведення надходження послуги, а в рядку звіту вкажіть рахунок витрат: тоді кредит дасть сам рахунок готелю, квиток чи чек. Якщо місяць надходження закрито, лишіть його й звіт як є"
                    .to_string()
            } else {
                format!(
                    "Місяць закрито або декларацію з ПДВ за нього подано, тому звіт не змінюється. Виправте поточним місяцем: «Ручна операція» з тим самим постачальником і договором на {sum}. Якщо податкової накладної постачальника немає, кредит за рахунком готелю, квитком чи чеком законний (п. 201.11 ПКУ): Дт 631 Кт 644, «Роль ПДВ» — «Технічне перенесення між 643, 644 і 641», уточнюючий розрахунок не потрібен. Якщо накладна надійде пізніше, кредиту за нею вдруге не беріть. Якщо кредит узято ще й за податковою накладною — Дт 631 Кт 641, «Роль ПДВ» — «Виправлення минулого періоду», і подайте уточнюючий розрахунок (п. 50.1 ПКУ). Якщо послугу ще не оприбутковано, замість 631 вкажіть 371. Після цього перевірка може показати ПДВ без боргу в розрахунках за договором: на рахунки й декларацію це не впливає"
                )
            };
            out.push(
                Finding::new(format!(
                    "Оплату постачальнику «{}» проведено без ПДВ {sum}: борг погашено не повністю, а цей ПДВ записано вдруге",
                    ctx.name(&key.counterparty.to_string()),
                ))
                .key(super::json_of(&key)?)
                .magnitude(vat.decimal())
                .cause("ПДВ уже врахував документ, яким оприбутковано товари чи послуги; попередня версія програми брала його ще раз з рядка авансового звіту")
                .fix(fix)
                .details(super::json_of(&Details { counterparty: key.counterparty, contract: key.contract, vat })?),
            );
        }
        Ok(())
    }
}
