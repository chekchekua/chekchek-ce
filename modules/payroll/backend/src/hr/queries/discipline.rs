//! The state of an organization's disciplinary actions on a date: the actions with their removal
//! and the end of their year (ст. 151 КЗпП). It is read by `hr.disciplinaryAction.list`, the
//! discipline journal and the incentive order (ч. 3 ст. 151: no incentives while an action is in
//! force).

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use crate::hr::documents::disciplinary_action::{
    DISCIPLINARY_ACTION, DisciplinaryActionHeader, DisciplinaryKind,
};
use crate::hr::documents::disciplinary_removal::{DISCIPLINARY_REMOVAL, DisciplinaryRemovalHeader};
use crate::hr::model::norms;

pub const DISCIPLINARY_REGISTER: &str = "hr.disciplinary";

/// ст. 147 КЗпП: the values of [`DisciplinaryKind`].
pub const KINDS: &[(&str, &str)] = DisciplinaryKind::OPTIONS;

/// The label for a kind code («» for an unknown code).
pub fn kind_label(kind: &str) -> &'static str {
    // saturate: a kind outside the list has no name
    DisciplinaryKind::parse(kind).map_or("", DisciplinaryKind::label)
}

/// `d` plus `months`: the corresponding date, or the last day of the month (ст. 241-1 КЗпП).
pub fn add_months(d: NaiveDate, months: u32) -> NaiveDate {
    d.checked_add_months(chrono::Months::new(months))
        // saturate: beyond the calendar of `chrono`, far from the dates of the books
        .unwrap_or(NaiveDate::MAX)
}

/// The action's own end date for an action imposed on `date`: a year later (ст. 151, 241-1 КЗпП).
pub fn valid_to(ctx: &dyn module_sdk_ledger::BoundedReads, date: NaiveDate) -> Result<NaiveDate> {
    let months = norms::keys::DISCIPLINARY_VALIDITY_MONTHS.on(ctx, date)?;
    Ok(add_months(date, months))
}

/// A posted action with its state.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionState {
    pub doc: Id,
    pub number: String,
    pub date: NaiveDate,
    pub employee: Id,
    pub kind: String,
    pub violation: String,
    /// A year from the action itself.
    pub own_to: NaiveDate,
    /// Extended by new actions imposed while it was in force (ст. 151 ч. 1).
    pub valid_to: NaiveDate,
    pub removed: Option<Removal>,
}

/// The posted order that removed an action.
#[derive(Debug, Clone, PartialEq)]
pub struct Removal {
    pub doc: Id,
    pub number: String,
    pub date: NaiveDate,
}

impl ActionState {
    /// The kind of the action, or `None` for an unknown code.
    pub fn kind_of(&self) -> Option<DisciplinaryKind> {
        DisciplinaryKind::parse(&self.kind)
    }

    /// In force on `d`: imposed, not removed and not expired.
    pub fn active_on(&self, d: NaiveDate) -> bool {
        self.date <= d && d <= self.valid_to && self.removed.as_ref().is_none_or(|r| r.date > d)
    }
}

pub(crate) fn posted(
    ctx: &dyn PostingReads,
    org: &Id,
    doc_type: &str,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<Document>> {
    if ctx.app().document_meta(doc_type).is_none() {
        return Ok(Vec::new());
    }
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_type.to_string()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    Ok(docs
        .into_iter()
        .filter(|d| exclude.is_none_or(|x| x.id() != d.id))
        .collect())
}

/// Posted actions of an organization (optionally of one employee, without one document), by
/// date, with removals and the extension by later actions.
pub fn actions(
    ctx: &dyn PostingReads,
    org: &Id,
    employee: Option<Ref<module_sdk_ledger::kinds::Employee>>,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<ActionState>> {
    let removals: Vec<Document> = posted(ctx, org, DISCIPLINARY_REMOVAL, exclude)?;
    let mut out = Vec::new();
    let f = DisciplinaryActionHeader::F;
    for d in posted(ctx, org, DISCIPLINARY_ACTION, exclude)? {
        let Some(emp) = d.header.read(f.employee)?.map(|e| e.id()) else {
            continue;
        };
        if employee.is_some_and(|e| e.id() != emp) {
            continue;
        }
        let own_to = valid_to(ctx, d.date)?;
        out.push(ActionState {
            doc: d.id,
            number: d.number.clone(),
            date: d.date,
            employee: emp,
            // The code (empty if blank).
            kind: d.header.read_code(f.kind)?,
            violation: d.header.read_or_default(f.violation)?,
            own_to,
            valid_to: own_to,
            removed: removal_of(&removals, d.id)?,
        });
    }
    out.sort_by(|a, b| a.date.cmp(&b.date).then(a.number.cmp(&b.number)));
    extend_by_later(&mut out);
    Ok(out)
}

/// The first of the removals that names the action.
fn removal_of(removals: &[Document], action: Id) -> Result<Option<Removal>> {
    for r in removals {
        let removed = r.header.read(DisciplinaryRemovalHeader::F.action)?;
        if removed.map(|a| a.id()) == Some(action) {
            return Ok(Some(Removal {
                doc: r.id,
                number: r.number.clone(),
                date: r.date,
            }));
        }
    }
    Ok(None)
}

/// A new action imposed while the previous one is in force keeps the previous one in force until
/// the new one ends (ст. 151 ч. 1 КЗпП; the interpretation is unverified). An extension may reach
/// the next action, so the pass repeats until nothing changes.
fn extend_by_later(actions: &mut [ActionState]) {
    loop {
        let mut changed = false;
        for i in 0..actions.len() {
            for j in 0..actions.len() {
                if extends(&actions[j], &actions[i]) {
                    actions[i].valid_to = actions[j].valid_to;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Whether `later` is imposed on the same employee while `action` is in force, and ends after it.
fn extends(later: &ActionState, action: &ActionState) -> bool {
    later.employee == action.employee
        && later.date > action.date
        && later.date <= action.valid_to
        && action.removed.as_ref().is_none_or(|r| r.date > later.date)
        && later.valid_to > action.valid_to
}

/// Actions of an employee in force on a date.
pub fn active(
    ctx: &dyn PostingReads,
    org: &Id,
    employee: Ref<module_sdk_ledger::kinds::Employee>,
    date: NaiveDate,
    exclude: Option<AnyDocRef>,
) -> Result<Vec<ActionState>> {
    Ok(actions(ctx, org, Some(employee), exclude)?
        .into_iter()
        .filter(|a| a.active_on(date))
        .collect())
}
