//! The cells of Д1 (J0200526 / F0200426): the tables of the tax invoices and adjustments.

use module_sdk_ledger::xml::{FormPackage, TableSpec};

use super::total;

/// The cells of the annex. Left open: only those of the cash method.
pub(super) fn with_cells(package: FormPackage, code: &str) -> FormPackage {
    let package = UNREGISTERED
        .iter()
        .fold(package, |package, part| part.describe(package, code));
    let package = special_export(package, code);
    let package = purchases(package, code);
    credit_adjustments(package, code)
}

/// A part of table 1.1 or 1.2: the tax invoices or the increasing adjustments not registered on the
/// day of filing.
struct Part {
    /// The number of the table with its part.
    number: &'static str,
    title: &'static str,
    /// What a row is.
    document: &'static str,
    /// The prefix of the tags of the rows, `T111RXXXX`, and of the total, `R0111`.
    row: &'static str,
    total: &'static str,
    /// Whether графа 9 (14 %) is there, not «х».
    fourteen: bool,
    carried: &'static str,
}

const UNREGISTERED: &[Part] = &[
    Part {
        number: "1.1",
        title: "Таблиця 1.1. Податкові накладні, не зареєстровані в ЄРПН на дату подання декларації: операції на митній території України",
        document: "Податкова накладна",
        row: "T111RXXXX",
        total: "R0111",
        fourteen: true,
        carried: "Усього за період (до рядків 1.1–1.3, 4.1–4.3 декларації)",
    },
    Part {
        number: "1.1 нерезидент",
        title: "Таблиця 1.1. Податкові накладні, не зареєстровані в ЄРПН на дату подання декларації: послуги, отримані від нерезидента",
        document: "Податкова накладна",
        row: "T112RXXXX",
        total: "R0112",
        fourteen: false,
        carried: "Усього за період (до рядків 6.1, 6.2 декларації)",
    },
    Part {
        number: "1.2",
        title: "Таблиця 1.2. Розрахунки коригування на збільшення, не зареєстровані в ЄРПН на дату подання декларації: згідно зі ст. 192 ПКУ",
        document: "Розрахунок коригування",
        row: "T121RXXXX",
        total: "R0121",
        fourteen: true,
        carried: "Усього за період (до рядків 7, 4.1.1, 4.2.1, 4.3.1 декларації)",
    },
    Part {
        number: "1.2 нерезидент",
        title: "Таблиця 1.2. Розрахунки коригування на збільшення, не зареєстровані в ЄРПН на дату подання декларації: послуги, отримані від нерезидента",
        document: "Розрахунок коригування",
        row: "T123RXXXX",
        total: "R0123",
        fourteen: false,
        carried: "Усього за період (до рядків 6.1, 6.2 декларації)",
    },
    Part {
        number: "1.2 частка",
        title: "Таблиця 1.2. Розрахунки коригування на збільшення, не зареєстровані в ЄРПН на дату подання декларації: перерахунок частки (п. 199.1 ПКУ)",
        document: "Розрахунок коригування",
        row: "T124RXXXX",
        total: "R0124",
        fourteen: true,
        carried: "Усього за період (до рядків 4.1.1, 4.2.1, 4.3.1 декларації)",
    },
];

impl Part {
    fn describe(&self, package: FormPackage, code: &str) -> FormPackage {
        let date = format!("{}: дата", self.document);
        let number = format!("{}: номер", self.document);
        let mut columns = vec![
            ("G2", "2", "Покупець (ІПН або умовний ІПН)"),
            ("G3D", "3", date.as_str()),
            ("G4S", "4", number.as_str()),
            ("G5", "5", "Ознака: операції за п. 198.5, 199.1 ПКУ"),
            ("G6", "6", "Обсяг постачання (без ПДВ)"),
            ("G7", "7", "ПДВ: основна ставка"),
            ("G8", "8", "ПДВ: ставка 7 %"),
        ];
        if self.fourteen {
            columns.push(("G9", "9", "ПДВ: ставка 14 %"));
        }
        let tags: Vec<String> = columns
            .iter()
            .map(|(column, _, _)| format!("{}{column}", self.row))
            .collect();
        let described: Vec<(&str, &str, &str)> = tags
            .iter()
            .zip(&columns)
            .map(|(tag, (_, graph, label))| (tag.as_str(), *graph, *label))
            .collect();
        let package = package.table_of(
            code,
            TableSpec::new(self.number, self.title).columns(&described),
        );

        let totals: Vec<(String, &str)> = columns
            .iter()
            .skip(4)
            .map(|(column, graph, _)| (format!("{}{column}", self.total), *graph))
            .collect();
        let totals: Vec<(&str, &str)> = totals.iter().map(|(t, g)| (t.as_str(), *g)).collect();
        let line = format!("Усього {}", self.number);
        total(code, package, (line.as_str(), self.carried), &totals)
    }
}

/// Table 1.3: the adjustments of the export of separate kinds of goods.
fn special_export(package: FormPackage, code: &str) -> FormPackage {
    let package = package.table_of(
        code,
        TableSpec::new(
            "1.3",
            "Таблиця 1.3. Коригування за вивезенням окремих видів товарів у митному режимі експорту (пп. «б», «в» пп. 97.4 п. 97 підрозд. 2 розд. XX ПКУ)",
        )
        .columns(&[
            ("T13RXXXXG2D", "2", "Розрахунок коригування: дата"),
            ("T13RXXXXG3S", "3", "Розрахунок коригування: номер"),
            ("T13RXXXXG4", "4", "Ознака коригування (1 — «б», 2 — «в»)"),
            ("T13RXXXXG5D", "5", "Податкова накладна: дата"),
            ("T13RXXXXG6S", "6", "Податкова накладна: номер"),
            ("T13RXXXXG7", "7", "Період, у якому відображено вивезення: місяць"),
            ("T13RXXXXG8", "8", "Період, у якому відображено вивезення: рік"),
            ("T13RXXXXG9", "9", "Обсяг постачання (без ПДВ) (+/-)"),
            ("T13RXXXXG10", "10", "ПДВ: основна ставка (+/-)"),
            ("T13RXXXXG11", "11", "ПДВ: ставка 14 % (+/-)"),
        ]),
    );
    total(
        code,
        package,
        (
            "Усього 1.3",
            "Усього за період (до рядків 7.2.2, 7.2.3 декларації)",
        ),
        &[("R013G9", "9"), ("R013G10", "10"), ("R013G11", "11")],
    )
}

/// Table 2.1: the purchases with VAT.
fn purchases(package: FormPackage, code: &str) -> FormPackage {
    let package = package.table_of(
        code,
        TableSpec::new("2.1", "Таблиця 2.1. Операції з придбання з ПДВ").columns(&[
            ("T21RXXXXG2", "2", "Постачальник (ІПН)"),
            ("T21RXXXXG31", "3", "Період складання: місяць"),
            ("T21RXXXXG32", "3", "Період складання: рік"),
            ("T21RXXXXG5", "5", "Ознака: необоротні активи"),
            ("T21RXXXXG6", "6", "Обсяг постачання (без ПДВ)"),
            ("T21RXXXXG7", "7", "ПДВ: основна ставка"),
            ("T21RXXXXG8", "8", "ПДВ: ставка 7 %"),
            ("T21RXXXXG9", "9", "ПДВ: ставка 14 %"),
            ("T21RXXXXG10", "10", "ПДВ: усього"),
        ]),
    );
    let package = total(
        code,
        package,
        ("Усього 2.1", "Усього за період"),
        &[
            ("R021G6", "6"),
            ("R021G7", "7"),
            ("R021G8", "8"),
            ("R021G9", "9"),
            ("R021G10", "10"),
        ],
    );
    let package = total(
        code,
        package,
        (
            "Усього 2.1 НА",
            "у тому числі придбання (створення) необоротних активів",
        ),
        &[
            ("R0211G6", "6"),
            ("R0211G7", "7"),
            ("R0211G8", "8"),
            ("R0211G10", "10"),
        ],
    );
    package.leaves_empty(
        code,
        &["T21RXXXXG4", "R0212G*"],
        "касового методу (п. 187.10 ПКУ) програма не веде: кредит виникає за першою подією",
    )
}

/// Table 2.2: the adjustments of the credit.
fn credit_adjustments(package: FormPackage, code: &str) -> FormPackage {
    let package = package.table_of(
        code,
        TableSpec::new(
            "2.2",
            "Таблиця 2.2. Коригування податкового кредиту згідно зі ст. 192 ПКУ",
        )
        .columns(&[
            ("T22RXXXXG2", "2", "Постачальник (ІПН)"),
            ("T22RXXXXG311", "3.1", "Період складання ПН: місяць"),
            ("T22RXXXXG312", "3.1", "Період складання ПН: рік"),
            ("T22RXXXXG32", "3.2", "Ознака: необоротні активи"),
            ("T22RXXXXG331", "3.3", "Розрахунок коригування: місяць"),
            ("T22RXXXXG332", "3.3", "Розрахунок коригування: рік"),
            ("T22RXXXXG341", "3.4", "Інший документ: місяць"),
            ("T22RXXXXG342", "3.4", "Інший документ: рік"),
            ("T22RXXXXG4", "4", "Обсяг постачання (без ПДВ) (+/-)"),
            ("T22RXXXXG5", "5", "ПДВ: основна ставка (+/-)"),
            ("T22RXXXXG6", "6", "ПДВ: ставка 7 % (+/-)"),
            ("T22RXXXXG7", "7", "ПДВ: ставка 14 % (+/-)"),
            ("T22RXXXXG8", "8", "ПДВ: усього (+/-)"),
        ]),
    );

    let package = total(
        code,
        package,
        ("Усього 2.2 р.14", "До рядка 14 декларації"),
        &[
            ("R022G4", "4"),
            ("R022G5", "5"),
            ("R022G6", "6"),
            ("R022G7", "7"),
            ("R022G8", "8"),
        ],
    );

    let package = total(
        code,
        package,
        ("Усього 2.2 р.15", "До рядка 15 декларації"),
        &[
            ("R0220G4", "4"),
            ("R0220G5", "5"),
            ("R0220G6", "6"),
            ("R0220G7", "7"),
            ("R0220G8", "8"),
        ],
    );

    let package = total(
        code,
        package,
        (
            "Усього 2.2 НА",
            "у тому числі придбання (створення) необоротних активів",
        ),
        &[
            ("R0221G4", "4"),
            ("R0221G5", "5"),
            ("R0221G6", "6"),
            ("R0221G8", "8"),
        ],
    );

    let package = total(
        code,
        package,
        (
            "Усього 2.2 р.13.1",
            "Послуги нерезидента: до рядка 13.1 декларації",
        ),
        &[("R0223G4", "4"), ("R0223G5", "5"), ("R0223G8", "8")],
    );

    total(
        code,
        package,
        (
            "Усього 2.2 р.13.2",
            "Послуги нерезидента: до рядка 13.2 декларації",
        ),
        &[("R0224G4", "4"), ("R0224G6", "6"), ("R0224G8", "8")],
    )
}
