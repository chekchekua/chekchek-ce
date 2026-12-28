//! `payroll.hire_notice_submitted` (template Т6 `CoverageByDeadline`; designed as the diagnostic
//! `hire_notice_missing`): a worker hired under a labour contract in a month being closed has the
//! notice of hire (J3001005, of a sole proprietor F3001005) in the journal of submissions.
//!
//! Basis: КЗпП ст. 24 ч. 3 — «Працівник не може бути допущений до роботи без укладення трудового
//! договору, оформленого наказом чи розпорядженням власника …, та повідомлення центрального органу
//! виконавчої влади з питань забезпечення формування та реалізації державної політики з
//! адміністрування єдиного внеску … про прийняття працівника на роботу в порядку, встановленому
//! Кабінетом Міністрів України»; постанова КМУ від 17.06.2015 № 413 (ред. № 184 від 21.02.2025):
//! the notice is filed «до початку роботи працівника за укладеним трудовим договором», except for
//! the head of the enterprise and a member of the executive body (their data come from the ЄДР). A
//! civil-law contract needs no notice; a resident of Дія Сіті gives one about a gig contract
//! before the works start (Закон № 1667-IX, ч. 1 ст. 23).
//!
//! The event is a posted «Прийняття на роботу» order whose first working day falls in a month being
//! closed, or a gig contract whose term starts in it. A row of the `pri_regforms_tax_submissions` journal covers it if it is of that form,
//! made for this order or contract and not rejected by the DPS. `Cl·Warn` has no deadline: the notice is due
//! before the work starts, so at the closing it is already late, and the warning tells the user to
//! file it (ст. 265 КЗпП: the fine does not depend on the closing). Out of scope: a notice
//! filed outside the program.

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::invariants::{CoverageByDeadline, Deadline, Event, Uncovered};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::filing;
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::{Area, Basis, CheckCtx, Cost, Finding, Gate, Level, Outcome, RuleMeta};
use serde::{Deserialize, Serialize};

use module_sdk_ledger::typed::TypedRow;

use crate::hr::documents::common::TermsFields;
use crate::hr::documents::hire::HireHeader;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::position::{classifier_code, organization_head};
use crate::hr::queries::employment::doc_types;
use crate::hr::regforms::j3001005::hire_notice_form;
use crate::payroll::{GPH_CONTRACT, GphContractData, GphContractKind};

/// The key of an event: the employee with the order or with the gig contract.
#[derive(Serialize, Deserialize)]
struct NoticeKey {
    employee: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    document: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    contract: Option<Id>,
}

impl NoticeKey {
    /// The notice due by the first day of the work, `start`.
    fn event(self, start: Date, label: String) -> Result<Event> {
        Ok(Event {
            key: serde_json::to_value(&self).map_err(|e| Error::internal(e.to_string()))?,
            date: start,
            document: self.document,
            amount: Exact::new(Decimal::ONE),
            label,
            deadline: Some(start),
        })
    }
}

/// Code of the rule.
pub const HIRE_NOTICE_SUBMITTED: &str = "payroll.hire_notice_submitted";

/// Whether a position is the head of the enterprise or a member of its executive body: class 1210
/// of ДК 003:2010 or the flag on the card (the same test as in form J3001005).
fn is_head(ctx: &ReadCtx<'_>, position: Option<Id>) -> Result<bool> {
    let Some(pos) = position else {
        return Ok(false);
    };
    let Some(item) = ctx.catalog_item_opt(&pos)? else {
        return Ok(false);
    };
    Ok(organization_head(&item.data)? || classifier_code(&item.data)?.trim().starts_with("1210"))
}

/// Posted hiring orders for labour contracts whose first working day falls in a month being closed.
fn hires(ctx: &CheckCtx<'_>, org: &Id, area: &Area) -> Result<Vec<Event>> {
    let months = crate::payroll::closing_months(ctx, org, area)?;
    if months.is_empty() || ctx.read.app().document_meta(doc_types::HIRE).is_none() {
        return Ok(Vec::new());
    }
    let form = hire_notice_form(OrgKind::of(&ctx.read.catalog_item(org)?)?);
    let docs = ctx.read.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_types::HIRE.to_string()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for d in docs {
        let f = HireHeader::F;
        let (Some(emp_id), Some(start)) = (
            d.header.read(f.employee)?.map(|r| r.id()),
            d.header.read(f.start_date)?,
        ) else {
            continue;
        };
        if !months.iter().any(|p| p.contains(start)) {
            continue;
        }
        let emp = Employee::load(&ctx.read, &emp_id)?;
        if emp.employment.is_contractor() {
            continue;
        }
        let position = d
            .header
            .read(TermsFields::F.position)?
            .map(|r| r.id())
            .or(emp.position);
        if is_head(&ctx.read, position)? {
            continue;
        }
        let key = NoticeKey {
            employee: emp_id,
            document: Some(d.id),
            contract: None,
        };
        out.push(key.event(
            start,
            format!(
                "{}: прийняття з {} (наказ № {} від {}): повідомлення про прийняття працівника {form}",
                emp.name,
                module_sdk_ledger::kernel::format_date_ua(start),
                d.number,
                module_sdk_ledger::kernel::format_date_ua(d.date)
            ),
        )?);
    }
    out.extend(gig_contracts(ctx, org, &months, form)?);

    Ok(out)
}

/// The gig contracts whose term starts in a month being closed.
fn gig_contracts(
    ctx: &CheckCtx<'_>,
    org: &Id,
    months: &[Period],
    form: &str,
) -> Result<Vec<Event>> {
    if ctx.read.app().catalog_meta(GPH_CONTRACT).is_none() {
        return Ok(Vec::new());
    }
    let f = GphContractData::F;
    let mut out = Vec::new();
    for c in ctx.read.catalog_items(GPH_CONTRACT, Some(org))? {
        if c.is_group || c.deletion_mark || c.data.read(f.kind)? != Some(GphContractKind::Gig) {
            continue;
        }
        let (Some(employee), Some(start)) = (c.data.read(f.employee)?, c.data.read(f.from)?) else {
            continue;
        };
        if !months.iter().any(|p| p.contains(start)) {
            continue;
        }
        let employee = Employee::load(&ctx.read, &employee.id())?;
        let key = NoticeKey {
            employee: employee.id,
            document: None,
            contract: Some(c.id),
        };
        out.push(key.event(
            start,
            format!(
                "{}: {} — роботи з {}: повідомлення про укладення гіг-контракту {form}",
                employee.name,
                c.name,
                module_sdk_ledger::kernel::format_date_ua(start),
            ),
        )?);
    }
    Ok(out)
}

/// The journal of submissions has a notice of the order or of the contract that the DPS did not reject.
fn notice_filed(ctx: &CheckCtx<'_>, org: &Id, e: &Event, _deadline: Date) -> Result<Decimal> {
    let key = NoticeKey::deserialize(&e.key).map_err(|e| Error::internal(e.to_string()))?;
    let Some(basis) = key.document.or(key.contract) else {
        return Ok(Decimal::ONE);
    };
    // The journal belongs to `regforms`. A build without it has neither the form (its extension
    // point `module_sdk_ledger::xml::RegForms` is not declared, so the area's contribution is
    // dropped) nor the journal, so nothing was filed.
    let form = hire_notice_form(OrgKind::of(&ctx.read.catalog_item(org)?)?);
    if registry::find(&ctx.read, form).is_none() {
        return Ok(Decimal::ZERO);
    }
    let filed = filing::document_submission(&ctx.read, Some(org), Some(form), &basis)?.is_some();
    Ok(if filed { Decimal::ONE } else { Decimal::ZERO })
}

fn message(u: &Uncovered<'_>) -> String {
    format!("{} не вивантажено", u.event.label)
}

/// A warning without a deadline: the template's `until` would turn it into an error of the
/// closing after the first working day.
fn finish(mut f: Finding, _: &Uncovered<'_>) -> Finding {
    f.deadline = None;
    f
}

/// `payroll.hire_notice_submitted`.
pub const HIRE_NOTICE: CoverageByDeadline = CoverageByDeadline::new(
    HIRE_NOTICE_SUBMITTED,
    "Про кожного прийнятого за трудовим договором і кожен гіг-контракт подано повідомлення J3001005 (ФОП — F3001005)",
    "КЗпП ст. 24 ч. 3 (допуск до роботи — після повідомлення ДПС про прийняття), ст. 265 (штраф за допуск без повідомлення); постанова КМУ від 17.06.2015 № 413 у ред. постанови від 21.02.2025 № 184 (повідомлення — до початку роботи; крім керівника і члена виконавчого органу); Закон № 1667-IX, ч. 1 ст. 23 (гіг-контракт — до початку виконання робіт)",
    hires,
    notice_filed,
    Deadline::Own,
)
.message(message)
.cause("Працівник допущений до роботи без повідомлення ДПС або повідомлення подано не з програми")
.fix("Сформуйте повідомлення J3001005 (ФОП — F3001005) на наказ про прийняття чи гіг-контракт: Звітність → форма (або з наказу чи картки гіг-контракту — «XML для ДПС: J3001005»). Якщо повідомлення подано поза програмою, вивантажте його з програми й позначте прийнятим")
.finish(finish)
.meta(|m: RuleMeta| {
    m.norm(Basis::new("КЗпП", "ст. 24 ч. 3, ст. 265 (норму ще звіряємо)"))
        .also(Basis::new(
            "Постанова КМУ від 17.06.2015 № 413",
            "у ред. постанови № 184 від 21.02.2025",
        ))
        .area("payroll")
        .level(Level::L3)
        .gate(Gate::Close)
        .outcome(Outcome::Warn)
        .since("0.9.1")
        .cost(Cost::PerOrgPeriod)
});
