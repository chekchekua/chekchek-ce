//! `regforms.controls`: the controls of the DPS forms in the light review, run on request only
//! because building a form is expensive. Every registered form that is not document-based is built
//! as `regforms.preview` builds it, for every period of the review that the form applies to (the
//! months, the quarters and the year ending in the period), and its problems (`Issue`: a data
//! value, a control of the package, the XSD) become remarks. An error blocks the export (the
//! approval of the filing). A remark is visible with the right to view its form
//! (`regform:<форма>:VIEW`): the right to one form does not open another.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use engine::closing::Severity as DiagnosticSeverity;
use engine::invariants::{Basis, Gate};
use engine::platform::api::target::Target;
use engine::prelude::*;
use engine::review::{
    Adapter, Identity, MarkRule, Remark, RemarkObject, ReviewAdapter, ReviewCtx, ReviewMeta,
    ReviewScope, Source,
};
use serde_json::json;

use crate::document::{Issue, IssueSource, Severity};
use crate::service::{BuildParams, build};

/// The code of the review.
pub const CODE: &str = "regforms.controls";

/// The periods of a review that the forms are built for: every month, quarter and year that ends in
/// `from..=to`.
fn periods(from: NaiveDate, to: NaiveDate) -> Vec<(String, Option<kernel::Period>)> {
    let mut out = Vec::new();
    let mut p = kernel::Period::of(from);
    while p.first_day() <= to {
        if p.last_day() <= to {
            out.push((p.to_string(), Some(p)));
            if p.month().is_multiple_of(3) {
                out.push((format!("{}-Q{}", p.year(), p.month() / 3), None));
            }
            if p.month() == 12 {
                out.push((p.year().to_string(), None));
            }
        }
        p = p.next();
    }
    out
}

/// Turns a form problem into a remark; `month` is the period if it is a month (the screen target
/// names only a month).
pub fn remark_of(
    a: &Adapter,
    issue: &Issue,
    form_title: &str,
    period: &str,
    month: Option<kernel::Period>,
) -> Remark {
    let Issue {
        severity,
        source,
        form,
        field,
        row,
        line,
        message,
        confirm,
        code,
        link,
    } = issue;
    let severity = match severity {
        Severity::Error => DiagnosticSeverity::Error,
        Severity::Warning => DiagnosticSeverity::Warning,
    };
    let source_code = match source {
        IssueSource::Data => "DATA",
        IssueSource::Check => "CHECK",
        IssueSource::Xsd => "XSD",
    };
    // The core derives the remark's `regform:<форма>:VIEW` right from its object (the form); the
    // catalog code of the package remark is in its details.
    let mut r = a
        .problem(
            severity,
            &format!("regforms.{form}"),
            message.clone(),
            Some(Gate::Approve),
        )
        .object(RemarkObject::form(form, form_title.to_string()))
        // The code tells the problems of the whole form apart: they name no field.
        .key(json!({"form": form, "period": period, "field": field, "row": row, "line": line, "code": code}))
        .details(json!({"source": source_code, "row": row, "line": line, "form": form, "confirm": confirm, "code": code, "link": link}))
        .target(Target::Regform {
            form: form.clone(),
            period: month,
            state: None,
            document: None,
        });
    if let Some(f) = field {
        r = r.field(f.clone());
    }
    r
}

/// The review `regforms.controls`.
pub struct RegformControls;

impl ReviewAdapter for RegformControls {
    fn meta(&self) -> ReviewMeta {
        ReviewMeta::new(
            CODE,
            "Контролі форм звітності ДПС",
            "Помилки й попередження форм звітності ДПС за періоди перевірки: дані, контрольні співвідношення, схема XSD",
            Identity::PerPeriod,
            MarkRule::Same,
            // The source is `regforms.preview`, with `regform:<форма>:VIEW` for each form.
            Source::per_object(&crate::access::REGFORM, crate::access::VIEW),
        )
        .on_request()
        .area("Податкова звітність")
        .norm(Basis::new("ПКУ", "ст. 46, 48"))
        .since("0.18.0")
    }

    fn run(&self, ctx: &ReviewCtx<'_>, scope: &ReviewScope, out: &mut Adapter) -> Result<()> {
        let periods = periods(scope.from, scope.to);
        let built = built_forms(&ctx.read(), scope, &periods)?;
        // A return carries the problems of the forms attached to it (the financial statements), and
        // such a form is built for the period on its own too: its problems are its own remarks, not
        // once more those of the return.
        let own: BTreeSet<(&str, &str)> = built.iter().map(|b| (b.form.as_str(), b.raw)).collect();
        for b in &built {
            let mut remarks: Vec<Remark> = b
                .issues
                .iter()
                .filter(|i| i.form == b.form || !own.contains(&(i.form.as_str(), b.raw)))
                .map(|issue| remark_of(out, issue, &b.title, b.raw, b.month))
                .collect();
            // Two problems of one field of the form: no subject to tell them apart.
            engine::review::ordinals(&mut remarks);
            for r in remarks {
                out.push(r);
            }
        }
        Ok(())
    }
}

/// The problems of a form built for a period.
struct BuiltForm<'p> {
    form: String,
    title: String,
    raw: &'p str,
    month: Option<kernel::Period>,
    issues: Vec<Issue>,
}

/// Builds every form that is not of a document for each of `periods` it applies to.
fn built_forms<'p>(
    read: &ReadCtx<'_>,
    scope: &ReviewScope,
    periods: &'p [(String, Option<kernel::Period>)],
) -> Result<Vec<BuiltForm<'p>>> {
    let mut out = Vec::new();
    for f in crate::registry::all(read) {
        if f.package.per_document.is_some() {
            continue;
        }
        for (raw, month) in periods {
            let Ok(period) = crate::usecases::period(raw) else {
                continue;
            };
            if f.package.applies_to(&period).is_err() {
                continue;
            }
            let params = BuildParams {
                org: scope.org,
                form: f.package.code.clone(),
                period,
                state: crate::usecases::state(None),
                doc_id: None,
                params: serde_json::Map::new(),
            };
            match build(read, &params) {
                Ok(b) => out.push(BuiltForm {
                    form: params.form,
                    title: b.title,
                    raw,
                    month: *month,
                    issues: b.assembled.issues,
                }),
                // A form that cannot be built for the organization (its module does not apply to
                // it) stays silent in the review.
                Err(
                    Error::Business(_)
                    | Error::Refused { .. }
                    | Error::Validation { .. }
                    | Error::NotFound { .. },
                ) => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(field: &str, severity: Severity) -> Issue {
        Issue {
            severity,
            source: IssueSource::Xsd,
            form: "J0200126".into(),
            field: Some(field.into()),
            row: Some("3".into()),
            line: Some("9".into()),
            message: "Повідомлення форми".into(),
            confirm: true,
            code: Some("vat.declaration_ledger_mismatch".into()),
            link: None,
        }
    }

    /// `review_sources_complete`: every field of a form problem appears in the remark; the right is
    /// the view of this form only.
    #[test]
    fn every_field_of_a_problem_of_a_form_is_in_the_remark() {
        let month = kernel::Period::new(2026, 9).ok();
        let a = Adapter::stub();
        let r = remark_of(
            &a,
            &issue("HKBOS", Severity::Error),
            "Декларація з ПДВ",
            "2026-09",
            month,
        );
        let v = serde_json::to_value(&r).unwrap().to_string();
        for needle in [
            "J0200126",
            "Декларація з ПДВ",
            "HKBOS",
            "\"row\":\"3\"",
            "\"line\":\"9\"",
            "XSD",
            "Повідомлення форми",
            "ERROR",
            "APPROVE",
            "2026-09",
            "REGFORM",
            "\"confirm\":true",
            "vat.declaration_ledger_mismatch",
        ] {
            assert!(v.contains(needle), "«{needle}» is lost: {v}");
        }
        // The right of the remark is the core's from its object (`Source::per_object`, run.rs).
        let w = remark_of(
            &a,
            &issue("HKBUH", Severity::Warning),
            "Декларація з ПДВ",
            "2026-09",
            month,
        );
        assert_eq!(w.blocks(), None);
        assert_ne!(r.key_value(), w.key_value());
    }

    /// Two warnings of the whole form are two remarks, and each can be marked.
    #[test]
    fn the_problems_of_the_whole_form_differ_by_their_codes() {
        let whole = |code: &str| {
            let mut i = issue("HKBOS", Severity::Warning);
            (i.field, i.row, i.line, i.code) = (None, None, None, Some(code.into()));
            remark_of(&Adapter::stub(), &i, "Фінансова звітність", "2026", None)
        };
        let (begin, column) = (whole("statements.a"), whole("statements.b"));
        assert_ne!(begin.key_value(), column.key_value());
    }

    #[test]
    fn the_periods_of_a_review_are_the_months_the_quarters_and_the_year_they_end() {
        let d = |m, day| NaiveDate::from_ymd_opt(2026, m, day).unwrap();
        let p: Vec<String> = periods(d(10, 1), d(12, 31))
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        assert_eq!(p, ["2026-10", "2026-11", "2026-12", "2026-Q4", "2026"]);
        // A month not ended in the period is not built.
        let p: Vec<String> = periods(d(9, 1), d(9, 15))
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        assert!(p.is_empty());
    }
}
