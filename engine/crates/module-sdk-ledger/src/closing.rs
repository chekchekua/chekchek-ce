//! The closing of a month: the steps, the document, the state of the months, the hooks of a module

// surface: A card that differs from what a closing step read
pub use engine::closing::ChangedCard;
// surface: What `ClosingStep::changed_cards` found
pub use engine::closing::ChangedCards;
// surface: The organization's first day of accounting
pub use engine::closing::accounting_start;
// surface: `closing_months` for a rule of a check: the statuses of the months are computed once per
// check (`closed_months_of_check`)
pub use engine::closing::closing_months_in;
// surface: `fingerprint` for each period of `periods`, in the same order; the inputs of all of them
// come from one read of the ledger (`inputs_fingerprints`)
pub use engine::closing::fingerprints;
// surface: Recorded closings of the months `from..=to` (reopened months are omitted)
pub use engine::closing::journal;
// surface: The figures the module contribution `code` to `super::ClosingSnapshots` keeps with the
// closed month `period` of `org`
pub use engine::closing::kept_figures;
// surface: What a month that an update of the program left as it was closed lacks of a step, by the
// step's present calculation
pub use engine::closing::KeptDifference;
// surface: The `KeptDifference` of one closed month
pub use engine::closing::kept_by_month;
// surface: How a closing step computes the sum of its month (`ClosingStep::running_total`)
pub use engine::closing::RunningTotal;
// surface: The months before a month that are still to be closed, in the order the plan closes
// them: what their closings will still write is not in the books of a document of that month
pub use engine::closing::months_to_close_before;
// surface: The months of `org` whose last closing is recorded as done (closed, or changed since and
// due for re-closing)
pub use engine::closing::recorded_closed_months;
// surface: The month's regulated figures still hold: at most the analytics changed (the approved
// statements stay current)
pub use engine::closing::regulated_current;
// surface: The closing states of the months `first..=last`, across any years (the «Закриття»
// signals)
pub use engine::closing::states_of;
// surface: Closing status of every month of a year (`closing.month.list`), without the steps
pub use engine::closing::status;
// surface: Why the month `period` must be closed again before what its step `step` wrote is used
pub use engine::closing::step_outdated;
// surface: The financial statements port used by the step `final_checks`
pub use engine::closing::BalanceSheetTotals;
// surface: The totals of the balance sheet on a date (form № 1 / 1-м of the financial statements)
pub use engine::closing::BalanceTotals;
// surface: A table of a module in the fingerprint of the closing (a contribution to
// `ClosingInputs`)
pub use engine::closing::ClosingInput;
// surface: The extension point for closing fingerprint inputs (`Many`)
pub use engine::closing::ClosingInputs;
// surface: Kind of a closing by the month it belongs to
pub use engine::closing::ClosingKind;
// surface: A module's figures in the snapshot of a closed month (a contribution to
// `ClosingSnapshots`)
pub use engine::closing::ClosingSnapshot;
// surface: The extension point for module figures in the snapshot of a closed month (`Many`)
pub use engine::closing::ClosingSnapshots;
// surface: A human-readable diagnostic (in Ukrainian) with its cause and fix suggestions: the
// shared `Diagnostic` schema of results that carry diagnostics (closing, step previews)
pub use engine::closing::Diagnostic;
// surface: The table of a `Diagnostic`
pub use engine::closing::DiagnosticTable;
// surface: The port for filed financial statements (provided by mod-statements)
pub use engine::closing::FiledStatements;
// surface: Link from a diagnostic or a report cell to an object
pub use engine::closing::Link;
// surface: A recorded closing of a month (`journal`), for the signature of a helper that shows it
pub use engine::closing::JournalEntry;
// surface: The header of «Закриття місяця»
pub use engine::closing::MonthClosingHeader;
// surface: The table parts of «Закриття місяця»
pub use engine::closing::MonthClosingTables;
// surface: A month in `closing.month.list`
pub use engine::closing::MonthState;
// surface: Status of a month
pub use engine::closing::MonthStatus;
// surface: Severity of a diagnostic
pub use engine::closing::Severity;
// surface: A closing step or milestone represented by a type
pub use engine::closing::StepKind;
// surface: A rule «the recorded rows of these closing steps equal a dry run of the closing now»
pub use engine::closing::StepRecompute;
// surface: Why what a closing step wrote cannot be used (`step_outdated`)
pub use engine::closing::StepOutdated;
// surface: Result of a step in a closing
pub use engine::closing::StepResult;
// surface: Status of a step in a closing
pub use engine::closing::StepStatus;
// surface: A year closing check (a contribution to `YearCloseChecks`)
pub use engine::closing::YearCloseCheck;
// surface: The extension point for year closing checks (`Many`)
pub use engine::closing::YearCloseChecks;
// surface: Code of `ClosedMonthIsCurrent`
pub use engine::closing::CLOSED_MONTH_IS_CURRENT;
// surface: The «Регламентована звітність» tab shared by the profit tax return of `closing` and the
// financial statements of `statements` filed with it (п. 46.2 ПКУ), through `forms_area` of both
// modules, so both are on one tab
pub use engine::closing::FORMS_AREA;
// surface: The label of `FORMS_AREA`
pub use engine::closing::FORMS_AREA_LABEL;
// surface: Document type code
pub use engine::closing::MONTH_CLOSING;
// surface: The «Звіти» group shared by the closing and the financial statements it produces
// (`report_group` of the modules `closing` and `statements`): both modules use one group
pub use engine::closing::REPORT_GROUP;

/// Re-closes, after a program upgrade, the closed months whose only change is a value of a built-in
/// norm, so that upgrading existing databases goes unnoticed
pub mod after_update {
    // surface: Some closed month of `org` waits for a `step`: a changed built-in norm or version of
    // a closing step, the write-off of class 8 or the closing of 704 of an older release
    pub use engine::closing::after_update::pending;
    // surface: A chain of `org` runs (`step` continues it), or a partial one left its last months
    pub use engine::closing::after_update::running;
}

/// Which closing steps apply to an organization in a month and which are run
pub mod applicability {
    // surface: Marks the steps of a month of `org` that do not apply to it and did nothing
    // (`StepResult::not_applicable`, the reason); the others lose any flag they had
    pub use engine::closing::applicability::mark;
    // surface: Whether the module `module` works for `org` in `period`, the module-level form of
    // the rule of `decide`
    pub use engine::closing::applicability::module_runs;
    // surface: «Не застосовуються до організації: 18 кроків (потрібно: ФОП і єдиний податок, виробництво)»
    // for the steps `mark` marked; `None` when there are none
    pub use engine::closing::applicability::summary;
    // surface: The reason shown for a ФОП on a step of legal entity accounting (Закон № 996-XIV ст.
    // 2 ч. 1; `ClosingStep::legal_entity_only`)
    pub use engine::closing::applicability::LEGAL_ENTITY;
}

/// System document «Закриття місяця» (`month_closing`)
pub mod document {
    // surface: The header of «Закриття місяця»
    pub use engine::closing::document::MonthClosingHeader;
    // surface: Document type code
    pub use engine::closing::document::MONTH_CLOSING;
}

/// General-ledger helpers of the closing steps (Наказ 291 accounts of the result, closing entries,
/// balances by subconto), shared with the steps and the statements of mod-closing
pub mod gl {
    // surface: Balance at the end of a period (after every document and closing movement of its
    // last day)
    pub use engine::closing::gl::end_of;
    // surface: Net balances (debit − credit) of an account subtree by leaf account and side, where
    // the side is the slots, the cost object and the set (`account_balance_by_side`)
    pub use engine::closing::gl::net_by_side;
    // surface: Turnovers of an account subtree for `from..=to` against corresponding accounts, as
    // net credit − debit, ignoring entries whose corresponding account starts with one of `skip`
    pub use engine::closing::gl::net_credit_turnover_excluding;
    // surface: Net balance (debit − credit) of an account subtree; zero when the account is not in
    // the chart
    pub use engine::closing::gl::net_or_zero;
    // surface: Subconto values as strings for `GlEntry::dr_subs` / `GlEntry::cr_subs`
    pub use engine::closing::gl::subs;

    /// The accounts of the closing by the role they play in it
    pub mod acc {
        // surface: Deferred tax assets (П(С)БО 17)
        pub use engine::closing::gl::acc::DEFERRED_TAX_ASSET;
        // surface: Deferred tax liabilities (П(С)БО 17)
        pub use engine::closing::gl::acc::DEFERRED_TAX_LIABILITY;
        // surface: Auxiliary account of opening balances
        pub use engine::closing::gl::acc::OPENING;
        // surface: Overhead (загальновиробничі витрати)
        pub use engine::closing::gl::acc::OVERHEAD;
        // surface: Production (direct costs)
        pub use engine::closing::gl::acc::PRODUCTION;
        // surface: Profit tax expense (synthetic and leaf)
        pub use engine::closing::gl::acc::PROFIT_TAX_EXPENSE;
        // surface: Financial result (synthetic)
        pub use engine::closing::gl::acc::RESULT;
        // surface: Retained earnings (synthetic), profit, loss
        pub use engine::closing::gl::acc::RETAINED;
        // surface: account 442, the uncovered losses
        pub use engine::closing::gl::acc::RETAINED_LOSS;
        // surface: account 441, the retained profit
        pub use engine::closing::gl::acc::RETAINED_PROFIT;
        // surface: Tax settlements
        pub use engine::closing::gl::acc::TAXES;
        // surface: Cost of sales that receives unallocated overhead (П(С)БО 16, п. 16)
        pub use engine::closing::gl::acc::UNALLOCATED_OVERHEAD;
    }
}

/// Т10 `Recompute` for the closing steps
pub mod recompute {
    // surface: The template's Rust test, which is the violation case of every `StepRecompute` rule
    // (the public API cannot make a step read outside the fingerprint)
    pub use engine::closing::recompute::VIOLATION_TEST;
}

/// The core closing in the client's «Закриття» section
pub mod sections {
    // surface: The code of the processor «Закриття місяця і року»
    pub use engine::closing::sections::MONTH_PROCESSOR;
}

/// The general closing steps of the core: every organization closes its months with them, whatever
/// modules the application has
pub mod steps {
    // surface: Equity movement of the net result of the period (row 4100 of form № 4)
    pub use engine::closing::steps::NET_PROFIT_MOVEMENT;

    /// The steps of the closing of the core a step of a module stands next to
    pub mod code {
        // surface: the step that closes income and expenses to 79
        pub use engine::closing::steps::code::CLOSE_INCOME_EXPENSE;
        // surface: the step of the checks of the month
        pub use engine::closing::steps::code::PERIOD_CHECKS;
    }
}

/// The JSON-RPC methods of the closing orchestrator (`closing.*`)
pub mod usecases {
    // surface: The year accepted by the closing methods: 2000–2100
    pub use engine::closing::usecases::check_year;
    // surface: `{org, year}` of the year methods
    pub use engine::closing::usecases::OrgYearInput;
}
