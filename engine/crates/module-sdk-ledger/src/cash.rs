//! «Гроші» (service `cash`): an organization's money in bank accounts and cash desks, with one
//! implementation that every module uses

// surface: Number shown in the cash book for a document: the number of its cash order when another
// module stored one, otherwise the document number
pub use engine::cash::book_number;
// surface: Default GL account of a cash desk by currency
pub use engine::cash::default_cash_gl;
// surface: The cashier of the cash desk card `desk` on `on`
pub use engine::cash::desk_cashier;
// surface: Whether the money document `doc` is a receipt «Оплата від покупця»
// (`OP_CUSTOMER_PAYMENT`)
pub use engine::cash::is_customer_payment;
// surface: IBAN without spaces, in upper case
pub use engine::cash::normalize_iban;
// surface: The floor of the negative balance control of `cash` (`AppBuilder::negative_floor`, the
// core `negative_floor` of the «Гроші» service)
pub use engine::cash::overdraft_floor;
// surface: The main bank account or cash desk of the organization in a currency on a date: what a new
// document takes
pub use engine::cash::main_holder;
// surface: `reserve_order_number` that fails without the documents of the cash orders
pub use engine::cash::require_order_number;
// surface: Reserves an organization's next cash order number for the year of `date`, from the same
// sequence that the engine uses to number cash order documents (`ПКО-000017`)
pub use engine::cash::reserve_order_number;
// surface: The data of a bank account card (`bank_account.data`)
pub use engine::cash::BankAccountData;
// surface: The kind of a bank account (`bank_account.kind`)
pub use engine::cash::BankAccountKind;
// surface: The result of the count of a cash desk (`refs::CashCount`), in the currency of the desk
pub use engine::cash::CashCountView;
// surface: The data of a cash desk card (`cash_desk.data`)
pub use engine::cash::CashDeskData;
// surface: One change of a holder's money
pub use engine::cash::CashMove;
// surface: The extension point of the cash order series (`Optional`)
pub use engine::cash::CashOrderSeries;
// surface: The fields are the core's to fill
pub use engine::cash::CashRecord;
// surface: The deal of another module's document by its capability (`ByCap`, the `…Deal` markers of
// `refs`)
pub use engine::cash::DealView;
// surface: A bank account or a cash desk resolved from the catalog
pub use engine::cash::Holder;
// surface: `bank` or `cash`: the `kind` dimension of the `cash` register
pub use engine::cash::HolderKind;
// surface: A money holder in the `account` dimension of `cash`: a bank account or a cash desk; the
// `kind` dimension (`HolderKind`) says which
pub use engine::cash::HolderRef;
// surface: The fields that every money receipt and payment has
pub use engine::cash::MoneyDocView;
// surface: What a money movement is: a closed list; the sign of the movement gives the direction
// (`+` money comes in, `−` money goes out)
pub use engine::cash::MoneyNature;
// surface: The nature of a money movement with the facts of its document: what the constructor of a
// money movement takes (`super::Holder::cash_movement`)
pub use engine::cash::NatureFacts;
// surface: A record of the `money_nature` register
pub use engine::cash::NatureRecord;
// surface: Kind of a cash order
pub use engine::cash::OrderKind;
// surface: The document types whose numbering the cash orders share
pub use engine::cash::OrderSeries;
// surface: The deal that another module's document gives the payment entered «на підставі» it (a
// customer invoice for payment or sale, a supplier purchase
pub use engine::cash::PaidDealView;
// surface: The `operation` header value of a money receipt «Оплата від покупця»
pub use engine::cash::OP_CUSTOMER_PAYMENT;
// surface: The `operation` header value of a money payment that pays a tax or fee to a budget (the
// «Сплата податків і зборів» operation of the money documents)
pub use engine::cash::OP_TAX_PAYMENT;
// surface: Header field of a document of another module with the number of its cash order
pub use engine::cash::ORDER_NUMBER_FIELD;
// surface: Code of the register
pub use engine::cash::REGISTER;

/// «Природа руху коштів»
pub mod nature {
    // surface: Code of the register
    pub use engine::cash::nature::REGISTER;
}

/// The organization's bank account that receives a payment
pub mod receiving {
    // surface: `RECEIVING_ACCOUNT_RULE` for the form of `scope`: the id of the default account,
    // `None` without a contract or when several accounts fit (the accountant chooses)
    pub use engine::cash::receiving::derive_receiving_account;
    // surface: The payment currency of a document: the currency of the contract in `contract_field`
    // (`UAH` without a contract)
    pub use engine::cash::receiving::payment_currency;
    // surface: The «Банківський рахунок організації» field of a document that prints payment
    // details, bound to its contract (`CONTRACT_FIELD`) and derived by `rule`
    // (`RECEIVING_ACCOUNT_RULE`
    pub use engine::cash::receiving::receiving_account_field;
    // surface: The header field of a document (and the data field of a contract) that holds the
    // organization's receiving bank account
    pub use engine::cash::receiving::RECEIVING_ACCOUNT;
    // surface: The rule that derives a document's `RECEIVING_ACCOUNT`
    pub use engine::cash::receiving::RECEIVING_ACCOUNT_RULE;
}

/// The core's `cash` register («Грошові кошти»)
pub mod register {
    // surface: The mirror rules of `cash` under which a document that moves the register is a legal
    // operation, in this order
    pub use engine::cash::register::RULES;
}

/// State Treasury accounts in м
pub mod treasury {
    // surface: The city's account for `budget_code` in use on `date` among `accounts` (`None` if
    // the code has no account for the city as a whole)
    pub use engine::accounting::cash::treasury::account_on;
    // surface: All the accounts of the set in the database (none if the set is not loaded)
    pub use engine::accounting::cash::treasury::accounts;
    // surface: The КАТОТТГ code of the organization `org` (its card field «Код за КАТОТТГ», else
    // the code from the parts of its address) when it is outside м
    pub use engine::accounting::cash::treasury::community_outside_kyiv;
    // surface: Whether a tax payee is a body in м
    pub use engine::accounting::cash::treasury::is_kyiv_payee;
    // surface: When `iban` is one of `accounts`, the account in use on `date` for the budget
    // classification code that `iban` is opened for
    pub use engine::accounting::cash::treasury::on_date;
    // surface: All `accounts` opened for the same code as `iban` (`iban` itself included): a
    // statement line paid to any of them is a payment of that tax
    pub use engine::accounting::cash::treasury::same_code;
    // surface: A Treasury account in м
    pub use engine::accounting::cash::treasury::TreasuryAccount;
    // surface: The set of the Treasury accounts in м
    pub use engine::accounting::cash::treasury::TREASURY_SET;
}
