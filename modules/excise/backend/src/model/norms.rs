//! The norms of the report № 1-ОП: until when it is filed and what a report not filed costs. The
//! versions are in the data file `norms/excise.yaml`.

use module_sdk_ledger::norms::keys::def;
use module_sdk_ledger::norms::{
    Multiple, Norm, NormDef, NormGroup, NormKind, NotInForce, in_group,
};

/// The report is filed not later than this day of the month after the reported one (Закон
/// № 3817-IX, ст. 72 ч. 3); read on the last day of the reported month. «Не діє» before February
/// 2026: the earlier reports had another form that the program does not build.
pub const REPORT_DUE_DAY: Norm<u32, NotInForce> = Norm::whole(def(
    "excise.report_due_day",
    "Звіт № 1-ОП — не пізніше цього числа місяця, наступного за звітним (ст. 72 ч. 3 Закону № 3817-IX)",
    NormKind::Integer,
    None,
))
.or_not_in_force();

/// The fine for a report not filed, late or untrue, in minimum wages of 1 January of the year in
/// which it is found (Закон № 3817-IX, ст. 73 ч. 1, ч. 2 п. 30); read on the day it is found.
pub const REPORT_FINE_WAGES: Norm<Multiple, NotInForce> = Norm::multiple(def(
    "excise.report_fine_wages",
    "Штраф за неподаний, запізнілий чи недостовірний звіт № 1-ОП, мінімальних заробітних плат (ст. 73 ч. 2 п. 30 Закону № 3817-IX)",
    module_sdk_ledger::norms::NUMBER,
    None,
))
.or_not_in_force();

/// The norms of the module, in the group «Загальні».
pub const DEFS: &[NormDef] = &in_group(
    NormGroup::General,
    [REPORT_DUE_DAY.def(), REPORT_FINE_WAGES.def()],
);

/// Declares the norms and their built-in versions.
pub(crate) fn register(m: &mut module_sdk_ledger::ModuleBuilder<'_>) {
    m.norms(DEFS);
    m.norm_data(module_sdk_ledger::norm_data!("norms/excise.yaml"));
}
