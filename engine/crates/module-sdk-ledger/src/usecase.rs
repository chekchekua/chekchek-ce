//! The use cases: the typed input, the result, the access of a method

// surface: The description of a method (`RpcMethod::info`)
pub use engine::usecase::info;
// surface: the JSON Schema of a type without references
pub use engine::usecase::inline_schema_of;
// surface: `{"one_of": [<codes of T>]}`: the rule of a param of the list `T` in a schema built at
// run time (a literal list of codes in a `one_of` is the violation `literal-codes`)
pub use engine::usecase::one_of;
// surface: Reads the value of an object param as its type `T` at `path`
pub use engine::usecase::read_object;
// surface: The draft-07 schema of `T` for `Query::result_schema`
pub use engine::usecase::result_schema_of;
// surface: `validate_input` for a `Job`, whose start and every step validate the parameters
pub use engine::usecase::validate_job_input;
// surface: The access a method needs
pub use engine::usecase::Access;
// surface: Whether the dispatcher records a call as an operation in the change journal
pub use engine::usecase::AuditPolicy;
// surface: The budget of one step of a `Job` (its `Hold`): when the step began and how many units
// of work (the documents of a repost) it may take
pub use engine::usecase::Budget;
// surface: A short code in a receipt that is not an id: the public id of an agent token (`agt_…`),
// a currency, a report, a document type, a series of norms, a draft key
pub use engine::usecase::Code;
// surface: A method that changes data (module docs)
pub use engine::usecase::Command;
// surface: What the user is asked before calling a method that writes
pub use engine::usecase::Consent;
// surface: Params with a document under a key (`{doc, …}`); the document is validated by the rules
// of its type
pub use engine::usecase::DocInput;
// surface: A document or object number in a receipt («РН-000012»)
pub use engine::usecase::DocNumber;
// surface: Who may call a `Command` with `dryRun: true` (`x-dryRun`)
pub use engine::usecase::DryRun;
// surface: An error case a method declares: the OpenRPC document lists them under `errors` with the
// schema of `data` and a hint of what to do next
pub use engine::usecase::ErrorCode;
// surface: The speed of reading a form or a list: O(result) however large the database is
// (`Speed::Fast`)
pub use engine::usecase::Fast;
// surface: The class of a query that tries bounded reads first, such as the sections of «Закриття»
// or `doc.get` with a stored verdict
pub use engine::usecase::FastOrComputes;
// surface: The answer of a `FastOrComputes` query: done, or a request for the server to repeat the
// call as a computation
pub use engine::usecase::FastOrComputesAnswer;
// surface: How long a write may hold the writer of a database
pub use engine::usecase::Hold;
// surface: What validation has access to
pub use engine::usecase::InputCtx;
// surface: A long write (module docs
pub use engine::usecase::Job;
// surface: The messages of a receipt that are not warnings
pub use engine::usecase::Messages;
// surface: What a step of a `Job` gave: the cursor of the next step, or the result of the whole
pub use engine::usecase::Next;
// surface: The input of a use case without params: anything the request sends is ignored
pub use engine::usecase::NoInput;
// surface: The notices of a receipt
pub use engine::usecase::Notices;
// surface: The object params of an input described by their types: `input!` writes them from its
// `objects { … }`
pub use engine::usecase::ObjectParam;
// surface: the free-form objects an input declares with the type of each
pub use engine::usecase::Objects;
// surface: The value of a param `{"one_of": T}`: a code from the list `T` that passed the rule, as
// a value of the enum
pub use engine::usecase::OneOf;
// surface: The tables a method returns (`rpc.discover`, `output`)
pub use engine::usecase::OutputSchema;
// surface: an object of an input read into its type
pub use engine::usecase::ParsedObject;
// surface: The reads of one phase of a query that picks its form at run time (`FastOrComputes`,
// `DependsOnParams`)
pub use engine::usecase::Phase;
// surface: The plan of a `Job`: how many steps and where the first starts
pub use engine::usecase::Plan;
// surface: A method that only reads (see the module docs)
pub use engine::usecase::Query;
// surface: A rule of the object stage of a `Access::Document` or `Access::Catalog`
pub use engine::usecase::Rule;
// surface: an object of an input whose schema the metadata gives
pub use engine::usecase::SchemaByMetadata;
// surface: The area a `Job` reserves: an organization and its months
pub use engine::usecase::Scope;
// surface: The speed of a computation over a period or the whole database, such as a report or a
// check of the books (`Speed::SlowOnLargeData`)
pub use engine::usecase::SlowOnLargeData;
// surface: The stability of the method
pub use engine::usecase::Stability;
// surface: Why a `Job` stopped before a step (a condition broken by another write, a right
// revoked): a Ukrainian text the screen of the task shows
pub use engine::usecase::StopReason;
// surface: The target of a split in a table of a form: the field `#[field(split)]` of its rows
pub use engine::usecase::Target;
// surface: A trial (module docs)
pub use engine::usecase::Trial;
// surface: What happens to a trial that gave way (`x-holdsWriter`, `trial`)
pub use engine::usecase::TrialClass;
// surface: The input of a use case, validated from the raw JSON-RPC params
pub use engine::usecase::Validate;
// surface: The methods around it
pub use engine::usecase::Workflow;
// surface: The `SINCE` of a method named or added after `API_BASELINE` (`x-since`)
pub use engine::usecase::API_NEXT;

/// LIVR rules generated from metadata (`FieldMeta`)
pub mod meta_schema {
    // surface: The fields of the document object besides `header` and `tables` (the `Document`
    // structure of the API)
    pub use engine::usecase::meta_schema::document_envelope;
}

/// References that know what they point to
pub mod refs {
    // surface: A date `YYYY-MM-DD` (`Date`)
    pub use engine::usecase::refs::Date;
    // surface: The content of a file in base64 (`File`)
    pub use engine::usecase::refs::File;
    // surface: The schema of a moment of the server (UTC, ISO 8601)
    pub use engine::usecase::refs::Timestamp;
}
