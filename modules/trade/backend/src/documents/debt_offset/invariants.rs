//! The invariants of «Взаємозалік заборгованостей», checked on its structure
//! (`module_sdk_ledger::typed::DocInvariants`): the amount and the two contracts of the
//! counterparty, for the sale and the purchase, both in one currency. The pipeline runs them on posting
//! together with the generic checks and reports all errors at once (1001); posting checks the debts
//! on the date of the document.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, Ref};

use super::deals;
use super::model::{DebtOffset, DebtOffsetHeader, OffsetForm, OffsetKind};
use crate::documents::common::collect;

/// Read as a draft: its errors are reported together with the generic ones.
impl DocInvariants for DebtOffset {
    type Reading = DocDraft<DebtOffset>;

    // Invariants run when the document is saved or posted (Phase::Commit), with posting reads.
    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = DebtOffsetHeader::F;
        if !doc.header.amount.is_some_and(Amount::is_positive) {
            errors.push(f.amount.error("Сума заліку має бути більшою за нуль"));
        }
        if let Some((customer, supplier)) = collect(errors, deals(ctx, &doc.doc))? {
            if doc.header.offset_form == Some(OffsetForm::UnilateralNotice) {
                received(doc, errors);
                if doc.header.offset_kind == Some(OffsetKind::FutureSupply) {
                    // A future supply is not a claim that has fallen due (ЦКУ ст. 601 ч. 1), so it
                    // is offset only by agreement of both parties.
                    errors.push(f.offset_kind.error(
                        "Залік у рахунок майбутньої поставки оформлюється двостороннім актом: вимоги до покупця, строк виконання якої настав, ще немає (ст. 601 ЦК)",
                    ));
                } else if !customer.foreign() && !supplier.foreign() {
                    notice_terms(ctx, doc, &customer, &supplier, errors)?;
                }
            }
            errors.extend(super::currency::check(&doc.header, &customer, &supplier));
        }
        Ok(())
    }
}

/// Checks the day the counterparty received the notice of one party. The offset takes effect on
/// that day, so a notice without it is not posted (it is saved and printed, since it is sent before
/// it is received), and the day cannot be earlier than the notice itself.
fn received(doc: &DocDraft<DebtOffset>, errors: &mut Vec<FieldError>) {
    let f = DebtOffsetHeader::F;
    match doc.header.notice_received_date {
        None => errors.push(f.notice_received_date.error(
            "Залік за заявою однієї сторони відбувається в день, коли заяву одержав контрагент (ст. 601 ЦК; постанови Верховного Суду у справах № 914/346/20, № 911/545/25). Вкажіть дату одержання: до неї заяву можна зберегти й надрукувати, але не провести",
        )),
        Some(d) if d < doc.doc.date => errors.push(f.notice_received_date.error(format!(
            "Дата одержання заяви ({}) не може бути ранішою за дату заяви ({})",
            module_sdk_ledger::format::date(d),
            module_sdk_ledger::format::date(doc.doc.date)
        ))),
        Some(_) => {}
    }
}

/// A notice of one party offsets only claims that have fallen due (ЦКУ ст. 601 ч. 1): the parts of
/// both debts that the offset takes (the oldest first) must be due by its date.
fn notice_terms(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &DocDraft<DebtOffset>,
    customer: &module_sdk_ledger::settlements::Deal,
    supplier: &module_sdk_ledger::settlements::Deal,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = DebtOffsetHeader::F;
    let Some(amount) = doc.header.amount else {
        return Ok(());
    };
    let d = &doc.doc;
    for (deal, side, field, whose) in [
        (
            customer,
            module_sdk_ledger::settlements::Side::Customer,
            f.customer_contract,
            "вимоги до",
        ),
        (
            supplier,
            module_sdk_ledger::settlements::Side::Supplier,
            f.supplier_contract,
            "вимоги",
        ),
    ] {
        let mut left = amount;
        for (due, part) in crate::rules::offset_within_limitation::due_parts(
            ctx,
            d,
            Ref::new(deal.counterparty),
            Ref::new(deal.contract),
            side,
        )? {
            if !left.is_positive() {
                break;
            }
            left -= part.min_of(left);
            if due > d.date {
                let cp = ctx.repr(&deal.counterparty.to_string())?;
                let contract = ctx.repr(&deal.contract.to_string())?;
                let claim = match side {
                    module_sdk_ledger::settlements::Side::Customer => {
                        format!("{whose} {cp} за договором «{contract}»")
                    }
                    module_sdk_ledger::settlements::Side::Supplier => {
                        format!("{whose} {cp} до нас за договором «{contract}»")
                    }
                };
                errors.push(field.error(format!(
                    "Строк виконання {claim} (оплатити до {}) ще не настав: за заявою однієї сторони зараховуються лише вимоги, строк виконання яких настав (ст. 601 ЦК). Змініть дату заяви або оформіть двосторонній акт",
                    module_sdk_ledger::format::date(due)
                )));
                break;
            }
        }
    }
    Ok(())
}
