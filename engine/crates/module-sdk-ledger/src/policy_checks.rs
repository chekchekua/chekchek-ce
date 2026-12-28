//! The checks of the accounting policy a module adds

// surface: The input of a module check that `policy.set` runs
pub use engine::policy_checks::PolicyCheckRequest;
// surface: The extension point for checks of the accounting policy (`Many`): `policy.set` runs them
// in the order they were contributed (`m.contribute::<PolicyChecks>(check)`)
pub use engine::policy_checks::PolicyChecks;
// surface: Problems a module check found: errors reject the policy, warnings do not
pub use engine::policy_checks::PolicyIssues;
