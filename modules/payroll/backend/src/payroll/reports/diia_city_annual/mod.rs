//! Report `payroll.diia_city_annual` «Дія Сіті: звіт про відповідність вимогам (дані для
//! Мінцифри)». For every month of the reporting period of ст. 13 Закону № 1667-IX it shows the
//! specialists' average monthly pay by payments and by accruals (hryvnias and euro at the НБУ rate
//! on the 1st), the 1 200 € threshold, the average number of specialists and the marks of the
//! requirements; the notices give the period's share of qualified income and the deadline
//! ([`crate::payroll::queries::diia::annual`]). The print form is [`print`].

pub mod notices;
pub mod print;

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{Params, params_object};
use module_sdk_ledger::typed::{ReportRow, ReportRowValues};

use crate::payroll::queries::diia::annual::{
    ComplianceReport, REPORT_KINDS, ReportKind, ReportMonth, compliance_report,
};
use crate::payroll::reports::diia_city_annual::notices::{
    before_books_notice, months_before_books_notice, share_notice, unmarked_notice,
};
use crate::payroll::rules::notices::{PayrollFormNotice, PayrollReportNotice};
use module_sdk_ledger::notice::Notice;

/// Code of the report.
pub const ANNUAL_REPORT: &str = "payroll.diia_city_annual";

/// Registers the report and its print form.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.report(AnnualReport);
    m.menu(Menu::place(
        ItemRef::report(ANNUAL_REPORT),
        // Shown only to a Дія Сіті resident, as on the forms tab.
        Placement::new("payroll", "reports", 96).visible(Visibility::flag(
            module_sdk_ledger::ProfileFlag::DiiaCityResident,
        )),
    ));
    m.menu(Menu::place(
        ItemRef::report(ANNUAL_REPORT),
        Placement::new("reporting", "regulatory", 25)
            .label("Дія Сіті: звіт про відповідність (Мінцифри)")
            .visible(Visibility::flag(
                module_sdk_ledger::ProfileFlag::DiiaCityResident,
            )),
    ));
    print::register(m);
}

/// The columns of the report (`AnnualRow::columns()`); the row builders write the cells with the
/// keys `C.<column>`.
#[derive(ReportRow, Debug, Clone, Default, PartialEq)]
pub struct AnnualRow {
    #[column(label = "Місяць", kind = "period")]
    pub period: Option<String>,
    /// The currency rate, shown like every rate column (`ColumnKind::Rate`: «44,2000» on screen, in
    /// print and XLSX).
    #[column(label = "Курс € НБУ на 1-ше число")]
    pub eur_rate: Option<module_sdk_ledger::kernel::Rate>,
    #[column(label = "1 200 € у гривнях")]
    pub threshold: Option<Amount>,
    #[column(label = "Виплачено винагороди, грн")]
    pub pay_total: Option<Amount>,
    #[column(label = "Осіб, яким виплачено")]
    pub paid_specialists: Option<i64>,
    #[column(label = "Середня за виплатами (довідково), грн")]
    pub avg_paid: Option<Amount>,
    #[column(label = "Середня за виплатами (довідково), €", kind = "decimal")]
    pub avg_paid_eur: Option<String>,
    #[column(label = "Нараховано винагороди, грн")]
    pub accrued_total: Option<Amount>,
    #[column(label = "Осіб, яким нараховано")]
    pub accrued_specialists: Option<i64>,
    #[column(label = "Середня за нарахуваннями, грн")]
    pub avg_accrued: Option<Amount>,
    #[column(label = "Середня за нарахуваннями, €", kind = "decimal")]
    pub avg_accrued_eur: Option<String>,
    #[column(label = "Вимога 1 200 €")]
    pub avg_pay_ok: Option<String>,
    #[column(label = "Середньооблікова кількість", kind = "decimal")]
    pub specialists: Option<String>,
    #[column(label = "Середньооблікова кількість у цілих одиницях")]
    pub specialists_whole: Option<i64>,
    #[column(label = "Вимога 9 осіб")]
    pub headcount_ok: Option<String>,
    #[column(label = "Вимоги місяця")]
    pub state: Option<String>,
}

/// The identifiers of the columns.
const C: AnnualRowFields = AnnualRow::F;

/// The report «Дія Сіті: звіт про відповідність вимогам (дані для Мінцифри)».
pub struct AnnualReport;

/// Reads the parameters of the report (the organization, the kind, the year) and returns the
/// organization, the year and the report computed for them, or a notice.
pub(crate) fn report_of(
    ctx: &ReadCtx<'_>,
    params: &Value,
) -> Result<(Id, i32, std::result::Result<ComplianceReport, Notice>)> {
    let p = params_object(params)?;
    let org = Params(&p).org()?;
    let year = p.get_i64("year")?;
    let year = match i32::try_from(year) {
        Ok(y) if (2022..=2100).contains(&y) => y,
        Ok(_) | Err(_) => return Err(Error::field("year", "Вкажіть рік (з 2022)")),
    };
    let kind = ReportKind::parse(&p.text_of("kind", "Звіт")?);
    Ok((org, year, compliance_report(ctx, &org, kind, year)?))
}

impl Report for AnnualReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            ANNUAL_REPORT,
            "Дія Сіті: звіт про відповідність вимогам (дані для Мінцифри)",
        )
        .params(vec![
            FieldMeta::reference("org", "Організація", "organization").required(),
            FieldMeta::int("year", "Рік").plain().required(),
            FieldMeta::enumeration("kind", "Звіт", REPORT_KINDS)
                .required()
                .default_value(json!("ANNUAL")),
        ])
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (_, year, r) = report_of(ctx, params)?;
        let r = match r {
            Ok(r) => r,
            Err(why) => {
                let mut result = ReportResult::new(
                    "Дія Сіті: звіт про відповідність вимогам — дані",
                    format!("{year} рік (ст. 13 Закону № 1667-IX)"),
                    columns(),
                );
                result.notice(why);
                return Ok(result);
            }
        };
        let title = match r.kind {
            ReportKind::Annual => "Дія Сіті: річний звіт про відповідність вимогам — дані",
            ReportKind::Initial => "Дія Сіті: початковий звіт про відповідність вимогам — дані",
        };
        let mut result = ReportResult::new(
            title,
            format!(
                "звітний період {}–{} (ст. 13 Закону № 1667-IX); подати до Мінцифри не пізніше {}",
                module_sdk_ledger::kernel::format_date_ua(r.from),
                module_sdk_ledger::kernel::format_date_ua(r.to),
                module_sdk_ledger::kernel::format_date_ua(r.deadline)
            ),
            columns(),
        );
        for m in &r.months {
            result.rows.push(month_row(m));
        }
        result.notice(share_notice(&r.share));
        result.notices(before_books_notice(&r.share));
        result.notices(months_before_books_notice(&r));
        result.notices(unmarked_notice(&r.share));
        // Warns about salary of opening balances paid in a month of the report.
        for m in &r.months {
            if m.c.unsourced_paid.is_positive() {
                let label = m.period.label_ua();
                let mut chars = label.chars();
                let month: String = chars
                    .next()
                    .map(|c| c.to_uppercase().chain(chars).collect())
                    // saturate: a report or a read method shows a missing value as empty (0 /
                    // blank); it writes nothing to the books
                    .unwrap_or_default();
                // Raises the same question as 4ДФ, under the same code, about opening-balance
                // salary paid without an accrual.
                result.notice(Notice::new(PayrollFormNotice::OpeningWagesPaid, format!(
                    "{month}: виплачено {} грн (до видачі) {} спеціалістам за вступними залишками розрахунків з оплати праці й за гіг-контрактами (рахунки 661, 663), без документа нарахування в програмі. Суми до утримання податків програма не знає, тому цих виплат немає в «Виплачено винагороди» і в середній за виплатами за цей місяць (п. 12 ч. 1 ст. 1 Закону № 1667-IX: виплати до утримання податків) — середня за виплатами занижена. Перевірте її за даними попередньої облікової програми й урахуйте ці виплати у звіті до Мінцифри",
                    module_sdk_ledger::kernel::format_amount_ua(m.c.unsourced_paid),
                    m.c.unsourced_persons
                )));
            }
        }
        result.notice(Notice::new(PayrollReportNotice::ReportMethodNote, "Середньомісячна винагорода — двома числами: вимогу 1 200 € оцінюємо за нарахуваннями місяця на кількість осіб, яким їх нараховано (практика Мінцифри й ДПС), а за виплатами, здійсненими в місяці (п. 12 ч. 1 ст. 1 Закону № 1667-IX), — довідково. Середньооблікова кількість — поденно за Інструкцією № 286 (хворі входять) плюс гіг-спеціалісти за днями дії гіг-контракту; з 9 порівнюється у цілих одиницях — штатні й гіг-спеціалісти округлюються окремо за правилом парної цифри"));
        let failed: Vec<String> = r
            .months
            .iter()
            .filter(|m| {
                matches!(
                    m.state,
                    crate::payroll::queries::diia::annual::MonthState::Failed
                        | crate::payroll::queries::diia::annual::MonthState::ManualFailed
                )
            })
            .map(|m| m.period.label_ua())
            .collect();
        if !failed.is_empty() {
            result.notice(Notice::new(
                PayrollReportNotice::DiiaReportMonthsFailed,
                format!(
                    "Вимог п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX не виконано за: {} — запевнення про відповідність усім вимогам (п. 1 ч. 4 ст. 13) за ці місяці дати не можна",
                    failed.join(", ")
                ),
            ));
        }
        result.notice(Notice::new(
            PayrollReportNotice::ReportMethodNote,
            format!(
                "Звіт подається державною мовою разом з незалежним висновком аудитора (ч. 2, 3 ст. 13 Закону № 1667-IX); висновок аудитора програма не формує. Статус резидента — з {}",
                module_sdk_ledger::kernel::format_date_ua(r.status_date)
            ),
        ));
        Ok(result)
    }
}

/// The row of a month.
fn month_row(m: &ReportMonth) -> ReportRow {
    let c = &m.c;
    let mut row = ReportRow::new(0)
        .cell(C.period.name(), m.period)
        .cell(C.headcount_ok.name(), m.headcount_mark())
        .cell(C.avg_pay_ok.name(), m.avg_mark())
        .cell(C.state.name(), m.state.label());

    // The numbers of a month before the books are not zeros but unknown.
    if !m.before_books {
        row = row
            .cell(
                C.specialists.name(),
                c.specialists.hundredths().normalize().to_string(),
            )
            .cell(C.specialists_whole.name(), c.headcount.whole_total())
            .amount(C.pay_total.name(), c.pay_total)
            .amount(C.accrued_total.name(), c.accrued_total);
    }

    if let Some(rate) = c.rate {
        row = row.cell(C.eur_rate.name(), rate.rate());
    }
    if let Some(t) = c.threshold_uah {
        row = row.amount(C.threshold.name(), t);
    }

    if c.paid_specialists > 0 {
        row = row
            .cell(C.paid_specialists.name(), c.paid_specialists)
            .amount(C.avg_paid.name(), c.avg_pay);
    }
    if let Some(e) = c.avg_pay_eur {
        row = row.cell(
            C.avg_paid_eur.name(),
            e.amount().decimal().normalize().to_string(),
        );
    }

    if c.accrued_specialists > 0 {
        row = row
            .cell(C.accrued_specialists.name(), c.accrued_specialists)
            .amount(C.avg_accrued.name(), c.avg_accrued);
    }
    if let Some(e) = c.avg_accrued_eur {
        row = row.cell(
            C.avg_accrued_eur.name(),
            e.amount().decimal().normalize().to_string(),
        );
    }
    row
}

/// The report's columns (also used for a year without the report).
fn columns() -> Vec<Column> {
    AnnualRow::columns()
}
