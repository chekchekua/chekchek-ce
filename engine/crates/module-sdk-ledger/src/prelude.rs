//! What a module usually needs, in one line: `use module_sdk_ledger::prelude::*;`.

// surface: Builds a JSON value
pub use engine::prelude::json;
// surface: An amount read from the stored body of a document
pub use engine::prelude::stored_amount;
// surface: Balance row: per leaf account (and subconto/currency when grouped)
pub use engine::prelude::AccBalanceRow;
// surface: Turnover row
pub use engine::prelude::AccTurnoverRow;
// surface: An account of the chart
pub use engine::prelude::Account;
// surface: Account kind: active, passive, active-passive
pub use engine::prelude::AccountKind;
// surface: Parameters of account balance/turnover queries
pub use engine::prelude::AccountQuery;
// surface: The accounting area (облікова ділянка) of a section, declared by its owner
pub use engine::prelude::AccountingArea;
// surface: Accounting policy
pub use engine::prelude::AccountingPolicy;
// surface: Who makes a call: the user of the login session, or the built-in «Система» for CLI
// commands, seeders, accounting scenarios and requests without a session
pub use engine::prelude::Actor;
// surface: Money in hryvnias, to the kopeck
pub use engine::prelude::Amount;
// surface: The assembled application: registries of everything the modules provided
pub use engine::prelude::App;
// surface: One record of the journal: what happened to one object in an operation
pub use engine::prelude::AuditEntry;
// surface: Whether the dispatcher records a call as an operation in the change journal
pub use engine::prelude::AuditPolicy;
// surface: The decision on the date of a document entered «на підставі»
// (`DocumentTypeMeta::base_date`)
pub use engine::prelude::BaseDate;
// surface: The side of a document entered «на підставі» (`DocumentTypeMeta::base_side`)
pub use engine::prelude::BaseSide;
// surface: The explicit decision that a base only fills the document
// (`DocumentTypeMeta::base_side_none`)
pub use engine::prelude::BaseSideNone;
// surface: Legal basis of a parameter value (`status` in the API), not whether it applies today
// (that is `NormEffect`)
pub use engine::prelude::BasisKind;
// surface: The reads whose cost does not grow with the database
pub use engine::prelude::BoundedReads;
// surface: The state of a document in the books besides its posting status (`businessState` of
// `doc.get` and of the rows of `doc.list`)
pub use engine::prelude::BusinessState;
// surface: Calculator of derived movements
pub use engine::prelude::Calculator;
// surface: What a document type is in accounting terms
pub use engine::prelude::Cap;
// surface: A capability of a document type: an `UPPER_SNAKE` code (`VAT_FIRST_EVENT_CUSTOMER`)
pub use engine::prelude::Capability;
// surface: What `CatalogType::check` reports: errors and warnings in call order, with item paths
// (`data.<field>`, `data.<table>[i].<field>`, `name`, `code`)
pub use engine::prelude::CardChecks;
// surface: What `CatalogType::view` adds to the card shown through the API
pub use engine::prelude::CardView;
// surface: A command a module adds to a catalog card («Створити бак» on the vehicle card): a button
// on the card of a saved item
pub use engine::prelude::CatalogCommand;
// surface: A stored catalog item
pub use engine::prelude::CatalogItem;
// surface: Input of `catalog.save`
pub use engine::prelude::CatalogItemInput;
// surface: Behaviour of a catalog type
pub use engine::prelude::CatalogType;
// surface: Catalog type description (`meta.catalogTypes`)
pub use engine::prelude::CatalogTypeMeta;
// surface: One change of a call, written to the change feed
pub use engine::prelude::Change;
// surface: The date from which a change may affect what is computed (the earliest date of the row)
pub use engine::prelude::ChangeFrom;
// surface: The whole chart loaded in memory, with tree navigation
pub use engine::prelude::Chart;
// surface: Context values of a form
pub use engine::prelude::ChoiceContextKey;
// surface: `param` — what is filtered on the target
pub use engine::prelude::ChoiceParam;
// surface: A predicate contributed by a module (the point `ChoicePredicates`), used as `@<code>` in
// `param`
pub use engine::prelude::ChoicePredicate;
// surface: A step of month/year closing
pub use engine::prelude::ClosingStep;
// surface: Column of a report
pub use engine::prelude::Column;
// surface: A method that changes data (module docs)
pub use engine::prelude::Command;
// surface: A row of `ReadCtx::corr_turnovers_by_subconto`
pub use engine::prelude::CorrDetailRow;
// surface: Turnovers of an account against corresponding accounts, with the subconto of **both**
// sides and the source (`ReadCtx::corr_turnovers_by_subconto`)
pub use engine::prelude::CorrQuery;
// surface: Turnover of an account against a corresponding account
pub use engine::prelude::CorrRow;
// surface: A request to write off a quantity from a valued register at cost
pub use engine::prelude::CostingRequest;
// surface: A calendar date
pub use engine::prelude::Date;
// surface: A decimal of arbitrary precision
pub use engine::prelude::Decimal;
// surface: A calculator's context
pub use engine::prelude::DerivedTx;
// surface: A human-readable diagnostic (in Ukrainian) with its cause and fix suggestions: the
// shared `Diagnostic` schema of results that carry diagnostics (closing, step previews)
pub use engine::prelude::Diagnostic;
// surface: The table of a `Diagnostic`
pub use engine::prelude::DiagnosticTable;
// surface: Reads the status records of a Дія Сіті resident (the record in force and the history)
// for the status methods and the checks of a new record
pub use engine::prelude::DiiaCityReadExt;
// surface: Setting the status of a Дія Сіті resident
pub use engine::prelude::DiiaCityWriteExt;
// surface: Filter by dimensions
pub use engine::prelude::DimFilter;
// surface: What the values of a code dimension that is not an enumeration are (a dimension without
// a reference type and without labels of its codes)
pub use engine::prelude::DimFormat;
// surface: A dirty register key: values of all dimensions `d1..dN` of the register
pub use engine::prelude::DimKey;
// surface: What `super::DocumentType::check` (and, as `CardChecks`, `check`) reports: errors and
// warnings in the order of the calls
pub use engine::prelude::DocChecks;
// surface: Filter of `ReadCtx::documents`
pub use engine::prelude::DocFilter;
// surface: What a command wrote to a document (module docs)
pub use engine::prelude::DocReceipt;
// surface: Posting status: a closed list of codes
pub use engine::prelude::DocStatus;
// surface: What `super::DocumentType::view` adds to a document in the API (and `view` to a card, as
// `CardView`)
pub use engine::prelude::DocView;
// surface: A document: the header fields, table parts and totals are stored as JSON, the rest as
// columns
pub use engine::prelude::Document;
// surface: A command on a document form («Заповнити за обліковими залишками»): the client sends
// `{doc, …params}` (the unsaved document) to `method`
pub use engine::prelude::DocumentCommand;
// surface: The behaviour of a module's document type
pub use engine::prelude::DocumentType;
// surface: Document type description (`meta.documentTypes`)
pub use engine::prelude::DocumentTypeMeta;
// surface: Drill-down target of a cell
pub use engine::prelude::Drill;
// surface: Filter of entry lists
pub use engine::prelude::EntryQuery;
// surface: Engine error
pub use engine::prelude::Error;
// surface: Movements left out of a balance or turnover query
pub use engine::prelude::Exclude;
// surface: The speed of reading a form or a list: O(result) however large the database is
// (`Speed::Fast`)
pub use engine::prelude::Fast;
// surface: Check-digit validation of a field
pub use engine::prelude::FieldCheck;
// surface: An error of a data field of a card, bound to `data.<field>` as the save reports it
pub use engine::prelude::FieldError;
// surface: Kind of a field (`FieldMeta.kind`)
pub use engine::prelude::FieldKind;
// surface: Field description
pub use engine::prelude::FieldMeta;
// surface: Role of a standard header field of a document (`FieldMeta.role`): the same meaning in
// every document type, so the client lays them out and finds them alike
pub use engine::prelude::FieldRole;
// surface: What the value of a field means (`FieldMeta.semantic`)
pub use engine::prelude::FieldSemantic;
// surface: Typed getters and setters over a JSON object
pub use engine::prelude::Fields;
// surface: A double entry produced by posting
pub use engine::prelude::GlEntry;
// surface: Identifier of any stored object (catalog item, document, …): a UUIDv7
pub use engine::prelude::Id;
// surface: A write into a periodic information register made by posting (deleted on unpost/repost)
pub use engine::prelude::InfoWrite;
// surface: What validation has access to
pub use engine::prelude::InputCtx;
// surface: The reads of an interactive read use case (see the module docs)
pub use engine::prelude::InteractiveReads;
// surface: Inventory valuation method
pub use engine::prelude::InventoryMethod;
// surface: Link from a diagnostic or a report cell to an object
pub use engine::prelude::Link;
// surface: What a module declares about itself
pub use engine::prelude::Manifest;
// surface: A schema migration
pub use engine::prelude::Migration;
// surface: A functional module
pub use engine::prelude::Module;
// surface: What a module registers through: the application builder seen as module
// `ModuleBuilder::id`
pub use engine::prelude::ModuleBuilder;
// surface: A module's identity: its code as given by its manifest (`Manifest::new`); the core is
// `"engine"`
pub use engine::prelude::ModuleId;
// surface: Position of a document (and its movements) on the timeline: the date, then a growing
// number
pub use engine::prelude::Moment;
// surface: Bound for balance queries
pub use engine::prelude::MomentBound;
// surface: Query of individual movements
pub use engine::prelude::MovementQuery;
// surface: The movement reads on every context that reads the books (`ctx.movement_turnovers(…)`)
pub use engine::prelude::MovementReads;
// surface: Result of `DocumentType::post`
pub use engine::prelude::MovementSet;
// surface: The code of the source of a row of the books: `primary`, a calculator code or a closing
// step code
pub use engine::prelude::MovementSource;
// surface: An interval of a period during which the balance of a controlled key was below zero
// (`ReadCtx::negative_spans`)
pub use engine::prelude::NegativeSpan;
// surface: The input of a use case without params: anything the request sends is ignored
pub use engine::prelude::NoInput;
// surface: One version of a norm: its dates, value, kind and fields of its basis, layer, and the
// flag of a version the accountant withdrew
pub use engine::prelude::NormVersion;
// surface: An option with the number of its clause, as a module declares it
// (`FieldMeta::….clause(3).norm("КЗпП", "ст. 108")`)
pub use engine::prelude::NumberedOption;
// surface: Details of a party to a document (organization, counterparty, employee) for print forms
// (Art. 9 of Law 996-XIV: name, codes, address, bank account)
pub use engine::prelude::Party;
// surface: Calendar month (`"YYYY-MM"`), the unit of closing and reporting
pub use engine::prelude::Period;
// surface: Grouping period of turnovers
pub use engine::prelude::Periodicity;
// surface: Where a document type, catalog type or report appears in the sections of the client
// (`meta.sections`)
pub use engine::prelude::Placement;
// surface: A section of the accounting policy order: the clauses of one policy section under a
// permanent number and a title
pub use engine::prelude::PolicyOrderSection;
// surface: Reading the typed accounting policy (`ctx.policy(org, date)`)
pub use engine::prelude::PolicyReadExt;
// surface: Setting the accounting policy (`ctx.set_policy(org, validFrom, &policy)`)
pub use engine::prelude::PolicyWriteExt;
// surface: Read-only view of the data as of the document's moment, without the document's own
// movements
pub use engine::prelude::PostingCtx;
// surface: The accounting policy of the document's organization on its date (`ctx.policy()` inside
// `DocumentType::post`)
pub use engine::prelude::PostingPolicyExt;
// surface: The reads a posting may do (module docs): the bounded reads plus scans of the books and
// documents
pub use engine::prelude::PostingReads;
// surface: A price of a unit, to 4 decimals
pub use engine::prelude::Price;
// surface: Read access for print forms
pub use engine::prelude::PrintCtx;
// surface: A GL entry with display texts, for the postings tables of forms
pub use engine::prelude::PrintEntry;
// surface: A print form
pub use engine::prelude::PrintForm;
// surface: Description of a print form
pub use engine::prelude::PrintFormMeta;
// surface: What is being printed
pub use engine::prelude::PrintInput;
// surface: The language of a printed form: the `language` parameter of `print.document` /
// `print.report` and the values of `PrintFormRef.languages`
pub use engine::prelude::PrintLanguage;
// surface: Details of the parties on a print form (`ctx.organization(org, date)`, `ctx.party(id,
// date)`): an extension of the platform's `PrintCtx`, in `prelude`
pub use engine::prelude::PrintPartyExt;
// surface: A form ready to render: the main Typst template and its JSON data
pub use engine::prelude::PrintSource;
// surface: What a print form prints
pub use engine::prelude::PrintTarget;
// surface: A processor (обробка) or special screen placed in a section: opened by a client `route`
// and/or run as an RPC `method` with `{org}`
pub use engine::prelude::ProcessorMeta;
// surface: A flag of the profile of an organization
pub use engine::prelude::ProfileFlag;
// surface: A quantity
pub use engine::prelude::Qty;
// surface: A method that only reads (see the module docs)
pub use engine::prelude::Query;
// surface: A rate as a fraction of one (`0.20`)
pub use engine::prelude::Rate;
// surface: Read-only context
pub use engine::prelude::ReadCtx;
// surface: What a calculator reads besides the books (`Calculator::reads`)
pub use engine::prelude::Reads;
// surface: The recorder of movements: the document they belong to
pub use engine::prelude::Recorder;
// surface: One key of a register: the value of its **first** dimension, optionally narrowed by
// other dimensions
pub use engine::prelude::RegKey;
// surface: A movement produced by `DocumentType::post` or a calculator
pub use engine::prelude::RegMovement;
// surface: Row of a balance query
pub use engine::prelude::RegRow;
// surface: Register definition
pub use engine::prelude::RegisterDef;
// surface: A report: metadata + a function of params
pub use engine::prelude::Report;
// surface: Report description (`meta.reports`)
pub use engine::prelude::ReportMeta;
// surface: Report result (the `ReportResult` structure of the API)
pub use engine::prelude::ReportResult;
// surface: A row; `cells` keys match column keys
pub use engine::prelude::ReportRow;
// surface: Value type of a resource
pub use engine::prelude::ResourceKind;
// surface: The result of the platform's calls, with its `Error`
pub use engine::prelude::Result;
// surface: A JSON object: a document header, a table row, catalog `data`, the params of a report
pub use engine::prelude::Row;
// surface: Visual style of a row
pub use engine::prelude::RowStyle;
// surface: A client section
pub use engine::prelude::SectionMeta;
// surface: `app.settlements()` / `ctx.settlements()`
pub use engine::prelude::SettlementsReadExt;
// surface: The parsed, pre-validated draft of the wizard
pub use engine::prelude::SetupDraft;
// surface: State shared by the steps of one `org.create` call
pub use engine::prelude::SetupState;
// surface: A step of `org.create`
pub use engine::prelude::SetupStep;
// surface: Severity of a diagnostic
pub use engine::prelude::Severity;
// surface: The speed of a computation over a period or the whole database, such as a report or a
// check of the books (`Speed::SlowOnLargeData`)
pub use engine::prelude::SlowOnLargeData;
// surface: The context of a closing step
pub use engine::prelude::StepCtx;
// surface: Result of a closing step: movements to write on behalf of the `month_closing` document
// and diagnostics
pub use engine::prelude::StepOutcome;
// surface: When a step runs
pub use engine::prelude::StepScope;
// surface: A stored costing request
pub use engine::prelude::StoredCostingRequest;
// surface: A stored entry
pub use engine::prelude::StoredGlEntry;
// surface: A stored movement (see `ReadCtx::movements`)
pub use engine::prelude::StoredMovement;
// surface: An account with the value of its **first** subconto, narrowed by the second and third if
// needed
pub use engine::prelude::SubcontoKey;
// surface: Table part of a document
pub use engine::prelude::TableMeta;
// surface: Reading the tax profile of an organization (`ctx.tax_profile(org, date)`; in `prelude`)
pub use engine::prelude::TaxProfileReadExt;
// surface: Row of a turnover query
pub use engine::prelude::TurnoverRow;
// surface: a value of an input that passed its rule
pub use engine::prelude::Valid;
// surface: The input of a use case, validated from the raw JSON-RPC params
pub use engine::prelude::Validate;
// surface: A JSON value
pub use engine::prelude::Value;
// surface: Meaning of an enum value that is a status (`EnumValue::outcome`)
pub use engine::prelude::ValueOutcome;
// surface: A condition over the profile of an organization
pub use engine::prelude::Visibility;
// surface: A context with write access
pub use engine::prelude::WriteCtx;
// surface: What a `Command` changes (`x-effect`): `Effect` without «nothing», because a method that
// changes nothing is a `super::Query`
pub use engine::prelude::WriteEffect;
// surface: What a calculator writes (`Calculator::writes`)
pub use engine::prelude::Writes;
