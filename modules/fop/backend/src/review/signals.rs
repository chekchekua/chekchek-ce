//! The «Потребує уваги» signals of a single tax payer in «Звітність»: what the ФОП panel already
//! counts, shown on the page of the area where the declaration is made. The module applies to a ФОП
//! and a legal entity on the single tax only (its manifest), so a legal entity on the general
//! system sees neither signal. The names suit a ФОП on the general system too.
//!
//! * **«Власні податки й звіти»**: the group of deadlines from the source
//!   `fop.calendar` (the single tax, the military levy, ЄСВ, ПДФО and the declaration that are
//!   unmet and overdue or due within the horizon; ПКУ ст. 295, 296).
//! * **«Ліміт доходу»**: the state of the group's income limit as of today, with the one condition
//!   and the texts of the review `fop.income_limit_use` ([`limit::verdict`]). Using up the share
//!   set in the setting gives a warning; exceeding the limit gives a warning until the day of the
//!   application (п. 293.8 ПКУ) and an error after it. Last year's excess whose transition is not
//!   registered remains the state of the limit in the new year (its application is due in January).

use module_sdk_ledger::Severity;
use module_sdk_ledger::access::Perm;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::review::{
    DeadlineSignal, ReviewCtx, SignalMeta, SignalScope, SignalSource, SignalValue, target,
};
use module_sdk_ledger::sections::Section;

use crate::model::settings::INCOME_LIMIT_WARNING_PERCENT;
use crate::model::status::Timeline;
use crate::model::visibility::for_single_tax;
use crate::queries::limit;

/// The code of the group «Власні податки й звіти».
pub const TAXES: &str = "fop.taxes_and_reports";
/// The code of the signal «Ліміт доходу».
pub const LIMIT: &str = "fop.income_limit_state";

const LIMIT_REPORT: &str = "fop.limit_monitor";
const LIMIT_SUBJECTS: &[Perm] = &[Perm::report(LIMIT_REPORT)];

/// The group «Власні податки й звіти» of the source `fop.calendar`: a ФОП and a
/// legal entity on the single tax alike.
fn taxes() -> DeadlineSignal {
    DeadlineSignal::new(
        TAXES,
        "Власні податки й звіти",
        "Єдиний податок або ПДФО підприємця, військовий збір, ЄСВ за себе і декларація, строк \
         сплати чи подання яких минув або настане в горизонті панелі, а сплату чи подання ще не \
         відображено; нагадування про сплату — і тоді, коли суму ще не нараховано",
        super::calendar::CODE,
        target::report("fop.tax_calendar", Vec::new()),
    )
    .place(Section::Reporting, 20)
    // Finding out whether a tax is paid reads the entries of the period, so this is not a light
    // signal of every refresh (`read_budget`).
    .heavy()
}

/// «Ліміт доходу» (Зв-4).
struct IncomeLimit;

impl SignalSource for IncomeLimit {
    fn meta(&self) -> SignalMeta {
        SignalMeta::new(
            LIMIT,
            "Ліміт доходу",
            "Скільки ліміту доходу групи єдиного податку використано з 1 січня: попередження — \
             з частки налаштування «Попереджати про наближення до ліміту доходу, % ліміту», \
             перевищення — зі строком заяви про перехід (ПКУ п. 291.4, 293.8). Перевищення \
             минулого року, перехід після якого не оформлено, лишається, доки його не оформлять, \
             але не довше за поточний рік (ПКУ пп. 298.2.3)",
            LIMIT_SUBJECTS,
        )
        .place(Section::Reporting, 30)
        // The general system has no limit of income.
        .visible(for_single_tax())
        .today()
    }

    fn count(&self, ctx: &ReviewCtx<'_>, scope: &SignalScope) -> Result<SignalValue> {
        let read = ctx.read();
        let t = Timeline::load(&read, &scope.org)?;
        let warn_from = INCOME_LIMIT_WARNING_PERCENT.get(&read)?;
        // The same reading as the panel review: the previous year's excess not followed by the
        // transition remains the state of the limit (`limit::current_facts`).
        let c = limit::current_facts(&read, &scope.org, &t, scope.today)?;
        // The tile opens the report for the year of the state shown, already run, so the user sees
        // the excess and its month there.
        let screen = target::formed_report(
            LIMIT_REPORT,
            vec![("year".to_string(), json!(c.year(scope.today)))],
        );
        let Some(v) = limit::verdict(&c.facts, warn_from) else {
            return Ok(SignalValue::new(0, "", Severity::Info, screen));
        };
        let severity = match v.deadline() {
            Some(d) if d < scope.today => Severity::Error,
            _ => Severity::Warning,
        };
        let mut out = SignalValue::new(1, c.what(&v), severity, screen).amount(v.magnitude());
        if let Some(d) = v.deadline() {
            out = out.date(d);
            if d < scope.today {
                out = out.overdue(1);
            }
        }
        Ok(out)
    }
}

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.deadline_signal(taxes());
    m.signals(IncomeLimit);
}
