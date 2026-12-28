//! «Довідка про визнання боргу», the default print form of «Визнання боргу»
//! (`trade.debt_acknowledgement`): the debt, the act by which the debtor acknowledged it, the
//! ground checked and what the limitation period does (ЦКУ ст. 264), signed by the organization.
//! The act of reconciliation itself is printed from its report; this note is the internal record
//! of the fact, with the details of ст. 9 Закону № 996-XIV (`crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::format;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::TypedRow;

use crate::documents::codes::DEBT_ACKNOWLEDGEMENT;
use crate::documents::debt_acknowledgement::{AcknowledgementState, DebtAcknowledgementHeader};
use crate::print::common::{contract_text, printed_amount, printed_text};
use crate::print::party_change::{Act, ActParty, build};

/// Code of the form.
pub const DEBT_ACKNOWLEDGEMENT_NOTE: &str = "trade.debt_acknowledgement_note";

/// «Довідка про визнання боргу».
pub struct DebtAcknowledgementNote;

impl PrintForm for DebtAcknowledgementNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(DEBT_ACKNOWLEDGEMENT_NOTE, "Довідка про визнання боргу")
            .document(DEBT_ACKNOWLEDGEMENT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Довідка про визнання боргу» друкується з документа",
            ));
        };
        let f = DebtAcknowledgementHeader::F;
        let amount = printed_amount(doc, f.amount)?;
        let evidence = printed_text(doc, f.evidence)?;
        let on = match doc.header.read(f.acknowledged_on)? {
            Some(day) => format::date(day),
            None => String::new(),
        };
        let points = points(doc, &on)?;
        let table = acknowledged(ctx, doc, on, amount)?;
        build(
            ctx,
            doc,
            Act {
                title: "Довідка про визнання боргу",
                subtitle: "(перебіг позовної давності)",
                parties: vec![ActParty::Org("Організація")],
                basis: evidence,
                preamble: String::new(),
                points,
                table,
                total: ("Визнана сума".to_string(), amount),
                words_label: "Визнана сума",
            },
        )
    }
}

/// The debt of the document: of the buyer to us, or ours to the supplier.
fn whose(ctx: &PrintCtx<'_>, doc: &Document) -> Result<String> {
    let f = DebtAcknowledgementHeader::F;
    let name = match doc.header.read(f.counterparty)? {
        Some(cp) => ctx.party(&cp.id(), doc.date)?.full_name,
        None => String::new(),
    };
    Ok(match doc.header.read(f.side)? {
        Some(Side::Customer) => format!("Борг покупця {name} перед нами"),
        Some(Side::Supplier) => format!("Наш борг перед постачальником {name}"),
        None => name,
    })
}

/// The points of the note: how the debt was acknowledged, the ground and the limitation period.
fn points(doc: &Document, on: &str) -> Result<Vec<String>> {
    let f = DebtAcknowledgementHeader::F;
    let how = match doc.header.read(f.acknowledgement_kind)? {
        Some(kind) => kind.label().to_string(),
        None => String::new(),
    };
    let mut points = vec![format!("Борг визнано {on}. Спосіб визнання: {how}.")];
    for (label, field) in [
        ("Від боржника підписав", f.signatory),
        ("Повноваження підписанта", f.signatory_authority),
        ("Борг підтверджують первинні документи", f.primary_documents),
        ("Підставу перевірив і підтвердив", f.confirmed_by),
    ] {
        let text = printed_text(doc, field)?;
        if !text.is_empty() {
            points.push(format!("{label}: {text}."));
        }
    }
    points.push(match doc.header.read(f.state)? {
        Some(AcknowledgementState::Confirmed) => "Визнання підтверджено: перебіг позовної давності перервано, від дня визнання він починається заново (стаття 264 Цивільного кодексу України).".to_string(),
        Some(AcknowledgementState::Recorded) | None => "Факт визнання зафіксовано. Підставу ще не підтверджено, тому перебіг позовної давності в обліку не змінено.".to_string(),
    });
    Ok(points)
}

/// The debt acknowledged on the day `on`.
fn acknowledged(ctx: &PrintCtx<'_>, doc: &Document, on: String, amount: Amount) -> Result<Table> {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Борг", 3),
        Col::text("Договір", 2),
        Col::center("Дата визнання"),
        Col::number("Визнано, грн"),
    ]);
    table.row(vec![
        "1".into(),
        whose(ctx, doc)?,
        contract_text(ctx, doc, DebtAcknowledgementHeader::F.contract.name())?,
        on,
        format::amount(amount),
    ]);
    Ok(table)
}
