//! «Валюта» (service `fx`)

// surface: Currency code of a contract (`UAH` when not set or when the contract does not exist)
pub use engine::fx::contract_currency;
// surface: The currency of a contract (the hryvnia when not set, when the contract does not exist
// or when the code of its currency is not in ISO 4217
pub use engine::fx::contract_currency_of;
// surface: The currency of a contract for its amounts in a currency (the settlements in the
// currency of the contract): the hryvnia when not set or when the contract does not exist
pub use engine::fx::contract_currency_strict;
// surface: Whether a contract is in a foreign currency
pub use engine::fx::contract_is_foreign;
// surface: The currency of a `currency` catalog item (the hryvnia when the reference is empty)
pub use engine::fx::currency;
// surface: Code of a `currency` catalog item (`UAH` when the reference is empty)
pub use engine::fx::currency_code;
// surface: Currency code of a catalog item with a `currency` reference — a contract, a bank
// account, a cash desk (`UAH` when not set)
pub use engine::fx::currency_of;
// surface: The NBU rate for the contract currency of `deal` on the date of the document being
// posted (НП(С)БО 21 п. 5); 1 for the hryvnia
pub use engine::fx::deal_rate;
// surface: `deal_rate` on a given `date`, over the bounded reads
pub use engine::fx::deal_rate_on;
// surface: The currency of a document, that is, the currency of its amounts and totals
// (`Document.totals`, the sum in the `doc.list` journal); one rule for printing and the journal
pub use engine::fx::document_currency;
// surface: Values a document of `total` (in its contract currency, at the `rate` of that currency)
// against the contract balance before the document
pub use engine::fx::document_valuation;
// surface: The foreign currency of a catalog item with a `currency` reference (a contract), `None`
// for the hryvnia
pub use engine::fx::foreign_currency;
// surface: The oldest date that a record of the NBU rate in force on `date` may carry and still be
// the rate of that date rather than a stale one
pub use engine::fx::fresh_rate_since;
// surface: Whether an account is in the policy list of non-operating items (a code or a group of
// codes)
pub use engine::fx::fx_activity;
// surface: The last positive NBU rate of `currency` on or before `date`, with the date of its
// record (`None` if no rate is set); 1 for the hryvnia
pub use engine::fx::fx_rate_on;
// surface: Whether a currency code is a foreign currency (not the hryvnia, not empty)
pub use engine::fx::is_foreign;
// surface: The account prefixes of non-operating items under a policy (`FxOptions`); an empty list
// means none
pub use engine::fx::non_operating_prefixes;
// surface: The currency for a code of the catalog `currency` (`None` if the code is not an ISO 4217
// letter code; the catalog does not check it)
pub use engine::fx::parse_currency;
// surface: The last positive NBU rate of `currency` on or before `date` (`None` if no rate is set)
pub use engine::fx::rate_on;
// surface: The hryvnia valuation of a document (`document_valuation`)
pub use engine::fx::DocumentValuation;
// surface: Activity of a monetary item for its exchange difference
pub use engine::fx::FxActivity;
// surface: What the accounting policy says of the activity of the monetary items
// (`super::activity::item_activity`)
pub use engine::fx::FxPolicy;
// surface: the exchange differences of the money items of a month
pub use engine::fx::FxRevaluation;
// surface: A row of a document in the currency of its contract (`DocumentValuation::rows`)
pub use engine::fx::RowCur;
// surface: The hryvnia amounts of a document row (`DocumentValuation::rows`)
pub use engine::fx::RowUah;
// surface: Where the exchange difference of the debt of a buyer for a non-current asset sold goes
// (the option `fxSoldAssetDebt` of the accounting policy)
pub use engine::fx::SoldAssetDebt;
// surface: The default account prefixes of non-operating monetary items
pub use engine::fx::NON_OPERATING_DEFAULT;
// surface: Policy key with the account prefixes of non-operating monetary items
pub use engine::fx::NON_OPERATING_POLICY_KEY;
// surface: Code of the step (and the source of its entries and movements)
pub use engine::fx::REVALUATION;
// surface: The national currency (`UAH`, `meta.model.nationalCurrency`)
pub use engine::fx::UAH;

/// The accounts of the exchange difference of a monetary item — one rule for the balance sheet date
/// (the closing step `fx_revaluation`) and the date of an operation (a payment, a return, an
/// offset, a refund of an overpayment, the money written off), so that the difference of one item
/// always goes to the same account (a temporary decision)
pub mod activity {
    // surface: The activity of a contract for the exchange differences of its items
    pub use engine::fx::activity::contract_activity;
    // surface: Income item of operating exchange gains (714)
    pub use engine::fx::activity::GAIN_ITEM;
    // surface: Expense item of operating exchange losses (945)
    pub use engine::fx::activity::LOSS_ITEM;
}

/// `engine.fx_difference_by_calculator` — an exchange difference on the date of an operation is
/// booked only by the calculators of the exchange differences
pub mod by_calculator {
    // surface: Code of the rule
    pub use engine::fx::by_calculator::FX_DIFFERENCE_BY_CALCULATOR;
}

/// The exchange difference of a settled currency debt
pub mod debt {
    // surface: What the document left in the registers of the items it settles (`FX_DEBT`)
    pub use engine::fx::debt::DebtValue;
}

/// `engine.currency_exchange_net` — a purchase or a sale of currency books only its result
pub mod exchange {
    // surface: Code of the rule
    pub use engine::fx::exchange::CURRENCY_EXCHANGE_NET;
}

/// `fx_revaluation` (10): the revaluation of monetary balances in foreign currency at the NBU rate
/// on the last day of the month (П(С)БО 21)
pub mod revaluation {
    // surface: Income item of non-operating exchange gains (744)
    pub use engine::fx::revaluation::GAIN_NON_OPERATING_ITEM;
    // surface: Expense item of non-operating exchange losses (974)
    pub use engine::fx::revaluation::LOSS_NON_OPERATING_ITEM;
}
