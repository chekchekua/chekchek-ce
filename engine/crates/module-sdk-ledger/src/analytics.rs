//! The analytics of the books by concept R

// surface: The code of an analytic type: checked against the space of the codes (the module doc)
pub use engine::analytics::AnalyticTypeCode;
// surface: A module's declaration of an analytic type (see the module documentation)
pub use engine::analytics::AnalyticTypeDecl;
// surface: The analytics values that a header, a table row or a card carries: type code → item of
// the type's catalog
pub use engine::analytics::Analytics;
// surface: Where an expense (or revenue) goes: the account and the analytics values by type
pub use engine::analytics::CostAddress;
// surface: A cost address as a form keeps it in a draft's row or header, where the account may be
// blank while the values are entered (`CostAddress::check_shape`)
pub use engine::analytics::DraftAddress;
// surface: The document table row an entry comes from: a hint on the write path, never stored (like
// `element_hint`)
pub use engine::analytics::LineRef;

/// The history of the cost address of a card: a change applies from the first month not accrued yet
pub mod address_history {
    // surface: The key of the table part of a card that keeps the history
    pub use engine::accounting::analytics::address_history::ADDRESS_HISTORY;
    // surface: The cost address of a card before and after a save
    pub use engine::accounting::analytics::address_history::AddressChange;
    // surface: The history of a card: the address in force in a month, the note about a change
    pub use engine::accounting::analytics::address_history::AddressHistory;
    // surface: The address in effect from a month
    pub use engine::accounting::analytics::address_history::AddressRevision;
    // surface: The row of the table part, for the card that declares it
    pub use engine::accounting::analytics::address_history::AddressRow;
    // surface: The history of a card being saved
    pub use engine::accounting::analytics::address_history::track;
}

/// «Об'єкти аналітики», the core catalog `analytic_object`: the values of a type that has its own
/// list (a project, an order, a line of business)
pub mod object {
    // surface: «Об'єкти аналітики»
    pub use engine::accounting::analytics::object::AnalyticObject;
    // surface: The catalog code
    pub use engine::accounting::analytics::object::ANALYTIC_OBJECT;
    // surface: The card of an object: its «Об'єкт витрат» group is what the closing reads
    pub use engine::accounting::analytics::object::AnalyticObjectData;
    // surface: How the closing treats a cost object: a contract with a customer or capitalized
    pub use engine::accounting::analytics::object::ClosingMode;
    // surface: The state of an object: whether it is completed
    pub use engine::accounting::analytics::object::ObjectState;
    // surface: An object as the closing reads it, with whether its type may be a cost object
    pub use engine::accounting::analytics::object::CostObjectCard;
    // surface: The card of an object of the analytics by its reference
    pub use engine::accounting::analytics::object::cost_object_card;
}

/// «Ціна об'єкта витрат» with its dates: the records of the register `cost_object_prices`
/// (`super::registers::COST_OBJECT_PRICES`)
pub mod prices {
    // surface: The price of cost object `object` in `org` on `date`
    pub use engine::analytics::prices::price_at;
}

/// How the revenue of a cost object is recognized, with its dates: the registers
/// `cost_object_revenue_methods` and `cost_object_estimates` (НП(С)БО 15 п. 10–14)
pub mod revenue_methods {
    // surface: A record with the date it applies from
    pub use engine::analytics::revenue_methods::Dated;
    // surface: The expected total costs of a cost object from a date
    pub use engine::analytics::revenue_methods::EstimateRecord;
    // surface: The method of a cost object from a date
    pub use engine::analytics::revenue_methods::MethodRecord;
    // surface: The way the revenue of a cost object is recognized: a closed list
    pub use engine::analytics::revenue_methods::RevenueMethod;
    // surface: The expected total costs of an object, by date
    pub use engine::analytics::revenue_methods::estimates;
    // surface: The record in force on a date
    pub use engine::analytics::revenue_methods::in_force;
    // surface: The methods of an object, by date
    pub use engine::analytics::revenue_methods::methods;
    // surface: The cost objects of an organization that have a method
    pub use engine::analytics::revenue_methods::objects;
}

/// The decomposition of an entry side, a single core mechanism
pub mod resolve {
    // surface: Whether a value of an analytic type goes to a side of an account in an organization
    // on a date: a document asks before it fills a value itself
    pub use engine::analytics::resolve::kept_on;
    // surface: The subconto slots of `account` filled by kind (step 1 of the decomposition, for
    // things that are not entry sides
    pub use engine::analytics::resolve::slots_of;
}

/// «Розподілити рядок»: the parts of a document row
pub mod split {
    // surface: The parts of a row as its body keeps them
    pub use engine::analytics::split::AnalyticsSplit;
    // surface: The key of the parts in a row
    pub use engine::analytics::split::SPLIT;
    // surface: What the parts of a row replace
    pub use engine::analytics::split::TargetKind;
}

/// «Види аналітики», the core catalog `analytic_type`: one list of the analytic breakdowns of the
/// books, for the accountant and for reading
pub mod types {
    // surface: The catalog code
    pub use engine::accounting::analytics::types::ANALYTIC_TYPE;
}
