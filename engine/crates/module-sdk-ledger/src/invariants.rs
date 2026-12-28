//! The rules of the books: the framework and the rules of the shared registers

// surface: The rule of a valued register: its balance per location and item with quantity 0 has
// amount 0 at the end of the area
pub use engine::accounting::invariants::ValuedZeroQtyZeroAmount;
// surface: The code of `engine.movement_date_in_operation_period`
pub use engine::accounting::invariants::MOVEMENT_DATE_IN_OPERATION_PERIOD;
// surface: Whether an account is a stock account at cost kept in `stock`
pub use engine::invariants::is_stock_account;
// surface: What the finding's message is about
pub use engine::invariants::Absent;
// surface: One side of a bound
pub use engine::invariants::Aggregate;
// surface: What a full check looks at (`integrity.start {org?, dateFrom?, dateTo?}`)
pub use engine::invariants::Area;
// surface: The base of a document entered «на підставі» (`FromBasis`): which documents qualify and
// how they are read for filling
pub use engine::invariants::Basis;
// surface: Where a consequence names its basis
pub use engine::invariants::BasisRef;
// surface: The side of the balance or the turnover of an account aggregate
pub use engine::invariants::BookSide;
// surface: One comparison of a rule
pub use engine::invariants::Bound;
// surface: What the finding's message is about
pub use engine::invariants::BoundBreach;
// surface: The declaration of a bound rule (a constant: `pub const RULE: Bounded =
// Bounded::state(…)…`)
pub use engine::invariants::Bounded;
// surface: The comparison of a module's cards with their accounts at the end of a day
pub use engine::invariants::CardReconciliation;
// surface: The point for the comparisons of cards with accounts («Звірка регістрів з рахунками»)
pub use engine::invariants::CardReconciliations;
// surface: One key of the comparison: an object (or the balance without a card) and its amount
pub use engine::invariants::CardRow;
// surface: Shared state of one check: the chart (loaded once), display names, memos of the rules
// and the rule set stamps of closed periods
pub use engine::invariants::CheckCtx;
// surface: A consequence: a document type that covers a part of its basis
pub use engine::invariants::Claim;
// surface: How the register and the document are compared
pub use engine::invariants::Compare;
// surface: The declaration of a coverage rule (a constant)
pub use engine::invariants::CoverageByDeadline;
// surface: The declaration of a rule «the consequences do not cover more than the basis» (a
// constant)
pub use engine::invariants::Covers;
// surface: When an event has to be covered
pub use engine::invariants::Deadline;
// surface: One need: what is needed (a parameter code, a rate code, a currency) on which date, with
// the key and figures for the finding
pub use engine::invariants::Demand;
// surface: Where the needs come from
pub use engine::invariants::Demands;
// surface: The declaration of a recompute rule of documents (a constant)
pub use engine::invariants::DocRecompute;
// surface: The declaration of a rule «movements = the document» (a constant)
pub use engine::invariants::DocTotalsMirror;
// surface: An event of `Extension::after`
pub use engine::invariants::Event;
// surface: What the finding's message is about
pub use engine::invariants::Excess;
// surface: The multiplier `k`
pub use engine::invariants::Factor;
// surface: The findings of a filing, split by the outcome of the rule (`FormLine::filing`): the
// texts (with the fix) that reject the filing and the remarks of the package
pub use engine::invariants::Filing;
// surface: The declaration of a form rule (a constant)
pub use engine::invariants::FormLine;
// surface: A form of the owner: its lines (code → value) for an organization and a period
pub use engine::invariants::FormSource;
// surface: How the amount is derived from the base
pub use engine::invariants::Formula;
// surface: Which side of the declaration the judged document is
pub use engine::invariants::Judged;
// surface: What the finding's message is about
pub use engine::invariants::KeyRateBreach;
// surface: Where the rate of a key comes from
pub use engine::invariants::KeyRateOf;
// surface: The declaration of a lifecycle rule (a constant)
pub use engine::invariants::Lifecycle;
// surface: What the finding's message is about
pub use engine::invariants::LineBreach;
// surface: One comparison of a rule: `left` (the form) against `right` (the books or another form)
pub use engine::invariants::LineCheck;
// surface: What a replacement of a party moves between two contracts of one side (`transfer`)
pub use engine::invariants::Moved;
// surface: The declaration of a presence rule (a constant)
pub use engine::invariants::NormPresent;
// surface: What a basis offers
pub use engine::invariants::Offer;
// surface: What a state allows
pub use engine::invariants::Permit;
// surface: Whether a type goes on the sides of the accounts matching a mask
pub use engine::invariants::Presence;
// surface: A rate: its code as the texts show it (`20`, `pdfo`, `USD`) and its value as a fraction
// (`0.20`; for a currency rate, hryvnias per unit)
pub use engine::invariants::Rate;
// surface: What the finding's message is about
pub use engine::invariants::RateBreach;
// surface: A key of the sums: the values of the key dimensions (in the order of the declaration; an
// absent value is empty) and the month of the period dimension
pub use engine::invariants::RateKey;
// surface: Where the rate comes from
pub use engine::invariants::RateOf;
// surface: The declaration of a rate rule (a constant)
pub use engine::invariants::RateTimesBase;
// surface: The declaration of a rate rule per key (a constant, `RateTimesBase::per_key(…)…`)
pub use engine::invariants::RateTimesBaseByKey;
// surface: When an uncovered event is a finding
pub use engine::invariants::ReportFrom;
// surface: How much of a key a document offers or claims
pub use engine::invariants::Share;
// surface: A moment the rule judges: the end of the day `date`, the document the finding links to
// (the closing document of the month) and the words of the message («січень 2026»)
pub use engine::invariants::SignMoment;
// surface: The period of a form: `from..=to`; the balances are those at the end of `to`
pub use engine::invariants::Span;
// surface: The state of an object on a date
pub use engine::invariants::State;
// surface: A term of a sum
pub use engine::invariants::Term;
// surface: How a recorder refers to the object
pub use engine::invariants::Through;
// surface: The rounding a difference may have
pub use engine::invariants::Tolerance;
// surface: The total of a page (`Page`)
pub use engine::invariants::Total;
// surface: What the finding's message is about
pub use engine::invariants::TotalsBreach;
// surface: What the finding's message is about
pub use engine::invariants::Uncovered;
// surface: What a key of the subject without the analytics is compared with
pub use engine::invariants::Unkeyed;
// surface: What the finding's message is about
pub use engine::invariants::Unstable;
// surface: Which documents a check without a period reposts (with a period, every posted document
// of the types within it)
pub use engine::invariants::Window;
// surface: Basis of the rules «register = ledger»
pub use engine::invariants::LEDGER_NORM;
// surface: The code of `engine.opening_account_only_opening_docs`
pub use engine::invariants::OPENING_ACCOUNT_ONLY_OPENING_DOCS;

/// The declaration of the ledger mirror of a register (template Т1 `Mirror`)
pub mod mirror {
    // surface: Where a dimension of the register comes from on a side of an entry
    pub use engine::invariants::mirror::From;
}

/// Rule templates: a rule declared as data instead of a hand-written `impl Invariant`
pub mod templates {

    /// Т2 `BalanceSign`: the sign of the balance of a group of accounts at a moment, declared as
    /// data: which accounts, which side the balance may have (`Allowed`; `Allowed::Zero` is Т8
    /// `ZeroAfterStep`, where the accounts are closed), how the balance is taken (`By`: the group,
    /// every leaf account, the values of subconto kinds summed over the leaves), at which moments
    /// (`Moments`: the declaring owner knows them, such as the end of a closed month or of a closed
    /// year) and, optionally, a bound by the opposite balance of another group under the same key
    /// (Т4 `Bounded` with k = 1: 0 ≤ Кт 285 ≤ Дт 282 of a shop)
    pub mod balance_sign {
        // surface: A moment the rule judges: the end of the day `date`, the document the finding
        // links to (the closing document of the month) and the words of the message («січень 2026»)
        pub use engine::invariants::templates::balance_sign::SignMoment;
    }

    /// Т4 `Bounded`: one aggregate within a multiple of another, `A ≤ k × B` or `A ≥ k × B` under
    /// the same key, at a moment or for a document, declared as data
    pub mod bounded {
        // surface: The moments of a state rule: a single one, the end of the area (`area.to`, or
        // the whole database when the area is open)
        pub use engine::invariants::templates::bounded::area_end;
        // surface: The values of the key of an aggregate (its subconto kinds or dimensions, in
        // order)
        pub use engine::invariants::templates::bounded::Key;
        // surface: Where a bound is judged
        pub use engine::invariants::templates::bounded::Scope;
    }
}
