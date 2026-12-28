//! The typed domain model: a Rust structure is the only source of the fields of a document, a
//! catalog card, a register record or a report

// surface: `doc_of` with the currencies of the amounts in a currency (`Currencies::of(ctx)`): the
// rows and the totals can take a currency field from the header
pub use engine::typed::doc_in;
// surface: Reads a stored document of `K` strictly (`FieldSet::read`, `TableSet::read`): every
// error of every part at once
pub use engine::typed::doc_of;
// surface: `draft_of` with the currencies of the amounts in a currency
pub use engine::typed::draft_in;
// surface: Reads a stored document of `K` as a draft
pub use engine::typed::draft_of;
// surface: A form's «Заповнити за …» command (Alt+F)
pub use engine::typed::fill_from_basis_field;
// surface: An account of the chart of accounts (`FieldMeta::account`, a code such as «631» or
// «3311»)
pub use engine::typed::Account;
// surface: Any document: the target of a `Link` to a document of any type (the first-event document
// of a tax invoice, the source of an accrual)
pub use engine::typed::AnyDoc;
// surface: A reference to a document of any type, such as a base document or the recorder of a
// movement
pub use engine::typed::AnyDocRef;
// surface: A reference to an item of a catalog of any type, for platform reads that take an item of
// unknown kind next to an organization
pub use engine::typed::AnyItemRef;
// surface: The base of a document entered «на підставі» (`FromBasis`): which documents qualify and
// how they are read for filling
pub use engine::typed::Basis;
// surface: The result of `fill_from_basis_field`, a form's «Заповнити за …» command
pub use engine::typed::BasisFieldFill;
// surface: The JSON of a body for `doc.save` / `catalog.save` written field by field (the module
// documentation)
pub use engine::typed::Body;
// surface: Another module's base
pub use engine::typed::ByCap;
// surface: A marker type of a document capability with its view
pub use engine::typed::CapKind;
// surface: A reference to a document of any type with the capability `C` (a document of another
// module, such as the invoice a payment pays, `Cap::InvoiceForPayment`)
pub use engine::typed::CapRef;
// surface: Another module's document read through a core view (`ByCap`)
pub use engine::typed::CapSource;
// surface: A catalog item with its typed data
pub use engine::typed::Card;
// surface: A catalog item with its data read as a draft: every field may be blank, a malformed one
// is blank and a problem
pub use engine::typed::CardDraft;
// surface: derives the fields of a catalog card from a structure
pub use engine::typed::CatalogFields;
// surface: A catalog type's invariants on the structure of its card (`impl CatalogInvariants for
// TemplateItem`), registered with `AppBuilder::catalog_invariants`
pub use engine::typed::CatalogInvariants;
// surface: A marker of a catalog type (`catalog_kind!`): `Ref<T>` of it is a field value
pub use engine::typed::CatalogKind;
// surface: The code of an item of the catalog `K`, kept as text (`FieldMeta::code_of`: a timesheet
// letter code «Р», «ВЧ» from `hr.time_code`)
pub use engine::typed::Code;
// surface: A column type of a report row: the column type of `Column` (`amount`, `date`, …) and the
// cell (the JSON of the value; for a code enum, its label)
pub use engine::typed::ColumnValue;
// surface: Resolves the currencies of a structure's amounts in a currency from database reads (the
// currency of a reference) and the document header (the source for a field of a row or of the
// totals)
pub use engine::typed::Currencies;
// surface: What `currency_of = …` may name: the identifier of a field (or a dimension) that is a
// reference to a currency, to an object with a currency, or a letter code
pub use engine::typed::CurrencyOf;
// surface: The class of a stored column of the books, or of a field of a classified card (the
// organization, the contract, the item, and the fields their extensions add), says what reads it
pub use engine::typed::DataClass;
// surface: Typed access to the table parts kept in the data of a catalog item (a `Row`)
pub use engine::typed::DataTables;
// surface: The type of a dimension of a register record: its definition and its text in `d1…`
pub use engine::typed::DimValue;
// surface: A document with its typed header, table parts and totals
pub use engine::typed::Doc;
// surface: A draft with its typed parts: every field may be blank (`Drafted`)
pub use engine::typed::DocDraft;
// surface: derives the header of a document from a structure
pub use engine::typed::DocFields;
// surface: A document type's invariants on its structure (`impl DocInvariants for BankPayment`)
pub use engine::typed::DocInvariants;
// surface: derives the kinds of operation of a document from an enum
pub use engine::typed::DocOperation;
// surface: derives the tables of a document from a structure
pub use engine::typed::DocTables;
// surface: derives the totals of a document from a structure
pub use engine::typed::DocTotals;
// surface: A code enum (`#[derive(FieldEnum)]`, and `<Op>Kind` of `#[derive(DocOperation)]`), the
// value of an enumeration field: the document stores its code, and it has a label
pub use engine::typed::FieldEnum;
// surface: The name of a structure field, typed by its value and by the structure that declares it
pub use engine::typed::FieldId;
// surface: The name of a field of the structure `O`, without its type: from `FieldId::key`, or from
// `FieldKey::find` for a name that a check computed (a path of a message)
pub use engine::typed::FieldKey;
// surface: A field name without its type, for a list of fields of different types passed to a
// builder that takes names (`computed_from`, `control_negative`)
pub use engine::typed::FieldName;
// surface: A structure of fields: a document header, a table row, the data of a catalog card, the
// parameters of a report, the fields another module adds
pub use engine::typed::FieldSet;
// surface: The type of a structure field (`#[derive(DocFields)]` and the others)
pub use engine::typed::FieldValue;
// surface: The «на підставі» factory: fills a new document from its base `B` (`impl
// FromBasis<BankReceipt> for BankPayment`)
pub use engine::typed::FromBasis;
// surface: The stored parts of an information record
pub use engine::typed::InfoParts;
// surface: A record of an information register: `#[derive(RegisterRecord)]` with `#[register(code =
// …, label = …, info, overlap = exclusive, class = closing_input)]`
pub use engine::typed::InfoRecordValue;
// surface: The condition of a `KeyFilter`
pub use engine::typed::KeyCond;
// surface: A list condition on a search key: the field (its JSON key, or `<table>.<field>` for a
// field of a row) and a condition on its stored value
pub use engine::typed::KeyFilter;
// surface: A marker type of a catalog type or document type, carrying its code
pub use engine::typed::Kind;
// surface: The number (from 1) of a row of the numbering `T`
pub use engine::typed::LineRef;
// surface: The row numbering a `LineRef` points into: a marker type of the module that owns the
// numbering
pub use engine::typed::LineSpace;
// surface: A reference from a document field to another document, with the link kind `K`:
// `Link<links::Pays, ByCap<InvoiceForPayment>>` is the invoice a payment pays
pub use engine::typed::Link;
// surface: The structure with no fields (a document without totals)
pub use engine::typed::NoFields;
// surface: A document without table parts
pub use engine::typed::NoTables;
// surface: The JSON form of a decimal value (`Body::form`)
pub use engine::typed::NumForm;
// surface: A document operation: an enum whose variants hold only the fields of that operation
// (`#[derive(DocOperation)]`)
pub use engine::typed::Operation;
// surface: An account that entries go to, chosen in a field (an accounting policy option
pub use engine::typed::PostingAccount;
// surface: A reference to an item of the catalog `T` or to a document of the type `T`
pub use engine::typed::Ref;
// surface: A record of an accumulation register: `#[derive(RegisterRecord)]` with `#[register(code
// = …, label = …, balance | turnover)]`
pub use engine::typed::RegisterRecord;
// surface: What a «на підставі» document fills from its base
pub use engine::typed::Remainder;
// surface: The parameters of a report or a processing: `#[derive(ReportParams)]`
pub use engine::typed::ReportParams;
// surface: A row; `cells` keys match column keys
pub use engine::typed::ReportRow;
// surface: A row of a report: `#[derive(ReportRow)]`
pub use engine::typed::ReportRowValues;
// surface: derives the totals of a report from a structure
pub use engine::typed::ReportTotals;
// surface: The type of a resource of an accumulation register
pub use engine::typed::ResourceValue;
// surface: The value of a subconto field whose kind follows an account (`ctor = subconto(F.account,
// 1)`) or a kind field (`ctor = subconto_value(F.kind)`)
pub use engine::typed::SubcontoValue;
// surface: The name of a table part, typed by the structure of its rows `T` and by the table parts
// structure `O` that declares it (`#[derive(DocTables)]`
pub use engine::typed::TableId;
// surface: The table parts of a document (`#[derive(DocTables)]`), each a `Vec` of rows of a
// `FieldSet`
pub use engine::typed::TableSet;
// surface: The table parts of a stored document
pub use engine::typed::Tables;
// surface: What an issue took: per pool, and the shortage (units beyond the stock, without a price)
pub use engine::typed::Taken;
// surface: A document type with a typed body
pub use engine::typed::TypedDocument;
// surface: Typed access to one field of a row by its identifier
pub use engine::typed::TypedRow;

/// What the derives of the model call; a module names it only in a hand-written twin of a derive
pub mod __private {
    // surface: Reads a value of a code enum
    pub use engine::typed::__private::read_enum;
}
