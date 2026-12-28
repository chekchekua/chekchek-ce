//! The demo databases: the story of the demo company and what a module adds to a month of it

// surface: Sums the dues per `(date, account, tax)`, in the order of their first appearance: one
// payment per tax and day in volume modes
pub use engine::demo::aggregate_dues;
// surface: Amount in a field of a response (missing or empty → zero)
pub use engine::demo::amount_of;
// surface: Calls a registered RPC method inside the current transaction, without running the
// calculators (`WriteCtx::call_handler`)
pub use engine::demo::call;
// surface: Human-readable text of a failed closing: the error and the errors of the steps
pub use engine::demo::failure_text;
// surface: An identifier in a value (a JSON string)
pub use engine::demo::id_in;
// surface: Identifier in the `id` field of a response
pub use engine::demo::id_of;
// surface: A `DemoMembers` contribution that makes the module a member of `template`
pub use engine::demo::member;
// surface: Runs what the form does by itself with a draft: the commands of its type that it runs on
// a new draft (`onNew`) and on an accepted change of a field (`onChange`)
pub use engine::demo::run_form_commands;
// surface: How far the calendar has come: the days of `period` up to `day` are done (0 means none),
// the month end of `period` is not
pub use engine::demo::Cursor;
// surface: Where a seeding stops (`through`)
pub use engine::demo::Cutoff;
// surface: The seeding session of a template: the transaction, the plan and the running month, the
// organization and what the parts share
pub use engine::demo::Demo;
// surface: The data that a module adds to every card of a catalog type that a demo makes through
// `Demo::catalog`, in the same save
pub use engine::demo::DemoCard;
// surface: The day of the month an anchored Month part runs on in volume modes (`DemoPart::on_day`)
pub use engine::demo::DemoDay;
// surface: Module memberships in the demo templates (`Many`, a platform extension point)
pub use engine::demo::DemoMembers;
// surface: A part of a demo template written by a module
pub use engine::demo::DemoPart;
// surface: A demo person: a fictional name (the login), a position and one seed role
pub use engine::demo::DemoPerson;
// surface: SplitMix64: a deterministic stream of 64-bit numbers and the draws built on it
pub use engine::demo::DemoRng;
// surface: The body of a part
pub use engine::demo::DemoRun;
// surface: The saved sessions of the volume seedings (`Optional`, a platform extension point)
pub use engine::demo::DemoSessions;
// surface: When a part runs
pub use engine::demo::DemoStage;
// surface: A volume seeding session as it is saved between calls
pub use engine::demo::DemoState;
// surface: The templates of the demo data: the codes above, in the order the demo module lists them
// (the list of the API is this enum)
pub use engine::demo::DemoTemplate;
// surface: When the form runs the commands of a type by itself (`run_form_commands`)
pub use engine::demo::FormRun;
// surface: A value a part leaves for a later part of another module
pub use engine::demo::Handover;
// surface: A receipt whose supplier's tax invoice the VAT part registers
pub use engine::demo::IncomingInvoice;
// surface: The act to a Ukrainian customer the VAT part draws up the tax invoice of
pub use engine::demo::InvoiceOfAct;
// surface: The claim of a sick leave to the Pension Fund the payroll part files (the day it is
// filed and the amount the Fund finances), for the financing the cash part books
pub use engine::demo::PfuClaim;
// surface: A receipt of a nonresident's services, on which the VAT part charges VAT by a tax
// invoice of type 14 (п. 208.2 ПКУ)
pub use engine::demo::ReverseChargeReceipt;
// surface: The plan of a seeding of a volume mode: the calendar from `start` to `through`
pub use engine::demo::SeedPlan;
// surface: Where the calendar is when it picks the parts to run (`DemoPart::runs`)
pub use engine::demo::Slot;
// surface: The month of the demo year whose current account statement is imported from the
// client-bank file (the cash part of `demo_trade`)
pub use engine::demo::StatementMonth;
// surface: The months of the story within the calendar: `first..=through` of `year`
pub use engine::demo::StoryMonths;
// surface: A tax that the part that computed it leaves for the part that pays it (the bank payment
// of the cash module); dues are kept in the order they are due
pub use engine::demo::TaxDue;
// surface: The VAT payable that the VAT part leaves for the cash part to top up СЕА
pub use engine::demo::VatTopup;
// surface: How much the volume layer generates (`demo.seed {volume}`)
pub use engine::demo::Volume;
// surface: The sole proprietor of the 3rd group
pub use engine::demo::DEMO_FOP3;
// surface: The IT company, resident of Дія Сіті
pub use engine::demo::DEMO_IT_DIIA;
// surface: The password of every demo person; the login screen of a demo database shows it
pub use engine::demo::DEMO_PASSWORD;
// surface: The bakery
pub use engine::demo::DEMO_PRODUCTION;
// surface: Wholesale trading company (the original `demo.seed`)
pub use engine::demo::DEMO_TRADE;
// surface: The trading company with a retail shop
pub use engine::demo::DEMO_TRADE_RETAIL;
// surface: The version of the volume-layer generators, part of every `Demo::rng` stream and of the
// saved session
pub use engine::demo::GEN_VERSION;
// surface: The session value (`Demo::put`) that says the seeding is closing again the months that
// an upgrade of chekchek made «потребує перезакриття» (`mod-demo`, `scenario::calendar`)
pub use engine::demo::RECLOSING;

/// Generators of the volume layer: fictional people, companies, requisites with valid check digits,
/// addresses, and the calendar factors of the flows
pub mod generators {

    /// Fictional addresses in real cities
    pub mod addresses {
        // surface: An address drawn from `rng`: a city by its weight, a street, a building 1–120,
        // an office in two of three addresses
        pub use engine::demo::generators::addresses::address;
    }

    /// Calendar factors of the flows: the season of a month, the weight of a weekday and the spread
    /// of a monthly count over the days of the month
    pub mod calendar {
        // surface: Saturday or Sunday
        pub use engine::demo::generators::calendar::is_weekend;
        // surface: `per_month` at the season of `month`, rounded half up (at least 1 when
        // `per_month` is not 0)
        pub use engine::demo::generators::calendar::seasonal;
        // surface: How many of the `total` events in the month of `date` fall on `date`, with the
        // days weighted by `weight`
        pub use engine::demo::generators::calendar::spread;
        // surface: The weight of a weekday in per mille: Monday–Thursday 1 000, Friday 1 100,
        // Saturday 300, Sunday 0
        pub use engine::demo::generators::calendar::weekday_per_mille;
        // surface: Monday to Friday get 1 000, the weekend 0: the weight of office work without
        // holidays
        pub use engine::demo::generators::calendar::weekdays_only;
    }

    /// Fictional companies: a legal form and a coined two-part name from curated roots, unique in
    /// the database; a ЄДРПОУ from the block `59…`, the ІПН of a VAT payer, an IBAN and an address
    /// (`super::requisites`, `super::addresses`)
    pub mod companies {
        // surface: The coined name of the `n`-th company of `template` (distinct for `n` below
        // `NAMES`)
        pub use engine::demo::generators::companies::coined_name;
        // surface: The `n`-th company in the database of `template`
        pub use engine::demo::generators::companies::company;
        // surface: The legal form of a legal entity
        pub use engine::demo::generators::companies::Form;
    }

    /// Fictional people: unique full names in Ukrainian, an explicit sex, a birth date in the age
    /// range of the role, a РНОКПП that encodes both (`super::requisites::rnokpp`), a phone in the
    /// fictional block `+38044555xxxx` and an e-mail at `example.com`
    pub mod people {
        // surface: The `n`-th person in the database
        pub use engine::demo::generators::people::person;
        // surface: A person's sex (the card `person`: `MALE` / `FEMALE`)
        pub use engine::demo::generators::people::Sex;
    }

    /// Requisites of fictional companies and people with valid check digits (verified against the
    /// validators of `requisites`)
    pub mod requisites {
        // surface: The IBAN of the `n`-th account in the database: the bank `30009x` (`x` = `n mod
        // 10`) and the account `00000 2600` + `n` in ten digits
        pub use engine::demo::generators::requisites::iban;
    }
}

/// The session contract of the volume layer
pub mod vol {
    // surface: The role of the `n`-th volume object of a kind: `role("wh", 1)` = `wh.vol.1`
    pub use engine::demo::vol::role;
    // surface: The kind of a customer
    pub use engine::demo::vol::CustomerKind;
    // surface: `vol.material_demand`
    pub use engine::demo::vol::MaterialDemand;
    // surface: How a customer pays
    pub use engine::demo::vol::PayProfile;
    // surface: `vol.payables`: what the organization owes a supplier for a document of the volume
    // layer
    pub use engine::demo::vol::Payable;
    // surface: `vol.receivables`: what a customer owes for a document of the volume layer
    pub use engine::demo::vol::Receivable;
    // surface: The kind of a person on the payroll, in the words of the templates
    pub use engine::demo::vol::StaffKind;
    // surface: The kind of a supplier
    pub use engine::demo::vol::SupplierKind;
    // surface: `vol.customers`: a customer of the volume layer with its contract
    pub use engine::demo::vol::VolCustomer;
    // surface: `vol.items`: goods of the volume layer
    pub use engine::demo::vol::VolItem;
    // surface: `vol.recipes`: what a volume product is made of — the materials of 100 pieces, the
    // main one first (the specification of the production part)
    pub use engine::demo::vol::VolRecipe;
    // surface: `vol.services`: services of the volume layer (sold or bought)
    pub use engine::demo::vol::VolService;
    // surface: `vol.staff`: a person on the payroll of the volume layer
    pub use engine::demo::vol::VolStaff;
    // surface: `vol.suppliers`: a supplier of the volume layer with its contract
    pub use engine::demo::vol::VolSupplier;
    // surface: `vol.retail_sales`: a Z-report of a volume shop
    pub use engine::demo::vol::ZReport;
    // surface: The role of the second bank account of the organization
    pub use engine::demo::vol::BANK_SECOND;
    // surface: Rows appended to the money table of the opening document
    pub use engine::demo::vol::OPENING_CASH;
    // surface: Rows appended to the settlements table of the opening document
    pub use engine::demo::vol::OPENING_SETTLEMENTS;
    // surface: Rows appended to the stock table of the story's opening document, exactly as the
    // document `opening_balance` takes them; empty in `OFF` mode
    pub use engine::demo::vol::OPENING_STOCK;
}
