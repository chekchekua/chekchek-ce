//! Metadata used by the Flutter client to build forms, and by the engine for generic validation

// surface: The default of a cost address field: the address with only the account `account`,
// `{"account": "92"}` (the card fills in the rest from the analytics of the account)
pub use engine::meta::address_default;
// surface: The name of the part of a cost address that holds the value of the kind `kind`:
// `analytics.<kind>`, which is the path of the value in the address and of its error
pub use engine::meta::address_part_name;
// surface: `param` — what is filtered on the target
pub use engine::meta::ChoiceParam;
// surface: A condition on the values of a form (`visibleWhen`, `requiredWhen`, `readOnlyWhen`,
// `when`)
pub use engine::meta::Condition;
// surface: Check-digit validation of a field
pub use engine::meta::FieldCheck;
// surface: Kind of a field (`FieldMeta.kind`)
pub use engine::meta::FieldKind;
// surface: Field description
pub use engine::meta::FieldMeta;
// surface: Role of a standard header field of a document (`FieldMeta.role`): the same meaning in
// every document type, so the client lays them out and finds them alike
pub use engine::meta::FieldRole;
// surface: The figures of a matrix of a document (`matrixInfo.<table>` of `doc.get`,
// `doc.recalculate`, form commands)
pub use engine::meta::MatrixInfo;
// surface: Matrix of a table
pub use engine::meta::MatrixShape;
// surface: A field's party (`FieldMeta.party`, `x-party` in the API schema)
pub use engine::meta::PartyMeta;
// surface: A role of a document party
pub use engine::meta::PartyRole;
// surface: The side of settlements a role is on (the dimension `side` of the register
// `settlements`): the party is our customer or our supplier
pub use engine::meta::PartySide;
// surface: Where a document type, catalog type or report appears in the sections of the client
// (`meta.sections`)
pub use engine::meta::Placement;
// surface: What a related link points to (`RelatedMeta::kind`)
pub use engine::meta::RelatedKind;
// surface: A related object of a document or catalog type (`related`)
pub use engine::meta::RelatedMeta;
// surface: Meaning of an enum value that is a status (`EnumValue::outcome`)
pub use engine::meta::ValueOutcome;
// surface: Tone of a value
pub use engine::meta::ValueTone;
// surface: The condition of choice of an account by its code or the code of its parent (`$account`:
// a prefix of the code, `FieldMeta::posting_account`)
pub use engine::meta::ACCOUNT_PARAM;
// surface: The part «рахунок» of a cost address (`FieldMeta::address_account`)
pub use engine::meta::ADDRESS_ACCOUNT;
// surface: The condition of choice of an account without subaccounts (`FieldMeta::posting_account`)
pub use engine::meta::LEAF_PARAM;

/// The date of a document entered «на підставі»
pub mod base_date {
    // surface: Whether `d` is a working day according to the calendar of the build (the port
    // `WorkCalendar`; without it, every weekday is)
    pub use engine::meta::base_date::is_working_day;
    // surface: `d`, or the nearest working day before it according to `working` (ч. 2 ст. 115 КЗпП:
    // a pay day that falls on a day off moves to the working day before it)
    pub use engine::meta::base_date::working_on_or_before;
    // surface: The decision on the date of a document entered «на підставі»
    // (`DocumentTypeMeta::base_date`)
    pub use engine::meta::base_date::BaseDate;
}

/// The side of a document entered «на підставі»
pub mod base_side {
    // surface: The side of a document entered «на підставі» (`DocumentTypeMeta::base_side`)
    pub use engine::meta::base_side::BaseSide;
}

/// Derived fields: values that the program derives from other fields of the same form (the VAT rate
/// of a row from its item and the status of the seller, the expense account of an employee from the
/// division, the kind, currency and VAT mode of a contract from its counterparty) **until the
/// accountant changes them by hand**
pub mod derived {
    // surface: Whether a value is blank: missing, `null`, an empty string or list
    pub use engine::meta::derived::blank;
    // surface: The forced value of a derived cost address (`derive_force`)
    pub use engine::meta::derived::complete_address;
    // surface: Whether the rule of a derived field leaves the value of the map alone: typed by the
    // accountant or taken by the program on purpose
    pub use engine::meta::derived::is_kept;
    // surface: Whether the derived field `field` of the map was set by hand
    pub use engine::meta::derived::is_manual;
    // surface: A rule that offers a new form today's value (`Derived::Offer`, or
    // `Derived::Undecided` if there is none): a stored form keeps the one it took
    pub use engine::meta::derived::offers;
    // surface: A rule whose `None` means `Derived::Gone`: the ground of the value is in the form
    pub use engine::meta::derived::or_gone;
    // surface: A rule whose `None` means `Derived::Undecided`: the value is read from the cards,
    // and a stored form does not lose what they lack today
    pub use engine::meta::derived::or_undecided;
    // surface: Gives a derived field of the map back to its rule: neither manual nor taken
    pub use engine::meta::derived::release;
    // surface: Writes a value of a derived field that a module takes on purpose (a copy from a
    // base, the rate of the goods paid for) and marks it so
    pub use engine::meta::derived::set_taken_value;
    // surface: Marks the value a derived field of the map holds as taken on purpose
    pub use engine::meta::derived::take;
    // surface: The cost address that a rule derives (`derived`), plus the analytics that the
    // accountant added to the address the field holds (`current`) and that the derived one does not
    // name and the rule does not own (`own`
    pub use engine::meta::derived::with_added_analytics;
    // surface: The rule of a derived field
    pub use engine::meta::derived::DeriveFn;
    // surface: What a rule of a derived field reads: the form around the field
    pub use engine::meta::derived::DeriveScope;
    // surface: What the rule of a derived field returns for the form around it
    pub use engine::meta::derived::Derived;
    // surface: The key of a map (header, row) with the values the program took on purpose
    pub use engine::meta::derived::BASIS;
    // surface: The key in a map that holds the stamps of its derived fields: `{field: value}`, the
    // value the rule gave last (see the module docs)
    pub use engine::meta::derived::DERIVED;
    // surface: The key of a map (header, row, card data) that lists its derived fields set by hand
    pub use engine::meta::derived::MANUAL;
}

/// The labels every document gives to the same total
pub mod total_labels {
    // surface: The amount without VAT (trade, VAT, assets)
    pub use engine::meta::total_labels::AMOUNT;
    // surface: The compared quantity of `stock`
    pub use engine::meta::total_labels::QTY;
    // surface: the label of the total of a document
    pub use engine::meta::total_labels::TOTAL;
    // surface: the label of the VAT total of a document
    pub use engine::meta::total_labels::VAT;
    // surface: The totals of a document with VAT: the amount excluding VAT, the VAT and the total
    pub use engine::meta::total_labels::WITH_VAT;
}
