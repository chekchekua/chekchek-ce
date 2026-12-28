# The contract of the modules: changes

One version for both crates, `module-sdk` and `module-sdk-ledger`: `module_sdk::SDK_VERSION`. A line here says what an author of a module has to do. Every added, deprecated and removed name stands in the section of its version in backticks, by itself or by its module (`module::*`); `cargo xtask check-deps contract` checks it. The rules of the version are in `engine/docs/modules.md`. The API of the modules is not stable yet: it may change between the releases of the program without a period of compatibility.

## 2.0 — 2026-12-24

The contract now covers both tiers.

**Extensions** (`module-sdk`): no name of 1.0 changed. Write `sdk = "2.x"` in `module.toml` and `sdk_requirement!(pub SDK = "2.x")` in the crate; a `match` on `FieldKind` or `ReadCall` without a `_` arm (a host of its tests) gets new arms.

- Added: `module_sdk::Price`, `module_sdk::Rate`, `module_sdk::Period`, `module_sdk::Exact`, `module_sdk::Rounding` of the kernel, and the field kind `FieldKind::Price`: a price of a unit in the currency the record names. `FieldKind::Amount` stays hryvnias.
- Added: `FieldKind::Table`: rows as a parameter of a method. A row error has the path `<table>[<row>].<field>`.
- Added: the field `subtype` of `host::CatalogList`: the objects of one analytic type. A literal of the struct names it (`subtype: None`).
- Added: `module_sdk::host::CostObjectHours` and `ReadCall::CostObjectHours`: the hours of the employees by cost object (`hr.costObjectHours.get`).

**Ledger modules** (`module-sdk-ledger`):

- Added: `module_sdk_ledger::*`, the names of the engine that a ledger module uses, under the paths they have in the engine; `print` as `module_sdk_ledger::print`, `regforms` as `module_sdk_ledger::xml`, `kernel` as `module_sdk_ledger::kernel`. A module depends on this crate instead of `engine`, `kernel`, `print`, `regforms` and `rusqlite`.
- What the contract gives instead of the inside of the engine: `review::target` (the screens a signal leads to), `schema`, `own` (the module's own tables), `testing::derived`, `testing::sql` (the SQLite names of the connection of the test harness).

**The host** (`module-sdk`):

- `ReadCall::CatalogGet` reads the card of any catalog by its id alone.
- The texts of `ReportTable::notices` are shown above the table with the name of the module.
- `RegisterRead` and `RegisterWrite` check the values of the dimensions and resources by the declared kinds, as the parameters of a method, and refuse a date of a register without periods.
- `cost_object` and `hierarchy` of an analytic type over a catalog are a finding of the build: they work only with `AnalyticValues::OwnList`.
- Deprecated: `SdkRequirement::checked`; write `sdk_requirement!`.

## 1.0 — 2026-12-19

The contract of the extensions: the declarations as data, the calls of the host with the access of the user, the registrar without the write API of the books.
