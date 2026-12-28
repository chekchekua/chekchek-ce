//! The cells of the annexes of the return that the form asks for and the program does not fill yet,
//! named as on the form (the archive `j0200126.arj` of the ДПС), each group with a note on what is
//! missing ([`FormPackage::open_cells`]). A cell the program starts to fill moves to the file of its
//! form.

use module_sdk_ledger::xml::{FieldSpec, FormPackage, TableSpec};

/// Д2: table 1.1, the refund that arose from the adjustments of the same export.
pub(super) fn d2(package: FormPackage, code: &str) -> FormPackage {
    const NOTE: &str = "таблиці 1.1 (відшкодування, що виникло за рахунок коригування за експортом окремих видів товарів) програма не складає";
    let table = TableSpec::new(
        "1.1",
        "Таблиця 1.1. Розшифровка суми податку, задекларованої до бюджетного відшкодування, яка виникла за рахунок коригування податкових зобов'язань за операцією з вивезення за межі митної території України у митному режимі експорту окремих видів товарів (з графи 9 таблиці 1)",
    )
    .columns(&[
        (
            "T11RXXXXG2",
            "2",
            "Постачальник (індивідуальний податковий номер або умовний індивідуальний податковий номер)",
        ),
        (
            "T11RXXXXG3",
            "3",
            "Звітний (податковий) період, у якому накладні включено до податкового кредиту: місяць",
        ),
        (
            "T11RXXXXG4",
            "4",
            "Звітний (податковий) період, у якому накладні включено до податкового кредиту: рік",
        ),
        (
            "T11RXXXXG5",
            "5",
            "Звітний (податковий) період, у якому враховано або фактично сплачено до Державного бюджету України: місяць",
        ),
        (
            "T11RXXXXG6",
            "6",
            "Звітний (податковий) період, у якому враховано або фактично сплачено до Державного бюджету України: рік",
        ),
        (
            "T11RXXXXG7",
            "7",
            "Фактично сплачено постачальникам товарів / послуг або до Державного бюджету України: сума податку на додану вартість",
        ),
    ]);
    let total = FieldSpec::new("R011G7", "Усього 1.1", "Усього").graph("7");
    package
        .open_table(code, NOTE, table)
        .open_cells(code, NOTE, [total])
}
