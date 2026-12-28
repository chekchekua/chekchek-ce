//! The demo people of a demo database

// surface: Checks the rows of a commission
pub use engine::people::check_commission;
// surface: The non-deleted employee cards of an organization (all organizations with `None`)
pub use engine::people::employees;
// surface: «Матеріально відповідальна особа»: one field type for every document and card that names
// the person in charge of the valuables
pub use engine::people::mvo;
// surface: Declares the field of a **card** (`meta = engine::people::mvo_of_card`): the employees
// working today
pub use engine::people::mvo_of_card;
// surface: The name on the person card `person`; `None` if the card is gone or names nobody (a
// dangling reference is printed blank)
pub use engine::people::person_name;
// surface: The person card of the employee record `employee` (`None` if the record is gone or names
// no person card)
pub use engine::people::person_of_record;
// surface: The signatory for the person `person` of an operation of the organization `org` on `on`
pub use engine::people::person_signatory;
// surface: Declares a person field of a **document** for someone who may be the entrepreneur
// himself (`meta = engine::people::person_signer`
pub use engine::people::person_signer;
// surface: The position of an employee card (`None` without one): its name as the signatures of the
// primary documents print it (ст. 9 Закону № 996-XIV)
pub use engine::people::position_of;
// surface: `signatory` for an optional reference; `None` if no person is named
pub use engine::people::signatory_of;
// surface: «Особа документа»: one declaration for every field of a document or a card that names a
// person of the organization responsible for an operation or signing a form (the master who hands
// over the products, the storekeeper who accepts them, the head of a shop, the person who approves
// an order or an act)
pub use engine::people::signer;
// surface: The materially responsible person on the card of the warehouse `warehouse`
// (`warehouse.data.responsible`)
pub use engine::people::warehouse_mvo;
// surface: Picks the commission of a document the program creates itself (the demo, the samples of
// the forms)
pub use engine::people::working_commission;
// surface: Picks the materially responsible person for a document the program creates itself (the
// demo, the samples of the forms) on `on`
pub use engine::people::working_mvo;
// surface: Picks, for a document the program creates itself (the demo, the samples of the forms),
// the person of an operation on `on` who may be the entrepreneur (`PERSON_OF_ORG_ON`)
pub use engine::people::working_person_signer;
// surface: Picks the person for a document the program creates itself (the demo, the samples of the
// forms) on `on`
pub use engine::people::working_signer;
// surface: A commission member: the employee record and whether this member is the chairman
pub use engine::people::CommissionMember;
// surface: The base employee card (`employee.data`); the personnel records module extends it
// (`AppBuilder::catalog_extension_after`)
pub use engine::people::EmployeeData;
// surface: A signatory of a form: the name from the person card and the position on the date
pub use engine::people::Signatory;
// surface: What a module that does not know the personnel records reads of a hire (`Cap::Hire`)
pub use engine::people::HireView;
// surface: The label of the commission table in every document
pub use engine::people::COMMISSION_LABEL;
// surface: The name of the commission table in every document
pub use engine::people::COMMISSION_TABLE;
// surface: «Працює на дату» (`@employedOn ← date`): the employees working in the organization on
// the date
pub use engine::people::EMPLOYED_ON;
// surface: Code of the employee catalog
pub use engine::people::EMPLOYEE;
// surface: «Може бути матеріально відповідальною особою на дату» (`@mvoOn ← date`)
pub use engine::people::MVO_ON;
// surface: Code of the natural person catalog
pub use engine::people::PERSON;
// surface: Code of the position catalog
pub use engine::people::POSITION;
// surface: Field of the base card `employee`: the position (a reference to `POSITION`)
pub use engine::people::POSITION_FIELD;

/// The base card `employee` (Працівники)
pub mod employee {
    // surface: The base employee card (`employee.data`); the personnel records module extends it
    // (`AppBuilder::catalog_extension_after`)
    pub use engine::accounting::people::employee::EmployeeData;
    // surface: Whether a РНОКПП of an employee card is well-formed: 10 digits (п. 70.2 ПКУ)
    pub use engine::people::employee::rnokpp_is_valid;
}

/// `person`: the natural person, a tenant-level card that the employee records of the organizations
/// link to
pub mod person {
    // surface: The birth date and the sex a card has once saved (`fill`): its own, otherwise the
    // typical values its РНОКПП encodes
    pub use engine::accounting::people::person::birth_and_sex;
    // surface: A natural person's card (`person.data`; its tables are `ChildRow`, `PspBenefitRow`
    // and `DisabilityRow`)
    pub use engine::accounting::people::person::PersonData;
    // surface: The citizenship of a person (`person.citizenship`)
    pub use engine::people::person::Citizenship;
    // surface: A generated person
    pub use engine::people::person::Person;
    // surface: The kind of the tax social benefit (ПКУ п. 169.1): `person.pspBenefits[].kind`
    pub use engine::people::person::PspKind;
    // surface: The sex of a person (`person.sex`)
    pub use engine::people::person::Sex;
}

/// The base card `position` (Посади)
pub mod position {
    // surface: One analytics position of an account: the subconto kind (the code the chart stores,
    // which is the code of its catalog) and whether an entry side must fill it
    pub use engine::people::position::Position;
    // surface: The card of a position (`position.data`): the code of the Класифікатор професій ДК
    // 003:2010; the module of the personnel records adds the rest
    pub use engine::people::position::PositionData;
}
