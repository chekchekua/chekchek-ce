//! «Розрахунки з контрагентами» (the `settlements` service): the single implementation of
//! settlements with customers and suppliers that every module uses

// surface: The warning of a document that moves an advance of a buyer between two of its contracts
pub use engine::core_docs::advance_moved_text;
// surface: Moves an advance of a buyer between two contracts with its VAT and first events, as a
// row Дт 681 Кт 681 of «Ручна операція» does
pub use engine::core_docs::move_buyer_advance;
// surface: Marks a movement of a debt that passes between two contracts of one counterparty: its
// first event moves with it (`Cap::BalanceMove`)
pub use engine::core_docs::moved_with_first_event;
// surface: Moves our advance to a supplier between two of its contracts: a refund of the
// prepayment under one and a new payment under the other, first events of the tax credit
pub use engine::core_docs::move_supplier_advance;
// surface: Takes back the first event of our advance to a supplier that is written off as a bad
// debt, as by its refund
pub use engine::core_docs::supplier_advance_lost;
// surface: An advance that a document moves between two contracts of one counterparty
pub use engine::core_docs::AdvanceMove;
// surface: `advance_offset` for a document total in the currency of the contract
pub use engine::settlements::advance_offset_in;
// surface: Values a supply (in the currency of its contract, at the rate of the day) against the
// settlements before it: what the advances cover is at their hryvnias, the oldest first
pub use engine::settlements::supply_valuation;
// surface: The balance of a contract just before the document being posted
pub use engine::settlements::queries::balance;
// surface: Like `balance`, for an organization at a bound (`date` picks the policy of the
// accounts), with the register read without the movements of `exclude` (the document itself)
pub use engine::settlements::balance_at;
// surface: Returns the contract settlements that a side on `account` with the subconto `subs` moves
// (see the module documentation); `None` if these are not settlements of a supply
pub use engine::settlements::contract_side;
// surface: Contracts of a counterparty within an organization (not deleted, not groups): `(id,
// kind, currency code)`
pub use engine::settlements::contracts_of;
// surface: Part of a decrease of debt (a return) that exceeds the current debt and therefore
// becomes an advance (overpayment): `max(0, total − max(balance, 0))`
pub use engine::settlements::excess_over_debt;
// surface: Filter of the register `settlements` for a contract of a counterparty and a side
pub use engine::settlements::filter;
// surface: The rule of the settlement sub-account
pub use engine::settlements::foreign_accounts;
// surface: The invoice for payment that the settlements of the buyer `counterparty` of `doc` are
// kept by
pub use engine::settlements::invoice_key;
// surface: `invoice_key` for a side: the settlements with a supplier are kept by «Рахунок
// постачальника»
pub use engine::settlements::invoice_key_of;
// surface: The deal to which a return of goods credits the money paid for them; `None` when the
// document is no return credited as an advance
pub use engine::settlements::credited_to;
// surface: The header field «Зарахувати за рахунком» of a return of goods
pub use engine::settlements::CREDIT_INVOICE_FIELD;
// surface: The deal that a document settles with the balances of the contract by invoice; `None`
// when the settlements of the side are not kept by an invoice
pub use engine::settlements::settled_balances;
// surface: The register balance that a document settles just before it: of its invoice or of the
// contract
pub use engine::settlements::document_balance;
// surface: The header field «Рахунок постачальника» of the payments of money
pub use engine::settlements::SUPPLIER_INVOICE_FIELD;
// surface: Whether a counterparty is a nonresident (`CounterpartyKind::nonresident`)
pub use engine::settlements::is_nonresident;
// surface: Reads the counterparty (`cp_field`) and contract (`contract_field`) of a document and
// checks that the contract belongs to the organization and the counterparty and suits the side
pub use engine::settlements::load_deal;
// surface: `load_deal` for the deal party of the document, found by its role in the metadata
// (`deal_field_of`
pub use engine::settlements::load_document_deal;
// surface: Nets a receivable of a customer contract against a payable of a supplier contract
// (взаємозалік, ЦКУ ст. 601)
pub use engine::settlements::net;
// surface: Nets a payable of a supplier contract against a future supply to the same party under a
// customer contract (залік у рахунок майбутньої поставки, ЦКУ ст. 601)
pub use engine::settlements::net_into_advance;
// surface: `offset_advance` of an offset in the currency of the contract with its hryvnias at the
// rate of the advance (`advance_offset_in`)
pub use engine::settlements::offset_advance_valued;
// surface: `return_excess` for a return in the currency of the contract with its hryvnias at the
// return rate
pub use engine::settlements::return_excess_in;
// surface: Returns the `settlements` movement of a payment or a refund `sign` of an amount in the
// currency of the contract with its hryvnias
pub use engine::settlements::settling_movement_valued;
// surface: Splits a payment in a currency against `open`, the outstanding amount in that currency
// (≤ 0 means there is nothing to cover; for a refund, it is the advance)
pub use engine::settlements::split_valued;
// surface: Moves a balance of `side` from the deal `from` to the deal `to` when a party of the
// obligation is replaced (`Cap::PartyChange`
pub use engine::settlements::transfer;
// surface: `with_currency` for an amount that carries its currency
pub use engine::settlements::with_cur;
// surface: Returns `register` (the register balance of a contract at `at`) with its parts on the
// debt and advance accounts of the contract in the ledger at `at` (`LedgerParts`
pub use engine::settlements::with_ledger;
// surface: The balance of settlements under a contract just before the document: positive for a
// debt (the customer owes us / we owe the supplier), negative for an advance
pub use engine::settlements::Balance;
// surface: What `ContractKinds` takes: a value of the field `contract.kind` and the settlement
// sides its contracts serve
pub use engine::settlements::ContractKindDecl;
// surface: The extension point for contract kinds (`Many`): a module contributes a kind (a
// contribution to `ContractKinds`)
pub use engine::settlements::ContractKinds;
// surface: The contract settlements that an entry side moves
pub use engine::settlements::ContractSide;
// surface: The counterparty and contract of a document, checked against each other
pub use engine::settlements::Deal;
// surface: What deal of a buyer a document settles (`invoice_key`)
pub use engine::settlements::DealKey;
// surface: A buyer's settlement balances under a contract by invoice just before a moment: first
// the key `None` (without an invoice), then the invoices, oldest first
pub use engine::settlements::KeyedBalances;
// surface: What a replacement of a party moves between two contracts of one side (`transfer`)
pub use engine::settlements::Moved;
// surface: The settlement accounts of an organization (defaults of the chart merged with the policy
// section `POLICY_KEY`)
pub use engine::settlements::SettlementAccounts;
// surface: The counterparty, the contract and the side of a balance
pub use engine::settlements::SettlementKey;
// surface: One change of the settlements of a contract: the movement of the `settlements` register
// and, when one entry books it, that entry
pub use engine::settlements::SettlementMove;
// surface: A record of the `settlements` register
pub use engine::settlements::SettlementRecord;
// surface: `app.settlements()` / `ctx.settlements()`
pub use engine::settlements::SettlementsReadExt;
// surface: The side of settlements (dimension `side` of the register `settlements`)
pub use engine::settlements::Side;
// surface: Division of a payment into the part that settles an existing balance and the rest, in
// the currency of the holder (`split_valued`)
pub use engine::settlements::SplitValued;
// surface: One balance that a replacement of a party moves (`transfer`), in hryvnias
pub use engine::settlements::Transfer;
// surface: The contract kinds for settlements with a customer, as the registry holds them once
// every module has registered
pub use engine::settlements::CUSTOMER_SIDE;
// surface: Contract kinds of a purchase (`contract.kind`): «З постачальником» or «Інший»
pub use engine::settlements::PURCHASE_CONTRACTS;
// surface: Code of the register
pub use engine::settlements::REGISTER;
// surface: Contract kinds of a sale (`contract.kind`): «З покупцем» or «Інший»
pub use engine::settlements::SALE_CONTRACTS;
// surface: `CUSTOMER_SIDE` for the supplier side: «З постачальником», «Інший» and the kinds of the
// modules («З комісіонером» for its fee, «З переробником»)
pub use engine::settlements::SUPPLIER_SIDE;

/// The settlement accounts
pub mod accounts {
    // surface: Whether a counterparty is a nonresident (`CounterpartyKind::nonresident`)
    pub use engine::settlements::accounts::is_nonresident;
    // surface: The policy section of the settlement accounts
    pub use engine::settlements::accounts::POLICY_KEY;
}

/// Debt aging by the term of non-payment, one implementation for the settlements report of trade
/// (by the due dates of the documents) and the reserve for doubtful debts of closing (by the dates
/// of the receivable entries)
pub mod aging {
    // surface: Splits a debit `balance` at `at` into parts by age: the balance is covered by the
    // most recent debits first
    pub use engine::settlements::aging::age_balance;
    // surface: Debit balances of the receivable accounts at the end of `at` with their aging
    pub use engine::settlements::aging::aged_receivables;
    // surface: Covers a debt `balance` with the latest positive increases first
    pub use engine::settlements::aging::cover_latest;
    // surface: `cover_latest` for a debt in a foreign currency
    pub use engine::settlements::aging::cover_latest_in_currency;
    // surface: A debit entry of a receivable
    pub use engine::settlements::aging::Debit;
    // surface: The debtor of a receivable
    pub use engine::settlements::aging::Debtor;
    // surface: A receivable with its aged parts
    pub use engine::settlements::aging::Receivable;
}

/// The dates of the debts entered with «Введення залишків»
pub mod opening_debts {
    // surface: The due date of a debt, or the day an undated debt was known to be there
    pub use engine::settlements::opening_debts::Due;
    // surface: The opening debts of a document by the movement they made
    pub use engine::settlements::opening_debts::OpeningDebts;
}

/// Which document settled which debt within a contract
pub mod allocation {
    // surface: Returns the debt of the document `base` (a sale, a purchase) left to settle, that
    // is, what a payment «на підставі» it has left to pay (the convention for a document of the
    // debt)
    pub use engine::settlements::allocation::debt_left;
    // surface: Returns the money of a return of goods left to give back: what a refund «на
    // підставі» the return pays (the convention for a document that lowers a debt)
    pub use engine::settlements::allocation::refund_left;
    // surface: Returns the posted documents that refer to a document, and to the supplies of an
    // invoice for payment
    pub use engine::settlements::allocation::documents_of;
    // surface: Returns what the posted returns and price decreases took off the debts of the
    // invoices for payment, by invoice
    pub use engine::settlements::allocation::taken_off_invoices;
}

/// The settlement balances of the organization per contract at the end of a day (the register
/// `settlements`)
pub mod balance {
    // surface: Settlements balances per contract at the end of a date
    pub use engine::settlements::balance::settlements_balance;
    // surface: A settlements balance of one contract
    pub use engine::settlements::balance::BalanceItem;
    // surface: Filter of `settlements_balance`
    pub use engine::settlements::balance::BalanceParams;
    // surface: Result of `settlements.balance.list`
    pub use engine::settlements::balance::BalanceResult;
}

/// A document's counterparty and contract (checked against each other and against the side of
/// settlements), with the contract currency and its other terms
pub mod deal {
    // surface: Builds the deal from a contract item as it is (no checks)
    pub use engine::settlements::deal::deal_of;
}

/// Arithmetic of the exchange difference on a currency debt settled by a payment, a refund or a
/// return: the settled part against its book value
pub mod fx {
    // surface: Returns the hryvnia book value of the advance of a currency contract just before
    // `at`
    pub use engine::settlements::fx::advance_book_value;
    // surface: Returns the hryvnia book value of `refunded_cur` of an advance of `advance_cur`
    // booked at `advance_uah`, or `None` if there is no advance to refund
    pub use engine::settlements::fx::advance_refund_book;
    // surface: Exchange difference of a refund of a currency advance (`customer_refund` refunds the
    // advance received on 681, `supplier_refund` the advance issued on 371)
    pub use engine::settlements::fx::advance_refund_difference;
    // surface: Returns a buyer's overpayment under a currency contract that the parties agreed to
    // return in money, just before `at`
    pub use engine::settlements::fx::demanded_overpayment;
    // surface: Returns the historical hryvnia value of a part `refunded` (in the currency) of the
    // overpayment of a buyer demanded back on 685 under a contract, just before `at`
    pub use engine::settlements::fx::demanded_overpayment_historical;
    // surface: Returns the difference of a payment that settles `paid` (hryvnias and currency) of
    // the debt of a currency contract, by the ledger balance just before `at`
    pub use engine::settlements::fx::difference;
    // surface: The exchange difference of a payment or a refund (the form of the document shows it
    // before the posting; the calculator `fx_settlement` books it)
    pub use engine::settlements::fx::FxDifference;
}

/// The ledger rules of the service «Розрахунки з контрагентами»
pub mod invariants {
    // surface: Code of the debt / advance split rule
    pub use engine::settlements::invariants::SETTLEMENTS_DEBT_ADVANCE_SPLIT;
    // surface: Code of the party sub-account rule
    pub use engine::settlements::invariants::SETTLEMENTS_PARTY_ACCOUNT;
    // surface: Code of the settlements VAT rule
    pub use engine::settlements::invariants::SETTLEMENTS_VAT_MATCHES_EVENTS;
}

/// «Основний договір»: the contract a document gets when the accountant leaves its contract blank
pub mod main_contract {
    // surface: Returns `f` as the contract field of a trade or asset document: not required on the
    // form, and a blank one gets the main contract on saving (`MAIN_CONTRACT`)
    pub use engine::settlements::main_contract::deal_field;
    // surface: The card is marked «Основний договір»
    pub use engine::settlements::main_contract::is_main;
    // surface: Whether print forms refer to the contract
    pub use engine::settlements::main_contract::printed;
    // surface: Returns `f` as the contract field of a money document, and of a return, an
    // adjustment or an invoice to a buyer (`MAIN_CONTRACT_UNSETTLED`)
    pub use engine::settlements::main_contract::unsettled_field;
}

/// The contract settlements that an entry side moves, whatever document books it
pub mod payments {
    // surface: Whether money paid or received on the `side` of a contract is a payment (the
    // customer pays us, we pay the supplier) rather than a refund of one
    pub use engine::settlements::payments::is_payment;
}

/// Reads settlements: the register balance of a contract just before a document (`balance`), the
/// filter for a contract (`filter`), the ledger position of a contract on its debt and advance
/// accounts (`Position`) and the contracts of a counterparty
pub mod queries {
    // surface: Like `balance`, for an organization at a bound (`date` picks the policy of the
    // accounts), with the register read without the movements of `exclude` (the document itself)
    pub use engine::settlements::queries::balance_at;
    // surface: The settlements key of a contract with a side: `filter` as a bounded read of one key
    // (the counterparty is the first dimension of the register)
    pub use engine::settlements::queries::key;
}

/// The core's `settlements` register: its definition and the declaration of its mirror on the
/// ledger (`mirror`)
pub mod register {
    // surface: A record of the `settlements` register
    pub use engine::settlements::register::SettlementRecord;
    // surface: The rule of the amount: `engine.settlements_match_ledger`
    pub use engine::settlements::register::AMOUNT_RULE;
    // surface: The rule of the currency amount: `engine.settlements_currency_matches_ledger`
    pub use engine::settlements::register::CURRENCY_RULE;
    // surface: The rules of the `settlements` mirror for which a document that moves the register
    // is a legal operation, in this order (the amount, the currency amount)
    pub use engine::settlements::register::RULES;
}
