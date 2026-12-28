//! «Коригування боргу» (`trade.debt_adjustment`) with its print form «Акт коригування боргу»: the
//! debt or the advance of one counterparty passes from one of its contracts to another by an
//! agreement of the parties (ЦКУ ст. 604 ч. 1, 2; ст. 651 ч. 1). The counterparty stays, so this is
//! no replacement of a party ([`super::debt_transfer`]).
//!
//! | balance | entry | VAT |
//! |---|---|---|
//! | the buyer's debt | Дт 361 «новий договір» Кт 361 «попередній» | the shipment was the first event: nothing, and the payment under the new contract is none (`module_sdk_ledger::settlements::moved_with_first_event`) |
//! | our debt to the supplier | Дт 631 «попередній» Кт 631 «новий» | the same |
//! | the buyer's advance | Дт 681 «попередній» Кт 681 «новий» | as «Ручна операція» does: refunded under the former contract (an adjustment to the tax invoice on the advance), paid anew under the new one (`module_sdk_ledger::settlements::move_buyer_advance`) |
//! | our advance to the supplier | Дт 371 «новий» Кт 371 «попередній» | refunded under the former contract and paid anew under the new one, with no VAT entry of its own: the credit falls by the supplier's adjustment or line 15 of the return, and rises with the new tax invoice (`module_sdk_ledger::settlements::move_supplier_advance`) |
//!
//! The parties move the debt, they do not postpone it, so the document keeps the due date
//! (`dueDate`, the rule [`DUE_DATE_RULE`]): the aging and the limitation period run on from it.

pub mod model;

pub mod print {
    pub mod debt_adjustment_act;
}

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::format;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::meta::derived::DeriveScope;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::register;
use module_sdk_ledger::settlements::{
    AdvanceMove, Deal, Moved, SettlementAccounts, Side, Transfer, move_buyer_advance,
    move_supplier_advance, moved_with_first_event, transfer,
};
use module_sdk_ledger::typed::{FieldSet, Ref, TypedRow};
use module_sdk_ledger::vat::payment;

use super::codes::DEBT_ADJUSTMENT;
use super::common::party_change::{balance_before, positive, validation_messages};
use super::common::{collect, load_deal};
use crate::model::accounts::TradeAccounts;
use crate::rules::TradeNotice;
use crate::rules::offset_within_limitation::{DebtOf, debt_parts};
pub use model::{AdjustedBalance, DebtAdjustment, DebtAdjustmentHeader, DebtAdjustmentTotals};

/// The fields of the header.
const F: <DebtAdjustmentHeader as FieldSet>::Ids = DebtAdjustmentHeader::F;

/// The rule that derives «Оплатити до»: the earliest due date of the debt that passes.
pub const DUE_DATE_RULE: &str = "trade.adjusted_debt_due_date";

/// Registers the document type and its rule.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(DUE_DATE_RULE, derived::offers(derive_due_date));
    m.document(DebtAdjustmentType)
        .legal_paths(register::RULES)
        .typed::<DebtAdjustment>();
}

/// [`DUE_DATE_RULE`]: the due date of the oldest part of the debt under the former contract.
fn derive_due_date(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date), Some(side), Some(counterparty), Some(contract)) = (
        s.org,
        s.date,
        s.header.read(F.side)?,
        s.header.read(F.counterparty)?,
        s.header.read(F.contract)?,
    ) else {
        return Ok(None);
    };
    if s.header.read(F.balance_kind)? != Some(AdjustedBalance::Debt) {
        return Ok(None);
    }
    let parts = debt_parts(
        ctx,
        &DebtOf {
            org,
            counterparty,
            contract,
            side,
            advance: false,
            at: MomentBound::end_of_day(date),
            exclude: s.id,
        },
    )?;
    Ok(parts
        .first()
        .map(|(due, _)| serde_json::to_value(due))
        .transpose()?)
}

/// The deals of the former and of the new contract, both of the counterparty and of the side, in
/// hryvnias.
fn deals(ctx: &dyn PostingReads, doc: &Document) -> Result<(Deal, Deal)> {
    let side = doc.header.read_req(F.side)?;
    let mut errors = Vec::new();
    let from = collect(
        &mut errors,
        load_deal(ctx, doc, side, F.counterparty.name(), F.contract.name()),
    )?;
    let to = collect(
        &mut errors,
        load_deal(
            ctx,
            doc,
            side,
            F.counterparty.name(),
            F.target_contract.name(),
        ),
    )?;
    for (deal, field) in [(&from, F.contract), (&to, F.target_contract)] {
        if deal.as_ref().is_some_and(Deal::foreign) {
            errors.push(field.error(
                "Договір в іноземній валюті: між договорами переносять лише гривневі борги й аванси — валютний борг має свій курс і курсові різниці за договором (НП(С)БО 21)",
            ));
        }
    }
    Error::check(errors)?;
    match (from, to) {
        (Some(from), Some(to)) => Ok((from, to)),
        _ => Err(Error::internal("договори коригування боргу не прочитано")),
    }
}

/// The balance the document moves (`what`, `have` on the date) covers the amount, and the new
/// contract has no balance of the other kind (`other`): it would be settled, which is a netting the
/// document does not record.
fn guard(amount: Amount, what: &str, have: Amount, other: &str, taker: Amount) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if amount > have {
        errors.push(F.amount.error(format!(
            "Сума {} більша, ніж {what} за договором на дату документа ({})",
            format::amount(amount),
            format::amount(have)
        )));
    }
    if taker.is_positive() {
        errors.push(F.target_contract.error(format!(
            "За цим договором на дату документа є {other} {}: перенесений {what} зарахувався б у нього. Оберіть інший договір або зарахуйте {other} документом «Ручна операція»",
            format::amount(taker)
        )));
    }
    errors
}

/// What the tax authority reads into our advance `amount` moved between two contracts of a
/// supplier; `None` if the payment under neither is a first event of the tax credit.
fn supplier_text(
    ctx: &dyn PostingReads,
    doc: &Document,
    from: &Deal,
    to: &Deal,
    amount: Amount,
) -> Result<Option<String>> {
    if payment::payment_direction(
        ctx,
        &doc.org,
        doc.date,
        Side::Supplier,
        Ref::new(from.counterparty),
        Ref::new(from.contract),
    )?
    .is_none()
    {
        return Ok(None);
    }
    let (a, b) = (
        ctx.repr(&from.contract.to_string())?,
        ctx.repr(&to.contract.to_string())?,
    );
    Ok(Some(format!(
        "Аванс {}, перенесений на інший договір, для ПДВ — повернення передоплати за договором «{a}» і нова оплата за договором «{b}» (позиція податкової служби, Податковий кодекс цього прямо не визначає). Постачальник має скласти розрахунок коригування до податкової накладної на аванс (реєструєте його ви) і нову податкову накладну за договором «{b}». Податковий кредит за договором «{a}» зменшиться в декларації за місяць документа: рядком 14, якщо розрахунок, складений у цьому місяці, зареєстровано до подання декларації, інакше рядком 15. Кредит за договором «{b}» з'явиться після реєстрації нової накладної",
        format::money(amount)
    )))
}

pub struct DebtAdjustmentType;

impl DocumentType for DebtAdjustmentType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(DEBT_ADJUSTMENT, "Коригування боргу", "Коригування боргів")
            .total_labels(&[total_labels::TOTAL])
            .moves(&["settlements", "vat_events"])
            .capability(Cap::BalanceMove)
            .number_prefix("КБ-")
            .printable()
            .header_of::<DebtAdjustmentHeader>()
            .totals_of::<DebtAdjustmentTotals>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // A draft without the amount has a zero total.
        let total: Amount = doc.header.read(F.amount)?.into_iter().sum();
        doc.totals.write(DebtAdjustmentTotals::F.total, total);
        Ok(())
    }

    /// The amount, two different contracts and a balance the document moves.
    fn check(
        &self,
        _ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let mut errors: Vec<FieldError> =
            positive(doc.header.read(F.amount)?, F.amount.name(), "Сума")
                .into_iter()
                .collect();
        let (from, to) = (
            doc.header.read(F.contract)?,
            doc.header.read(F.target_contract)?,
        );
        if from.is_some() && from == to {
            errors.push(F.target_contract.error(
                "Оберіть інший договір: борг переносять на інший договір того самого контрагента",
            ));
        }
        out.errors(errors);
        Ok(())
    }

    /// The contracts ([`deals`]), and what the tax authority reads into a moved advance of a buyer.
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
        if !out.shows_warnings() {
            if let Err(e) = deals(ctx, doc) {
                out.errors(validation_messages(e)?);
            }
            return Ok(());
        }
        if doc.header.read(F.balance_kind)? == Some(AdjustedBalance::Advance) {
            let (from, to) = deals(ctx, doc)?;
            let amount = doc.header.read_req(F.amount)?;
            let text = match doc.header.read_req(F.side)? {
                Side::Customer => module_sdk_ledger::settlements::advance_moved_text(
                    ctx, doc, &from, &to, amount,
                )?,
                Side::Supplier => {
                    if let Some(invoices) =
                        ctx.port::<dyn module_sdk_ledger::ports::PurchaseTaxInvoices>()
                    {
                        out.notices(invoices.refund_warnings(
                            ctx,
                            &doc.org,
                            &Ref::new(from.counterparty),
                            Some(&Ref::new(from.contract)),
                            doc.date,
                        )?);
                    }
                    supplier_text(ctx, doc, &from, &to, amount)?
                }
            };
            if let Some(text) = text {
                out.notice(Notice::on(
                    TradeNotice::AdvanceMovedAsRefund,
                    F.amount.error(text),
                ));
            }
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let (from, to) = deals(ctx, doc)?;
        let mv = AdvanceMove {
            doc,
            from: &from,
            to: &to,
            amount: doc.header.read_req(F.amount)?,
            content: format!("Коригування боргу, {}", doc.number),
        };
        let side = doc.header.read_req(F.side)?;
        let accounts = TradeAccounts::from_policy(&ctx.policy()?)?.settlements;
        let mut set = MovementSet::new();
        match doc.header.read_req(F.balance_kind)? {
            AdjustedBalance::Debt => move_debt(ctx, &accounts, side, mv, &mut set)?,
            AdjustedBalance::Advance => move_advance(ctx, &accounts, side, mv, &mut set)?,
        }
        Ok(set)
    }
}

/// Moves a debt of `side`: the limitation of an amount above it, the entry and the movements.
fn move_debt(
    ctx: &PostingCtx<'_>,
    accounts: &SettlementAccounts,
    side: Side,
    mv: AdvanceMove<'_>,
    set: &mut MovementSet,
) -> Result<()> {
    let before = balance_before(ctx, mv.from, side)?;
    let taker = balance_before(ctx, mv.to, side)?;
    let (debt, advance) = (before.debt(), taker.advance());
    Error::check(guard(mv.amount, "борг", debt, "аванс", advance))?;
    let (entry, movements) = transfer(
        accounts,
        &Transfer {
            side,
            moved: Moved::Debt,
            from: mv.from,
            to: mv.to,
            amount: mv.amount,
            vat: before.debt_vat_share(mv.amount),
        },
        mv.content,
    );
    set.entry(entry);
    for m in movements {
        set.movement(moved_with_first_event(m));
    }
    Ok(())
}

/// Moves an advance of `side` with its first event.
fn move_advance(
    ctx: &PostingCtx<'_>,
    accounts: &SettlementAccounts,
    side: Side,
    mv: AdvanceMove<'_>,
    set: &mut MovementSet,
) -> Result<()> {
    let before = balance_before(ctx, mv.from, side)?;
    let taker = balance_before(ctx, mv.to, side)?;
    let (advance, debt) = (before.advance(), taker.debt());
    Error::check(guard(mv.amount, "аванс", advance, "борг", debt))?;
    match side {
        Side::Customer => move_buyer_advance(ctx, accounts, mv, set),
        Side::Supplier => move_supplier_advance(ctx, accounts, mv, set),
    }
}
