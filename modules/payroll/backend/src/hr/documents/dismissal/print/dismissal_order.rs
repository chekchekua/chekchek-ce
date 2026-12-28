//! `hr.dismissal_order` — «Наказ (розпорядження) про припинення трудового договору (контракту)»
//! (типова форма № П-4, наказ Держкомстату України від 05.12.2008 № 489), document `hr.dismissal`:
//! the order, with the cause in the wording of the law, and the calculation of the compensation for
//! unused vacation.

use chrono::NaiveDate;
use module_sdk_ledger::kernel::trace::Calc;
use module_sdk_ledger::kernel::{Days, Exact};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::words;
use module_sdk_ledger::print::{data, format};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::documents::dismissal::{DismissalBasis, DismissalHeader};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::print::common::data_value;
use crate::hr::queries::employment::{Timeline, doc_types};
use crate::payroll::traced;
use crate::payroll::{average_block, exact_daily};
use crate::print::common::{
    accountant_signatures, date_quoted, division_name, employee_of, expect_document, form_ref_489,
    head_signature, hryvnias, org_block, person, source, terms_on,
};

pub const DISMISSAL_ORDER: &str = "hr.dismissal_order";

const DISMISSAL_TYP: &str = include_str!("../../../../../templates/dismissal_order.typ");

/// «Звільнення» — типова форма № П-4 з розрахунком компенсації невикористаної відпустки.
pub struct DismissalOrder;

/// The data for the template of the dismissal order (П-4).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct DismissalOrderData {
    frame: Value,
    form_ref: Value,
    org: Value,
    number: String,
    date: String,
    employee: Value,
    division: String,
    dismissal_date: String,
    reason: String,
    compensation: String,
    severance: String,
    basis: String,
    head: Value,
    calc: Value,
}

/// The calculation of the order: its sections and totals.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct CalcTotals {
    compensation: Value,
    severance: Value,
    totals: Value,
    signatures: Value,
}

impl PrintForm for DismissalOrder {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            DISMISSAL_ORDER,
            "Наказ про припинення трудового договору (П-4)",
        )
        .document(doc_types::DISMISSAL)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, "Наказ про припинення трудового договору")?;
        let title = "Наказ про припинення трудового договору";
        let org = ctx.organization(&doc.org, doc.date)?;
        let emp = employee_of(ctx, doc)?;
        let tl = Timeline::load(ctx, &doc.org, &emp)?;

        // A draft prints too: the fields are read one by one, only the date is required.
        let f = DismissalHeader::F;
        let date = doc.header.read_req(f.dismissal_date)?;
        let terms = terms_on(&tl, &emp, date);
        let pay = FinalPay::of(doc)?;

        let compensation = pay.compensation_section(ctx, doc, &emp, &tl, date)?;
        let severance = pay.severance_section(ctx, doc, &emp, date)?;
        let calc = if compensation.is_null() && severance.is_null() {
            Value::Null
        } else {
            data_value(&CalcTotals {
                compensation,
                severance,
                totals: document_totals(doc)?,
                signatures: accountant_signatures(&org),
            })
        };
        let (cause, basis) = dismissal_cause(
            doc.header.read(f.basis_code)?,
            &doc.header.read_or_default(f.reason)?,
            &doc.header.read_or_default(f.basis_doc)?,
        );
        let data = data_value(&DismissalOrderData {
            frame: data::document_frame(ctx, doc, title),
            form_ref: form_ref_489("П-4"),
            org: org_block(&org),
            number: doc.number.clone(),
            date: format::date(doc.date),
            employee: person(ctx, &emp, &terms)?,
            division: division_name(ctx, &emp, &terms)?,
            dismissal_date: date_quoted(date),
            reason: cause,
            compensation: pay.compensation_text(),
            severance: pay.severance_text(),
            basis,
            head: head_signature(&org),
            calc,
        });
        Ok(source(
            DISMISSAL_TYP,
            data,
            data::document_file_name(title, doc),
        ))
    }
}

/// The amounts of the order: the compensation of unused vacation (ст. 83 КЗпП, ст. 24 Закону «Про
/// відпустки») and the severance pay (ст. 44 КЗпП) are separate sections of its calculation.
struct FinalPay {
    /// The days of unused vacation.
    days: i64,
    compensation: Amount,
    severance: Amount,
    /// The severance in average monthly earnings.
    months: Exact,
    /// The severance in minimum wages (п. 3 ст. 36 КЗпП).
    min_wages: Option<i64>,
}

impl FinalPay {
    fn of(doc: &Document) -> Result<Self> {
        let (f, h) = (DismissalHeader::F, &doc.header);
        Ok(FinalPay {
            days: h
                .read(f.unused_vacation_days)?
                // saturate: an order without days of unused vacation prints a zero
                .map_or(0, Days::get),
            compensation: h.read_or_default(f.compensation)?,
            severance: h.read_or_default(f.severance)?,
            months: Exact::new(h.read_or_default(f.severance_months)?.decimal().normalize()),
            min_wages: h.read(f.severance_min_wages)?,
        })
    }

    fn compensation_section(
        &self,
        ctx: &PrintCtx<'_>,
        doc: &Document,
        emp: &Employee,
        tl: &Timeline,
        date: NaiveDate,
    ) -> Result<Value> {
        let days = self.days;
        if days <= 0 {
            return Ok(Value::Null);
        }
        let pay = traced::field(ctx, doc, DismissalHeader::F.compensation.name())?;
        let mut block = average_block(ctx, doc, emp, tl, date, &[pay])?;
        // The unrounded daily average is used, so that the product gives the compensation
        // («728,767123… × 5», not «728,77 × 5» = 3 643,85).
        let daily = exact_daily(ctx, doc, emp, date)?;
        block["result"] = json!([[
            format!(
                "Компенсація за {days} {} невикористаної відпустки: {} × {days}",
                calendar_days(days.unsigned_abs()),
                module_sdk_ledger::format::amount_exact(daily)
            ),
            hryvnias(self.compensation)
        ]]);
        Ok(block)
    }

    fn severance_section(
        &self,
        ctx: &PrintCtx<'_>,
        doc: &Document,
        emp: &Employee,
        date: NaiveDate,
    ) -> Result<Value> {
        if !self.severance.is_positive() {
            return Ok(Value::Null);
        }
        let min_wage = doc.header.read(DismissalHeader::F.min_wage)?;
        match (self.min_wages, min_wage) {
            (Some(count), Some(min_wage)) => Ok(self.in_min_wages(count, min_wage, date)),
            _ => self.in_average_months(ctx, doc, emp, date),
        }
    }

    /// п. 3 ст. 36 КЗпП: the severance in minimum wages of the dismissal date.
    fn in_min_wages(&self, count: i64, min_wage: Amount, date: NaiveDate) -> Value {
        data_value(&CalcSection {
            text: String::new(),
            base_period: String::new(),
            months: Value::Null,
            lines: json!([
                [
                    format!(
                        "Мінімальна заробітна плата на день звільнення, {}",
                        format::date(date)
                    ),
                    hryvnias(min_wage)
                ],
                [
                    format!("Вихідна допомога: {} × {}", format::amount(min_wage), count),
                    hryvnias(self.severance)
                ],
            ]),
            norms: "ст. 44 КЗпП (п. 3 ст. 36 — у розмірі мінімальних заробітних плат)".to_string(),
        })
    }

    /// The severance in average monthly earnings, by the stored traces of the document; a document
    /// without them is explained by the note of its accrual row.
    fn in_average_months(
        &self,
        ctx: &PrintCtx<'_>,
        doc: &Document,
        emp: &Employee,
        date: NaiveDate,
    ) -> Result<Value> {
        let f = DismissalHeader::F;
        let monthly = doc.header.read_or_default(f.avg_monthly)?;

        // The unrounded average monthly earnings are used, so that the product gives the severance;
        // a document that no longer gives them shows its own rounded ones.
        // saturate: without a stored explanation the average prints as the document keeps it
        let exact = exact_monthly(ctx, doc, emp, date)?.unwrap_or(monthly.decimal());
        let result = json!([
            format!(
                "Вихідна допомога: {} × {}",
                module_sdk_ledger::format::amount_exact(exact),
                format::decimal(self.months.decimal(), 0, 2)
            ),
            hryvnias(self.severance)
        ]);
        if let (Some(m), Some(sev)) = (
            traced::field(ctx, doc, f.avg_monthly.name())?,
            traced::field(ctx, doc, f.severance.name())?,
        ) {
            return Ok(severance_block(ctx, doc, &m, &sev, result));
        }

        Ok(data_value(&CalcSection {
            text: severance_explanation(ctx, doc)?,
            base_period: String::new(),
            months: Value::Null,
            lines: json!([
                [
                    "Середній місячний заробіток (Порядок № 100, п. 2: два календарні місяці перед звільненням)",
                    hryvnias(monthly)
                ],
                result,
            ]),
            norms: String::new(),
        }))
    }

    /// «Вихідна допомога ___ грн ___ коп.» of П-4: the amount the document accrued.
    fn severance_text(&self) -> String {
        if !self.severance.is_positive() {
            return String::new();
        }
        let amount = hryvnias(self.severance);
        match self.min_wages {
            Some(count) => format!("{amount} ({count} × мінімальна заробітна плата)"),
            None => format!(
                "{amount} ({} × середній місячний заробіток)",
                format::decimal(self.months.decimal(), 0, 2)
            ),
        }
    }

    fn compensation_text(&self) -> String {
        if self.days <= 0 {
            return "невикористаної щорічної відпустки немає".to_string();
        }
        format!(
            "за {} {} невикористаної щорічної відпустки",
            self.days,
            calendar_days(self.days.unsigned_abs())
        )
    }
}

/// The totals of the whole document: accrued, withheld and to pay.
fn document_totals(doc: &Document) -> Result<Value> {
    let f = DismissalHeader::F;
    let accrued: Amount = doc
        .rows(crate::payroll::T_ACCRUALS)
        .iter()
        .map(|r| r.get_amount("amount"))
        .sum::<Result<Amount>>()?;
    let withheld = |field| doc.header.read_or_default(field).map(hryvnias);
    let mut lines = Vec::new();
    if let Some(month) = doc.header.read(f.month_pay)? {
        lines.push(json!([
            "Зарплата за дні місяця звільнення",
            hryvnias(month)
        ]));
    }
    lines.extend([
        json!(["Разом нараховано", hryvnias(accrued)]),
        json!(["Утримано ПДФО", withheld(f.pdfo)?]),
        json!(["Утримано військовий збір", withheld(f.military_levy)?]),
        json!(["До виплати", withheld(f.to_pay)?]),
    ]);
    Ok(Value::Array(lines))
}

/// The unrounded average monthly earnings for the severance pay, from the stored trace of
/// `severance` of the printed version (its nested `monthly`), else of `avgMonthly`. A version
/// without them is computed again if the result still gives the document's average monthly earnings
/// (`None` otherwise).
fn exact_monthly(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    emp: &Employee,
    date: NaiveDate,
) -> Result<Option<Decimal>> {
    let f = DismissalHeader::F;
    if let Some(sev) = traced::field(ctx, doc, f.severance.name())?
        && sev.child("monthly").is_some()
    {
        return Ok(Some(
            crate::payroll::explain_average::severance_line(&sev).0,
        ));
    }
    if let Some(m) = traced::field(ctx, doc, f.avg_monthly.name())?
        .as_ref()
        .and_then(traced::unrounded)
    {
        return Ok(Some(m));
    }
    let reads: &ReadCtx<'_> = ctx;
    let (avg, monthly) = crate::hr::documents::common::preview_inputs(reads, doc, emp, |i| {
        i.order_100_other(reads, date)
            .map(|(avg, monthly)| (avg.preliminary(), monthly))
    })?;
    let exact = avg.monthly_t(&mut Calc::off()).decimal();
    let stored = doc.header.read(f.avg_monthly)?;
    Ok((stored == Some(monthly) && Amount::new(exact) == monthly).then_some(exact))
}

/// A section of the order's calculation (the compensation for unused vacation, the severance pay).
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct CalcSection {
    text: String,
    base_period: String,
    months: Value,
    lines: Value,
    norms: String,
}

/// The calculation of the severance pay from the stored traces of the printed version: the two
/// months of the average (`avgMonthly` with its nested daily average), the average monthly earnings
/// and the severance (`severance`), with the norms of the rules.
fn severance_block(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    monthly: &module_sdk_ledger::kernel::trace::Trace,
    severance: &module_sdk_ledger::kernel::trace::Trace,
    result: Value,
) -> Value {
    let app = ctx.app();
    let shown = monthly
        .result()
        .decimal()
        .map(|d| format::amount(Amount::new(d)))
        .or_blank();
    let mut norms = vec![monthly, severance];
    let (base, months, mut lines, text) = match monthly.child("average") {
        Some(avg) => {
            norms.push(avg);
            let lines = if let Value::Array(l) = traced::average_lines(app, avg) {
                l
            } else {
                Vec::new()
            };
            (
                traced::base_period(avg),
                // saturate: an average calculated from the salary has no table of months
                traced::months_table(app, avg).unwrap_or(Value::Null),
                lines,
                traced::reasons_note(app, avg),
            )
        }
        None => (String::new(), Value::Null, Vec::new(), String::new()),
    };
    lines.push(json!([
        format!(
            "Середній місячний заробіток (Порядок № 100, п. 2, 8: два календарні місяці перед звільненням): {}",
            traced::formula_only(app, monthly)
        ),
        format!("{shown} грн")
    ]));
    lines.push(result);
    data_value(&CalcSection {
        text,
        base_period: base,
        months,
        lines: json!(lines),
        norms: traced::norms_text(app, &norms, doc.date),
    })
}

fn calendar_days(n: u64) -> &'static str {
    words::plural(
        n,
        ["календарний день", "календарні дні", "календарних днів"],
    )
}

/// How the document computed the average monthly earnings for the severance: the explanation of the
/// average in the note of its accrual row (`Вихідна допомога: …; <average>`), as the document wrote
/// it. The print does not recompute it.
fn severance_explanation(ctx: &PrintCtx<'_>, doc: &Document) -> Result<String> {
    let kinds = crate::payroll::Kinds::load(ctx)?;
    let severance = kinds.by_code(crate::payroll::kind_codes::SEVERANCE)?;
    let f = crate::payroll::InterimAccrualLine::F;
    for r in doc.rows(crate::payroll::T_ACCRUALS) {
        if r.read(f.kind)?.map(|k| k.id()) == Some(severance.id) {
            let note = r.read_or_default(f.note)?;
            return Ok(match note.split_once("; ") {
                Some((_, avg)) => avg.to_string(),
                None => String::new(),
            });
        }
    }
    Ok(String::new())
}

/// «Причина та підстава звільнення» of П-4: for a ground from the list, the wording of the law with
/// the article (the same text as Д5 графа 17); otherwise the free text of the order. For a listed
/// ground the free text names the basis document (заява, службова записка) and goes into «Підстава»
/// together with «Документ-підстава».
fn dismissal_cause(
    code: Option<DismissalBasis>,
    reason: &str,
    basis_doc: &str,
) -> (String, String) {
    let reason = reason.trim();
    let basis_doc = basis_doc.trim();
    let join = |a: &str, b: &str| match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}; {b}"),
    };
    match code.and_then(crate::payroll::termination_text) {
        Some(t) => (capitalize(t), join(reason, basis_doc)),
        None => (reason.to_string(), basis_doc.to_string()),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

#[cfg(test)]
mod dismissal_tests {
    use super::*;

    #[test]
    fn the_cause_is_the_wording_of_the_law_for_a_listed_ground() {
        assert_eq!(
            dismissal_cause(
                Some(DismissalBasis::Art38),
                "Заява працівника від 06.11.2026",
                ""
            ),
            (
                "За власним бажанням, частина перша статті 38 Кодексу законів про працю України"
                    .to_string(),
                "Заява працівника від 06.11.2026".to_string()
            )
        );
        assert_eq!(
            dismissal_cause(None, "За власним бажанням, ст. 38 КЗпП України", "Заява"),
            (
                "За власним бажанням, ст. 38 КЗпП України".to_string(),
                "Заява".to_string()
            )
        );
        assert_eq!(
            dismissal_cause(
                Some(DismissalBasis::Art36P1),
                "Угода від 01.11.2026",
                "Службова записка"
            )
            .1,
            "Угода від 01.11.2026; Службова записка"
        );
    }
}
