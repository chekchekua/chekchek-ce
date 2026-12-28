//! Explanations of calculations: the platform part between the trace builder (`trace`) and the API

// surface: A calculation rule
pub use engine::explain::CalcRule;
// surface: The point of the calculation rules (`Many`): a module contributes its rules
// (`m.contribute::<CalcRules>(..)`); the owner of a rule is the module that contributes it
pub use engine::explain::CalcRules;
// surface: The collector of a context (`ctx.explain()`): on during the passes the platform records,
// off everywhere else
pub use engine::explain::Explain;
// surface: What the platform does with a defect of an explanation: a trace of the recalculation
// that does not agree with the document, an unknown rule, a trace that cannot be stored
pub use engine::explain::ExplainPolicy;
// surface: The state of a subject in a set
pub use engine::explain::ItemState;
// surface: What a version of a document says about one subject (`ReadCtx::explanation`)
pub use engine::explain::Lookup;
// surface: Where a trace was recorded
pub use engine::explain::Origin;
// surface: The state of a version's set
pub use engine::explain::SetState;
// surface: The address of a subject, valid under the grammar of its kind
pub use engine::explain::Subject;
// surface: The tone of a reason
pub use engine::explain::Tone;

/// Renders a calculation as one line for the accountant
pub mod text {
    // surface: The calculation in one line: `«formula» = «result»` (only the result when the
    // formula is a single value), then the texts of the reasons, by «; »
    pub use engine::explain::text::line;
    // surface: The text of a reason: the template of the rule with its parameters (`{income}`), or
    // the code when the rule does not declare the reason
    pub use engine::explain::text::reason_text;
    // surface: A value as the accountant reads it: `510,48`, `657,534246…` (`MONEY_EXACT`), `18 %`,
    // `15 дн.`, `31.03.2026`, `03.2026`
    pub use engine::explain::text::value_text;
}
