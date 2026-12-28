//! «Визнання боргу» (`trade.debt_acknowledgement`) with its print form «Довідка про визнання
//! боргу»: an act of the debtor that shows it acknowledges the debt interrupts the limitation
//! period, which begins anew (ЦКУ ст. 264 ч. 1, 3). The document makes no entries and moves no
//! register: the debt stays as it is.
//!
//! The fact is not the ground. A signed act of reconciliation is an acknowledgement when an
//! authorized person of the debtor signed it, it names the amount, and primary documents confirm
//! the debt (КГС ВС, 05.03.2019, справа № 910/1389/18, a supporting source). So the document has
//! two states ([`AcknowledgementState`]): «Зафіксовано» changes nothing, and «Визнання
//! підтверджено», which requires those details, restarts the period
//! ([`crate::domain::limitation`]) for the rule `trade.offset_within_limitation` and the write-off
//! of payables ([`super::payable_write_off`]).

pub mod model;

pub mod print {
    pub mod debt_acknowledgement_note;
}

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{FieldSet, Ref, TypedRow};

use super::codes::DEBT_ACKNOWLEDGEMENT;
use super::common::load_deal;
use super::common::party_change::{positive, validation_messages};
use crate::documents::common::limitation::limitation_on;
use crate::domain::limitation::{Acknowledged, DebtPart};
use crate::rules::TradeNotice;
use crate::rules::offset_within_limitation::{Limitation, due_parts};
pub use model::{
    AcknowledgementKind, AcknowledgementState, DebtAcknowledgement, DebtAcknowledgementHeader,
    DebtAcknowledgementTotals,
};

/// The fields of the header.
const F: <DebtAcknowledgementHeader as FieldSet>::Ids = DebtAcknowledgementHeader::F;

/// Registers the document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(DebtAcknowledgementType)
        .typed::<DebtAcknowledgement>();
}

/// The confirmed acknowledgements of the debt of `side` under a contract made by `on`, whenever
/// they were recorded.
pub(crate) fn confirmed_acknowledgements(
    ctx: &dyn BoundedReads,
    org: &Id,
    side: Side,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    on: Date,
) -> Result<Vec<Acknowledged>> {
    let mut out = Vec::new();
    for d in ctx.posted_documents_of_party(
        org,
        &[DEBT_ACKNOWLEDGEMENT],
        counterparty.into(),
        None,
        None,
    )? {
        let h = DebtAcknowledgementHeader::read(&d.header)?;
        if h.state == AcknowledgementState::Confirmed
            && h.side == side
            && h.contract == contract
            && h.acknowledged_on <= on
        {
            out.push(Acknowledged {
                on: h.acknowledged_on,
                amount: h.amount,
            });
        }
    }
    Ok(out)
}

pub struct DebtAcknowledgementType;

/// The details «Визнання підтверджено» requires: without them the ground is not checked.
fn unconfirmed(doc: &Document) -> Result<Vec<FieldError>> {
    let mut errors = Vec::new();
    for (field, text) in [
        (
            F.evidence,
            "Вкажіть документ, яким боржник визнав борг: назву, номер і дату",
        ),
        (F.signatory, "Вкажіть, хто підписав документ від боржника"),
        (
            F.signatory_authority,
            "Вкажіть, чим підтверджено повноваження підписанта",
        ),
        (
            F.primary_documents,
            "Вкажіть первинні документи, що підтверджують борг",
        ),
        (
            F.confirmed_by,
            "Вкажіть, хто перевірив і підтвердив підставу",
        ),
    ] {
        if doc.header.read(field)?.is_none_or(|t| t.trim().is_empty()) {
            errors.push(field.error(text));
        }
    }
    if !errors.is_empty() {
        errors.push(F.state.error(
            "Без цих даних позовна давність не починається заново: заповніть їх або виберіть «Зафіксовано»",
        ));
    }
    Ok(errors)
}

/// The parts of the debt whose limitation period ended before the day of the acknowledgement, with
/// the last day of the period of each; earlier acknowledgements have begun it anew.
fn expired_before(
    ctx: &dyn PostingReads,
    doc: &Document,
    h: &DebtAcknowledgementHeader,
    period: &Limitation,
    parts: Vec<(Date, Amount)>,
) -> Result<Vec<(DebtPart, Date)>> {
    let on = h.acknowledged_on;
    let acks: Vec<Acknowledged> =
        confirmed_acknowledgements(ctx, &doc.org, h.side, h.counterparty, h.contract, on)?
            .into_iter()
            .filter(|a| a.on < on)
            .collect();
    let parts = parts
        .into_iter()
        .map(|(due, amount)| DebtPart::due(due, amount))
        .collect();
    Ok(period
        .restarted(parts, &acks)
        .into_iter()
        .filter_map(|p| {
            let end = period.end(p.since).filter(|end| *end < on)?;
            Some((p, end))
        })
        .collect())
}

/// What the acknowledgement does not do: the debt under the contract is smaller than the amount
/// acknowledged, or its limitation period had already run out (КГС ВС, справа № 911/935/18).
fn doubts(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let h = DebtAcknowledgementHeader::read(&doc.header)?;
    let mut out = Vec::new();
    let parts = due_parts(ctx, doc, h.counterparty, h.contract, h.side)?;
    let debt: Amount = parts.iter().map(|p| p.1).sum();
    if h.amount > debt {
        out.push(Notice::on(
            TradeNotice::AcknowledgedAboveDebt,
            F.amount.error(format!(
                "Визнано {}, а борг за договором в обліку — {}: звірте розрахунки з контрагентом до підтвердження",
                format::money(h.amount),
                format::money(debt)
            )),
        ));
    }
    let Some(period) = limitation_on(ctx, &doc.org, h.acknowledged_on)? else {
        return Ok(out);
    };
    let expired = expired_before(ctx, doc, &h, &period, parts)?;
    if let Some((_, end)) = expired.first() {
        out.push(Notice::on(
            TradeNotice::AcknowledgedAfterLimitation,
            F.acknowledged_on.error(format!(
                "Давність за {} боргу сплинула ще {}: визнання після її спливу перебігу не перериває (Верховний Суд, справа № 911/935/18)",
                format::money(expired.iter().map(|(p, _)| p.amount).sum()),
                format::date(*end)
            )),
        ));
    }
    Ok(out)
}

impl DocumentType for DebtAcknowledgementType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(DEBT_ACKNOWLEDGEMENT, "Визнання боргу", "Визнання боргів")
            .total_labels(&[total_labels::TOTAL])
            .number_prefix("ВБ-")
            .printable()
            .header_of::<DebtAcknowledgementHeader>()
            .totals_of::<DebtAcknowledgementTotals>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // A draft without the amount has a zero total.
        let total: Amount = doc.header.read(F.amount)?.into_iter().sum();
        doc.totals.write(DebtAcknowledgementTotals::F.total, total);
        Ok(())
    }

    /// The amount, the day of the acknowledgement and, for the confirmed state, its ground.
    fn check(
        &self,
        _ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let mut errors: Vec<FieldError> = positive(
            doc.header.read(F.amount)?,
            F.amount.name(),
            "Визнана сума боргу",
        )
        .into_iter()
        .collect();
        if doc
            .header
            .read(F.acknowledged_on)?
            .is_some_and(|d| d > doc.date)
        {
            errors.push(F.acknowledged_on.error(
                "Дата визнання пізніша за дату документа: документ оформлюють у день визнання або пізніше",
            ));
        }
        if doc.header.read(F.state)? == Some(AcknowledgementState::Confirmed) {
            errors.extend(unconfirmed(doc)?);
        }
        out.errors(errors);
        Ok(())
    }

    /// The contract of the debt ([`load_deal`]) and the doubts about the acknowledgement
    /// ([`doubts`]).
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
        if out.shows_warnings() {
            out.notices(doubts(ctx, doc)?);
            return Ok(());
        }
        let side = doc.header.read_req(F.side)?;
        if let Err(e) = load_deal(ctx, doc, side, F.counterparty.name(), F.contract.name()) {
            out.errors(validation_messages(e)?);
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}
