//! «Перевірка обліку»: one format of a remark for everything the program checks, the class of
//! «огляд» rules that never block, the thresholds with effective dates and the deadlines of the
//! «Потребує уваги» panel

// surface: A deadline
pub use engine::review::Deadline;
// surface: What to do by the date
pub use engine::review::DeadlineAction;
// surface: What a source of deadlines declares
pub use engine::review::DeadlineMeta;
// surface: A group of one source's deadlines as a signal, registered by the owner of the source
// with `m.deadline_signal(g)`
pub use engine::review::DeadlineSignal;
// surface: A module's source of deadlines: every unmet obligation whose `due` is within
// `from..=to`, and every overdue one whose `ends` (if any) has not passed, regardless of `from`
pub use engine::review::DeadlineSource;
// surface: Whether a remark stays the same one across periods (a debt) or there is one per period
// (the payroll of a month)
pub use engine::review::Identity;
// surface: What happens to a «це нормально» mark when the data changes
pub use engine::review::MarkRule;
// surface: A remark
pub use engine::review::Remark;
// surface: What a remark is about, with its name for the accountant
pub use engine::review::RemarkObject;
// surface: A review of «Перевірка обліку»
pub use engine::review::Review;
// surface: The context of one review call, shared by every check of it; nothing is kept between
// calls
pub use engine::review::ReviewCtx;
// surface: The declaration of a review
pub use engine::review::ReviewMeta;
// surface: What a review looks at: an organization and a period (both ends inclusive), on the
// business date `today`
pub use engine::review::ReviewScope;
// surface: The declaration of a signal
pub use engine::review::SignalMeta;
// surface: What a counter looks at: an organization, a section, the working period (both ends
// inclusive) and the business date
pub use engine::review::SignalScope;
// surface: A counter of a module: registered with `m.signals(s)`
pub use engine::review::SignalSource;
// surface: What one signal counts for one organization
pub use engine::review::SignalValue;
// surface: The right of a check's source: what the method or screen that the check adapts requires
pub use engine::review::Source;
// surface: A typed key of a threshold: a constant of the owner crate
pub use engine::review::Threshold;
// surface: The declaration of a threshold: its code (`<space>.<name>`, D03), its label and its unit
pub use engine::review::ThresholdDef;

/// Where a signal or a remark leads: the screens of the program a module may send the accountant
/// to. A module calls the verb of the screen and hands the result on ([`target::Screen`]); the enum
/// behind them belongs to the platform, so a new field of a screen changes no module.
pub mod target {
    use engine::platform::api::target::{Settings, Target};
    use kernel::{Id, Period};
    use serde_json::Value;

    // surface: what the verbs below give, for the signature of a helper: a module makes one only by
    // a verb and does not look inside
    pub type Screen = Target;

    // surface: a report with its params (none: as the screen opens it), not formed yet
    pub fn report(code: &str, params: Vec<(String, Value)>) -> Target {
        of_report(code, params, false)
    }

    // surface: a report with its params, formed at once
    pub fn formed_report(code: &str, params: Vec<(String, Value)>) -> Target {
        of_report(code, params, true)
    }

    fn of_report(code: &str, params: Vec<(String, Value)>, run: bool) -> Target {
        Target::Report {
            code: code.to_string(),
            params: (!params.is_empty()).then(|| params.into_iter().collect()),
            run,
        }
    }

    // surface: the screen of a processor of a section
    pub fn processor(code: &str) -> Target {
        processor_on(code, None)
    }

    // surface: the screen of a processor on a month (only a processor declared with one)
    pub fn processor_on(code: &str, period: Option<Period>) -> Target {
        Target::Processor {
            code: code.to_string(),
            period,
        }
    }

    // surface: the closing of a month
    pub fn closing(period: Option<Period>) -> Target {
        Target::Closing { period, year: None }
    }

    // surface: the journal of a document type (without one, the journal of every operation)
    pub fn journal(doc_type: Option<&str>) -> Target {
        Target::journal(doc_type.map(str::to_string))
    }

    // surface: a stored document
    pub fn document(id: Id) -> Target {
        Target::Document { id }
    }

    // surface: the form of a new document of a type
    pub fn new_document(doc_type: &str) -> Target {
        Target::NewDocument {
            doc_type: doc_type.to_string(),
            based_on: None,
        }
    }

    // surface: a form of the regulated reporting for a month
    pub fn form(form: &str, period: Option<Period>) -> Target {
        Target::Regform {
            form: form.to_string(),
            period,
            state: None,
            document: None,
        }
    }

    // surface: the exchange rates, on a currency
    pub fn rates(currency: Option<String>) -> Target {
        Target::Settings(Settings::Rates { currency })
    }
}
