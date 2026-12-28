//! The notices of the reports of a Дія Сіті resident: the share of the qualified income (shared with
//! [`crate::payroll::reports::diia_city_qualified`] and the print form) and the months of the
//! annual report that precede the start of the books.

use chrono::NaiveDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;

use crate::domain::text::fmt_amount;
use crate::payroll::queries::diia::annual::{ComplianceReport, MonthState};
use crate::payroll::queries::diia::before_books::{BeforeBooks, IncomeBefore};
use crate::payroll::queries::diia::qualified::{QualifiedShare, ShareVerdict};
use crate::payroll::rules::notices::{PayrollCardNotice, PayrollReportNotice};

fn day(date: NaiveDate) -> String {
    module_sdk_ledger::kernel::format_date_ua(date)
}

/// The notice of the share, for the report and (its text) the print form: the requirement met,
/// not met, or the share not defined (no total income, or the income before the books not known).
pub(crate) fn share_notice(s: &QualifiedShare) -> Notice {
    let (from, to) = (day(s.from), day(s.to));
    let requirement = format!(
        "вимогу п. 4 ч. 1 ст. 5 Закону № 1667-IX (не менше {} %)",
        format::decimal(s.min_share.percent_value(), 0, 4)
    );
    match &s.verdict {
        ShareVerdict::Known { share, met } => {
            let (code, verdict) = if *met {
                (PayrollReportNotice::DiiaShareMet, "виконано")
            } else {
                (PayrollReportNotice::DiiaShareNotMet, "не виконано")
            };
            Notice::new(
                code,
                format!(
                    "Частка кваліфікованого доходу за {from}–{to}: {} % ({} грн з {} грн загального доходу) — {requirement} {verdict}",
                    fmt_amount(Amount::new(share.value())),
                    fmt_amount(s.qualified),
                    fmt_amount(s.total),
                ),
            )
        }
        ShareVerdict::NoIncome => Notice::new(
            PayrollReportNotice::DiiaShareUndefined,
            format!(
                "За {from}–{to} загального доходу (чистий дохід від реалізації, роялті) немає: частку кваліфікованого доходу не визначено"
            ),
        ),
        ShareVerdict::Open(before) => Notice::new(
            PayrollReportNotice::DiiaShareUndefined,
            format!(
                "Частку кваліфікованого доходу за {from}–{to} не визначено: {}. Чи виконано {requirement}, програма сказати не може",
                open_reason(s, before)
            ),
        ),
    }
}

/// Why the share is not determined.
fn open_reason(s: &QualifiedShare, b: &BeforeBooks) -> String {
    let (from, to) = (day(b.from), day(b.to));
    match &b.income {
        IncomeBefore::Entered(_) => {
            let unknown: Amount = s
                .lines
                .iter()
                .filter(|l| l.qualified().is_none())
                .map(|l| l.total())
                .sum();
            format!(
                "{} грн доходу до початку обліку (з {} грн загального) внесено без виду діяльності",
                fmt_amount(unknown),
                fmt_amount(s.total)
            )
        }
        IncomeBefore::PartOf {
            from: first,
            to: last,
        } => format!(
            "дохід за {from}–{to}, до початку обліку, — частина суми за {}–{}, яку внесено без поділу за місяцями",
            day(*first),
            day(*last)
        ),
        IncomeBefore::NotEntered | IncomeBefore::Unknown => {
            format!("доходу за {from}–{to}, до початку обліку, у програмі немає")
        }
    }
}

/// What the accountant does about the income before the start of the books; `None` when it is in the
/// report with the kinds of activity.
pub(crate) fn before_books_notice(s: &QualifiedShare) -> Option<Notice> {
    let ShareVerdict::Open(b) = &s.verdict else {
        return None;
    };
    let start = day(b.start);
    let text = match &b.income {
        IncomeBefore::Entered(_) => format!(
            "Дохід до початку обліку ({start}) внесено без виду діяльності: {}. У документі «Обороти до початку обліку» (розділ «Головне») розділіть рядки рахунків 70 за номенклатурою (графа «Аналітика 1»), а в картці номенклатури заповніть «Дія Сіті: вид діяльності». Суми за видами візьміть з попередньої програми",
            s.undetermined.join(", ")
        ),
        IncomeBefore::NotEntered => format!(
            "Облік у програмі ведеться з {start}. Якщо підприємство працювало до {start}, внесіть його дохід з {} документом «Обороти до початку обліку» (розділ «Головне»): рахунки 70 — за номенклатурою (графа «Аналітика 1»), у картці якої заповнено «Дія Сіті: вид діяльності», роялті на 719 — за статтею доходів",
            day(b.from)
        ),
        IncomeBefore::PartOf { .. } | IncomeBefore::Unknown => format!(
            "Облік у програмі ведеться з {start}. Загальний і кваліфікований дохід за {}–{} порахуйте за даними попередньої програми й додайте до сум звіту",
            day(b.from),
            day(b.to)
        ),
    };
    Some(Notice::new(
        PayrollReportNotice::DiiaIncomeBeforeBooks,
        text,
    ))
}

/// The notice about items without a Дія Сіті kind of activity: their income does not count as
/// qualified (the same question as on the item's card, `payroll.item_diia_activity_missing`).
pub(crate) fn unmarked_notice(s: &QualifiedShare) -> Option<Notice> {
    (!s.unmarked.is_empty()).then(|| {
        Notice::new(
            PayrollCardNotice::ItemDiiaActivityMissing,
            format!(
                "Без ознаки «Дія Сіті: вид діяльності» у номенклатурі: {} — дохід від них вважається не кваліфікованим. Заповніть ознаку в картці номенклатури",
                s.unmarked.join(", ")
            ),
        )
    })
}

/// The months of the report before the start of the books: their pay and headcount are not in the
/// program, and those without a manual record are not checked.
pub(crate) fn months_before_books_notice(r: &ComplianceReport) -> Option<Notice> {
    let start = r.books_from?;
    r.months.iter().find(|m| m.before_books)?;
    let open: Vec<String> = r
        .months
        .iter()
        .filter(|m| m.state == MonthState::BeforeBooks)
        .map(|m| m.period.label_ua())
        .collect();

    let mut text = format!(
        "Облік у програмі ведеться з {}: середньої винагороди й середньооблікової кількості спеціалістів за попередні місяці в ній немає, візьміть їх для звіту з попередньої програми",
        day(start)
    );
    if !open.is_empty() {
        text.push_str(&format!(
            ". За {} вимог п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX (1 200 €, 9 осіб) не перевірено: установіть ознаки цих місяців вручну на екрані «Дія Сіті: відповідність вимогам»",
            open.join(", ")
        ));
    }
    Some(Notice::new(
        PayrollReportNotice::DiiaReportMonthsBeforeBooks,
        text,
    ))
}
