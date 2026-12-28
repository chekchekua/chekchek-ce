//! The appendices МПЗ (J0114830, line 06.2 МПЗ of the return) and МПЗ-З (J0114930, the plots) of
//! the profit tax return J0100130 (ПКУ п. 141.9, ст. 38-1; наказ № 897). The liability, the taxes
//! paid and the difference come from the port `MinimumTaxLiability` of the local taxes; their forms
//! are in the package of the return ([`crate::regforms::j0100130`]).

use module_sdk_ledger::kernel::{Exact, Percent};
use module_sdk_ledger::ports::{
    MinimumTaxLiability, MinimumTaxPlot, MinimumTaxYear, PaidTax, PlotTenure, PlotValuation,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::{Check, FieldSpec, Filled, FormPackage, TableSpec};
use module_sdk_ledger::xml::{
    forms as form,
    forms::{Dec0, Dec2, Fixed},
};
use serde::Serialize;

use crate::regforms::j0100130::ReturnValues;

/// Code of the appendix МПЗ (the difference between the minimum tax liability and the taxes paid).
pub const J0114830: &str = "J0114830";
/// Code of the appendix МПЗ-З to the appendix МПЗ (the liability of each plot).
pub const J0114930: &str = "J0114930";

/// The appendix МПЗ in whole hryvnias (наказ № 897, додаток МПЗ): 02 — the total liability, 03 —
/// what is counted as paid (the sum of 03.1–03.7), 04 = 02 − 03. The positive 04 goes to the line
/// 06.2 МПЗ of the return (примітка 4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MpzValues {
    /// The share of agricultural production, %; `None` if the accountant has not entered it.
    pub r01: Option<Dec0>,
    pub r02: Dec0,
    /// 03 and 03.1–03.7. `None` while the difference is unknown: a zero would say that nothing was
    /// paid.
    pub paid: Option<MpzPaid>,
}

/// The lines 03.1–03.7 of the appendix МПЗ.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MpzPaid {
    pub r031: Dec0,
    pub r032: Dec0,
    pub r033: Dec0,
    pub r034: Dec0,
    pub r035: Dec0,
    pub r036: Dec0,
    pub r037: Dec0,
}

impl MpzPaid {
    /// The line 03.
    pub fn total(&self) -> Dec0 {
        self.r031 + self.r032 + self.r033 + self.r034 + self.r035 + self.r036 + self.r037
    }
}

impl MpzValues {
    pub(crate) fn of(year: &MinimumTaxYear) -> Self {
        let counted = |taxes: &[PaidTax]| Dec0::round_uah(year.counted(taxes).decimal());
        MpzValues {
            r01: year.share.map(|s| Dec0::round_uah(s.value())),
            r02: Dec0::round_uah(year.total.decimal()),
            paid: year.difference.map(|_| MpzPaid {
                r031: counted(&[PaidTax::ProfitTax]),
                r032: counted(&[PaidTax::StaffIncomeTax, PaidTax::LandLeaseIncomeTax]),
                r033: counted(&[PaidTax::StaffMilitaryLevy, PaidTax::LandLeaseMilitaryLevy]),
                r034: counted(&[PaidTax::SingleTax]),
                r035: counted(&[PaidTax::LandTax]),
                r036: counted(&[PaidTax::WaterRent]),
                r037: counted(&[PaidTax::LandRent]),
            }),
        }
    }

    /// The line 04.
    pub fn difference(&self) -> Option<Dec0> {
        self.paid.as_ref().map(|p| self.r02 - p.total())
    }

    /// The line 06.2 МПЗ of the return: the positive difference (пп. 141.9.5 ПКУ). `None` while it
    /// is unknown.
    pub fn increase(&self) -> Option<Dec0> {
        self.difference().map(|d| d.max(Dec0::ZERO))
    }
}

/// The minimum tax liability that the return of the period carries: the payer calculates it for the
/// calendar year, in the annual return (пп. 141.9.1, 141.9.5 ПКУ). `None` for the other periods,
/// without agricultural plots and without the module of the local taxes.
pub fn minimum_tax_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Option<MinimumTaxYear>> {
    if !period.is_year_end() {
        return Ok(None);
    }
    let Some(port) = ctx.port::<dyn MinimumTaxLiability>() else {
        return Ok(None);
    };
    Ok(port
        .year(ctx, org, period.year_of())?
        .filter(|y| y.system.is_general()))
}

/// The lines of the appendix МПЗ for the return of the period.
pub fn mpz_values(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Option<MpzValues>> {
    Ok(minimum_tax_of(ctx, org, period)?
        .as_ref()
        .map(MpzValues::of))
}

/// Puts the line 06.2 МПЗ into the values of the return: it increases the tax of the year (line 17),
/// also of a year with a loss (пп. 141.9.5 абз. 4 ПКУ).
pub(crate) fn with_minimum_tax(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    mut v: ReturnValues,
) -> Result<ReturnValues> {
    v.mpz = mpz_values(ctx, org, period)?;
    // An unknown difference leaves the line empty: the notices of the calculation say why.
    if let Some(increase) = v.mpz.as_ref().and_then(MpzValues::increase) {
        v.r0062 = increase;
        v.r017 += increase;
        v.r019 += increase;
    }
    Ok(v)
}

/// The flag, the line and the appendices of the return.
pub(crate) fn with_mpz_annexes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    v: &ReturnValues,
    mut filled: Filled,
) -> Result<Filled> {
    let (Some(values), Some(year)) = (&v.mpz, minimum_tax_of(ctx, org, period)?) else {
        return Ok(filled);
    };
    let paid = values.paid.as_ref();
    let line = |of: fn(&MpzPaid) -> Dec0| paid.map(of);
    filled = filled
        .annex(form::J0114830 {
            R01G3: values.r01,
            R02G3: Some(values.r02),
            R03G3: line(MpzPaid::total),
            R031G3: line(|p| p.r031),
            R032G3: line(|p| p.r032),
            R033G3: line(|p| p.r033),
            R034G3: line(|p| p.r034),
            R035G3: line(|p| p.r035),
            R036G3: line(|p| p.r036),
            R037G3: line(|p| p.r037),
            R04G3: values.difference(),
            H01: true,
            ..Default::default()
        })
        .annex(plots_annex(&year)?);
    for notice in year.notices {
        filled = filled.notice(notice);
    }
    Ok(filled)
}

/// The areas of the plots by the columns 3–7 of the appendix МПЗ-З.
#[derive(Default)]
struct Areas {
    all: Exact,
    owned_arable: Exact,
    owned_other: Exact,
    leased_arable: Exact,
    leased_other: Exact,
}

/// The appendix МПЗ-З: a row for each plot and the totals of the areas and of the liability.
fn plots_annex(year: &MinimumTaxYear) -> Result<form::J0114930> {
    let mut d = form::J0114930::new();
    let mut sum = Areas::default();
    for (row, plot) in (1u32..).zip(&year.plots) {
        set_plot(&mut d, row, plot, &mut sum)?;
    }
    d.R01G3 = Some(Fixed::round(sum.all.decimal()));
    d.R01G4 = Some(Fixed::round(sum.owned_arable.decimal()));
    d.R01G5 = Some(Fixed::round(sum.owned_other.decimal()));
    d.R01G6 = Some(Fixed::round(sum.leased_arable.decimal()));
    d.R01G7 = Some(Fixed::round(sum.leased_other.decimal()));
    d.R01G18 = Some(Dec0::round_uah(year.total.decimal()));
    Ok(d)
}

fn set_plot(
    d: &mut form::J0114930,
    row: u32,
    plot: &MinimumTaxPlot,
    sum: &mut Areas,
) -> Result<()> {
    let (area, arable) = (plot.area_ha, plot.arable_ha);
    let other = area - arable;
    if !plot.cadastral.is_empty() {
        d.T1RXXXXG2S.set(row, plot.cadastral.as_str());
    }
    d.T1RXXXXG3.set(row, Fixed::round(area.decimal()));
    sum.all += area;
    match plot.tenure {
        PlotTenure::Owned => {
            d.T1RXXXXG4.set(row, Fixed::round(arable.decimal()));
            d.T1RXXXXG5.set(row, Fixed::round(other.decimal()));
            sum.owned_arable += arable;
            sum.owned_other += other;
        }
        PlotTenure::Leased => {
            d.T1RXXXXG6.set(row, Fixed::round(arable.decimal()));
            d.T1RXXXXG7.set(row, Fixed::round(other.decimal()));
            sum.leased_arable += arable;
            sum.leased_other += other;
        }
    }

    // Column 8 = (4 + 6) / 3 × 100; column 15 = 13 / 3 or 14 / 3. A plot without an area has neither.
    if let (Some(share), Some(per_hectare)) = (
        arable.checked_div(area),
        plot.by_formula.exact().checked_div(area),
    ) {
        let percent = Percent::from_fraction(share.decimal());
        d.T1RXXXXG8.set(row, Fixed::round(percent.value()));
        d.T1RXXXXG15
            .set(row, Dec2::from(Amount::new(per_hectare.decimal())));
    }
    match plot.valuation {
        PlotValuation::Plot(valuation) => {
            d.T1RXXXXG9.set(row, valuation);
            d.T1RXXXXG13.set(row, plot.by_formula);
        }
        PlotValuation::RegionalArable(per_hectare) => {
            d.T1RXXXXG10.set(row, Amount::new(per_hectare.decimal()));
            d.T1RXXXXG14.set(row, plot.by_formula);
        }
    }

    d.T1RXXXXG11
        .set(row, Fixed::round(plot.coefficient.decimal()));
    d.T1RXXXXG12.set(row, i64::from(plot.months));
    if let Some(floor) = plot.floor {
        if floor.arable {
            d.T1RXXXXG16.set(row, floor.amount);
        } else {
            d.T1RXXXXG17.set(row, floor.amount);
        }
    }
    d.T1RXXXXG18.set(row, plot.liability);
    Ok(())
}

/// The lines of the appendix МПЗ as the form names them (наказ № 897).
const MPZ_LINES: &[(&str, &str, &str)] = &[
    (
        "R01G3",
        "01",
        "Частка сільськогосподарського товаровиробництва за податковий (звітний) період, %",
    ),
    (
        "R02G3",
        "02 МПЗ-З",
        "Загальне мінімальне податкове зобов'язання",
    ),
    (
        "R03G3",
        "03",
        "Загальна сума сплачених податків, зборів, платежів та витрат на оренду земельних ділянок, у тому числі:",
    ),
    ("R031G3", "03.1", "податок на прибуток підприємств"),
    ("R032G3", "03.2", "податок на доходи фізичних осіб"),
    ("R033G3", "03.3", "військовий збір"),
    ("R034G3", "03.4", "єдиний податок"),
    ("R035G3", "03.5", "земельний податок"),
    (
        "R036G3",
        "03.6",
        "рентна плата за спеціальне використання води",
    ),
    (
        "R037G3",
        "03.7",
        "20 відсотків витрат на сплату орендної плати",
    ),
    (
        "R04G3",
        "04",
        "Різниця між сумою загального мінімального податкового зобов'язання та загальною сумою сплачених податків, зборів, платежів та витрат на оренду земельних ділянок (рядок 02 МПЗ-З – рядок 03 додатка МПЗ) (+,–)",
    ),
    ("H01", "МПЗ-З", "Наявність додатка: МПЗ-З"),
];

/// The columns of the appendix МПЗ-З: the plots.
const PLOT_COLUMNS: &[(&str, &str, &str)] = &[
    ("T1RXXXXG2S", "2", "Кадастровий номер земельної ділянки"),
    ("T1RXXXXG3", "3", "Площа земельної ділянки (S), га"),
    ("T1RXXXXG4", "4", "Власна: рілля, га"),
    ("T1RXXXXG5", "5", "Власна: інша земля с/г призначення, га"),
    ("T1RXXXXG6", "6", "Орендована: рілля, га"),
    (
        "T1RXXXXG7",
        "7",
        "Орендована: інша земля с/г призначення, га",
    ),
    (
        "T1RXXXXG8",
        "8",
        "Частка ріллі, % ((графа 4 + графа 6) / графу 3 × 100)",
    ),
    (
        "T1RXXXXG9",
        "9",
        "Нормативна грошова оцінка для земельної ділянки, нормативна грошова оцінка якої проведена (НГОд), грн",
    ),
    (
        "T1RXXXXG10",
        "10",
        "Нормативна грошова оцінка для земельної ділянки, нормативна грошова оцінка якої не проведена (НГО), грн",
    ),
    ("T1RXXXXG11", "11", "Коефіцієнт (К)"),
    ("T1RXXXXG12", "12", "Кількість календарних місяців (М)"),
    (
        "T1RXXXXG13",
        "13",
        "МПЗ земельної ділянки, нормативна грошова оцінка якої проведена: НГОд × К × М / 12, грн",
    ),
    (
        "T1RXXXXG14",
        "14",
        "МПЗ земельної ділянки, нормативна грошова оцінка якої не проведена: НГО × S × К × М / 12, грн",
    ),
    (
        "T1RXXXXG15",
        "15",
        "Розрахована сума МПЗ земельної ділянки за 1 га (графа 13 / графу 3) або (графа 14 / графу 3), грн",
    ),
    (
        "T1RXXXXG16",
        "16",
        "Частка ріллі не менше 50 % і графа 15 < 1400: 1400 × графу 3 × М / 12, грн",
    ),
    (
        "T1RXXXXG17",
        "17",
        "Частка ріллі менше 50 % і графа 15 < 700: 700 × графу 3 × М / 12, грн",
    ),
    (
        "T1RXXXXG18",
        "18",
        "Сума мінімального податкового зобов'язання (МПЗ): найбільше значення із показників граф 13, 14, 16, 17, грн",
    ),
];

/// The row «Усього» of the appendix МПЗ-З: the tag, the graph and the name.
const PLOT_TOTALS: &[(&str, &str, &str)] = &[
    ("R01G3", "3", "Усього: площа земельних ділянок, га"),
    ("R01G4", "4", "Усього: власна рілля, га"),
    (
        "R01G5",
        "5",
        "Усього: власна інша земля с/г призначення, га",
    ),
    ("R01G6", "6", "Усього: орендована рілля, га"),
    (
        "R01G7",
        "7",
        "Усього: орендована інша земля с/г призначення, га",
    ),
    (
        "R01G18",
        "18",
        "Усього: сума мінімального податкового зобов'язання, грн (переноситься до рядка 02 МПЗ-З додатка МПЗ)",
    ),
];

/// The cells of the two appendices.
fn cells(p: FormPackage) -> FormPackage {
    let lines = MPZ_LINES
        .iter()
        .map(|(tag, line, label)| FieldSpec::new(tag, line, label));
    let totals = PLOT_TOTALS
        .iter()
        .map(|(tag, graph, label)| FieldSpec::new(tag, "Усього", label).graph(graph));
    p.fields_from(J0114830, lines)
        .table_of(
            J0114930,
            TableSpec::new("1", "Земельні ділянки").columns(PLOT_COLUMNS),
        )
        .fields_from(J0114930, totals)
}

/// The package of the return with the appendices МПЗ and МПЗ-З: the line 06.2 in the view and the
/// control ratios of the forms.
pub(crate) fn with_mpz_package(p: FormPackage) -> FormPackage {
    cells(p.annex(J0114830).annex(J0114930))
        .field(FieldSpec::new(
            "R0062G3",
            "06.2 МПЗ",
            "Позитивна різниця між загальним мінімальним податковим зобов'язанням і сплаченими податками (додаток МПЗ)",
        ))
        .check(Check::new(
            "R0062G3 = max(0, J0114830.R04G3)",
            "Рядок 06.2 МПЗ = позитивне значення рядка 04 додатка МПЗ",
        ))
        .check(Check::new(
            "J0114830.R04G3 = J0114830.R02G3 - J0114830.R03G3",
            "Додаток МПЗ: рядок 04 = рядок 02 МПЗ-З − рядок 03",
        ))
        .check(Check::new(
            "J0114830.R03G3 = J0114830.R031G3 + J0114830.R032G3 + J0114830.R033G3 + J0114830.R034G3 + J0114830.R035G3 + J0114830.R036G3 + J0114830.R037G3",
            "Додаток МПЗ: рядок 03 = сума рядків 03.1–03.7",
        ))
        .check(Check::new(
            "J0114830.R02G3 = J0114930.R01G18",
            "Рядок 02 МПЗ-З додатка МПЗ = «Усього» графи 18 додатка МПЗ-З",
        ))
}
