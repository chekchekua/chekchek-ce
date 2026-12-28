//! Documents: model, type trait, movement sets and storage

// surface: Whether a document type can currently be entered «на підставі» a source document
// (`doc.basedOnOption.list`, `doc.new`)
pub use engine::document::BasedOnCheck;
// surface: The day the operation of a document is booked on (`DocumentType::booked_on`)
pub use engine::document::BookedOn;
// surface: A document: the header fields, table parts and totals are stored as JSON, the rest as
// columns
pub use engine::document::Document;
// surface: An event of `Extension::after`
pub use engine::document::Event;
// surface: The location in a valued register that a costing request writes off from
pub use engine::document::Loc;
// surface: The reads of one phase of a query that picks its form at run time (`FastOrComputes`,
// `DependsOnParams`)
pub use engine::document::Phase;
// surface: What the row of a costing request sells: its item, its quantity and its line
pub use engine::document::RowGoods;
// surface: The row a costing request belongs to when it writes off a part of the set of the row
pub use engine::document::SetRow;

/// Document cost columns
pub mod cost_columns {
    // surface: The line of the costing request (and its entries) for part `part` of row `row` in a
    // cost table of `rows` rows: `part · rows + row + 1`
    pub use engine::document::cost_columns::cost_line;
    // surface: The row, in a cost table of `rows` rows, that an entry line belongs to (`cost_line`)
    pub use engine::document::cost_columns::row_of_line;
}

/// A damaged stored document has a body value that its field cannot read, written by an earlier
/// version of the program or around the API (the core save rejects such a value)
pub mod damage {
    // surface: Splits a reading of a stored document into its value or the damage it found
    pub use engine::document::damage::split;
}

/// The fill contract
pub mod fill {
    // surface: A row that the recalculation itself derives in a filled table (an indexation row, a
    // top-up to the minimum wage)
    pub use engine::document::fill::derived;
    // surface: `merge` into the table of `doc`
    pub use engine::document::fill::merge_into;
    // surface: A table part a form command fills (`DocumentType::filled_tables`)
    pub use engine::document::fill::FilledTable;
    // surface: A row a fill generated, the only thing a fill gives the table (`merge`)
    pub use engine::document::fill::Generated;
    // surface: The stable key of a filled table row, which identifies it across refills and edits
    pub use engine::document::fill::RowKey;
    // surface: The key that holds a row's origin in a filled table
    pub use engine::document::fill::ORIGIN;
}

/// The parties of a document: who they are according to the metadata (`PartyMeta`), by name and
/// with their roles
pub mod party {
    // surface: The deal party of a document as an id (`deal_party`); `None` if there is no deal
    // party or it is blank
    pub use engine::document::party::deal_party_id;
    // surface: The roles that the party fields in a document header have now, declared on the field
    // or taken from the operation of the document, each once, in the order of the fields
    pub use engine::document::party::header_roles;
}

/// A pass over many parties reads their posted documents in groups. «Заповнити» of the payroll
/// fills every employee, and each employee's calculation reads the documents that name him by the
/// index of the parties (`ReadCtx::posted_documents_of_party`
pub mod party_pass {
    // surface: Runs `f` and groups the reads that find the documents of `parties` of `org` through
    // the index of the parties (see the module docs)
    pub use engine::document::party_pass::grouped_by_party;
}
