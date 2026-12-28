//! The annex «Розрахунок загального мінімального податкового зобов'язання за податковий (звітний)
//! рік» of the declarations of the single tax: F0133209 and F0134207 (annex 2 of a ФОП) and J0135709
//! (the annex of a legal entity), наказ Мінфіну від 19.06.2015 № 578 у ред. наказу від 31.01.2025
//! № 57. One table of plots and one list of taxes; the forms of a ФОП and of a legal entity number
//! the lines of the taxes differently.

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::ports::{
    MinimumTaxPlot, MinimumTaxYear, PaidTax, PlotTenure, PlotValuation,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::forms::{Dec2, F0134207, F0134207Code, Fixed, Int, J0135709, Number};
use module_sdk_ledger::xml::{FieldSpec, FormData, FormPackage, TableSpec};
use rust_decimal_macros::dec;

/// The taxes of the lines 02.1–02.9 of annex 2 of a ФОП in the order of the form.
const FOP_LINES: [PaidTax; 9] = [
    PaidTax::SingleTax,
    PaidTax::OwnIncomeTax,
    PaidTax::OwnMilitaryLevy,
    PaidTax::StaffIncomeTax,
    PaidTax::StaffMilitaryLevy,
    PaidTax::LandLeaseIncomeTax,
    PaidTax::LandLeaseMilitaryLevy,
    PaidTax::LandTax,
    PaidTax::WaterRent,
];

/// The taxes of the lines 02.1–02.9 of the annex of a legal entity in the order of the form.
const LEGAL_LINES: [PaidTax; 9] = [
    PaidTax::SingleTax,
    PaidTax::ProfitTax,
    PaidTax::StaffIncomeTax,
    PaidTax::StaffMilitaryLevy,
    PaidTax::LandLeaseIncomeTax,
    PaidTax::LandLeaseMilitaryLevy,
    PaidTax::LandTax,
    PaidTax::WaterRent,
    PaidTax::OwnMilitaryLevy,
];

/// The names of the lines 02.1–02.9 of a ФОП, word for word.
const FOP_NAMES: [&str; 9] = [
    "єдиний податок",
    "податок на доходи фізичних осіб (ПДФО)",
    "військовий збір",
    "ПДФО з доходів фізичних осіб, які перебувають з платником єдиного податку у трудових або цивільно-правових відносинах",
    "військовий збір з доходів фізичних осіб, які перебувають з платником єдиного податку у трудових або цивільно-правових відносинах",
    "ПДФО з доходів за договорами оренди",
    "військовий збір з доходів за договорами оренди",
    "земельний податок",
    "рентна плата за спеціальне використання води (у разі її сплати)",
];

/// The names of the lines 02.1–02.9 of a legal entity, word for word.
const LEGAL_NAMES: [&str; 9] = [
    "єдиний податок",
    "податок на прибуток",
    "податок на доходи фізичних осіб (ПДФО) з доходів фізичних осіб, які перебувають з платником єдиного податку у трудових або цивільно-правових відносинах",
    "військовий збір з доходів фізичних осіб, які перебувають з платником єдиного податку у трудових або цивільно-правових відносинах",
    "ПДФО з доходів за договорами оренди",
    "військовий збір з доходів за договорами оренди",
    "земельний податок",
    "рентна плата за спеціальне використання води (у разі її сплати)",
    "військовий збір",
];

/// Whose annex it is: the numbering of the lines of the taxes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Payer {
    Entrepreneur,
    Legal,
}

impl Payer {
    fn names(self) -> [&'static str; 9] {
        match self {
            Payer::Entrepreneur => FOP_NAMES,
            Payer::Legal => LEGAL_NAMES,
        }
    }

    fn lines(self) -> [PaidTax; 9] {
        match self {
            Payer::Entrepreneur => FOP_LINES,
            Payer::Legal => LEGAL_LINES,
        }
    }
}

/// Графи 4 і 6 «частка ріллі, %» of a plot.
fn arable_share(plot: &MinimumTaxPlot) -> Fixed<2> {
    let share = plot
        .arable_ha
        .checked_mul(Exact::new(dec!(100)))
        .and_then(|part| part.checked_div(plot.area_ha));
    let share = match share {
        Some(share) => share,
        // A plot without an area has no arable part.
        None => Exact::ZERO,
    };
    Fixed::round(share.decimal())
}

/// The structures of a ФОП and of a legal entity have the same fields and are two types.
macro_rules! annex {
    ($form:ident, $payer:expr, $data:expr) => {{
        let data: &MinimumTaxYear = $data;
        let mut a = $form::new();
        let (mut own, mut leased) = (Exact::ZERO, Exact::ZERO);
        let (mut valued, mut unvalued) = (Amount::ZERO, Amount::ZERO);
        for (n, plot) in (1u32..).zip(&data.plots) {
            a.T1RXXXXG2S.set(n, plot.cadastral.as_str());
            let area = Fixed::<4>::round(plot.area_ha.decimal());
            match plot.tenure {
                PlotTenure::Owned => {
                    own += plot.area_ha;
                    a.T1RXXXXG3.set(n, area);
                    a.T1RXXXXG4.set(n, arable_share(plot));
                }
                PlotTenure::Leased => {
                    leased += plot.area_ha;
                    a.T1RXXXXG5.set(n, area);
                    a.T1RXXXXG6.set(n, arable_share(plot));
                }
            }
            match plot.valuation {
                PlotValuation::Plot(value) => {
                    valued += plot.liability;
                    a.T1RXXXXG7.set(n, Dec2::from(value));
                    a.T1RXXXXG11.set(n, Dec2::from(plot.liability));
                }
                PlotValuation::RegionalArable(per_ha) => {
                    unvalued += plot.liability;
                    let per_ha = per_ha.round(module_sdk_ledger::kernel::Rounding::Kopeck);
                    a.T1RXXXXG8.set(n, Dec2::from(per_ha));
                    a.T1RXXXXG12.set(n, Dec2::from(plot.liability));
                }
            }
            a.T1RXXXXG9.set(n, Number::from(plot.coefficient.decimal()));
            a.T1RXXXXG10.set(n, Int::from(plot.months));
        }
        let money = |v: Amount| Some(Dec2::from(v));
        let rent = data.counted(&[PaidTax::LandRent]);
        // Графа 14 of a plot: the calculation has the rent of the year as one amount, so the line of a
        // plot is known only when one plot is leased.
        let mut leases = (1u32..)
            .zip(&data.plots)
            .filter(|(_, plot)| plot.tenure == PlotTenure::Leased);
        if let (Some((n, _)), None) = (leases.next(), leases.next())
            && !rent.is_zero()
        {
            a.T1RXXXXG14.set(n, Dec2::from(rent));
        }
        a.R002G3 = Some(Fixed::round(own.decimal()));
        a.R002G5 = Some(Fixed::round(leased.decimal()));
        // К is one for all the plots of the year.
        a.R002G9 = data.plots.first().map(|p| Number::from(p.coefficient.decimal()));
        a.R002G11 = money(valued);
        a.R002G12 = money(unvalued);
        a.R002G13 = money(data.total);
        a.R002G14 = money(rent);
        a.R01G3 = money(data.total);
        a.R02G3 = money(data.counted_total() - rent);
        let slots = [
            &mut a.R021G3,
            &mut a.R022G3,
            &mut a.R023G3,
            &mut a.R024G3,
            &mut a.R025G3,
            &mut a.R026G3,
            &mut a.R027G3,
            &mut a.R028G3,
            &mut a.R029G3,
        ];
        for (tax, slot) in $payer.lines().into_iter().zip(slots) {
            *slot = money(data.counted(&[tax]));
        }
        a.R03G3 = money(rent);
        a.R04G3 = data.difference.map(Dec2::from);
        a
    }};
}

/// Annex 2 of a ФОП: F0133209 to the quarterly form, F0134207 to the annual one (one body).
pub fn entrepreneur(data: &MinimumTaxYear, code: F0134207Code) -> FormData {
    annex!(F0134207, Payer::Entrepreneur, data).into_data(code)
}

/// The annex of a legal entity.
pub fn legal(data: &MinimumTaxYear) -> FormData {
    FormData::from(annex!(J0135709, Payer::Legal, data))
}

/// The description of the annex `code`: the table of the plots, its total and the lines of the
/// taxes, word for word.
pub fn blank(p: FormPackage, code: &str, payer: Payer) -> FormPackage {
    let p = p
        .annex(code)
        .table_of(
            code,
            TableSpec::new("1", "Земельні ділянки").columns(&[
                ("T1RXXXXG2S", "2", "Кадастровий номер земельної ділянки (у разі наявності)"),
                ("T1RXXXXG3", "3", "Площа земельної ділянки (S): власна, га"),
                ("T1RXXXXG4", "4", "Площа земельної ділянки (S): власна, частка ріллі, %"),
                ("T1RXXXXG5", "5", "Площа земельної ділянки (S): орендована, га"),
                ("T1RXXXXG6", "6", "Площа земельної ділянки (S): орендована, частка ріллі, %"),
                ("T1RXXXXG7", "7", "Нормативна грошова оцінка земельної ділянки, нормативна грошова оцінка якої проведена (НГОд), грн"),
                ("T1RXXXXG8", "8", "Нормативна грошова оцінка земельної ділянки, нормативна грошова оцінка якої не проведена (НГО), грн"),
                ("T1RXXXXG9", "9", "Коефіцієнт (К)"),
                ("T1RXXXXG10", "10", "Кількість календарних місяців (М)"),
                ("T1RXXXXG11", "11", "Мінімальне податкове зобов'язання для земельної ділянки, нормативна грошова оцінка якої проведена: НГОд × К × М / 12, грн"),
                ("T1RXXXXG12", "12", "Мінімальне податкове зобов'язання для земельної ділянки, нормативна грошова оцінка якої не проведена: НГО × S × К × М / 12, грн"),
                ("T1RXXXXG14", "14", "20 % витрат на сплату орендної плати земельних ділянок, грн"),
            ]),
        );

    let total = [
        ("3", "Усього: площа власних ділянок, га"),
        ("5", "Усього: площа орендованих ділянок, га"),
        ("9", "Усього: коефіцієнт (К)"),
        (
            "11",
            "Усього: мінімальне податкове зобов'язання ділянок, нормативна грошова оцінка яких проведена",
        ),
        (
            "12",
            "Усього: мінімальне податкове зобов'язання ділянок, нормативна грошова оцінка яких не проведена",
        ),
        (
            "13",
            "Загальне мінімальне податкове зобов'язання (ЗМПЗ) (сума граф 11 та 12 рядка 2)",
        ),
        (
            "14",
            "Усього: 20 % витрат на сплату орендної плати земельних ділянок",
        ),
    ];

    let p = total.iter().fold(p, |p, (graph, label)| {
        p.field_of(code, FieldSpec::new(&format!("R002G{graph}"), "2", label))
    });
    let p = (1..).zip(payer.names()).fold(p, |p, (n, label)| {
        p.field_of(
            code,
            FieldSpec::new(&format!("R02{n}G3"), &format!("02.{n}"), label),
        )
    });
    [
        ("R01G3", "01", "Загальне мінімальне податкове зобов'язання (ЗМПЗ) (графа 13 рядка 2 розділу I цього Розрахунку)"),
        ("R02G3", "02", "Загальна сума сплачених податків, зборів, платежів протягом податкового (звітного) року, у тому числі"),
        ("R03G3", "03", "20 відсотків витрат на сплату орендної плати (рядок 2 графи 14 розділу I цього Розрахунку)"),
        ("R04G3", "04", "Різниця між сумою загального мінімального податкового зобов'язання та загальною сумою сплачених податків, зборів, платежів та витрат на оренду земельних ділянок (рядок 01 – рядок 02 – рядок 03 розділу II цього Розрахунку) (+/–)"),
    ]
    .iter()
    .fold(p, |p, (tag, line, label)| {
        p.field_of(code, FieldSpec::new(tag, line, label))
    })
}

/// The calculation of the year that the declaration attaches: only that of the posted document
/// (without it the difference of рядок 04 is unknown and the notices say what to do).
pub fn attached(data: Option<&MinimumTaxYear>) -> Option<&MinimumTaxYear> {
    data.filter(|d| d.difference.is_some())
}
