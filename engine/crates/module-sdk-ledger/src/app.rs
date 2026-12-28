//! What a module declares through its `ModuleBuilder` and the points it contributes to

// surface: Module registration checks (`BuildCheck`), run in contribution order once every module
// has registered (mod-migration checks its dictionaries against the cards)
pub use engine::app::BuildChecks;
// surface: What a module may read from the registrations while a point checks its contributions
// (`Point::verify`)
pub use engine::app::BuildView;
// surface: A point item that a document type's module gives per type (a document's input VAT rows,
// the goods of a conditional supply, the group of a daily tax invoice): one per type
pub use engine::app::ByDocType;
// surface: The patches of the standard chart the core seeds (`ChartPatch`), applied in the order of
// the contributions (the patched chart is `ChartPatches`)
pub use engine::app::ChartPatches;
// surface: The labels of the coded arguments of a predicate of the choice: `(predicate, [(value,
// label)])`; one set per predicate
pub use engine::app::ChoicePredicateLabels;
// surface: Choice predicates (e.g. payroll's `@employedOn`); codes are unique
pub use engine::app::ChoicePredicates;
// surface: The demo data module's methods
pub use engine::app::DemoMethods;
// surface: The item of `DemoMethods`: the demo data module's methods by name
pub use engine::app::DemoSeeder;
// surface: What is declared about a document type of the module (`ModuleBuilder::document`)
pub use engine::app::DocDecl;
// surface: An object of the module a `Menu::place` places: a type by its marker, or a report
pub use engine::app::ItemRef;
// surface: What `ModuleBuilder::menu` declares: one channel for sections, processors, the places of
// the module's objects and the «Створити» actions of section workplaces
pub use engine::app::Menu;
// surface: Families of norm codes built from a pattern (`statements.eur_avg_rate_<year>`)
pub use engine::app::NormFamilies;
// surface: What `ModuleBuilder::policy` declares of the accounting policy order: one constructor
// per `policy_*` function of `AppBuilder`, with the same arguments
pub use engine::app::Policy;
// surface: How `Policy::typed` declares an option of the form: a clause of the order or an option
// without a number
pub use engine::app::PolicyEntry;
// surface: The item of `ChoicePredicateLabels`: a predicate code and the labels of its values
pub use engine::app::PredicateLabels;
// surface: A seeder (`ModuleBuilder::seed`)
pub use engine::app::Seed;
// surface: What is declared about a typed document type of the module
// (`m.document(X).typed::<K>()`)
pub use engine::app::TypedDocDecl;
