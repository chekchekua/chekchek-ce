//! The catalogs of the core: their data, codes and predefined items

// surface: Whether a nonresident counterparty (`counterparty.nonresidentKind`) is a «фізична особа»
// under п. 3 пп. 19 розд
pub use engine::accounting::catalogs::NonresidentKind;
// surface: the fields of a tax card as a draft holds them
pub use engine::accounting::catalogs::TaxDataDraft;
// surface: The budget revenue classification code for VAT on goods produced in Ukraine (наказ
// Мінфіну від 14.01.2011 № 11; the code in force since 2016)
pub use engine::accounting::catalogs::VAT_BUDGET_CODE;
// surface: The single-line form of the address in the field `key` of a card (print, XML `HLOC`,
// messages): an old line as is, the parts by their presentation; `""` if blank
pub use engine::core_catalogs::address_text;
// surface: `contract_caption` of a contract card (`contract`): its name, number and date
pub use engine::core_catalogs::contract_caption_of;
// surface: The error text of a contract of the wrong kind for a side (the texts of the built-in
// kinds; a module kind joins the list)
pub use engine::core_catalogs::contract_kind_message;
// surface: A `contract` field bound to the counterparty field `cp_field` of the same form and to
// the contract kinds `kinds` (strict), filled in when exactly one contract fits (`autoFill`)
pub use engine::core_catalogs::contract_ref;
// surface: A counterparty's country from its card data: a nonresident's alpha-2 code (`country`),
// Ukraine for a resident (every other kind)
pub use engine::core_catalogs::counterparty_country;
// surface: The counterparty of a party named in a foreign file (a bank statement, a tax invoice):
// the card with its ЄДРПОУ / РНОКПП, or a new card
pub use engine::core_catalogs::counterparty_of_file;
// surface: The counterparty with the ЄДРПОУ / РНОКПП `code`, if any: the one whose card refuses a
// second card with this code
pub use engine::core_catalogs::counterparty_with_code;
// surface: What an import gets for a party that a foreign file names (`counterparty_of_file`)
pub use engine::core_catalogs::PartyOfFile;
// surface: The payer or payee, if given (`NatureFacts::counterparty`)
pub use engine::core_catalogs::counterparty_ref;
// surface: The country with the alpha-2 `code` in the database's catalog
pub use engine::core_catalogs::country_card;
// surface: An error of a data field of a card, bound to `data.<field>` as the save reports it
pub use engine::core_catalogs::data_error;
// surface: The entrepreneur's own name, taken from the organization name by removing the
// organizational form in front («ФОП», «Фізична особа — підприємець», «Фізична особа-підприємець»,
// any dash or case)
pub use engine::core_catalogs::entrepreneur_person;
// surface: Whether a ФОП had confirmed his state registration by `date`: the date of the extract is
// given and not later than `date`
pub use engine::core_catalogs::fop_registration_confirmed;
// surface: Whether an IBAN passes the single IBAN policy (`check_iban`: ISO 13616, MOD 97-10; a
// Ukrainian IBAN has 29 characters)
pub use engine::core_catalogs::iban_is_valid;
// surface: Whether the contract `contract` is an export contract (`ContractVatMode::is_export`):
// the one predicate that every module uses
pub use engine::core_catalogs::is_export_contract;
// surface: Whether a rate code is one of the zero rates (`0_export`, `0_domestic`)
pub use engine::core_catalogs::is_zero_vat_rate;
// surface: Accounts of an item under an accounting policy (Інструкція до Плану рахунків, наказ
// Мінфіну № 291)
pub use engine::core_catalogs::item_accounts;
// surface: The accounts of the income from a service, with their sub-accounts (Інструкція № 291)
pub use engine::core_catalogs::SERVICE_REVENUE_ACCOUNTS;
// surface: The kind of income by which the PDFO of a tax agent is paid to its own budget account
pub use engine::core_catalogs::IncomeTaxBudget;
// surface: The settlement that a payment by a tax card closes (the PDFO for each of its cards)
pub use engine::core_catalogs::paid_settlement;
// surface: The typical price of an item card in the currency and with the VAT of a document
pub use engine::core_catalogs::item_price;
// surface: `tax_settlement` of a tax the database must have (the taxes that the core and the
// modules seed): `NotFound` when it is missing
pub use engine::core_catalogs::require_tax_settlement;
// surface: Whether the services of a document are supplied outside Ukraine
pub use engine::core_catalogs::services_supplied_abroad;
// surface: The settlement of an already loaded tax item
pub use engine::core_catalogs::settlement_of;
// surface: The account of a tax item card, «Рахунок розрахунків»
pub use engine::core_catalogs::tax_account;
// surface: The scope of a rule or a calculator that reads or writes the settlements of taxes: the
// groups `TAX_ACCOUNT_GROUPS` and `extra`
pub use engine::core_catalogs::tax_account_scope;
// surface: The tax with code `code` (`Tax` predefined codes
pub use engine::core_catalogs::tax_settlement;
// surface: The «Ціни» mode of a contract card (`None` if it is blank or the card is not a contract)
pub use engine::core_catalogs::vat_mode_of;
// surface: «Марка, модель» of a vehicle card (one line for the print forms)
pub use engine::core_catalogs::vehicle_model_line;
// surface: The error message for a wrong VIN (`vin` trimmed)
pub use engine::core_catalogs::vin_message;
// surface: VIN: 17 characters, Latin letters except I, O, Q and digits (ДСТУ ISO 3779 (unverified))
pub use engine::core_catalogs::vin_ok;
// surface: A kind of economic activity of an organization (`organization.activities`): a class of
// the `kved` classifier (ДК 009:2010)
pub use engine::core_catalogs::ActivityRow;
// surface: Makes the address fields of the module's catalog cards objects in the API responses
// (рішення 11)
pub use engine::core_catalogs::AddressInResponses;
// surface: Shows the read-only columns filled from another card as that card has them now
pub use engine::core_catalogs::FilledInResponses;
// surface: A bank account in payment details: a checked `Iban` and its bank's name
pub use engine::core_catalogs::BankAccountRef;
// surface: A branch of a counterparty as the forms name it
pub use engine::core_catalogs::BranchName;
// surface: The kind of activity of the cash flow statement (НП(С)БО 1, форма № 3, розд
pub use engine::core_catalogs::CashFlowActivity;
// surface: The card of a cash flow item (`cash_flow_item.data`): its lines of form № 3
pub use engine::core_catalogs::CashFlowItemData;
// surface: The nature of a movement (`cash_flow_item.kind`)
pub use engine::core_catalogs::CashFlowKind;
// surface: A row of «Діти» (`person.children`)
pub use engine::core_catalogs::ChildRow;
// surface: The citizenship of a person (`person.citizenship`)
pub use engine::core_catalogs::Citizenship;
// surface: The card of a contract (`contract.data`)
pub use engine::core_catalogs::ContractData;
// surface: An item of `ContractTermSources`: a card field the module adds (`field`, a source of the
// derived `kind` and `activity`) and what its value says
pub use engine::core_catalogs::ContractTermSource;
// surface: The extension point for contract terms that modules derive from their fields (`Many`):
// `m.contribute::<ContractTermSources>(ContractTermSource { … })`
pub use engine::core_catalogs::ContractTermSources;
// surface: The rule of a contract's mark of an import advance under the limit term (Закон
// № 2473-VIII ст. 13): set for a contract with a nonresident supplier
pub use engine::core_catalogs::RULE_IMPORT_DEADLINE;
// surface: What a module says about a contract based on the fields it adds to the card (such as
// «Вид фінансового договору» of the finance module)
pub use engine::core_catalogs::ContractTermsHint;
// surface: The prices of a contract and its VAT (`contract.vatMode`)
pub use engine::core_catalogs::ContractVatMode;
// surface: The card of a counterparty (`counterparty.data`)
pub use engine::core_catalogs::CounterpartyData;
// surface: The kind of a counterparty (`counterparty.kind`)
pub use engine::core_catalogs::CounterpartyKind;
// surface: The tax system of a counterparty as the accountant knows it (`counterparty.taxSystem`)
pub use engine::core_catalogs::CounterpartyTaxSystem;
// surface: The card of a country of the list (`country.data`, ПК КС)
pub use engine::core_catalogs::CountryData;
// surface: The ISO 4217 letter code of a currency (`UAH`, `USD`, `EUR`)
pub use engine::core_catalogs::Currency;
// surface: The card of a currency (`currency.data`; the item code is the letter code of ISO 4217)
pub use engine::core_catalogs::CurrencyData;
// surface: A row of «Інвалідність» (`person.disabilities`)
pub use engine::core_catalogs::DisabilityRow;
// surface: «Підрозділ»
pub use engine::core_catalogs::Division;
// surface: The card of a division (`division.data`)
pub use engine::core_catalogs::DivisionData;
// surface: The kind of a division (`division.kind`)
pub use engine::core_catalogs::DivisionKind;
// surface: Categories of enterprises (Закон № 996-XIV, ч. 2 ст. 2)
pub use engine::core_catalogs::EnterpriseCategory;
// surface: «Стаття руху капіталу»
pub use engine::core_catalogs::EquityMovement;
// surface: The card of a movement of equity (`equity_movement.data`): its line of form № 4
pub use engine::core_catalogs::EquityMovementData;
// surface: Kinds of ESV payer (ознака платника ЄСВ, J0500111 `R081G3`…`R085G3`)
pub use engine::core_catalogs::EsvPayerKind;
// surface: The card of an expense item (`expense_item.data`)
pub use engine::core_catalogs::ExpenseItemData;
// surface: The kind of an expense (`expense_item.kind`)
pub use engine::core_catalogs::ExpenseKind;
// surface: «Стаття доходів»
pub use engine::core_catalogs::IncomeItem;
// surface: The card of an income item (`income_item.data`)
pub use engine::core_catalogs::IncomeItemData;
// surface: One item of an attribute list
pub use engine::core_catalogs::Item;
// surface: The card of an item (`item.data`)
pub use engine::core_catalogs::ItemData;
// surface: The date, the currency and the VAT of the prices a caller asks `item_price` for
pub use engine::core_catalogs::PriceTerms;
// surface: Whether the typical price of an item card contains VAT
pub use engine::core_catalogs::PriceVat;
// surface: Kind of an item (`item.kind`)
pub use engine::core_catalogs::ItemKind;
// surface: Kind of a business entity (`organization.kind`): a legal entity or a ФОП
pub use engine::core_catalogs::OrgKind;
// surface: An organization's tax system (`organization.taxSystem`)
pub use engine::core_catalogs::OrgTaxSystem;
// surface: The card of an organization (`organization.data`; its kinds of activity are
// `ActivityRow`)
pub use engine::core_catalogs::OrganizationData;
// surface: the fields of an organization card as a draft holds them
pub use engine::core_catalogs::OrganizationDataDraft;
// surface: A generated person
pub use engine::core_catalogs::Person;
// surface: A natural person's card (`person.data`; its tables are `ChildRow`, `PspBenefitRow` and
// `DisabilityRow`)
pub use engine::core_catalogs::PersonData;
// surface: A predefined item of a core catalog («Предопределенные» of 1С)
pub use engine::core_catalogs::Predefined;
// surface: A row of «Податкова соціальна пільга» (`person.pspBenefits`)
pub use engine::core_catalogs::PspBenefitRow;
// surface: The kind of the tax social benefit (ПКУ п. 169.1): `person.pspBenefits[].kind`
pub use engine::core_catalogs::PspKind;
// surface: «Стаття дебіторської заборгованості» (`RECEIVABLE_ITEMS`)
pub use engine::core_catalogs::ReceivableItem;
// surface: The set of the financial statements (НП(С)БО 25 і 1; ст. 11 Закону № 996-XIV)
pub use engine::core_catalogs::ReportingFramework;
// surface: The sex of a person (`person.sex`)
pub use engine::core_catalogs::Sex;
// surface: Where the card of a tax may point
pub use engine::core_catalogs::TaxAccountRule;
// surface: The card of a tax (`tax.data`)
pub use engine::core_catalogs::TaxData;
// surface: «Податкова інспекція» (SPR_STI)
pub use engine::core_catalogs::TaxOfficeCatalog;
// surface: The sub-account of Інструкція № 291 on which a kind of payment is settled
pub use engine::core_catalogs::TaxRoot;
// surface: A tax from the «Податки та збори» catalog and its settlement account
pub use engine::core_catalogs::TaxSettlement;
// surface: A term of a sum
pub use engine::core_catalogs::Term;
// surface: A unit of work of a step that no cursor splits (a document of a repost, a part of a demo
// data template) and how long it took
pub use engine::core_catalogs::Unit;
// surface: The card of a unit of measure (`unit.data`)
pub use engine::core_catalogs::UnitData;
// surface: «Транспортний засіб»
pub use engine::core_catalogs::Vehicle;
// surface: The card of a vehicle (`vehicle.data`)
pub use engine::core_catalogs::VehicleData;
// surface: The fuel of a vehicle (`vehicle.fuelType`)
pub use engine::core_catalogs::VehicleFuel;
// surface: The type of a vehicle (`vehicle.vehicleType`)
pub use engine::core_catalogs::VehicleType;
// surface: «Склад»
pub use engine::core_catalogs::Warehouse;
// surface: The card of a warehouse (`warehouse.data`)
pub use engine::core_catalogs::WarehouseData;
// surface: The kind of a warehouse (`warehouse.kind`)
pub use engine::core_catalogs::WarehouseKind;
// surface: An organization's table of kinds of economic activity
pub use engine::core_catalogs::ACTIVITIES;
// surface: The tables of a person card (stored as arrays in `data`)
pub use engine::core_catalogs::CHILDREN;
// surface: the kind of a contract that is neither a sale nor a purchase
pub use engine::core_catalogs::CONTRACT_KIND_OTHER;
// surface: The side the main contract of a kind serves (`None` if the kind has no main contract)
pub use engine::core_catalogs::CONTRACT_KIND_PURCHASE;
// surface: The built-in contract kinds (`contract.kind`)
pub use engine::core_catalogs::CONTRACT_KIND_SALE;
// surface: Code of the country catalog
pub use engine::core_catalogs::COUNTRY_CATALOG;
// surface: The kind of the catalog of countries: a field that keeps the code of a country
pub use engine::accounting::catalogs::CountryCatalog;
// surface: The contract kinds for settlements with a customer, as the registry holds them once
// every module has registered
pub use engine::core_catalogs::CUSTOMER_SIDE;
// surface: the disability groups of a person
pub use engine::core_catalogs::DISABILITIES;
// surface: «У тому числі» lines of form № 3 and the line each of them details
pub use engine::core_catalogs::F3_MEMO_LINES;
// surface: Рахунок 65 «Розрахунки за страхуванням» (Інструкція № 291)
pub use engine::core_catalogs::INSURANCE_GROUP;
// surface: Code of the catalog of the kinds of economic activity
pub use engine::core_catalogs::KVED;
// surface: Code of the classifier catalog
pub use engine::core_catalogs::KZEP;
// surface: Tables of a person card (stored as arrays in `data`)
pub use engine::core_catalogs::PSP_BENEFITS;
// surface: Kinds of the tax social benefit (ПКУ п. 169.1): the values of `PspKind`
pub use engine::core_catalogs::PSP_KINDS;
// surface: Contract kinds of a purchase (`contract.kind`): «З постачальником» or «Інший»
pub use engine::core_catalogs::PURCHASE_CONTRACTS;
// surface: the code of the catalog of receivable items
pub use engine::core_catalogs::RECEIVABLE_ITEM;
// surface: Items of current receivables by which the reserve for doubtful debts (38) is kept: its
// second subconto «Статті дебіторської заборгованості»
pub use engine::core_catalogs::RECEIVABLE_ITEMS;
// surface: Contract kinds of a sale (`contract.kind`): «З покупцем» or «Інший»
pub use engine::core_catalogs::SALE_CONTRACTS;
// surface: Item kinds kept in stock (`item.kind` except `service`)
pub use engine::core_catalogs::STOCK_ITEM_KINDS;
// surface: `CUSTOMER_SIDE` for the supplier side: «З постачальником», «Інший» and the kinds of the
// modules («З комісіонером» for its fee, «З переробником»)
pub use engine::core_catalogs::SUPPLIER_SIDE;
// surface: Рахунок 64 «Розрахунки за податками й платежами» (Інструкція № 291)
pub use engine::core_catalogs::TAX_GROUP;
// surface: Ukraine's alpha-2 code: the country of every resident, and never a country in the form
// 9-ЗЕЗ (Роз'яснення, розд
pub use engine::core_catalogs::UKRAINE;
// surface: A supply that is not an object of VAT (пп. «б» п. 185.1, ст. 196, п. 186.2–186.3 ПКУ
pub use engine::core_catalogs::VAT_NOT_OBJECT;
// surface: VAT rate options of items and document rows (the rate of a supply by a VAT payer)
pub use engine::core_catalogs::VAT_RATES;
// surface: Zero rate for supplies on the customs territory of Ukraine (пп. 195.1.3 ПКУ): code `902`
pub use engine::core_catalogs::VAT_ZERO_DOMESTIC;
// surface: Zero rate for exported goods (пп. 195.1.1 ПКУ): code `901` of the tax invoice
pub use engine::core_catalogs::VAT_ZERO_EXPORT;
// surface: The branch that a new document of a deal takes while its field is blank
pub use engine::core_catalogs::branch_of_deal;
// surface: A field with a branch of the counterparty of the same form
pub use engine::core_catalogs::branch_ref;
// surface: The field of a document with a branch of its counterparty, taken from the contract
pub use engine::core_catalogs::deal_branch_ref;
// surface: «Транспортні засоби»: one vehicle card for every module
pub use engine::core_catalogs::VEHICLE;
// surface: Vehicle fuels: the values of `VehicleFuel`
pub use engine::core_catalogs::VEHICLE_FUEL_TYPES;
// surface: Vehicle types: the values of `VehicleType`
pub use engine::core_catalogs::VEHICLE_TYPES;

/// `BankAccountRef`: a payment account's details as one value, the IBAN and the bank
pub mod bank {
    // surface: Bank names by МФО from a database's `engine.banks` set, read once for a form that
    // names several banks
    pub use engine::core_catalogs::bank::BankNames;
}
