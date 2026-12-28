//! The act whose defect a requisition repairs. A requisition that debits 24 «Брак у виробництві» may
//! name the act: its costs are then the loss of that act (НП(С)БО 16 п. 14: the losses from a defect are
//! «витрати на виправлення такого технічно неминучого браку»; ст. 9 Закону № 996-XIV: the primary
//! document is the basis of the record). A requisition without an act posts as before.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref};

use super::{DefectAct, DefectActHeader, DefectKind};
use crate::documents::common::POSTED_CHOICE;
use crate::documents::material_issue::{MaterialIssue, MaterialIssueHeader};
use crate::domain::calc::Sub;
use module_sdk_ledger::typed::Kind;

/// The fixable defect that a document repairs.
#[derive(Debug, Clone, PartialEq)]
pub struct RepairedAct {
    pub id: Id,
    pub number: String,
    /// «У межах норм».
    pub within: bool,
    pub division: Sub,
    pub product: Sub,
}

/// The choices of the field «Акт про брак»: the posted acts on a fixable defect.
pub(crate) fn fixable_acts(f: FieldMeta) -> FieldMeta {
    f.choice(ChoiceParam::values(POSTED_CHOICE, &["POSTED"]).message("{value} не проведено"))
        .choice(
            ChoiceParam::values(
                DefectActHeader::F.defect_kind.name(),
                &[DefectKind::Fixable.code()],
            )
            .message("{value} — не на виправний брак: витрати на виправлення не можуть до нього належати"),
        )
}

/// The act that a document names, if the act is posted and its defect is fixable.
pub(crate) fn repaired_act(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<RepairedAct>> {
    if doc.doc_type != MaterialIssue::CODE {
        return Ok(None);
    }
    let named = MaterialIssueHeader::read_draft(&doc.header)
        .strict()?
        .defect_act;
    match named {
        Some(act) => read_act(ctx, act.r()),
        None => Ok(None),
    }
}

/// The posted act on a fixable defect; `None` for any other document.
pub(crate) fn read_act(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    act: Ref<DefectAct>,
) -> Result<Option<RepairedAct>> {
    let Some(doc) = ctx.document_opt(&act.id())? else {
        return Ok(None);
    };
    if doc.doc_type != DefectAct::CODE || !doc.is_posted() || doc.deletion_mark {
        return Ok(None);
    }
    let header = DefectActHeader::read_draft(&doc.header).strict()?;
    if header.defect_kind != Some(DefectKind::Fixable) {
        return Ok(None);
    }
    Ok(Some(RepairedAct {
        id: doc.id,
        number: doc.number.clone(),
        within: header.within_norm == Some(true),
        division: header.division.map(|division| division.to_string()),
        product: header.product.map(|product| product.to_string()),
    }))
}
