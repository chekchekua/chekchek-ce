//! The VAT foundation of the accounting core: everything about VAT that the modules need, in one
//! place: `engine::vat::…` (no module keeps a copy)

// surface: Whether the counterparty of the document (its deal party
pub use engine::vat::counterparty_vat_payer;
// surface: Whether a counterparty (its card data) is a Ukrainian VAT payer on `date`
pub use engine::vat::counterparty_vat_payer_on;
// surface: Returns whether `s` is an 18-character registration number of a customs declaration (see
// the module doc)
pub use engine::vat::customs_number_ok;
// surface: Returns the group of the daily tax invoice of the Z-report `doc` under `policy`, as its
// module tells it
pub use engine::vat::daily_invoice_group;
// surface: The warning of a document that charges the recipient's 7 % on a nonresident's services
// whose kind the list marks as disputed (`recipient_rate_disputed`)
pub use engine::vat::disputed_reduced_rate_warning;
// surface: Whether the rate has a percent: a rate that bears VAT or a zero rate (not an exemption,
// a supply that is not an object of VAT or a seller who is not a VAT payer)
pub use engine::vat::has_percent;
// surface: VAT included in a gross amount at a rate code
pub use engine::vat::in_gross;
// surface: Whether a rate code is one of `VAT_RATES` (the rates of rows; `NON_PAYER` is not one)
pub use engine::vat::is_known_rate;
// surface: Whether a rate code bears VAT (20, 14, 7 %): not a zero rate, not `EXEMPT` or
// `NOT_OBJECT`
pub use engine::vat::is_taxed;
// surface: Whether `code` is the VAT benefit code of a supply
pub use engine::vat::is_vat_benefit_code;
// surface: The VAT rate of an item, by the one rule that every module follows: the rate of its card
// (`ItemData::vat_rate`, the options `super::ITEM_VAT_RATES`)
pub use engine::vat::item_rate;
// surface: `item_rate` of the item `item` read from the database
pub use engine::vat::item_rate_of;
// surface: The treatment of the **lines** of a document on `side`: the forced `VAT_NON_PAYER` while
// the seller is not a VAT payer on the date of the document
pub use engine::vat::line_vat_treatment;
// surface: The phrase for a document without VAT, by the cause
pub use engine::vat::no_vat_text;
// surface: `no_vat_text` in English for the forms printed in English
pub use engine::vat::no_vat_text_en;
// surface: VAT on top of a net amount at a rate code: `net × rate`: `100,00` at `7` → `7,00`
// (`VatRates::on_net`)
pub use engine::vat::on_net;
// surface: The VAT rate that the recipient charges on a nonresident's service supplied in Ukraine
// (п. 208.2 ПКУ)
pub use engine::vat::recipient_rate;
// surface: Whether the recipient's 7 % rate for a service of the kind `kind` on `date`
// (`recipient_rate`) rests on a disputed reading of the law (`ReducedServiceRow::disputed`)
pub use engine::vat::recipient_rate_disputed;
// surface: Whether the recipient of a nonresident's service of the kind `kind` charges the reduced
// rate of 7 % on `date` (п. 208.2 ПКУ)
pub use engine::vat::recipient_reduced;
// surface: Axis (а): whether the seller of the operation is a VAT payer on the document date: the
// organization on the customer side, the counterparty on the supplier side (`None` while the
// counterparty is not chosen)
pub use engine::vat::seller_vat_payer;
// surface: The header that names the place of supply of its service (п. 186.2–186.4 ПКУ)
pub use engine::vat::ServiceHeader;
// surface: Whether the contract says its services are supplied outside Ukraine
pub use engine::vat::contract_services_abroad;
// surface: The single VAT clause for print forms and payment purposes
pub use engine::vat::vat_clause;
// surface: `vat_clause` in English: «including VAT 20 % — 333.33 UAH», «VAT 0 % (export)», or
// `no_vat_text_en`
pub use engine::vat::vat_clause_en;
// surface: The VAT treatment of a document on `side` with the contract in `contract_field`
pub use engine::vat::vat_treatment;
// surface: Returns the group of the daily tax invoice that a Z-report belongs to under a policy
pub use engine::vat::DailyGroup;
// surface: The extension point for the groups of the daily tax invoice (`Many`): the `DailyGroup`
// of a document type, one per type (a type given twice is D02)
pub use engine::vat::DailyInvoiceGroups;
// surface: The kind of a balance on 643 (the items of `VatBalanceKind`)
pub use engine::vat::Kind643;
// surface: The rate of an operation as a whole (the money documents): `VatRate` (the name of the
// pilot, `mod-cash`)
pub use engine::vat::PaymentVatRate;
// surface: The VAT treatment of an operation (`vat_treatment`)
pub use engine::vat::Treatment;
// surface: A VAT event under construction; `VatEvent::movement` gives the register movement
pub use engine::vat::VatEvent;
// surface: A VAT rate with its kind
pub use engine::vat::VatRate;
// surface: The history of the list `vat_rates`, read once (`VatRateHistory::read`)
pub use engine::vat::VatRateHistory;
// surface: The kind of a `VatRate`: what the rate means for the VAT of a supply
pub use engine::vat::VatRateKind;
// surface: The VAT rates on a date, from the norm-list `vat_rates` read once (`VatRates::on`)
pub use engine::vat::VatRates;
// surface: The only error text for a rejected number (наказ Мінфіну № 651, розд
pub use engine::vat::CUSTOMS_NUMBER_FORMAT;
// surface: `direction` of a tax credit (a purchase)
pub use engine::vat::IN;
// surface: The code of the rule that derives the rate of a line (`derive_line_rate`,
// `FieldMeta::derived`)
pub use engine::vat::LINE_RATE_RULE;
// surface: `direction` of tax liabilities (a supply)
pub use engine::vat::OUT;
// surface: The rate options of an operation as a whole (the money documents): the values of
// `VatRate`
pub use engine::vat::PAYMENT_VAT_RATES;
// surface: `event` of an increase in the compensation for a supply already made (п. 192.1 ПКУ
pub use engine::vat::PRICE_INCREASE;
// surface: The error message for a VAT benefit code that fails `is_vat_benefit_code`
pub use engine::vat::VAT_BENEFIT_CODE_TEXT;
// surface: The conditional code of a VAT benefit not yet in the handbooks of the ДПС (Порядок №
// 1307, п. 16 пп. 7; Порядок № 21, розд
pub use engine::vat::VAT_BENEFIT_CONDITIONAL;
// surface: Code of the register
pub use engine::vat::VAT_EVENTS;
// surface: The `vat_events.event` value for a supply that is not an object of VAT (ст. 196, п.
// 186.2–186.3 ПКУ); it is not part of the first event (п. 187.1 ПКУ)
pub use engine::vat::VAT_EVENT_NOT_OBJECT;
// surface: A supply that is not an object of VAT (пп. «б» п. 185.1, ст. 196, п. 186.2–186.3 ПКУ
pub use engine::vat::VAT_NOT_OBJECT;
// surface: VAT rate options of items and document rows (the rate of a supply by a VAT payer)
pub use engine::vat::VAT_RATES;

/// A contract's advance by rate: which advances, at which rates, a supply offsets
pub mod advance_lots {
    // surface: The advance VAT that a rate change moves: the VAT of the parts of lots taken at
    // other rates less the VAT of the same amounts at the rates of the supply
    pub use engine::vat::advance_lots::rate_change_vat;
    // surface: The open advance lots of the contract `counterparty` / `contract` before `before` in
    // `direction`
    pub use engine::vat::advance_lots::replay;
    // surface: `replay` before each of `points` in one walk of the contract: the `i`-th element of
    // the result holds the lots before the moment `points[i]` (its events not yet taken)
    pub use engine::vat::advance_lots::replay_before_each;
    // surface: The rates of the lines of a supply from their codes (`(rate code, amount with
    // VAT)`): an error for a code that is not a rate
    pub use engine::vat::advance_lots::supply_lines;
    // surface: The VAT inside the amount with VAT `gross` at `rate` (`VatRates::in_gross`)
    pub use engine::vat::advance_lots::vat_in_gross;
    // surface: The rate of a lot of the advance
    pub use engine::vat::advance_lots::AdvanceRate;
    // surface: What the goods shipped against an advance at another rate change in the tax invoice
    // on the advance (a provisional decision)
    pub use engine::vat::advance_lots::Change;
    // surface: The parts of the advance that an increase of the price takes
    pub use engine::vat::advance_lots::IncreaseParts;
    // surface: The open advance of a contract as lots, the oldest first
    pub use engine::vat::advance_lots::Lots;
    // surface: What a supply at the rate `to` took of a lot
    pub use engine::vat::advance_lots::Taken;
    // surface: An increase of the price of goods already supplied takes the money received before
    // its date back from the tax invoices on that money
    pub use engine::vat::advance_lots::PRICE_INCREASE_TWO_ADJUSTMENTS;
}

/// The typed attributes that the VAT of the core reads, and the rule over them
pub mod attrs {
    // surface: A rate as databases keep it in the attributes of a movement whose writers put the
    // code of a row
    pub use engine::vat::attrs::blank_rate;
    // surface: The adjustment reason (`adjustmentReason`) that the `vat_events` movement of a price
    // change carries
    pub use engine::vat::attrs::AdjustmentReason;
    // surface: The attributes of a movement of `vat_events`: the union of the keys of its writers
    // (the core, trade, assets, money, retail, commission, the VAT module)
    pub use engine::vat::attrs::VatEventAttrs;
}

/// «Вид залишку ПДВ» is the third analytics of 643 «Податкові зобов'язання» (by design)
pub mod balance_kind {
    // surface: The kind that a side of 643 takes when nothing else names it: in a manual operation
    // or a row of the opening balances
    pub use engine::vat::balance_kind::default_kind;
    // surface: The balance of one kind of 643 of a contract (debit − credit) before `before`
    pub use engine::vat::balance_kind::kind_balance;
    // surface: The id of the item of a kind, as subconto text
    pub use engine::vat::balance_kind::kind_id;
    // surface: The typed reference to the item of a kind; an error in a database without it (the
    // catalog seeder creates the items in every database, `ensure_items`)
    pub use engine::vat::balance_kind::kind_ref;
    // surface: The subconto of a side of 643: the counterparty, the contract and the id of the kind
    pub use engine::vat::balance_kind::subs;
    // surface: The kind of an entry of 643 that only the switched-off scheme «через податкову
    // накладну» writes (`super::liability::Scheme::TaxInvoice`
    pub use engine::vat::balance_kind::tax_invoice_scheme_kind;
    // surface: The entry that moves a contract's VAT `vat` from the kind `from` to `to` on 643 (Дт
    // 643 [to] Кт 643 [from])
    pub use engine::vat::balance_kind::transition;
    // surface: The kind of a balance on 643 (the items of `VatBalanceKind`)
    pub use engine::vat::balance_kind::Kind643;
    // surface: The code of the catalog «Вид залишку ПДВ» and of the subconto kind
    pub use engine::vat::balance_kind::VAT_BALANCE_KIND;
}

/// The VAT benefits for whose operations the law switches off п. 198.5 and / or ст. 199 ПКУ
pub mod benefits {
    // surface: The exclusion from п. 198.5 ПКУ for an exempt use on `date` under the contract
    // `contract` of the item `item` (`None` for a document without an item card
    pub use engine::vat::benefits::compensation_excluded;
    // surface: The VAT benefit code of the contract `contract` (`contract.vatBenefitCode`; `None`
    // if there is no contract, it is not a contract or it has no code)
    pub use engine::vat::benefits::contract_benefit_code;
    // surface: Whether the contract `contract` is marked «Державний контракт з оборонних
    // закупівель» (`contract.defenceStateContract`
    pub use engine::vat::benefits::contract_is_defence_state;
    // surface: What the list in force on `date` switches off for an operation with the benefit
    // `code`
    pub use engine::vat::benefits::exclusion;
    // surface: The VAT benefit code from the card of `item` (`item.vatBenefitCode`, filled only for
    // an item exempt by its card)
    pub use engine::vat::benefits::item_benefit_code;
    // surface: What the law switches off for the operations of a benefit on a date (`exclusion`)
    pub use engine::vat::benefits::Exclusion;
}

/// The goods whose input VAT charges no п. 198.5 ПКУ liabilities at an untaxed use, and the part of
/// an untaxed use of goods that they cover
pub mod compensated {
    // surface: Returns the warning for an untaxed use of `items` (taxed according to their cards)
    // on the date of `doc`, when some of the goods were bought with VAT before the organization
    // became a VAT payer
    pub use engine::vat::compensated::before_registration_warning;
    // surface: The goods of `item` that `org` bought without VAT through `through`, `(date,
    // quantity)` in date order
    pub use engine::vat::compensated::bought_without_vat;
    // surface: The parts of an item, by the input VAT of its purchase, that every document took out
    // of the warehouses (a transfer into a shop at sale prices brings them)
    pub use engine::vat::compensated::issued_parts;
    // surface: Returns, per `(invoice, item)`, the goods from purchases with the use of ст. 199 ПКУ
    // that the untaxed uses of `org` dated through `through` took
    pub use engine::vat::compensated::mixed_used;
    // surface: Returns the warning for an untaxed use of `items` (taxed according to their cards)
    // on the date of `doc`, when some of the goods were bought with VAT that is not in the tax
    // credit in the period of the use
    pub use engine::vat::compensated::pending_credit_warning;
    // surface: Like `purchase_repost_warning_from`, but leaves out the documents `except`
    pub use engine::vat::compensated::purchase_repost_warning_except;
    // surface: The parts, by the input VAT of the purchase, of the goods a receipt brought into a
    // place kept outside the register `stock` (a shop at sale prices)
    pub use engine::vat::compensated::received_parts;
    // surface: The goods of an organization bought with the input VAT compensated at the purchase,
    // per item: `(date, quantity)` in date order (`PurchaseTaxInvoices::compensated_goods`)
    pub use engine::vat::compensated::Compensated;
    // surface: The covered parts of the untaxed rows of one document, row by row (`DocParts::part`)
    pub use engine::vat::compensated::DocParts;
    // surface: The compensating liabilities of п. 198.5 ПКУ on goods supplied without VAT
    pub use engine::vat::compensated::UntaxedSupply;
    // surface: The goods that a document issued from the stock, with the part of their cost bought
    // with VAT by the rate of the purchase
    pub use engine::vat::compensated::issued_purchases;
    // surface: The services of a purchase debited to a product and bought with VAT
    pub use engine::vat::compensated::service_purchases;
    // surface: The part of a cost bought with VAT, by the rate of the purchase
    pub use engine::vat::compensated::ByRate;
    // surface: The base of the liabilities on the lost goods of a pool of the stock: their purchase
    // price; none when there is no credit to compensate
    pub use engine::vat::compensated::base_of_pool;
    // surface: The purchases in a loss, by the rate of the liabilities on them
    pub use engine::vat::compensated::loss_by_rate;
    // surface: Lost goods that a store does not keep by batches, by the rates of the receipts that
    // brought them to the stores
    pub use engine::vat::compensated::loss_by_receipts;
    // surface: The mark of the costing request that writes off lost goods: the liabilities take what
    // was bought with VAT, at the rate of the purchase
    pub use engine::vat::compensated::loss_mark;
    // surface: The lost rows of a posted document with what each charges
    pub use engine::vat::compensated::loss_rows;
    // surface: The lost goods charged at one rate
    pub use engine::vat::compensated::LossPart;
    // surface: What a lost row charges, by the rate of the liabilities
    pub use engine::vat::compensated::LossParts;
    // surface: A lost row of a document
    pub use engine::vat::compensated::LossRow;
    // surface: The rule by which the liabilities on a loss take the purchases, each at its rate
    pub use engine::vat::compensated::LOSS_BY_PURCHASES;
    // surface: The rule by which the liabilities on a shortage are on 947 in every place
    pub use engine::vat::compensated::LOSS_VAT_ACCOUNT;
    // surface: What a loss is: it decides the account of the liabilities on it
    pub use engine::vat::compensated::LossNature;
    // surface: The expense account of the liabilities on a loss
    pub use engine::vat::compensated::loss_vat_account;
    // surface: What the accountant risks when the base of a loss has goods bought at a reduced rate
    pub use engine::vat::compensated::REDUCED_RATE_RISK;
    // surface: The path of the products a semi-finished product goes into, so that a product made
    // of itself ends the walk
    pub use engine::vat::compensated::MadeInto;
    // surface: The liabilities on an own product supplied untaxed take the purchases with VAT in it
    pub use engine::vat::compensated::PRODUCT_BASE_BY_PURCHASES;
}

/// The conditional supply of п. 198.5 ПКУ
pub mod conditional {
    // surface: Returns the costing request mark of a row whose liabilities come from a use outside
    // the business activity (`ATTR`, `Use::NonBusiness`); the debit is the request's
    pub use engine::vat::conditional::attrs;
    // surface: Returns the attributes of the costing request of a row with the liabilities of a
    // `ConditionalTarget` on the request's debit (for a use outside the business activity, see
    // `attrs`)
    pub use engine::vat::conditional::attrs_for;
    // surface: The `vat_events` event for this use
    pub use engine::vat::conditional::event;
    // surface: `event` of a `ConditionalTarget`
    pub use engine::vat::conditional::event_of;
    // surface: Returns the warning for a row at the rate «Не є об'єктом оподаткування» where goods
    // (or a non-current asset) are sold while lying outside the customs territory (пп. «а» п.
    // 185.1, пп. «а» п. 186.1 ПКУ)
    pub use engine::vat::conditional::goods_abroad_warning;
    // surface: Returns `(base, VAT)` for one row: the base is the cost written off, but not lower
    // than the base entered in the row (п. 189.1 ПКУ)
    pub use engine::vat::conditional::liability;
    // surface: Returns the conditional supply that a costing request carries (`ATTR`), or `None`
    // for an ordinary issue
    pub use engine::vat::conditional::line_of;
    // surface: Returns the whole mark of a costing request (`ATTR`): the line, the target and the
    // debit (`costs_of` gives the purchase price of its parts)
    pub use engine::vat::conditional::mark_of;
    // surface: Returns the goods of the conditional supply of `doc` if its module provides them
    // (`SupplyRows`)
    pub use engine::vat::conditional::supply_rows;
    // surface: What the costing request of a write-off row carries for the calculator
    pub use engine::vat::conditional::ConditionalLine;
    // surface: The calculator of the conditional supply of a module (п. 198.5 «г» ПКУ)
    pub use engine::vat::conditional::ConditionalSupply;
    // surface: The extension point for the goods of a conditional supply (`Many`): the `SupplyRows`
    // of a document type, one per type (a type given twice is D02)
    pub use engine::vat::conditional::ConditionalSupplyRows;
    // surface: Where the liabilities of a marked row are declared
    pub use engine::vat::conditional::ConditionalTarget;
    // surface: The kind of item sold where it lies outside the customs territory
    // (`goods_abroad_warning`)
    pub use engine::vat::conditional::GoodsAbroad;
    // surface: The п. 198.5 ПКУ mark of a row, as stored under `ATTR` of its costing request
    pub use engine::vat::conditional::Mark;
    // surface: A function that returns the goods of a document's conditional supply when they are
    // not the rows of its tables (the fuel above the norm of a waybill, not its refuels)
    pub use engine::vat::conditional::SupplyRows;
    // surface: The kind of use of goods bought with VAT that gives rise to the п. 198.5 ПКУ
    // liabilities
    pub use engine::vat::conditional::Use;
    // surface: The attribute of the costing request of a row that bears the liabilities
    pub use engine::vat::conditional::ATTR;
    // surface: Code of the expense item for compensating liabilities (account 949; пп. «а», «б» п.
    // 198.5, ст. 199 ПКУ)
    pub use engine::vat::conditional::COMPENSATING_ITEM;
    // surface: `event` of the `vat_events` movement of a use not in the business activity
    // (`Use::NonBusiness`)
    pub use engine::vat::conditional::EVENT;
    // surface: Reason type 09, which databases of an earlier release stored in `attrs.reasonType`
    // of a `CONDITIONAL` event to mean an exempt use, before the event `EXEMPT_USE` (`Use::Exempt`)
    // existed
    pub use engine::vat::conditional::EXEMPT_REASON;
}

/// The first-event cover of one contract (ПКУ п. 187.1, 192.1, 192.2)
pub mod cover {
    // surface: The nettings of the debts on `side` of the contracts of `org` through `through` (of
    // one counterparty, and contract, with `only`), in the order of their moments
    pub use engine::vat::cover::nettings;
    // surface: Returns the nettings of one counterparty (and one contract, if given), like
    // `nettings` with `only`, read by the key of its settlements (the counterparty is the first
    // dimension of the register)
    pub use engine::vat::cover::nettings_of_key;
    // surface: Returns whether a return of goods by the counterparty with card `data` on `date`
    // lowers the cover only when the money is refunded
    pub use engine::vat::cover::refund_first;
    // surface: Like `replay`, but reports to `step` the moment of every event and netting, with the
    // cover before and after it
    pub use engine::vat::cover::walk;
    // surface: The state of the first event of one contract (amounts with VAT)
    pub use engine::vat::cover::Cover;
    // surface: A debt on one side settled by a netting (a document of `Cap::DebtOffset`,
    // «Взаємозалік»
    pub use engine::vat::cover::Netting;
    // surface: What settles or moves the debt of a contract without money (`Netting`)
    pub use engine::vat::cover::NettingKind;
}

/// The type 11 tax invoice on the daily totals of retail sales (п. 201.4 ПКУ; п. 12 Порядку № 1307)
pub mod daily_invoice {
    // surface: Returns the lines of the tax invoice of a day for one rate (п. 201.4 ПКУ
    pub use engine::vat::daily_invoice::day_invoice_lines;
    // surface: Returns the VAT at `rate` for a day with sales `sales` and same-day returns
    // `returns` (amounts with VAT)
    pub use engine::vat::daily_invoice::day_vat;
    // surface: Distributes `vat`, the VAT of one rate of a tax invoice of a day, over its lines
    // with VAT `grosses`
    pub use engine::vat::daily_invoice::line_vats;
    // surface: A sale (`qty`, `gross` positive) or a same-day return (negative) of the goods `key`
    // at the price `price` with VAT per unit, of one rate
    pub use engine::vat::daily_invoice::DayCheck;
}

/// What a purchase document says about the input VAT of the goods of one item
pub mod goods_vat {
    // surface: Returns what the document `id` says about the VAT of the goods of `item` it received
    // (see the module docs)
    pub use engine::vat::goods_vat::goods_vat;
    // surface: The goods of an item in a receipt, by the VAT they were bought with (`goods_vat`)
    pub use engine::vat::goods_vat::GoodsVat;
    // surface: The VAT of bought goods is read by the rows of the item
    pub use engine::vat::goods_vat::GOODS_VAT_BY_ROWS;
}

/// The services of a natural person under a civil-law contract, the basis of a tax invoice of type
/// 14 for a nonresident performer (`ContractorAct`)
pub mod contractor {
    // surface: The extension point for the services of a nonresident performer (`Many`): the
    // `ServicesOf` of a document type, one per type (a type given twice is D02)
    pub use engine::vat::contractor::ContractorServices;
    // surface: The services of a nonresident performer in a document; `None` for another document
    pub use engine::vat::contractor::nonresident_services;
    // surface: The services of a nonresident performer that an act accepts
    pub use engine::vat::contractor::NonresidentServices;
    // surface: The services of an act of a nonresident performer (a contribution to
    // `ContractorServices`)
    pub use engine::vat::contractor::ServicesOf;
}

/// The input VAT of a document that is the basis of an incoming tax invoice without being a
/// purchase of its rows (`VatInput`)
pub mod input {
    // surface: Returns the input VAT of `doc` if its module provides it
    pub use engine::vat::input::input_rows;
    // surface: The rows of the input VAT of a document (a contribution to `VatInputRows`)
    pub use engine::vat::input::InputRows;
    // surface: The input VAT of a document
    pub use engine::vat::input::VatInput;
    // surface: The extension point for the rows of the input VAT (`Many`): the `InputRows` of a
    // document type, one per type (a type given twice is D02)
    pub use engine::vat::input::VatInputRows;
}

/// The core's bookkeeping rules for the VAT base over the register `vat_events`, whoever writes it
/// (trade, money, assets, retail, the conditional supplies, the opening balances)
pub mod invariants {
    // surface: Code of the rule that checks the events against the totals of the document
    pub use engine::vat::invariants::VAT_EVENTS_MATCH_DOCUMENT_TOTALS;
    // surface: Code of the rule that checks the rate on the date
    pub use engine::vat::invariants::VAT_RATE_VALID_ON_DATE;
}

/// Decides which accounts carry the VAT liability of a supply
pub mod liability {
    // surface: Returns the liability entry of an advance received (or of goods handed over to a
    // commission agent
    pub use engine::vat::liability::advance;
    // surface: Returns the VAT of the advance part `part` of a payment `total` with the VAT `vat`
    // at the rate `rate`
    pub use engine::vat::liability::advance_part_vat;
    // surface: Returns the covered VAT of every line `(rate code, amount with VAT, VAT)` of a
    // supply in hryvnias whose amount `total_cur` (contract currency) is offset against an advance
    // by `offset_cur`
    pub use engine::vat::liability::covered_by_advance_lines;
    // surface: Returns the covered VAT of every line `(rate code, amount with VAT, VAT)` of a
    // supply valued by `valuation` (`document_valuation`), of which an advance of the first event
    // covers the part `offset_cur` (in the currency of the contract)
    pub use engine::vat::liability::covered_by_advance_valued;
    // surface: Moves to 641 the liability `entry` (Дт <949 / revenue> Кт 643) of an event that is
    // never offset against an advance
    pub use engine::vat::liability::direct;
    // surface: Returns the advance of a contract before `before`: the payments ahead of the
    // supplies (`super::cover::Cover::advance`), whose VAT is already on 641
    pub use engine::vat::liability::first_event_advance;
    // surface: Returns the part of the buyer's money `gross` (with VAT), credited to the seller's
    // account by a payment agent, that is a new first event (п. 187.1 «а» ПКУ)
    pub use engine::vat::liability::first_event_of_credit;
    // surface: Returns the part of a payment `gross` (with VAT) of the buyer that is a new first
    // event (п. 187.1 ПКУ), under a contract whose supply is ahead of its revenue
    pub use engine::vat::liability::first_event_of_payment;
    // surface: Returns the part of a supply `gross` (with VAT) under a contract that is a new first
    // event (п. 187.1 ПКУ)
    pub use engine::vat::liability::first_event_part;
    // surface: Returns the part of a return of goods of `gross` (with VAT) that frees money paid
    // for them (the part of the payments above the remaining shipments,
    // `super::cover::Cover::give_back`)
    pub use engine::vat::liability::freed_by_return;
    // surface: Returns whether a tax document (a tax invoice, an increasing adjustment) books the
    // liability itself, which is the case only under `Scheme::TaxInvoice`
    pub use engine::vat::liability::invoice_books_liability;
    // surface: Whether liabilities waiting for their tax invoice sit on the credit of 643 (the
    // compensating liabilities before the consolidated tax invoice of type 08)
    pub use engine::vat::liability::pending_on_643;
    // surface: Returns the part of a refund of `gross` to a buyer that decreases the first event of
    // the contract (п. 192.1 ПКУ), that is, how much the refund lowers the cover
    // (`super::cover::Cover::pay`), and whether it takes the whole advance of the cover (for the
    // transition of the VAT of a refunded advance)
    pub use engine::vat::liability::refund_decrease;
    // surface: Returns the part of a return of goods of `gross` (with VAT) that decreases the first
    // event of the contract (п. 192.1 ПКУ)
    pub use engine::vat::liability::return_decrease;
    // surface: Returns whether the liability that a recipient charges on the services of a
    // nonresident (a tax invoice of type 14, п. 208.2 ПКУ) is booked Дт 644 Кт 641 on the date of
    // the invoice
    pub use engine::vat::liability::reverse_charge_on_644;
    // surface: Returns the VAT of the part `part` of an amount `total` that carries the VAT `vat`
    // (the advance part of a payment, the advance offset of a shipment)
    pub use engine::vat::liability::share;
    // surface: Returns the VAT entries of a supply line
    pub use engine::vat::liability::supply;
    // surface: Returns the advance of a contract whose VAT is on the debit of 643 before `before`,
    // for the cases where it may be smaller than the advance of the settlements
    pub use engine::vat::liability::vat_advance;
    // surface: Returns the id of the seeded tax «ПДВ», the subconto of 641 (`None` if the database
    // does not have it)
    pub use engine::vat::liability::vat_tax_id;
    // surface: The VAT that a supply closes on 643 against its revenue («закриває залишком»)
    pub use engine::vat::liability::AdvanceVat;
    // surface: The VAT of a contract's advance as the settlements hold it just before a supply, and
    // the advance itself in the currency of the contract
    pub use engine::vat::liability::AdvanceVatBalance;
    // surface: The code of the seeded tax «ПДВ» (the subconto of 641)
    pub use engine::vat::liability::VAT_TAX;
}

/// The compensating liabilities of п. 198.5 ПКУ that waited for the tax invoice of a purchase, when
/// the document of the use can no longer be reposted
pub mod locked_pending {
    // surface: The first open day for the liabilities of a registration on `registered`: the day
    // after the lock date when the registration is in the locked period, else the registration
    pub use engine::vat::locked_pending::charge_date;
    // surface: The lock date of `org` (documents dated on or before it are read-only)
    pub use engine::vat::locked_pending::lock_date;
    // surface: Returns the waiting parts of the untaxed uses of `items` bought by `purchase` that
    // were stored without the credit (posted before the registration), in documents dated not later
    // than the lock date of `org`
    pub use engine::vat::locked_pending::parts;
    // surface: Books the liabilities of `parts` on `date` into `set` of the tax invoice's
    // registration (`doc_type`, `number`, used in the text)
    pub use engine::vat::locked_pending::post;
    // surface: Returns the warning of a registration that charged the liabilities of `parts` (`vat`
    // in all) on `date` for the registration on `registered`
    pub use engine::vat::locked_pending::warning;
    // surface: A part of an untaxed use of the goods of a purchase that waited for its tax invoice,
    // in a document that the lock date prevents from being reposted
    pub use engine::vat::locked_pending::LockedPart;
}

/// VAT of an amount by a rate code
pub mod math {
    // surface: Returns the VAT of the lines of a document, each line `(rate code, amount)`, in
    // their order
    pub use engine::vat::math::by_lines;
    // surface: Distributes a known VAT of one rate code (the change of the VAT of a document,
    // before less after) over the amounts of the lines of that rate by the largest remainder of
    // their `amount × rate` (or `amount × rate / (1 + rate)`)
    pub use engine::vat::math::distribute;
    // surface: How the amounts of the lines of a document relate to their VAT: without it (the VAT
    // on top) or with it (the VAT included)
    pub use engine::vat::math::LinesBase;
}

/// The minimum VAT base of a supply (п. 188.1 ПКУ)
pub mod min_base {
    // surface: Adds `(base, VAT)` to the liabilities of a rate
    pub use engine::vat::min_base::add;
    // surface: Returns the mark of a costing request for a line compared with its base (`ATTR`);
    // `exempt` is the exemption chosen in the row (`EXEMPT_REASONS`, `""` for none)
    pub use engine::vat::min_base::attrs;
    // surface: Writes the entries Dt 949 Ct 643 and the events `EVENT` of the liabilities by rate
    // of the document `doc` with the buyer `cp` under `contract`
    pub use engine::vat::min_base::book;
    // surface: Books a `CoverLiability` on its date
    pub use engine::vat::min_base::book_cover;
    // surface: `book` on the expense of the booking (`MinBaseBooking::expense`)
    pub use engine::vat::min_base::book_with;
    // surface: Returns the write-down to net realisable value that an expense movement of `stock`
    // carried away (`WRITEDOWN`, written by the provider of the costing protocol), or zero if there
    // is none
    pub use engine::vat::min_base::carried_writedown;
    // surface: Returns the base that a goods line may not go below (п. 188.1 абз. 2 ПКУ)
    pub use engine::vat::min_base::comparison_base;
    // surface: Returns how corrections of their cost change the liabilities for one document's
    // goods (`CoverLiability`), in date order
    pub use engine::vat::min_base::cover_liabilities;
    // surface: Returns whether the minimum base applies to the supplies of `org` on `date`, which
    // is the case when the organization is a VAT payer
    pub use engine::vat::min_base::enabled;
    // surface: The rows of goods of a document supplied below their minimum base (`ExcessLine`), in
    // the order of the document
    pub use engine::vat::min_base::goods_excess;
    // surface: Returns the liabilities of the goods of one document by rate
    pub use engine::vat::min_base::goods_liabilities;
    // surface: Returns the tax liabilities on the difference of one line, `(base difference, VAT)`,
    // when the cost written off exceeds the base and the line bears VAT and claims no exemption
    pub use engine::vat::min_base::line_liability;
    // surface: Returns the line a costing request carries (`ATTR`), or `None` for an issue without
    // the check
    pub use engine::vat::min_base::line_of;
    // surface: Adds the mark `ATTR` to the other attributes of a costing request (a request that a
    // valuation built: a transfer to a commission agent)
    pub use engine::vat::min_base::mark;
    // surface: Returns the documents with costing requests marked with `attrs` at the `stock` keys
    // among `keys`, from `from` on
    pub use engine::vat::min_base::recorders_of_keys;
    // surface: The purchase price of the goods each row of a posted document issued, by the line of the
    // row: the cost plus the write-down it carried, of all the parts for a set
    pub use engine::vat::min_base::row_prices;
    // surface: The liabilities by VAT rate: rate → (base difference, VAT)
    pub use engine::vat::min_base::ByRate;
    // surface: The excess of the minimum base over the price of one row of goods: the item, the
    // quantity, the rate, the base and the VAT
    pub use engine::vat::min_base::ExcessLine;
    // surface: What `book_with` books: the liabilities by rate, the expense they go to, the parties
    // of the supply, the sign (−1 — a return) and the supply a reversal belongs to
    pub use engine::vat::min_base::MinBaseBooking;
    // surface: The expense that the liabilities of the minimum base are booked on
    pub use engine::vat::min_base::MinBaseExpense;
    // surface: What a costing request carries for the check
    pub use engine::vat::min_base::MinBaseLine;
    // surface: The calculator of the minimum base for the documents of a module (п. 188.1 ПКУ)
    pub use engine::vat::min_base::MinBaseSupply;
    // surface: The ordinary price of an item (п. 188.1 абз. 2 ПКУ
    pub use engine::vat::min_base::OrdinaryPrice;
    // surface: The `event` value of the `vat_events` movement for the liabilities on the difference
    pub use engine::vat::min_base::EVENT;
    // surface: The exemptions from the minimum base that a row can claim
    pub use engine::vat::min_base::EXEMPT_REASONS;
    // surface: The code of the expense item for the liabilities on the difference (account 949)
    pub use engine::vat::min_base::EXPENSE_ITEM;
    // surface: Name of the expense item `EXPENSE_ITEM`
    pub use engine::vat::min_base::EXPENSE_ITEM_NAME;
}

/// Decides whether money paid under a contract is a first event for VAT, and of which direction
pub mod payment {
    // surface: Returns the open advance of a contract by rate before `before`, as `(rate code,
    // amount)` lines for `vat_by_rates`
    pub use engine::vat::payment::advance_lines;
    // surface: What the buyer's money under `contract` is for the first event of `org` on `date`:
    // a taxed supply, an exempt one, or no first event
    pub use engine::vat::payment::buyer_money;
    // surface: Returns the document whose goods a payment of `counterparty` on `side` pays for
    pub use engine::vat::payment::paid_base;
    // surface: Returns the document whose goods a payment pays for, with the rates that the payment
    // charged
    pub use engine::vat::prior_invoice::paid_goods;
    // surface: The payment of an invoice written before the registration as a VAT payer charges the
    // VAT of the goods to come
    pub use engine::vat::prior_invoice::INVOICE_BEFORE_REGISTRATION;
    // surface: The direction of the `vat_events` `PAYMENT` event for money paid (or refunded) on
    // the `side` of a contract on `date` by the organization `org`
    pub use engine::vat::payment::payment_direction;
    // surface: The VAT of a payment (the only way to a `PaidVat`): what the money pays for, in this
    // order
    pub use engine::vat::payment::resolve;
    // surface: Returns the rate of an item row
    pub use engine::vat::payment::row_rate;
    // surface: Returns the weight of an item row of a document among its rows: its total with VAT,
    // or else its amount, or else price × quantity, or else one
    pub use engine::vat::payment::row_weight;
    // surface: Splits by rate the amount `amount` paid for the goods `lines` (`goods_lines`)
    pub use engine::vat::payment::vat_by_rates;
    // surface: What the money of a buyer is for VAT when it reaches the seller
    pub use engine::vat::payment::BuyerMoney;
    // surface: The source of the lines for the VAT of a payment (`resolve`)
    pub use engine::vat::payment::PaidSource;
    // surface: The advance moved to another contract takes the subject of the supply under it
    pub use engine::vat::payment::ADVANCE_MOVE_CHANGES_SUBJECT;
    // surface: The start of the VAT of an overpayment credited by hand to the next supply
    pub use engine::vat::payment::OVERPAYMENT_CREDITED_BY_HAND;
    // surface: The VAT of a payment by rate, a value that witnesses the rule: only `resolve`
    // creates it
    pub use engine::vat::payment::PaidVat;
    // surface: The input of `resolve`: the money document, the side, the party and whether it is a
    // refund
    pub use engine::vat::payment::PaymentQuery;
    // surface: One rate of a payment split by the goods it pays for: the part of the payment and
    // its VAT
    pub use engine::vat::payment::RatePart;
}

/// The role of a VAT entry: what an entry on 641 «Розрахунки за податками» (subconto «ПДВ»), 643
/// «Податкові зобов'язання» or 644 «Податковий кредит» is for the VAT return
pub mod role {
    // surface: The part of the VAT return a role is a line of
    pub use engine::accounting::vat::role::DeclarationPart;
    // surface: Reads the roles of stored entries (see the module documentation), with the documents
    // of the entries and the id of the tax «ПДВ» read once
    pub use engine::accounting::vat::role::RoleReader;
    // surface: Where the role of an entry comes from (`RoleReader::role`)
    pub use engine::accounting::vat::role::RoleSource;
    // surface: The kinds of an entry side that the registry of shapes distinguishes
    pub use engine::accounting::vat::role::SideKind;
    // surface: The role of an entry, with the date that determines the return period it belongs to
    pub use engine::accounting::vat::role::VatPosting;
    // surface: The role of an entry of VAT (see the module documentation)
    pub use engine::accounting::vat::role::VatPostingRole;
}

/// The core's view of a supply document
pub mod supply {
    // surface: The УКТЗЕД code of a fixed asset for the tax invoice of its sale or return (from its
    // card, «Код УКТ ЗЕД»; if blank it is unknown, and the tax invoice warns)
    pub use engine::vat::supply::asset_code;
    // surface: The rate entered on the card of an item (`None` if blank), read strictly: a stored
    // code that is not a rate is an error naming the card
    pub use engine::vat::supply::card_rate;
    // surface: Whether the document type is a disposal of non-current assets
    // (`SellerCap::DisposesOfAssets`)
    pub use engine::vat::supply::disposes_of_assets;
    // surface: An item's code for a tax invoice row
    pub use engine::vat::supply::item_code;
    // surface: The supply lines of the item rows in the tables `tables` of a document (all its
    // tables if `tables` is empty)
    pub use engine::vat::supply::item_lines;
    // surface: Whether the document type is a seller (`SellerCap::Sells`)
    pub use engine::vat::supply::sells;
    // surface: Makes the type a seller with `caps` that gives its supply lines to the tax invoices
    // (`SupplyLines`)
    pub use engine::vat::supply::supply_lines;
    // surface: The totals of the supply document `doc` in `currency`, the currency of its contract
    // (a document under a foreign-currency contract has its amounts in that currency)
    pub use engine::vat::supply::supply_totals;
    // surface: What the line of the primary document says about the quantity it supplies
    pub use engine::vat::supply::LineChange;
    // surface: A capability of the seller a type declares with the lines of its supply
    // (`TypedDocDecl::supply_lines`)
    pub use engine::vat::supply::SellerCap;
    // surface: One line of a supply of goods or services as the tax invoice states it (п. 201.1
    // «е», «є», «і» ПКУ; Порядок № 1307 п. 16, графи 3–12)
    pub use engine::vat::supply::SupplyLine;
    // surface: A core port: the supply lines of a document type that writes the events `SHIPMENT`,
    // `RETURN` or `PRICE_INCREASE` of `vat_events`
    pub use engine::vat::supply::SupplyLines;
    // surface: The function that returns a document type's supply lines
    // (`SupplyLines::supply_lines`)
    pub use engine::vat::supply::SupplyLinesFn;
    // surface: The extension point for supply lines (`Many`): one function per document type
    pub use engine::vat::supply::SupplyLinesOf;
    // surface: The totals that every supply document has: the amount with VAT and the VAT (zero if
    // absent, like the totals of a document without rows)
    pub use engine::vat::supply::SupplyTotalsView;
}

/// The column «VIN / IMEI» of an earlier release, in the databases that hold its codes
pub mod retired_unit_codes {
    // surface: Whether a row of an adjustment corrects a row of the tax invoice, so that its codes
    // (of the units returned) are not those of the new row
    pub use engine::vat::retired_unit_codes::corrects_a_row;
    // surface: Drops the codes of a row, kept elsewhere
    pub use engine::vat::retired_unit_codes::drop_codes;
    // surface: Moves the codes of a row of a tax invoice or of an adjustment into its description
    pub use engine::vat::retired_unit_codes::to_description;
}

/// The VAT treatment of an operation: one rule for every module, on two independent axes
pub mod treatment {
    // surface: Whether the counterparty of the document (its deal party
    pub use engine::vat::treatment::counterparty_vat_payer;
}
