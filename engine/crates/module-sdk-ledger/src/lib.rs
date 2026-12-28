//! `module-sdk-ledger`: the part of the contract that a ledger module is written on, that is, a
//! module that posts to the books. An extension, which only reads them, has `module-sdk` alone.
//!
//! A ledger module depends on this crate and `module-sdk`, and on no other crate of the program.
//! Every name it may use stands here one by one, with `// surface: <why>`; what is not here is
//! inside the platform and changes without notice. The types are those of the engine, not copies,
//! so a module written on the contract and one that is not yet pass each other the same
//! `Ref<Counterparty>`.
//!
//! * the crate root and its modules: the names of the engine under the paths they have there
//!   (`module_sdk_ledger::vat::VatRates` is `engine::vat::VatRates`);
//! * [`print`]: the print forms (the crate `print`);
//! * [`xml`]: the forms for the tax service (the crate `regforms`);
//! * [`kernel`]: money, quantities, dates, codes;
//! * [`prelude`]: what almost every file needs;
//! * [`own`]: the module's own tables;
//! * `testing`: the harness of the tests, with the feature `test-stubs`, only in
//!   `[dev-dependencies]`.
//!
//! **The version** is [`module_sdk::SDK_VERSION`], one for both crates. `SURFACE.txt` lists the
//! names with the version each came in; `cargo xtask check-deps contract` compares it with the code
//! and says which version a change needs. A change also has its line in `module-sdk/CHANGELOG.md`.
//!
//! **This API is not stable yet**: it repeats what the modules use today, is wide and may change
//! between the releases of the program (`engine/docs/modules.md`).
#![forbid(unsafe_code)]

// The derives write `::module_sdk_ledger::__macro`, also in this crate and its examples.
extern crate self as module_sdk_ledger;

pub mod acc;
pub mod access;
pub mod accountable;
pub mod accounts;
pub mod actions;
pub mod analytics;
pub mod app;
pub mod artifacts;
pub mod assets;
pub mod audit;
pub mod calc;
pub mod calendar;
pub mod caps;
pub mod cash;
pub mod catalog;
pub mod choice;
pub mod closing;
pub mod codes;
pub mod core_catalogs;
pub mod core_docs;
pub mod costs;
pub mod ctx;
pub mod deferrals;
pub mod demo;
pub mod diia_city;
pub mod document;
pub mod error;
pub mod explain;
pub mod extension;
pub mod field_states;
pub mod fields;
pub mod files;
pub mod format;
pub mod fx;
pub mod gl;
pub mod info;
pub mod info_meta;
pub mod invariants;
pub mod kernel;
pub mod kinds;
pub mod links;
pub mod marks;
pub mod meta;
pub mod movable_sale;
pub mod norms;
pub mod notice;
pub mod opening;
pub mod own;
pub mod people;
pub mod policy;
pub mod policy_checks;
pub mod ports;
pub mod posting;
pub mod prelude;
pub mod print;
pub mod print_party;
pub mod queries;
pub mod reference;
pub mod register_side;
pub mod registers;
pub mod report;
pub mod requisites;
pub mod review;
pub mod rule_start;
pub mod schema;
pub mod sections;
pub mod seeding;
pub mod settings;
pub mod settlements;
pub mod setup;
pub mod stock;
pub mod tax_profile;
pub mod tax_treaty;
#[cfg(feature = "test-stubs")]
pub mod testing;
pub mod text_list;
pub mod typed;
pub mod usecase;
pub mod users;
pub mod vat;
pub mod verdict;
pub mod xml;
pub mod year_frame;

// What the derives and macros write, not the hand of a module: `engine::__macro` lists it.
#[doc(hidden)]
pub use engine::__macro;
// surface: The version of the contract the module is written on, checked by the compiler
pub use module_sdk::sdk_requirement;
// surface: Implements `AuditEntities` for a `CodeEnum` with labels: a module's object kinds in the
// journal of changes and the change feed, all of them journaled
pub use engine::audit_entities;
// surface: Declares the marker of a calculator: `engine::calculator_kind!(pub Costing =
// "inventory.costing");`
pub use engine::calculator_kind;
// surface: Declares the marker type of a catalog type: `catalog_kind!(pub Counterparty =
// "counterparty");`
pub use engine::catalog_kind;
// surface: Declares the marker of a closing step or a milestone: `engine::closing_step_kind!(pub
// FxRevaluation = "fx");`
pub use engine::closing_step_kind;
// surface: Declares the marker type of a document type: `document_kind!(pub BankPayment =
// "cash.bank_payment");`
pub use engine::document_kind;
// surface: Declares the input of a method: its type, its livr rules and its JSON schema
pub use engine::input;
// surface: Implements `Serialize` (the code) and `JsonSchema` (the codes and their names,
// `labelled_codes_schema`) for a list of codes with `ALL`, `code` and `label`
// (`#[derive(CodeEnum)]` with `label = …`), so the store, the response and `rpc.discover` share one
// declaration of the codes and names
pub use engine::labelled_codes;
// surface: Built-in versions of the norms the module declares: a data file in its crate, compiled
// into the binary (`m.norm_data(engine::norm_data!("norms/vat.yaml"))`)
pub use engine::norm_data;
// surface: Declares the notices of a module: the codes with their severity, text and condition
pub use engine::notices;
// surface: Implements `FieldValue` for a group of options of the policy (a structure with
// `DocFields`)
pub use engine::policy_group;
// surface: Declares the answer of a command: its type and its JSON schema
pub use engine::receipt;
// surface: The id a stored dimension or subconto holds (`what` is its name for the message), `None`
// if blank
pub use engine::stored_id;
// surface: The id held by a subconto of kind `kind` (`"expense_item"`, `"contract"` …) in the
// books, on `account` if the reader knows it
pub use engine::stored_subconto;
// surface: The declaration of an own table (`own::Table`): its columns, keys and references
pub use engine::table;
// surface: The data file with the versions of the crate's thresholds, compiled into the binary; the
// path is relative to the crate root
pub use engine::threshold_data;
// surface: Declares that the catalog kind `K` has the data `D` (`TypedCatalog`, `ctx.load`,
// `ctx.find`)
pub use engine::typed_catalog;
// surface: Declares the typed body of the document kind `K`: `TypedDocument`, `ctx.load`,
// `ctx.find` and a «на підставі» base document (`Basis`, read as a draft)
pub use engine::typed_document;
// surface: A value the draft may lack: a refusal of the accountant's input is `None`, any other
// error stays
pub use engine::unless_refused;
// surface: The accounting area (облікова ділянка) of a section, declared by its owner
pub use engine::AccountingArea;
// surface: Accounting policy
pub use engine::AccountingPolicy;
// surface: What an accountant may type on a mirrored account at a place
pub use engine::Allow;
// surface: The assembled application: registries of everything the modules provided
pub use engine::App;
// surface: What a full check looks at (`integrity.start`)
pub use engine::Area;
// surface: The decision on the date of a document entered «на підставі»
// (`DocumentTypeMeta::base_date`)
pub use engine::BaseDate;
// surface: The base of a document entered «на підставі» (`FromBasis`): which documents qualify and
// how they are read for filling
pub use engine::Basis;
// surface: Legal basis of a parameter value (`status` in the API), not whether it applies today
// (that is `NormEffect`)
pub use engine::BasisKind;
// surface: The reads whose cost does not grow with the database
pub use engine::BoundedReads;
// surface: The state of a document in the books besides its posting status (`businessState` of
// `doc.get` and of the rows of `doc.list`)
pub use engine::BusinessState;
// surface: What a document type is in accounting terms
pub use engine::Cap;
// surface: Filter of `ReadCtx::catalog_list`
pub use engine::CatalogFilter;
// surface: The whole chart loaded in memory, with tree navigation
pub use engine::Chart;
// surface: Shared state of one check: the chart (loaded once), display names, memos of the rules
// and the rule set stamps of closed periods
pub use engine::CheckCtx;
// surface: Context values of a form
pub use engine::ChoiceContextKey;
// surface: What `HoldsFn` judges: one value `id` of the target for the organization `org` of the
// form, the argument `arg` of the predicate and the date `on` of the form
pub use engine::ChoiceHolds;
// surface: A list of codes: the values of an `enum` without fields and the code each is stored as
pub use engine::CodeEnum;
// surface: What one evaluation of a rule costs: the unit it is run for
pub use engine::Cost;
// surface: The method applied to an organization instead of the option of a clause
// (`NumberedOption::applied`)
pub use engine::AppliedMethod;
// surface: The value of a clause in words (`NumberedOption::describe`)
pub use engine::DescribeValue;
// surface: A human-readable diagnostic (in Ukrainian) with its cause and fix suggestions: the
// shared `Diagnostic` schema of results that carry diagnostics (closing, step previews)
pub use engine::Diagnostic;
// surface: What the values of a code dimension that is not an enumeration are (a dimension without
// a reference type and without labels of its codes)
pub use engine::DimFormat;
// surface: The judgement of a saved version of a document: what the form warns with and the closing
// names, from one trial computation
pub use engine::DocJudgement;
// surface: A document: the header fields, table parts and totals are stored as JSON, the rest as
// columns
pub use engine::Document;
// surface: How the accountant may type a side of a mirrored account, and what to use instead
pub use engine::EntryPolicy;
// surface: Option of an `enum` field; `fieldStates.<field>.options` lists those of the organization
pub use engine::EnumValue;
// surface: Engine error
pub use engine::Error;
// surface: Field description
pub use engine::FieldMeta;
// surface: What a rule found: the object, the figures and the text
pub use engine::Finding;
// surface: Where a rule blocks: the earliest point at which a violation stops the accountant
pub use engine::Gate;
// surface: A write into a periodic information register made by posting (deleted on unpost/repost)
pub use engine::InfoWrite;
// surface: The reads of an interactive read use case (see the module docs)
pub use engine::InteractiveReads;
// surface: A rule of the books
pub use engine::Invariant;
// surface: When a rule is checked
pub use engine::InvariantKind;
// surface: Inventory valuation method
pub use engine::InventoryMethod;
// surface: The two bricks of a section: «S: перегляд» and «S: робота» (the second has the first)
pub use engine::Level;
// surface: Link from a diagnostic or a report cell to an object
pub use engine::Link;
// surface: What a module declares about itself
pub use engine::Manifest;
// surface: The reason a manifest gives for a document type without a print form (`Manifest::unprinted`)
pub use engine::NoPrintForm;
// surface: What a mirror compares: the register resource with a value of the entries
pub use engine::Measure;
// surface: A schema migration
pub use engine::Migration;
// surface: The declaration of the ledger mirror of a register (see the module documentation)
pub use engine::Mirror;
// surface: A functional module
pub use engine::Module;
// surface: What a module registers through: the application builder seen as module
// `ModuleBuilder::id`
pub use engine::ModuleBuilder;
// surface: Caching name resolver (see `ReadCtx::names`)
pub use engine::Names;
// surface: One version of a norm: its dates, value, kind and fields of its basis, layer, and the
// flag of a version the accountant withdrew
pub use engine::NormVersion;
// surface: An account of «Інші залишки» a module offers (`SetupStep::opening_account_offer`)
pub use engine::OpeningAccountOffer;
// surface: The profile of an organization used by `Visibility`
pub use engine::OrgProfile;
// surface: What one `step` did
pub use engine::Outcome;
// surface: A record under a key of another document: refused or kept
pub use engine::Overlap;
// surface: Details of a party to a document (organization, counterparty, employee) for print forms
// (Art. 9 of Law 996-XIV: name, codes, address, bank account)
pub use engine::Party;
// surface: An explicit operation that may write into the locked period of an organization: the days
// from `from` are open for the call that runs it (`WriteCtx::with_period_key`)
pub use engine::PeriodKey;
// surface: Where a side is typed: the rules differ in the texts and in what a credit means
pub use engine::Place;
// surface: Where a document type, catalog type or report appears in the sections of the client
// (`meta.sections`)
pub use engine::Placement;
// surface: The input of a module check that `policy.set` runs
pub use engine::PolicyCheckRequest;
// surface: Problems a module check found: errors reject the policy, warnings do not
pub use engine::PolicyIssues;
// surface: A section of the accounting policy order: the clauses of one policy section under a
// permanent number and a title
pub use engine::PolicyOrderSection;
// surface: Reading the typed accounting policy (`ctx.policy(org, date)`)
pub use engine::PolicyReadExt;
// surface: The reads a posting may do (module docs): the bounded reads plus scans of the books and
// documents
pub use engine::PostingReads;
// surface: Read access for print forms
pub use engine::PrintCtx;
// surface: The language of a printed form: the `language` parameter of `print.document` /
// `print.report` and the values of `PrintFormRef.languages`
pub use engine::PrintLanguage;
// surface: A processor (обробка) or special screen placed in a section: opened by a client `route`
// and/or run as an RPC `method` with `{org}`
pub use engine::ProcessorMeta;
// surface: The typical value of an option that depends on the profile of a new organization (a
// typical value is declared only once, at its option)
pub use engine::ProfileDefault;
// surface: A flag of the profile of an organization
pub use engine::ProfileFlag;
// surface: Read-only context
pub use engine::ReadCtx;
// surface: What a calculator reads besides the books (`Calculator::reads`)
pub use engine::Reads;
// surface: The movements and entries of one recorder, read once for all document rules
pub use engine::RecorderData;
// surface: A resource value
pub use engine::ResValue;
// surface: The result of the platform's calls, with its `Error`
pub use engine::Result;
// surface: A JSON object: a document header, a table row, catalog `data`, the params of a report
pub use engine::Row;
// surface: What is declared about a rule of the module (`ModuleBuilder::rule`)
pub use engine::RuleDecl;
// surface: The metadata of a rule of the books
pub use engine::RuleMeta;
// surface: Which rules a closing step runs
pub use engine::RuleScope;
// surface: A client section
pub use engine::SectionMeta;
// surface: The parsed, pre-validated draft of the wizard
pub use engine::SetupDraft;
// surface: State shared by the steps of one `org.create` call
pub use engine::SetupState;
// surface: A step of `org.create`
pub use engine::SetupStep;
// surface: Severity of a diagnostic
pub use engine::Severity;
// surface: One shortage reported by negative balance control
pub use engine::Shortage;
// surface: A document named in a `Shortage`
pub use engine::ShortageDocument;
// surface: One side of an entry: a chart account with the stored values of its analytics, either
// typed by the constant (`ChartAccount::with`, `ChartAccount::side`) or placed by kind on an
// account read from data (`Side::by_kind`)
pub use engine::Side;
// surface: A typed side as the hooks of the owner see it
pub use engine::SideInput;
// surface: A problem of a typed side: the key of the row field it concerns (`drSub2`, `sub1`,
// `amount`…), the text and whether it is only a warning
pub use engine::SideProblem;
// surface: What the owner of a mirror adds to the derived side: its own rejections and checks, the
// reason a subconto is required and the shape of the movement
pub use engine::SideRules;
// surface: A stored entry
pub use engine::StoredGlEntry;
// surface: The tax system of an organization (`organization.taxSystem`, `ORG_TAX_SYSTEMS`)
pub use engine::TaxSystem;
// surface: A condition over the profile of an organization
pub use engine::Visibility;
// surface: The production calendar by which the date rule shifts the date of a base
// (`BaseDate::from_last_workday`)
pub use engine::WorkCalendar;
// surface: A context with write access
pub use engine::WriteCtx;
