//! The requisites that a tax invoice or an adjustment has in ЄРПН: the parties and the person who
//! drew it up. What is registered is what was sent (Порядок № 1246 п. 16), so the file and the
//! printed copy of a submitted document repeat them, whatever the cards say now; an error in them
//! is corrected by an adjustment only (Порядок № 1307 п. 22).
//!
//! A submission keeps them in its snapshot ([`super::snapshot`], the key [`KEY`]). They come from
//! the file last exported for the document, because that file was sent, or else from the cards at
//! the submission. A submission stored before the key existed takes them the same way from the file
//! or from the cards as they were when it was stored.

use module_sdk_ledger::core_catalogs::{CounterpartyData, OrganizationData};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::requisites::KeptRequisite;
use module_sdk_ledger::xml::journal;
use module_sdk_ledger::xml::{self, PreviousForm};
use serde::{Deserialize, Serialize};

use super::Submission;
use crate::invoices::regforms::{self, Cards, Parties, Purpose, Signatory, XmlParty};
use crate::model::reasons::ReasonType;

/// The key of the snapshot of a submission.
pub(super) const KEY: &str = "requisites";

/// The parties and the signatory of a document as ЄРПН has them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requisites {
    pub parties: Parties,
    pub signatory: Signatory,
}

/// The requisites for a new submission of `doc`: those already in the register if a submission
/// under review or registered is recorded again.
pub fn for_submission(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Requisites> {
    if let Some(r) = in_register(ctx, doc)? {
        return Ok(r);
    }
    let now = regforms::requisites_by_cards(ctx, doc, Cards::Now, Purpose::Print)?;
    Ok(match sent(ctx, doc, &now)? {
        Some(sent) => sent,
        None => now,
    })
}

/// The requisites of `doc` in ЄРПН; `None` if it is not there (never submitted, not accepted).
pub fn in_register(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Option<Requisites>> {
    let Some(rec) = super::submission(ctx, &doc.id)? else {
        return Ok(None);
    };
    if !rec.status.freezes_document() {
        return Ok(None);
    }
    if let Some(kept) = kept(&rec)? {
        return Ok(Some(kept));
    }
    let Some(stored_at) = super::stored_at(ctx, &doc.id)? else {
        return Ok(None);
    };
    let then =
        regforms::requisites_by_cards(ctx, doc, Cards::RecordedBy(&stored_at), Purpose::Print)?;
    Ok(Some(match sent(ctx, doc, &then)? {
        Some(sent) => sent,
        None => then,
    }))
}

/// The requisites of `doc` in ЄРПН against the cards now; `None` if it is not there. The person who
/// drew it up is named only if both have a name: a blank one is filled in by the file.
pub fn against_cards(ctx: &ReadCtx<'_>, doc: &Document) -> Result<Option<Vec<KeptRequisite>>> {
    let Some(kept) = in_register(ctx, doc)? else {
        return Ok(None);
    };
    let now = regforms::requisites_by_cards(ctx, doc, Cards::Now, Purpose::Print)?;
    let regforms::Supply {
        counterparty,
        reason,
        ..
    } = regforms::supply_of(ctx, doc)?;
    let counterparty = counterparty.map(|c| c.id());

    let own = doc.org;
    // The payer itself is the buyer of an invoice to a conditional recipient, and the nonresident
    // is the seller of its services.
    let (seller, buyer) = if reason == Some(ReasonType::NonresidentServices) {
        (counterparty, Some(own))
    } else if reason.is_some_and(|r| r.own_recipient()) {
        (Some(own), None)
    } else {
        (Some(own), counterparty)
    };

    let mut out = Vec::new();
    if let Some(card) = seller {
        out.extend(party(
            card,
            card == own,
            &kept.parties.seller,
            &now.parties.seller,
        ));
    }
    if let Some(card) = buyer {
        out.extend(party(
            card,
            card == own,
            &kept.parties.buyer,
            &now.parties.buyer,
        ));
    }
    if let (Some(printed), Some(current)) = (kept.signatory.name, now.signatory.name) {
        out.push(KeptRequisite {
            card: own,
            field: OrganizationData::F.director_name.name(),
            printed,
            current,
        });
    }
    Ok(Some(out))
}

/// The requisites of one party, whose card is `card`: that of the organization (`ours`) or of the
/// counterparty.
fn party(
    card: Id,
    ours: bool,
    kept: &XmlParty,
    now: &XmlParty,
) -> impl Iterator<Item = KeptRequisite> + use<> {
    let o = OrganizationData::F;
    let c = CounterpartyData::F;
    let fields = if ours {
        [
            o.full_name.name(),
            o.ipn.name(),
            o.edrpou.name(),
            o.branch_code.name(),
        ]
    } else {
        [
            c.full_name.name(),
            c.ipn.name(),
            c.edrpou.name(),
            c.branch_code.name(),
        ]
    };
    let values = |p: &XmlParty| {
        [
            p.name.clone(),
            p.ipn.clone(),
            p.tin.clone(),
            match p.branch {
                Some(number) => number.to_string(),
                None => String::new(),
            },
        ]
    };

    let pairs = values(kept).into_iter().zip(values(now));
    fields
        .into_iter()
        .zip(pairs)
        .map(move |(field, (printed, current))| KeptRequisite {
            card,
            field,
            printed,
            current,
        })
}

/// The requisites kept in the snapshot of a submission.
fn kept(rec: &Submission) -> Result<Option<Requisites>> {
    let stored: Value = serde_json::from_str(&rec.snapshot)?;
    Ok(match stored.get(KEY) {
        Some(r) => Some(serde_json::from_value(r.clone())?),
        None => None,
    })
}

/// The requisites of the file last exported for `doc`, if the file is of the document as it is:
/// the same number and date, and the same payers as in `now`. A file made before the document was
/// corrected is not what was sent.
fn sent(ctx: &ReadCtx<'_>, doc: &Document, now: &Requisites) -> Result<Option<Requisites>> {
    // An application without the journal of submissions (the `regforms` module) has exported nothing.
    if !xml::in_app(ctx.app()) {
        return Ok(None);
    }
    let Some(file) = journal::last_file_of_document(ctx, &doc.id)? else {
        return Ok(None);
    };
    let same = text(&file, "HNUM") == regforms::serial_text(doc)
        && text(&file, "HFILL") == doc.date.format("%d%m%Y").to_string()
        && text(&file, "HKSEL") == now.parties.seller.ipn
        && text(&file, "HKBUY") == now.parties.buyer_ipn();
    if !same {
        return Ok(None);
    }
    Ok(Some(Requisites {
        parties: Parties {
            seller: XmlParty {
                name: text(&file, "HNAMESEL"),
                ipn: now.parties.seller.ipn.clone(),
                tin: text(&file, "HTINSEL"),
                tin_kind: number(&file, "HKS")?,
                branch: number(&file, "HNUM2")?,
            },
            buyer: XmlParty {
                name: text(&file, "HNAMEBUY"),
                ipn: now.parties.buyer.ipn.clone(),
                tin: text(&file, "HTINBUY"),
                tin_kind: number(&file, "HKB")?,
                branch: number(&file, "HFBUY")?,
            },
        },
        signatory: Signatory {
            name: Some(text(&file, "HBOS")).filter(|t| !t.is_empty()),
            rnokpp: Some(text(&file, "HKBOS")).filter(|t| !t.is_empty()),
        },
    }))
}

/// The text of a tag of the file, blank if the file does not have it.
fn text(file: &PreviousForm, tag: &str) -> String {
    match file.text(tag) {
        Some(t) => t.trim().to_string(),
        None => String::new(),
    }
}

/// The number in a tag of a file of the program's own; `None` if the file does not have it.
fn number(file: &PreviousForm, tag: &str) -> Result<Option<u32>> {
    let t = text(file, tag);
    if t.is_empty() {
        return Ok(None);
    }
    t.parse().map(Some).map_err(|_| {
        Error::internal(format!(
            "Вивантажений файл {} має у полі {tag} не число: «{t}». Перевірте базу",
            file.code
        ))
    })
}
