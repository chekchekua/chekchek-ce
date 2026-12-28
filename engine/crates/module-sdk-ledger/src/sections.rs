//! The menu: the sections, the actions, the processors

// surface: A processor of the standard layout that a module registers next to the method it runs
// (`vat.registry` of mod-vat, `profitTax.capitalWithdrawalTax.get` of mod-closing, …)
pub use engine::accounting::sections::standard_processor;
// surface: A «Створити» action of a section's workplace
pub use engine::sections::Action;
// surface: The standard client sections that the core registers
pub use engine::sections::Section;
// surface: The section of an action or a signal: a core section by its type (`Section`), or a
// section the module registers itself (`SectionRef::own`)
pub use engine::sections::SectionRef;
// surface: A condition over the profile of an organization
pub use engine::sections::Visibility;
