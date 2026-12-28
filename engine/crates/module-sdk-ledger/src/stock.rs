//! «Запаси» — the stock service of the accounting core (service `stock`): what every module that
//! receives, moves or issues goods shares, in one place

// surface: The attributes of a movement that concern provisional units and their corrections:
// `PROVISIONAL`, `COVER_UNITS`, `COVER_COST`, `STORNO`; `None` if it has none of them
pub use engine::stock::chain_attrs;
// surface: The target of a request
pub use engine::stock::cost_target;
// surface: The estimated cost of issuing the rows of `table` of a document (columns `item`, `qty`)
// from `warehouse` one after another at `stock_moment`, by the `CostingProvider` provider
pub use engine::stock::estimate_issues;
// surface: The accounts of goods (stock, cost, revenue) under a policy: the options of `POLICY_KEY`
// or the defaults of the chart
pub use engine::stock::goods_accounts;
// surface: Accounts of an item under an accounting policy (Інструкція до Плану рахунків, наказ
// Мінфіну № 291)
pub use engine::stock::item_accounts;
// surface: The arrival moment and carried write-down of a transfer receipt (from its attributes
// `ARRIVED`, `WRITEDOWN`)
pub use engine::stock::lot_attrs;
// surface: The method of valuing the issues of an item for an organization on a date: that of the
// nearest of its groups that the accounting policy names, else that of the whole stock
pub use engine::stock::method_of;
// surface: The methods of an accounting policy: the one of the whole stock and those of the named
// groups; `of_item` gives that of an item
pub use engine::stock::ItemMethods;
// surface: `negative_cover_warnings` under every row of `table` of a document that brings its goods
// to `warehouse` (`item` is the name of the item column of the row type, `table_label` the name of
// the table in the messages)
pub use engine::stock::negative_cover_row_warnings;
// surface: The warehouse a new document of goods takes when the accountant has chosen none: named
// in the card of the organization, or the only one
pub use engine::stock::default_warehouse;
// surface: `default_warehouse` among the warehouses of one kind, for a document that takes no other
pub use engine::stock::default_warehouse_of;
// surface: The side of the deal a document of goods is on: goods bought or goods sold
pub use engine::stock::WarehouseSide;
// surface: The drill-down to the card of `item` in `warehouse` of `org` over `from`–`to`; `None` if
// no module of the application keeps the card
pub use engine::stock::stock_card;
// surface: The moment at which a document "looks at" stock
pub use engine::stock::stock_moment;
// surface: The subconto values of an account for a key
pub use engine::stock::stock_subs;
// surface: The witness that `doc` may receive goods into a shop: `None` when its type does not
// declare `Cap::StoreReceipt`
pub use engine::stock::store_receipt_doc;
// surface: The declaration of a valued register by its code (`stock` is always valued)
pub use engine::stock::valued_register;
// surface: The valued registers of an application, in declaration order (`stock` first; without the
// core, `stock` alone)
pub use engine::stock::valued_registers;
// surface: Flags the attributes of a costing request with `OFF_BALANCE`, keeping the attributes
// already there
pub use engine::stock::with_off_balance;
// surface: Where the cost of an issue goes besides the expense of its key
pub use engine::stock::CostTarget;
// surface: The provider of the costing protocol (`app.provide::<dyn CostingProvider>(…)`, one
// module of the application)
pub use engine::stock::CostingProvider;
// surface: The value of `COVER_COST`: the units of the issue's own shortage that a receipt covered,
// and their provisional cost
pub use engine::stock::CoverCost;
// surface: A derived GL entry in canonical form (for diffs)
pub use engine::stock::EntryRow;
// surface: A value estimated by the fill of a document at its moment, not a figure from the books:
// the cost of issuing a row of a draft (`estimate_issues`)
pub use engine::stock::Estimated;
// surface: The attribute `receiveAs.fixed` (`FixedSpec`): `{"amount", "lossAccount", "lossSub",
// "incomeAccount", "incomeSub"}` (each subconto holds up to three ids, `null` for none)
pub use engine::stock::FixedAttr;
// surface: A receipt at a fixed amount (`receiveAs.fixed`): the surplus of a regrading, received at
// its accounting price against the shortage it offsets (Положення № 879, розд
pub use engine::stock::FixedSpec;
// surface: The debit side of an issue at cost: the account and its subconto by kind
pub use engine::stock::GlSide;
// surface: An issue of a receipt valued by issues (`Valuation::ReceiptOfIssues`): what is issued
// and the returnable waste it yields
pub use engine::stock::Input;
// surface: The returnable waste of an issue (МР № 2 п. 2.13
pub use engine::stock::Less;
// surface: Returnable waste received at a fixed amount on a separate key and account
pub use engine::stock::LessSpec;
// surface: The location in a valued register that a costing request writes off from
pub use engine::stock::Loc;
// surface: A derived movement in canonical form (for diffs)
pub use engine::stock::MovRow;
// surface: A document type that moves the stock of the core is a legal operation for both rules of
// its mirror
pub use engine::stock::MovesStock;
// surface: An issue that took units beyond the stock of a key, not covered yet
// (`CostingProvider::open_shortages`)
pub use engine::stock::OpenShortage;
// surface: A part received from an issue that is split (`Valuation::Split`): it takes the share of
// the cost that its weight gives
pub use engine::stock::Part;
// surface: A place of a valued register in an attribute of a costing request: `{"register": …,
// "location": […]}`
pub use engine::stock::PlaceAttr;
// surface: The attribute `RECEIVE_AS` of an issue: the place and the product received, the quantity
// this issue brings in and the amount the document adds
pub use engine::stock::ReceiveAttr;
// surface: A receipt valued by the issue (`attrs.receiveAs`, `super::Valuation::ReceiptOfIssues`)
pub use engine::stock::ReceiveSpec;
// surface: The port of shops at sale prices (provided by the retail module)
pub use engine::stock::RetailPricing;
// surface: Attribute of an issue whose cost several items of the same document share by weights
pub use engine::stock::SPLIT_INTO;
// surface: An issue received as several items (`attrs.splitInto`, `super::Valuation::Split`)
pub use engine::stock::SplitSpec;
// surface: A part of a split issue as the calculator reads it (`SplitSpec`)
pub use engine::stock::SplitPart;
// surface: A shop kept at sale prices on a warehouse
pub use engine::stock::SaleStore;
// surface: One goods line received into a shop at sale prices by a document of another module
pub use engine::stock::ShopLine;
// surface: An item's stock account (Інструкція № 291
pub use engine::stock::StockAccount;
// surface: Stock accounts of an organization on a date
pub use engine::stock::StockAccounts;
// surface: The extension point of the card (`Optional`): the drill-down of the report's module
pub use engine::stock::StockCard;
// surface: A field of the warehouse card and the values of it that mean a place that is not a
// warehouse of goods
pub use engine::stock::SpecialPlace;
// surface: The extension point (`Many`) for the places that are records of «Склади» but not
// warehouses of goods: a document never takes such a place by itself
pub use engine::stock::SpecialPlaces;
// surface: What `StockCard` takes: the drill-down to the card
pub use engine::stock::StockCardDrill;
// surface: A costing key: the register, its location and the item (the organization is fixed per
// run)
pub use engine::stock::StockKey;
// surface: A `stock` movement being built
pub use engine::stock::StockMove;
// surface: A place of a valued register with the account that keeps it: the warehouse of `stock` on
// a stock account, a commission agent on 283, a processor on 206
pub use engine::stock::StockPlace;
// surface: Goods received into a shop at sale prices by one document (`RetailPricing::receipt`)
pub use engine::stock::StoreReceipt;
// surface: A document of another module that may receive goods into a shop at sale prices, because
// its type declares `Cap::StoreReceipt` (a value-witness)
pub use engine::stock::StoreReceiptDoc;
// surface: What a document asks the provider of the costing protocol to value
pub use engine::stock::Valuation;
// surface: `set.value(v)`: the requests of a valuation (`MovementSet::cost` of each)
pub use engine::stock::ValueExt;
// surface: Where the parts of a valued register are
pub use engine::stock::ValuedLayout;
// surface: The declaration of a valued register: the register, its location dimensions, the item,
// the batch and the resources of quantity and amount
pub use engine::stock::ValuedRegister;
// surface: The extension point of the valued registers (`Many`)
pub use engine::stock::ValuedRegisters;
// surface: Attribute of a `stock` movement that corrects the cost of a batch received by another
// document (the actual cost of production): that document
pub use engine::stock::ADJUSTS_RECORDER;
// surface: Attribute of a transfer receipt the provider writes: the moment the goods arrived at the
// enterprise (`{"date", "seq"}`), kept from the layer they left (НП(С)БО 9 п. 20)
pub use engine::stock::ARRIVED;
// surface: Attribute of a request that issues one batch first (a return to the supplier of a
// receipt): the batch (the receipt document)
pub use engine::stock::BATCH;
// surface: Source code of the movements and entries the costing calculator writes (the issues of
// `stock` at cost and their entries)
pub use engine::stock::COSTING;
// surface: The month closing milestone that the provider's step completes when the cost of the
// month is final (`ClosingStep::completes`)
pub use engine::stock::COSTING_CLOSED;
// surface: Attribute of a `COVER_OF` movement of a receipt that covered the issue's own shortage:
// the units covered and their provisional cost, `{"qty", "provisional"}`
pub use engine::stock::COVER_COST;
// surface: Attribute of a movement that the provider writes when a receipt covers units that an
// issue took beyond the stock
pub use engine::stock::COVER_OF;
// surface: The same correction on the key that received the issued goods (a transfer, a receipt
// valued by the issue): it changes the cost of what is there (an event of that key)
pub use engine::stock::COVER_TO;
// surface: Attribute of a `COVER_TO` movement
pub use engine::stock::COVER_UNITS;
// surface: Attribute of a customer-return request: the credit subconto of the entry
pub use engine::stock::CR_SUB;
// surface: Stock account of goods without an item card (the default of Наказ 291 for goods)
pub use engine::stock::DEFAULT_STOCK;
// surface: Attribute of an issue request whose debit is a currency account
pub use engine::stock::DR_CURRENCY;
// surface: The key of the fixed amount of a receipt in `super::RECEIVE_AS` (`FixedAttr`)
pub use engine::stock::FIXED;
// surface: 285 «Торгова націнка»
pub use engine::stock::MARKUP;
// surface: Attribute of a request whose written-off cost is a shortage or a spoilage loss before
// the culprits are found
pub use engine::stock::OFF_BALANCE;
// surface: Attribute that the provider writes on a transfer receipt (or on the product of a receipt
// valued by its issue)
pub use engine::stock::PROVISIONAL;
// surface: Attribute of an issue whose cost is received as another item by the same document (the
// products of processing)
pub use engine::stock::RECEIVE_AS;
// surface: 282 «Товари в торгівлі»: goods of a shop at sale prices
pub use engine::stock::RETAIL_GOODS;
// surface: Attribute of a request that *receives* goods returned by a customer, at the cost of the
// document that issued them (the sale)
pub use engine::stock::RETURN_OF;
// surface: Attribute of a request that revalues the stock to its net realisable value (П(С)БО 9 п.
// 24–28)
pub use engine::stock::REVALUE;
// surface: Code of the register of goods at cost
pub use engine::stock::STOCK;
// surface: The declaration of `stock`: warehouse × item × batch
pub use engine::stock::STOCK_VALUED;
// surface: Attribute of a correction (`COVER_OF`, `COVER_TO`) that the books record as a red
// reversal of the cost (`true`)
pub use engine::stock::STORNO;
// surface: Attribute of a transfer request: the warehouse that receives the issued layers at their
// cost, keeping the moment they arrived at the enterprise (НП(С)БО 9 п. 20)
pub use engine::stock::TRANSFER_TO;
// surface: Attribute of a transfer receipt the provider writes: the write-down to net realisable
// value the goods carry (П(С)БО 9 п. 28), handed over with them
pub use engine::stock::WRITEDOWN;

/// The accounts of an item by its kind
pub mod accounts {
    // surface: The policy section with the accounts of goods and services
    pub use engine::stock::accounts::POLICY_KEY;
}

/// The cost of an issue and its later corrections, for an amount computed from the cost
pub mod cost_steps {
    // surface: `Calculator::before_repost` of a calculator that follows the steps: which charges of
    // later receipts the rows of the document have
    pub use engine::stock::cost_steps::before_repost;
    // surface: The steps of the cost of the rows a document issued: the issue, then each correction
    // by a receipt that covered its shortage, at the date of the receipt
    pub use engine::stock::cost_steps::cost_steps;
    // surface: The documents whose amounts a change of the keys of the valued registers may change
    pub use engine::stock::cost_steps::recorders_of_keys;
    // surface: `Calculator::verify` of a calculator that follows the steps, with its changed rule
    pub use engine::stock::cost_steps::verify;
    // surface: A change of the cost of a document at one moment
    pub use engine::stock::cost_steps::CostStep;
    // surface: What the former rule did with a cheaper receipt of a period closed before the update
    pub use engine::stock::cost_steps::FormerReversal;
    // surface: The cost of the rows of a document, by the line of the costing request
    pub use engine::stock::cost_steps::RowCosts;
}

/// The purchase costs of goods entered after their sale, for a customer return
pub mod late_costs {
    // surface: Whether an organization has a document that enters costs of batches on a date or
    // later
    pub use engine::stock::late_costs::entered_from;
    // surface: The purchase costs of an item booked before a moment on the goods a sale had already
    // sold: the part of the cost of the sale that its own rows do not have
    pub use engine::stock::late_costs::late_costs;
    // surface: The rule «a customer return takes its share of the purchase costs entered between
    // the sale and the return», with its start date in a database of an earlier release
    pub use engine::stock::late_costs::RETURN_LATE_COSTS;
}

/// Splits a change in the cost of the goods of a receipt (a price change in a receipt row by
/// «Коригування надходження»
pub mod batch_split {
    // surface: Splits `total` in proportion to `weights` (the amounts, quantities or weights of the
    // rows of «Додаткові витрати на придбання»)
    pub use engine::stock::batch_split::allocate;
    // surface: Where the amount of `line` is now, by the rule of the core (`follow`, the same as
    // «Коригування надходження»)
    pub use engine::stock::batch_split::cost_parts;
    // surface: Splits the change `change` for `qty` units of `item` from the receipt `receipt` (its
    // batch on `warehouse`) by where the goods are on the date of the change document `doc`
    // (`Lies`, see the module documentation)
    pub use engine::stock::batch_split::follow;
    // surface: The rows that move the share of `line` that has gone or moved to where it is now
    // (`cost_parts`
    pub use engine::stock::batch_split::share_rows;
    // surface: The amount of `parts` that cannot follow the goods: gone in an earlier year, or by
    // an issue whose account cannot take it (it is booked to other operating expenses, 949)
    pub use engine::stock::batch_split::unfollowed;
    // surface: An amount without quantity that a document debits to a receipt's batch on one stock
    // key
    pub use engine::stock::batch_split::BatchCostLine;
    // surface: A document type that debits amounts without quantity to the batches of receipts
    // (`BatchCostLine`)
    pub use engine::stock::batch_split::BatchCostSource;
    // surface: The point of the document types of other modules that type costs to batches (`Many`
    pub use engine::stock::batch_split::BatchCosts;
    // surface: What a document is to the split: a sale (its issues reverse the cost of sales), and
    // an account a register keeps (an issue to it cannot take the change)
    pub use engine::stock::batch_split::Judge;
    // surface: Where a part of a batch's cost change is now (every part has the sign of the change)
    pub use engine::stock::batch_split::Lies;
}

/// `stock`: goods in warehouses at cost, with quantity and amount per warehouse, item and batch
pub mod register {
    // surface: A record of the `stock` register: goods in warehouses at cost, with the quantity and
    // the amount per warehouse, item and batch
    pub use engine::stock::register::StockRecord;
    // surface: Code of the register of goods at cost
    pub use engine::stock::register::STOCK;
}

/// Shops kept at sale prices
pub mod retail {
    // surface: The shop at sale prices on a warehouse, through the port (`None` if it is not a shop
    // or no module of the application keeps shops at sale prices)
    pub use engine::stock::retail::sale_store;
}

/// The valuation storage of the stock service
pub mod store {
    // surface: All derived entries of an organization by `(recorder, line)`
    pub use engine::stock::store::all_derived_entries;
    // surface: All derived movements of an organization (of every valued register) by `(recorder,
    // line)`
    pub use engine::stock::store::all_derived_movements;
    // surface: The keys that the receipts of one moment corrected, with the covering documents
    pub use engine::stock::store::correction_receivers;
    // surface: `cover_recorders`, read once for the calculators of one call
    // (`DerivedTx::memo_recorders`)
    pub use engine::stock::store::cover_recorders_shared;
    // surface: Derived entries of one request line, in insertion order
    pub use engine::stock::store::derived_entries;
    // surface: The derived movements of a document (of every valued register) by its lines
    pub use engine::stock::store::document_derived_movements;
    // surface: Derived movements of one request line (of every valued register), in insertion order
    pub use engine::stock::store::derived_movements;
    // surface: The earliest moment in an organization's valued register data
    pub use engine::stock::store::earliest_moment;
    // surface: The quantity and amount of `item` that the costing calculator wrote off from `stock`
    // by the document `recorder` (its derived expenses) before `before`
    pub use engine::stock::store::issued_cost;
    // surface: The quantity and amount of `item` that a document brought to `stock` before `before`
    pub use engine::stock::store::received_cost;
    // surface: The stored movements of a key with `lower <= moment < upper` (both optional),
    // excluding the movements of `exclude` (a document being edited), in the order of the moments
    // and the rows
    pub use engine::stock::store::key_movements;
    // surface: A movement `key_movements` gives, for the signature of a helper that classifies it
    pub use engine::stock::store::KeyMovement;
    // surface: The requests of a key at or after `lower` (typed reads of the platform), for the
    // provider that replays them with the movements (`key_movements`)
    pub use engine::stock::store::key_requests;
    // surface: Every key of an organization (of every valued register) that has movements or
    // costing requests
    pub use engine::stock::store::keys;
    // surface: `(recorder, line)` of derived movements or entries at or after `from` whose costing
    // request no longer exists (only possible after an interrupted or foreign change)
    pub use engine::stock::store::orphan_derived;
    // surface: Customer-return requests (`super::costing::RETURN_OF`, the column `return_of`) of an
    // organization by the document they return goods of: the key and the moment of each
    pub use engine::stock::store::returns_by_issue;
    // surface: The layouts of the valued registers of the application (`stock` and those of the
    // modules), with their definitions
    pub use engine::stock::store::Layouts;
}

/// The valuation protocol of any valued register: what a document asks the provider of the costing
/// protocol to value
pub mod valuation {
    // surface: The costing requests of a valuation
    pub use engine::stock::valuation::requests;
}

/// The parts of the stock of an item by the input VAT of its purchase, for a place a module keeps
/// outside the register `stock` (a shop at sale prices)
pub mod vat_parts {
    // surface: The kind of an issue, which decides the parts it takes (`StockParts::issue`)
    pub use engine::stock::vat_parts::IssueKind;
    // surface: A pool of an item's stock: what its goods were bought as, and what decides their
    // liabilities at a use
    pub use engine::stock::vat_parts::Pool;
    // surface: The parts of one item's stock with their purchase price
    pub use engine::stock::vat_parts::StockParts;
    // surface: What an issue took: per pool, and the shortage
    pub use engine::stock::vat_parts::Taken;
}
