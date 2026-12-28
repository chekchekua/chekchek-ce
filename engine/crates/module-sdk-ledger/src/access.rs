//! The permissions a module declares and the roles of the core it grants them to

// surface: A brick: a named set of permissions roles are made of
pub use engine::access::Brick;
// surface: The bricks of the core and of the modules (the section bricks are generated, not
// declared)
pub use engine::access::Bricks;
// surface: An action on a catalog type
pub use engine::access::CatAction;
// surface: An action on a document type
pub use engine::access::DocAction;
// surface: A module's part in a brick or a role of the core: «add my objects or my section to the
// brick / role of the core X»
pub use engine::access::Grant;
// surface: The parts of a module in a brick, a role or a section brick of the core
pub use engine::access::Grants;
// surface: The two bricks of a section: «S: перегляд» and «S: робота» (the second has the first)
pub use engine::access::Level;
// surface: A part of a brick, a role or a contribution
pub use engine::access::Part;
// surface: One permission named in code: built from a marker type or a constant, never from a
// string (`Perm::document::<kinds::BankPayment>(DocAction::Post)`)
pub use engine::access::Perm;
// surface: An action on a processor of the menu: open its screen and call its reading methods, run
// its writing methods
pub use engine::access::ProcAction;
// surface: A role of the seed: the program writes it into a database as a system role
pub use engine::access::RoleSeed;
// surface: The seed roles of the core and of the modules
pub use engine::access::RoleSeeds;
// surface: A cross-cutting permission of the core or of a module: the period lock date, the
// accounting policy, the users
pub use engine::access::Special;
// surface: The special permissions of the core and of the modules
pub use engine::access::Specials;
// surface: This database: its backups, restoring and resetting (the platform's `system.reset` names
// it)
pub use engine::access::ADMIN_BASES;

/// The bricks of the catalog
pub mod bricks {
    // surface: The reports of the general ledger
    pub use engine::access::bricks::GL_REPORTS;
    // surface: The manual operations and the opening balances
    pub use engine::access::bricks::MANUAL_ENTRIES;
    // surface: The accounting setup: the policy, the versions of the norms, the organizations, the
    // wizard, the chart, the transfer from BAS / 1С (`norms.versions.set` of the platform names it)
    pub use engine::access::bricks::SETUP;
}

/// The roles of a database and the roles of its users
pub mod roles {
    // surface: the seeded role ACCOUNTANT
    pub use engine::access::roles::ACCOUNTANT;
    // surface: the seeded role ADMINISTRATOR
    pub use engine::access::roles::ADMINISTRATOR;
    // surface: the seeded role ASSETS_ACCOUNTANT
    pub use engine::access::roles::ASSETS_ACCOUNTANT;
    // surface: the seeded role CHIEF_ACCOUNTANT
    pub use engine::access::roles::CHIEF_ACCOUNTANT;
    // surface: the seeded role HR_OFFICER
    pub use engine::access::roles::HR_OFFICER;
    // surface: the seeded role INVENTORY_ACCOUNTANT
    pub use engine::access::roles::INVENTORY_ACCOUNTANT;
    // surface: the seeded role MANAGER
    pub use engine::access::roles::MANAGER;
    // surface: the seeded role PAYROLL_ACCOUNTANT
    pub use engine::access::roles::PAYROLL_ACCOUNTANT;
    // surface: the seeded role PURCHASES_ACCOUNTANT
    pub use engine::access::roles::PURCHASES_ACCOUNTANT;
    // surface: the seeded role SALES_ACCOUNTANT
    pub use engine::access::roles::SALES_ACCOUNTANT;
    // surface: the seeded role SYSTEM_ADMINISTRATOR
    pub use engine::access::roles::SYSTEM_ADMINISTRATOR;
    // surface: the seeded role TAX_ACCOUNTANT
    pub use engine::access::roles::TAX_ACCOUNTANT;
    // surface: the seeded role TREASURER
    pub use engine::access::roles::TREASURER;
    // surface: the seeded role VAT_ACCOUNTANT
    pub use engine::access::roles::VAT_ACCOUNTANT;
}
