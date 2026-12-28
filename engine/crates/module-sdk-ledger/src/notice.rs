//! The messages to the accountant: the framework and the catalogue of the core

// surface: How the accountant confirms a `NoticeKind::Confirm`: names the mechanism the action
// already has, not a new one
pub use engine::notice::Confirmation;
// surface: The notices of the documents, the cards and the setup wizard of the accounting core
pub use engine::notice::EngineRecordNotice;
// surface: The notices of the core's VAT helpers that a module repeats with its own text (the name
// of the document a run is about)
pub use engine::notice::EngineVatNotice;
// surface: What fixes a notice
pub use engine::notice::Fix;
// surface: A notice for the accountant: a code of a catalogue, its message and where it points
pub use engine::notice::Notice;
// surface: A module's notice catalogue: a closed enum written with `notices!`
pub use engine::notice::NoticeCatalog;
// surface: What a notice does to the action of the accountant
pub use engine::notice::NoticeKind;
// surface: The norm a notice comes from
pub use engine::notice::NoticeNorm;
// surface: The declaration of a catalogue code
pub use engine::notice::NoticeSpec;
// surface: Catalogue notices in a response field (a method's `warnings`, `notes` or `problems`
pub use engine::notice::Notices;
// surface: the notices of the platform a module may raise
pub use engine::platform::notices::PlatformNotice;
