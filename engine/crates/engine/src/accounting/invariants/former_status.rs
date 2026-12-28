//! `engine.documents_follow_tax_status`: the posted documents that a repost under the tax status in
//! force on their date changes ([`crate::accounting::tax_profile::status_doc::former_effect`]): a
//! registration as a VAT payer, its cancellation or a change of the system was entered later than
//! its date. The same list is the notice of the posting of «Податковий статус»
//! ([`posted_status_notice`]).

use kernel::{Amount, Id};
use serde::Serialize;

use crate::accounting::format::money;
use crate::accounting::tax_profile::status_doc::TAX_STATUS_CODE;
use crate::accounting::tax_profile::status_doc::former_effect::{FormerEffect, former_effects};
use crate::ctx::ReadCtx;
use crate::document::Document;
use crate::error::Result;
use crate::notice::{EngineRecordNotice, Notice};
use crate::platform::integrity::{
    Area, Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RuleMeta,
};

/// The code of `engine.documents_follow_tax_status`.
pub const DOCUMENTS_FOLLOW_TAX_STATUS: &str = "engine.documents_follow_tax_status";

/// The version of the ПКУ that the rule was checked against.
const PKU_REDACTION: kernel::trace::Redaction = (2026, 11, 28);

/// How many documents the notice of the status names; the closing and the check of the books name
/// each one.
const SHOWN: usize = 20;

/// `engine.documents_follow_tax_status`.
pub struct DocumentsFollowTaxStatus;

impl Invariant for DocumentsFollowTaxStatus {
    fn code(&self) -> &str {
        DOCUMENTS_FOLLOW_TAX_STATUS
    }

    fn label(&self) -> &str {
        "Документи проведено за податковим статусом, який діє на їхню дату"
    }

    fn norm(&self) -> &str {
        "ПКУ п. 183.9 (платник ПДВ — з дати реєстрації), п. 184.2 (анулювання), п. 187.1"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        let (y, m, d) = PKU_REDACTION;
        RuleMeta::of(self)
            .norm(Basis::verified(
                "Податковий кодекс України",
                "п. 183.9, 184.2, 187.1",
                y,
                m,
                d,
            ))
            .area("vat")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(Cost::PerOrgPeriod)
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        // The documents are tried together, so a check of several months tries them once.
        let effects = ctx.shared(&format!("former_status:{org}"), || {
            Ok(serde_json::to_value(former_effects(&ctx.read, org)?)?)
        })?;
        for e in serde_json::from_value::<Vec<FormerEffect>>(effects)? {
            if area.from.is_some_and(|from| e.date < from) || area.to.is_some_and(|to| e.date > to)
            {
                continue;
            }
            out.push(finding(org, &e));
        }
        Ok(())
    }
}

/// The key of a finding: the document.
#[derive(Serialize)]
struct DocumentKey {
    document: Id,
}

/// The details of a finding: the change of the VAT after a repost, whether the month is closed, and
/// why the repost fails.
#[derive(Serialize)]
struct FormerDetails<'a> {
    vat: Amount,
    closed: bool,
    failure: Option<&'a str>,
}

fn finding(org: &Id, e: &FormerEffect) -> Finding {
    let changes = match (&e.failure, amount_of(e.vat)) {
        (Some(why), _) => format!("перепроведення завершується помилкою: {why}"),
        (None, Some(vat)) => format!("після перепроведення {vat}"),
        (None, None) => "перепроведення змінює його проводки".to_string(),
    };
    let fix = if e.closed {
        "Місяць документа закрито, програма його не змінює. Щоб виправити проводки, відкрийте місяць і перепроведіть документ; якщо декларацію вже подано, подайте уточнюючий розрахунок"
    } else {
        "Відкрийте документ і проведіть його ще раз або перепроведіть усі документи від дати статусу: «Журнал документів» → «Перепровести за період…». Після цього складіть податкові накладні"
    };
    Finding::new(format!(
        "{} проведено за попереднім податковим статусом: {changes}",
        e.title
    ))
    .org(*org)
    .document(e.id)
    .at(e.date)
    .key(super::links::value(&DocumentKey { document: e.id }))
    .magnitude(e.vat.abs().decimal())
    .details(super::links::value(&FormerDetails {
        vat: e.vat,
        closed: e.closed,
        failure: e.failure.as_deref(),
    }))
    .cause("«Податковий статус» проведено пізніше, ніж документ, а діє він з ранішої дати: платник ПДВ — з дати реєстрації (п. 183.9 ПКУ), а після анулювання — вже ні (п. 184.2)")
    .fix(fix)
}

/// «ПДВ 20 000,00» of a change of the VAT, or «ПДВ зменшиться на 20 000,00»; `None` if the VAT does
/// not change.
fn amount_of(vat: Amount) -> Option<String> {
    let text = money(vat.abs());
    if vat.is_zero() {
        None
    } else if vat.is_negative() {
        Some(format!("ПДВ зменшиться на {text}"))
    } else {
        Some(format!("ПДВ {text}"))
    }
}

/// The notice of the posting of «Податковий статус»: the posted documents that have to be reposted,
/// with the VAT of each, and apart from them those of the closed months.
pub(crate) fn posted_status_notice(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Vec<Notice>> {
    if doc.doc_type != TAX_STATUS_CODE {
        return Ok(Vec::new());
    }
    let (closed, open): (Vec<FormerEffect>, Vec<FormerEffect>) = former_effects(ctx, &doc.org)?
        .into_iter()
        .partition(|e| e.closed);
    let mut parts = Vec::new();
    if let (Some(first), Some(last)) = (open.first(), open.last()) {
        parts.push(format!(
            "Документи, проведені за попереднім податковим статусом: {}. Перепроведіть їх: «Журнал документів» → «Перепровести за період…» з {} до {}",
            listed(&open),
            kernel::format_date_ua(first.date),
            kernel::format_date_ua(last.date)
        ));
    }
    if !closed.is_empty() {
        parts.push(format!(
            "У закритих місяцях за попереднім податковим статусом проведено: {}. Програма їх не змінює: відкрийте місяць або, якщо декларацію вже подано, подайте уточнюючий розрахунок",
            listed(&closed)
        ));
    }
    if parts.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![Notice::new(
        EngineRecordNotice::DocumentsOfFormerStatus,
        parts.join(". "),
    )])
}

/// «РН-000002 від 10.10.2026 (ПДВ 10 000,00); …», the first [`SHOWN`] documents.
fn listed(effects: &[FormerEffect]) -> String {
    let mut shown: Vec<String> = effects
        .iter()
        .take(SHOWN)
        .map(|e| match (&e.failure, amount_of(e.vat)) {
            (Some(why), _) => format!("{} (не перепроводиться: {why})", e.title),
            (None, Some(vat)) => format!("{} ({vat})", e.title),
            (None, None) => e.title.clone(),
        })
        .collect();
    if let Some(rest) = effects.len().checked_sub(SHOWN).filter(|n| *n > 0) {
        shown.push(format!("і ще {rest}"));
    }
    shown.join("; ")
}
