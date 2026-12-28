//! The module's program settings: habits of the program that no law prescribes, each with a
//! sensible default that works in a fresh database. The module declares the setting: its code in
//! the module's namespace, its label and what it affects, its unit, default and bounds, and its
//! level. A user changes it with `settings.set` and restores the default with `settings.reset`. A
//! setting never changes an entry or an amount: the template reads them only in the storage term
//! reminders (`queries::reminders`).
//!
//! ```
//! # fn f(ctx: &module_sdk_ledger::ReadCtx<'_>, org: &module_sdk_ledger::kernel::Id) -> module_sdk_ledger::Result<()> {
//! use mod_template::model::settings;
//! // a setting of an organization: its own value, else the value of the base, else 7
//! let ahead: module_sdk_ledger::kernel::Days = settings::TERM_REMINDER_DAYS.get_for(ctx, org)?;
//! // a setting of the base: the stored value, else `true`
//! let overdue: bool = settings::REMIND_OVERDUE.get(ctx)?;
//! # let _ = (ahead, overdue); Ok(()) }
//! ```

use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::norms::NormGroup;
use module_sdk_ledger::settings::{PerOrg, Setting, SettingDef, about, bounds};

/// How many days before its storage term ends an act appears in the reminders
/// (`template.termReminder.list`); an organization's value overrides the database value.
pub const TERM_REMINDER_DAYS: Setting<Days, PerOrg> = Setting::days(
    about(
        "template.term_reminder_days",
        "Нагадувати про кінець строку зберігання, днів наперед",
        "За скільки днів до кінця строку зберігання акт приймання з'являється в нагадуваннях; 0 — лише в день закінчення строку",
    ),
    7,
    bounds(0, 90),
)
.group(NormGroup::Inventory)
.per_org();

/// Whether the reminders also show the acts whose term has already ended.
pub const REMIND_OVERDUE: Setting<bool> = Setting::flag(
    about(
        "template.remind_overdue",
        "Нагадувати і про строки, що вже минули",
        "Чи показують нагадування також акти, строк зберігання яких уже закінчився",
    ),
    true,
)
.group(NormGroup::Inventory);

/// The declarations of the module's settings (`m.settings(..)`: `settings.list`, `api.module`, the
/// checks of `settings.set`).
pub const DEFS: &[SettingDef] = &[TERM_REMINDER_DAYS.def(), REMIND_OVERDUE.def()];

/// Declares the module's settings.
pub(crate) fn register(m: &mut module_sdk_ledger::ModuleBuilder<'_>) {
    m.settings(DEFS);
}
