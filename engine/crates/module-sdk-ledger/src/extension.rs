//! The fields and the behaviour a module adds to an object it does not own

// surface: Where the fields of an extension are placed in the form of the target
pub use engine::extension::Anchor;
// surface: The messages of a check
pub use engine::extension::Checks;
// surface: The extension's own fields as a draft: every field may be blank, and a malformed one is
// blank
pub use engine::extension::Draft;
// surface: An event of `Extension::after`
pub use engine::extension::Event;
// surface: What `Extension::declare` declares about the target: its place in the module menu, a
// choice condition on one of its fields, a related object
pub use engine::extension::ExtDecl;
// surface: The target object as `super::Extension::fill` writes it
pub use engine::extension::ExtRow;
// surface: The fields and the behaviour a module adds to an object of another module or of the core
// (see the module documentation)
pub use engine::extension::Extension;
// surface: The movements an extension adds to the posting of a document (stage 3, after the owner's
// `post`, in the same set of the source `primary`)
pub use engine::extension::Moves;
// surface: The target «the catalog `K` of the core»: `type On = Of<Vehicle>`
pub use engine::extension::Of;
// surface: The phase of `Extension::check`
pub use engine::extension::Phase;
// surface: The target as the extension reads it: `CardDraft<K>` of a card, `CapSource<C::View>` of
// a document
pub use engine::extension::Read;
// surface: A register of the module that an extension writes movements to
// (`super::Extension::MOVES`)
pub use engine::extension::RegisterKey;
// surface: What `super::Extension::states` adds to the form of the object
pub use engine::extension::States;
// surface: A field in the form of the target `On` that an extension names in `Extension::GUARDS` or
// `Extension::FILLS`
pub use engine::extension::TargetField;
// surface: What `super::Extension::values` shows for card fields instead of the stored values
// (`catalog.get`, `catalog.list`)
pub use engine::extension::Values;
