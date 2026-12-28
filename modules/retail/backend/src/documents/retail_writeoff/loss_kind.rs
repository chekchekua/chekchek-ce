//! The kind of a row of a write-off and its VAT flag, derived until the accountant sets them by
//! hand: the kind from the reason in the header, the flag of the liabilities (п. 198.5 ПКУ) from the
//! kind. A row that stayed a shortage in a write-off of spoiled goods is warned about.

use module_sdk_ledger::ReadCtx;
use module_sdk_ledger::meta::derived::DeriveScope;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldValue, TypedRow};
use serde_json::Value;

use super::{LossKind, Reason, WriteoffHeader, WriteoffLine, WriteoffTables};
use crate::documents::common::{GOODS_LABEL, path, row_msg};
use crate::model::policy::RetailPolicy;
use crate::rules::notices::RetailNotice;

impl Reason {
    /// The kind a row takes from the reason.
    fn kind(self) -> LossKind {
        match self {
            Reason::Shortage => LossKind::Unknown,
            Reason::Spoilage => LossKind::Spoilage,
        }
    }
}

/// The rule of the kind of a row ([`crate::documents::derived::LOSS_KIND`]): that of the reason in
/// the header, while the accountant has not chosen another (a write-off may have rows of both).
pub(in crate::documents) fn of_reason(
    _: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let reason = s.header.read(WriteoffHeader::F.reason)?;
    Ok(reason.map(|reason| reason.kind().write_value()))
}

/// The rule of the conditional supply flag ([`crate::documents::derived::LOSS_VAT_MARK`]): by the
/// kind of the row and the policy option `shortageVat`; off for a non-payer of VAT.
pub(in crate::documents) fn vat_mark(
    ctx: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let (Some(org), Some(date), Some(row)) = (s.org, s.date, s.row) else {
        return Ok(None);
    };
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    let kind = LossKind::of(row.read(WriteoffLine::F.kind)?);

    // A stored policy always reads (`policy.set` refuses what does not).
    let option = RetailPolicy::for_org(reads, &org, date)?.shortage_vat;
    let marked = kind.marked_by(option) && reads.is_vat_payer(&org, date)?;
    Ok(Some(Value::Bool(marked)))
}

/// The forced value of the flag: a loss within the norms is use in the business activity, so natural
/// loss is never flagged, also in a row that came with the flag. The other kinds follow
/// [`vat_mark`] and the accountant.
pub(in crate::documents) fn never_marked(
    _: &ReadCtx<'_>,
    s: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let Some(row) = s.row else {
        return Ok(None);
    };
    let natural = row.read(WriteoffLine::F.kind)? == Some(LossKind::NaturalLoss);
    Ok(natural.then_some(Value::Bool(false)))
}

/// Warns about a shortage in a write-off of spoiled goods: it gets VAT liabilities that spoilage
/// does not. The other way round, a spoiled row in a write-off of a shortage has its own notice about
/// the liabilities.
pub(super) fn warnings(doc: &Document) -> Result<Vec<Notice>> {
    if doc.header.read(WriteoffHeader::F.reason)? != Some(Reason::Spoilage) {
        return Ok(Vec::new());
    }
    let goods = WriteoffTables::F.goods;
    let mut out = Vec::new();

    for (i, row) in doc.rows(goods.name()).iter().enumerate() {
        let Some(kind) = row.read(WriteoffLine::F.kind)? else {
            continue;
        };
        // Natural loss never gets the liabilities.
        if !matches!(kind, LossKind::Unknown | LossKind::Culpable) {
            continue;
        }
        let at = path(goods, i, WriteoffLine::F.kind);
        let text = row_msg(GOODS_LABEL, i, &against(kind));
        out.push(Notice::on(
            RetailNotice::LossKindAgainstReason,
            FieldError::new(at, text),
        ));
    }
    Ok(out)
}

/// The text of the warning.
fn against(kind: LossKind) -> String {
    format!(
        "вид списання «{}», а причина в шапці — «{}». Від виду рядка залежить ПДВ за п. 198.5 ПКУ: на нестачу його нараховують, на псування — ні. Перевірте вид списання",
        kind.label(),
        Reason::Spoilage.label()
    )
}
