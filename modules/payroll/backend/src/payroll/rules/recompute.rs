//! The payroll and its closing steps give the same result when recomputed on current data (template
//! Т10):
//!
//! * `payroll.taxes_up_to_date` (`DocRecompute`, `Cl·Bus`): a dry-run repost of a posted monthly
//!   payroll gives the same rows: its taxes are those of the current accruals, the earlier
//!   documents and the parameters (НП(С)БО 1 розд. III п. 3: the reporting is reliable; Закон
//!   № 996-XIV ст. 9 ч. 3 абз. 2). Posting rejects stale taxes (the commit half of the rule); after
//!   a later change the closing stops on the rule (in the step «Перевірка зарплати»).
//! * `payroll.diia_city_conditions_monthly` (`StepRecompute` of `payroll.diia_city_check`,
//!   `Cl·Warn`): the surcharges for a month in which a Дія Сіті resident does not meet the
//!   requirements (PDFO up to 18 %, ESV up to 22 %: ПКУ пп. 170.14¹.5; Закон № 2464-VI ч. 14¹
//!   ст. 8) are the same when recomputed on the closed month's data. Reposting a document of the
//!   month marks the month «потребує перезакриття», so a stale surcharge is never current: the
//!   fingerprint guards that, and the rule checks that the step itself reads only its inputs.
//! * `payroll.vacation_reserve_inventory` (`StepRecompute` of `payroll.vacation_reserve`,
//!   `Cl·Warn`): the vacation reserve of a closed month (the inventory of 31 December: unused days
//!   × the daily average × (1 + ESV), НП(С)БО 11 п. 15, 17) is the same when recomputed on the same
//!   data; the sign of 471 on 31.12 is `engine.vacation_reserve_not_debit`.

use module_sdk_ledger::closing::StepRecompute;
use module_sdk_ledger::invariants::{Area, CheckCtx, DocRecompute, Unstable, Window};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::{
    Basis, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome, RuleMeta,
};

use crate::payroll::calc::ACCRUAL_DOC;
use crate::payroll::queries::wage_places::{Moved, accounts_text, moved_wages, same_accounts};
use crate::payroll::rules::SINCE;

/// Code of `payroll.taxes_up_to_date`.
pub const TAXES_UP_TO_DATE_CODE: &str = "payroll.taxes_up_to_date";

fn taxes_message(u: &Unstable<'_>) -> String {
    match u.failure {
        Some(e) => format!("Податки в документі «{}» застаріли: {e}", u.title),
        None => format!(
            "Податки в документі «{}» застаріли: перепроведення на поточних даних дає інші рухи ({})",
            u.title,
            u.sources.join(", ")
        ),
    }
}

fn taxes_finish(f: Finding, u: &Unstable<'_>) -> Finding {
    f.link(Link::Document { id: u.document })
}

/// `payroll.taxes_up_to_date`. A repost that succeeds and gives other entries has the same taxes
/// (the posting refuses the stale ones), so when the wages of an employee moved to another account,
/// division, item or value of R, the finding says that and not «податки».
pub struct TaxesUpToDate;

impl Invariant for TaxesUpToDate {
    fn code(&self) -> &str {
        RECOMPUTE.code()
    }

    fn label(&self) -> &str {
        RECOMPUTE.label()
    }

    fn norm(&self) -> &str {
        RECOMPUTE.norm()
    }

    fn kind(&self) -> InvariantKind {
        RECOMPUTE.kind()
    }

    fn meta(&self) -> RuleMeta {
        Invariant::meta(&RECOMPUTE)
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let mut found = Vec::new();
        RECOMPUTE.check_state(ctx, org, area, &mut found)?;
        for f in found {
            let moved = match (f.document, f.at) {
                (Some(doc), Some(at)) if f.details["failure"].is_null() => {
                    moved_wages(&ctx.read, Ref::new(*org), &doc, Period::of(at))?
                }
                _ => Vec::new(),
            };
            out.push(match (moved.first(), f.document) {
                (Some(first), Some(doc)) => {
                    let title = ctx.read.document_title(&doc)?;
                    // saturate: a posted document has a title; without it the text names its kind
                    let title = title.unwrap_or_else(|| "Нарахування зарплати".to_string());
                    let link = Link::Catalog {
                        catalog_type: "employee".into(),
                        id: first.employee,
                    };
                    Finding {
                        message: moved_message(&title, &moved),
                        cause: Some(MOVED_CAUSE.into()),
                        fix: Some(MOVED_FIX.into()),
                        ..f
                    }
                    .link(link)
                }
                _ => f,
            });
        }
        Ok(())
    }
}

const MOVED_CAUSE: &str = "Після проведення документа в картці працівника чи в кадровому переведенні змінено рахунок, підрозділ, статтю або аналітику витрат. Суми й податки документа правильні";

/// It gives no advice to post the document again: that would move the expenses of the month.
const MOVED_FIX: &str = "Поверніть попереднє значення. Якщо воно змінилося з певної дати, після цього проведіть «Кадрове переведення» з цієї дати. Повторне проведення документа перенесло б витрати всього місяця на нове місце";

/// The text of a payroll whose wages moved: the employees with the posted account and the account
/// in force.
fn moved_message(title: &str, moved: &[Moved]) -> String {
    const SHOWN: usize = 3;
    let mut people: Vec<String> = moved
        .iter()
        .take(SHOWN)
        .map(|m| {
            if same_accounts(&m.posted, &m.in_force) {
                format!("{} — інший підрозділ, стаття чи аналітика", m.name)
            } else {
                format!(
                    "{} — проведено на {}, тепер {}",
                    m.name,
                    accounts_text(&m.posted),
                    accounts_text(&m.in_force)
                )
            }
        })
        .collect();
    if moved.len() > SHOWN {
        people.push(format!("і ще {}", moved.len() - SHOWN));
    }
    format!(
        "Рахунок витрат у документі «{title}» не відповідає картці чи кадровому переведенню: {}",
        people.join("; ")
    )
}

/// The dry-run repost of the rule.
const RECOMPUTE: DocRecompute = DocRecompute::of(
    TAXES_UP_TO_DATE_CODE,
    "Податки проведеного нарахування зарплати відповідають поточним даним",
    "НП(С)БО 1 розд. III п. 3 (достовірність звітності); Закон № 996-XIV ст. 9 ч. 3 абз. 2 (дані аналітичного обліку тотожні синтетичним); ПКУ п. 168.1, Закон № 2464-VI ст. 8 (податки нараховуються з нарахованого доходу)",
    &[ACCRUAL_DOC],
)
.sources(&["primary"])
.window(Window::LastMonth)
.message(taxes_message)
.cause("Після проведення документа змінилися попередні нарахування або норми законодавства")
.fix("Відкрийте документ, перерахуйте його і проведіть повторно")
.finish(taxes_finish)
.meta(|m: RuleMeta| {
    m.norm(Basis::verified("НП(С)БО 1", "розд. III п. 3", 2025, 12, 23))
        .also(Basis::verified("Закон № 996-XIV", "ст. 9 ч. 3 абз. 2", 2026, 4, 1))
        .area("payroll")
        .level(Level::L3)
        // The former error of the step `payroll_taxes_outdated`: the closing stops on it (the
        // posting refuses stale taxes itself).
        .gate(Gate::Close)
        .outcome(Outcome::Business)
        .since(SINCE)
        .cost(Cost::PerRecorder)
        .legal_paths(&[ACCRUAL_DOC])
});

/// `payroll.diia_city_conditions_monthly`.
pub const DIIA_CITY_CONDITIONS_MONTHLY: StepRecompute = StepRecompute {
    code: "payroll.diia_city_conditions_monthly",
    label: "Донарахування ПДФО і ЄСВ місяця, у якому резидент Дія Сіті не виконав вимог, відтворюються повторним розрахунком кроку «Перевірка вимог Дія Сіті»",
    norm: "ПКУ пп. 170.14¹.5 (невиконання вимог — ПДФО за ставкою п. 167.1); Закон № 2464-VI ст. 8 ч. 14¹ (ЄСВ на загальних підставах); Закон № 1667-IX ст. 5 ч. 1 п. 2, 3 (вимоги: 1 200 €, 9 спеціалістів)",
    steps: &[crate::payroll::queries::diia::compliance::DIIA_CITY_CHECK],
    meta: |m: RuleMeta| {
        m.norm(Basis::verified("ПКУ", "пп. 170.14¹.5", 2026, 11, 1))
            .also(Basis::verified(
                "Закон № 2464-VI",
                "ст. 8 ч. 14¹",
                2026,
                11,
                1,
            ))
            .also(Basis::new("Закон № 1667-IX", "ст. 5 ч. 1 п. 2, 3"))
            .area("payroll")
            .level(Level::L3)
            // A repost makes the month «потребує перезакриття»; the rule warns when the step does
            // not reproduce on the inputs of the closed month.
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since(SINCE)
            .cost(Cost::PerOrgPeriod)
            .legal_paths(&[module_sdk_ledger::closing::MONTH_CLOSING])
            .violation_test(module_sdk_ledger::closing::recompute::VIOLATION_TEST)
    },
};

/// `payroll.vacation_reserve_inventory`.
pub const VACATION_RESERVE_INVENTORY: StepRecompute = StepRecompute {
    code: "payroll.vacation_reserve_inventory",
    label: "Забезпечення відпусток закритого місяця (інвентаризація на 31 грудня) відтворюється повторним розрахунком кроку «Забезпечення виплат відпусток»",
    norm: "НП(С)БО 11 п. 15 (сума забезпечення — за оцінкою на дату балансу), п. 17 (залишок переглядається на кожну дату балансу); Інструкція № 291 субрах. 471",
    steps: &[crate::payroll::closing::payroll_vacation_reserve::STEP_CODE],
    meta: |m: RuleMeta| {
        m.norm(Basis::verified("НП(С)БО 11", "п. 15, 17", 2025, 12, 23))
            .also(Basis::verified(
                "Інструкція № 291",
                "субрах. 471",
                2025,
                12,
                23,
            ))
            .area("payroll")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since(SINCE)
            .cost(Cost::PerOrgPeriod)
            .legal_paths(&[module_sdk_ledger::closing::MONTH_CLOSING])
            .violation_test(module_sdk_ledger::closing::recompute::VIOLATION_TEST)
    },
};
