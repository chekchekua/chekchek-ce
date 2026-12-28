//! J0200126 «Податкова декларація з податку на додану вартість» with the annexes (наказ Мінфіну від
//! 28.01.2016 № 21 у ред. наказу від 09.08.2024 № 400, з періоду жовтень 2024):
//!
//! * the lines of `crate::vat_return::queries::declaration` in whole hryvnias by their tags
//!   (`R11GA`, `R11GB` …); `HD1`, `HD2`, `HD3`, `HD4` mark the annexes; line 16.2 with the table
//!   «Дані уточнюючих розрахунків» (`T2RXXXXG1D` … `T2RXXXXG4`, `R220G4`);
//! * Д1 (J0200526): table 1.1 holds the tax invoices included in the liabilities and not registered
//!   in ЄРПН on the filing day; table 2.1 the registered incoming tax invoices of lines 10.1–10.3
//!   by supplier (ІПН) and the month of drawing up, with kopecks, the totals in whole hryvnias
//!   equal to lines 10.1–10.3; table 2.2 the incoming adjustments of line 14 by supplier (графа 3.1
//!   is the month of the corrected tax invoice; the month of the adjustment has a separate column)
//!   and the decreases of line 15 without a registered adjustment (графа 3.4 is the month of the
//!   return, the other document; ЗІР 101.13 № 43615). An adjustment whose decrease line 15 of an
//!   earlier period made is not shown;
//! * Д2 (J0215226) when line 19 is filled: table 1 holds the negative value by period of origin,
//!   supplier and period of drawing up (`crate::vat_return::domain::layers`, «(перевірити)» the
//!   order); columns 8 and 9 are lines 20.1 and 20.2;
//! * Д3 (J0299826) when line 20.2 is filled: пп. «а» (line 20.2.1, the IBAN of the bank account)
//!   and table 1 of пп. «б» (line 20.2.2: КБК, account of the Treasury, sum);
//! * Д5 (J0215726) when ст. 199 ПКУ is applied in the year: table 1 holds the share of the year in
//!   December and of the first period of п. 199.3, table 2 the annual recalculation
//!   (`crate::vat_return::share_recalc`);
//! * Д6 (J0215826) when the month has a posted application with a complaint of п. 201.10 ПКУ
//!   (`crate::vat_return::complaint`);
//! * Д4 (J0299326) when line 5 is filled (Порядок № 21, розд. V п. 3 пп. 6): table 1 holds, by the
//!   norm and the name of the operation, the supplies that are not an object of VAT (table 1.1) and
//!   those whose place of supply is outside the customs territory (table 1.2), `R01G4` = т. 1.1 +
//!   т. 1.2; table 2 holds the exempt supplies by the code of the benefit, where a code that is not
//!   a VAT code of the handbook (1406…) becomes the conditional 99999999.
//!
//! The columns of the tables are checked against the forms of the ДПС archive `j0200126.arj`; the
//! names of the cells, and the cells left empty with the reasons, are in [`super::cells`].

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::cash::BankAccountData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::xml::forms::{
    Column, Dec0, Dec2, FormCode, Int, J0200126, J0200126Code, J0200526Code, J0215226,
    J0215226Code, J0215726Code, J0215826Code, J0299326Code, J0299826, J0299826Code,
};
use module_sdk_ledger::xml::{Check, FieldSpec, FillRequest, Filled, FormData, FormPackage};

use crate::model::rates::ua_date;
use crate::vat_return::domain::lines::*;

use super::d1::annex_d1;
use super::d4::annex_d4;
use crate::vat_return::queries::declaration::{self, Declaration, line_amounts, round};

pub const FORM: &str = "J0200126";

/// Form codes of the package, the return and its annexes Д1–Д6: the forms of a legal entity (J…)
/// and of an individual (F…) have the same structures (`module_sdk_ledger::xml::forms`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Codes {
    pub form: J0200126Code,
    pub d1: J0200526Code,
    pub d2: J0215226Code,
    pub d3: J0299826Code,
    pub d4: J0299326Code,
    pub d5: J0215726Code,
    pub d6: J0215826Code,
}

/// A legal entity.
pub const J: Codes = Codes {
    form: J0200126Code::J0200126,
    d1: J0200526Code::J0200526,
    d2: J0215226Code::J0215226,
    d3: J0299826Code::J0299826,
    d4: J0299326Code::J0299326,
    d5: J0215726Code::J0215726,
    d6: J0215826Code::J0215826,
};

/// An individual who is a VAT payer (Д1 F0200426 has `C_DOC_SUB` 004).
pub const F: Codes = Codes {
    form: J0200126Code::F0200126,
    d1: J0200526Code::F0200426,
    d2: J0215226Code::F0215226,
    d3: J0299826Code::F0299826,
    d4: J0299326Code::F0299326,
    d5: J0215726Code::F0215726,
    d6: J0215826Code::F0215826,
};

/// The package codes for a main form (the return or the clarifying calculation): F… for an
/// individual, J… for a legal entity.
pub fn codes_of(form: &str) -> Codes {
    if form.starts_with('F') { F } else { J }
}

/// The package: the return and its annexes, the arithmetic of the form.
pub fn package_of(c: &Codes) -> FormPackage {
    let code = c.form.as_str();
    let mut pkg = crate::invoices::regforms::filed_by_vat_payers(FormPackage::new(code), code)
        .title("Податкова декларація з податку на додану вартість")
        .norm("Наказ Мінфіну від 28.01.2016 № 21 у ред. наказу від 09.08.2024 № 400; ст. 200, 201, 202, пп. 49.18.1, 49.18.2 ПКУ")
        // A month (п. 202.1 ПКУ) or the quarter of a ФОП that chose it (п. 202.3 ПКУ, Закон
        // № 5064-IX): the organization files the kind of its period only.
        .periods(&[module_sdk_ledger::xml::InYear::Month, module_sdk_ledger::xml::InYear::Quarter])
        .filed_for(super::period::files_period)
        .period_starts_by(super::period::first_day)
        .when_exported(super::period::keep_first_period_whole)
        .valid_from(module_sdk_ledger::kernel::period!(2024, 10))
        // The calendar of the reporting: the VAT of the return is paid within the days of п. 57.1
        // after its last day of filing (п. 203.2 ПКУ), the sum of the return — made of its lines in
        // whole hryvnias (Порядок № 21 розд. III п. 4).
        .pays_as_declared(
            module_sdk_ledger::kinds::Tax::VAT,
            module_sdk_ledger::xml::PayTerm::AfterFiling,
            super::declared::net_of_period,
        )
        .accruals_moved_by(
            module_sdk_ledger::kinds::Tax::VAT,
            super::declared::moved_to_their_return,
        )
        .annex(c.d1.as_str())
        .annex(c.d2.as_str())
        .annex(c.d3.as_str())
        .annex(c.d4.as_str())
        .annex(c.d5.as_str())
        .annex(c.d6.as_str());
    pkg = pkg.graphs(
        code,
        &[
            ("А", "Обсяги постачання / придбання (без ПДВ)"),
            ("Б", "Сума ПДВ / дозволений податковий кредит"),
        ],
    );
    for def in declaration::LINES {
        for (tag, column) in [(def.tag_base, "А"), (def.tag_vat, "Б")] {
            let Some(tag) = tag else { continue };
            // Line 19.1 has, in place of the column А, the sum it is compared with.
            let spec = if tag.name() == J0200126::R191G3.name() {
                FieldSpec::of(tag, def.line.as_str(), SEA_FIELD_LABEL)
            } else {
                FieldSpec::new(tag.name(), def.line.as_str(), def.label).graph(column)
            };
            pkg = pkg.field(spec);
        }
    }
    // The flags of the annexes and the table «Дані уточнюючих розрахунків» ([`put_routed`]).
    for (mark, line, annex) in [
        (J0200126::HD1, "Д1", c.d1.as_str()),
        (J0200126::HD2, "Д2", c.d2.as_str()),
        (J0200126::HD3, "Д3", c.d3.as_str()),
        (J0200126::HD4, "Д4", c.d4.as_str()),
        (J0200126::HD5, "Д5", c.d5.as_str()),
        (J0200126::HD6, "Д6", c.d6.as_str()),
    ] {
        // saturate: the package of the return names its annexes by embedded forms only
        let title = module_sdk_ledger::xml::schemas::embedded(annex).map_or("", |e| e.title);
        pkg = pkg.field(FieldSpec::of(mark, line, title));
    }
    pkg = pkg
        .table(
            module_sdk_ledger::xml::TableSpec::new("2", "Дані уточнюючих розрахунків").columns(&[
                (J0200126::T2RXXXXG1D.name(), "1", "Дата"),
                (J0200126::T2RXXXXG2.name(), "2", "Реєстраційний номер"),
                (
                    J0200126::T2RXXXXG31.name(),
                    "3.1",
                    "Звітний (податковий) період, що уточнюється: місяць",
                ),
                (
                    J0200126::T2RXXXXG32.name(),
                    "3.2",
                    "Звітний (податковий) період, що уточнюється: рік",
                ),
                (J0200126::T2RXXXXG4.name(), "4", "Сума (+/-), грн"),
            ]),
        )
        .field(FieldSpec::of(
            J0200126::R220G4,
            "16.2",
            "Усього (рядок 16.2 декларації)",
        ));
    for (formula, text) in LINE_CHECKS {
        pkg = pkg.check(Check::new(formula, text));
    }
    for (annex, checks) in [
        (c.d1.as_str(), D1_CHECKS),
        (c.d2.as_str(), D2_CHECKS),
        (c.d3.as_str(), D3_CHECKS),
        (c.d4.as_str(), D4_CHECKS),
    ] {
        for (formula, text) in checks {
            pkg = pkg.check(Check::new(&format!("{annex}.{formula}"), text));
        }
    }
    let d3 = c.d3.as_str();
    let pkg = pkg.check(Check::new(
        &format!("{d3}.R07G1 <= max(0, {d3}.R06G4)"),
        "Додаток 3, таблиця 3: повернути на рахунок у банку можна не більше графи 4 таблиці 2",
    ));
    super::cells::with_cells(pkg, c)
}

/// The arithmetic of the return itself: `(formula, what it says)`.
const LINE_CHECKS: &[(&str, &str)] = &[
    (
        "R90GB = R11GB + R12GB + R13GB + R231GB + R232GB + R233GB + R41GB + R411GB + R42GB + R421GB + R43GB + R431GB + R61GB + R62GB + R71GB + R722GB + R723GB + R80GB",
        "Рядок 9 = сума рядків податкових зобов'язань колонки Б",
    ),
    (
        "R160GB = R161GB + R162GB + R163GB",
        "Рядок 16 = рядки 16.1 + 16.2 + 16.3",
    ),
    (
        "R170GB = R101GB + R102GB + R103GB + R111GB + R112GB + R113GB + R120GB + R131GB + R132GB + R140GB + R150GB + R160GB",
        "Рядок 17 = сума рядків податкового кредиту колонки Б",
    ),
    (
        "R180GB = max(0, R90GB - R170GB)",
        "Рядок 18 = рядок 9 − рядок 17, якщо різниця додатна",
    ),
    (
        "R190GB = max(0, R170GB - R90GB)",
        "Рядок 19 = рядок 17 − рядок 9, якщо різниця додатна",
    ),
    (
        "R200GB = R190GB - R191GB",
        "Рядок 20 = рядок 19 − рядок 19.1",
    ),
    (
        "R202GB = R2021GB + R2022GB",
        "Рядок 20.2 = рядки 20.2.1 + 20.2.2",
    ),
    (
        "R203GB = R200GB - R201GB - R202GB",
        "Рядок 20.3 = рядок 20 − рядок 20.1 − рядок 20.2",
    ),
    (
        "R210GB = R191GB + R203GB",
        "Рядок 21 = рядок 19.1 + рядок 20.3",
    ),
    (
        "R220G4 = R162GB",
        "Таблиця «Дані уточнюючих розрахунків»: усього = рядок 16.2",
    ),
];

/// Д1 against the lines of the return; the formula begins with a cell of the annex.
const D1_CHECKS: &[(&str, &str)] = &[
    (
        "R021G6 = R101GA + R102GA + R103GA",
        "Додаток 1, т. 2.1, усього обсяг = рядки 10.1–10.3 колонка А",
    ),
    (
        "R021G10 = R101GB + R102GB + R103GB",
        "Додаток 1, т. 2.1, усього ПДВ = рядки 10.1–10.3 колонка Б",
    ),
    (
        "R022G8 = R140GB",
        "Додаток 1, т. 2.2, «переноситься до рядка 14», ПДВ = рядок 14 колонка Б",
    ),
    (
        "R0220G8 = R150GB",
        "Додаток 1, т. 2.2, «переноситься до рядка 15», ПДВ = рядок 15 колонка Б",
    ),
];

/// Д2 against the lines of the return; the formula begins with a cell of the annex.
const D2_CHECKS: &[(&str, &str)] = &[
    (
        "R01G6 = R190GB",
        "Додаток 2, т. 1, усього графа 6 = рядок 19",
    ),
    (
        "R01G8 = R201GB",
        "Додаток 2, т. 1, усього графа 8 = рядок 20.1",
    ),
    (
        "R01G9 = R202GB",
        "Додаток 2, т. 1, усього графа 9 = рядок 20.2",
    ),
    (
        "R01G10 = R210GB",
        "Додаток 2, т. 1, усього графа 10 = рядок 21",
    ),
];

/// Д3 against the lines of the return; the formula begins with a cell of the annex.
const D3_CHECKS: &[(&str, &str)] = &[
    ("R0304G2 = R2021GB", "Додаток 3, пп. «а» = рядок 20.2.1"),
    ("R05G4 = R2022GB", "Додаток 3, пп. «б» = рядок 20.2.2"),
];

/// Д4 against the lines of the return; the formula begins with a cell of the annex.
const D4_CHECKS: &[(&str, &str)] = &[(
    "R02G5 = R51GA",
    "Додаток 4, т. 2, «переноситься до рядка 5.1», усього графа 5 = рядок 5.1 колонка А",
)];

/// The package of a legal entity.
pub fn package() -> FormPackage {
    package_of(&J)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(module_sdk_ledger::xml::registry::form(
        package_of(&J),
        fill,
    ));
    m.contribute::<module_sdk_ledger::xml::RegForms>(module_sdk_ledger::xml::registry::form(
        package_of(&F),
        fill,
    ));
}

/// Rounds to whole hryvnias for a `DGdecimal0` cell: «Усі показники у податковій звітності
/// проставляються у гривнях без копійок з відповідним округленням за загальновстановленими
/// правилами» (п. 4 розд. III Порядку № 21), half away from zero ([`Dec0::round_uah`],
/// `regforms::round_uah`). The amounts arrive here already rounded ([`round`]; checked for the
/// lines, their sums and the totals of the annexes); the rule is stated for any that does not.
pub(super) fn uah(a: Amount) -> Dec0 {
    Dec0::round_uah(a.decimal())
}

/// [`uah`] of a non-zero amount: a zero is not written.
pub(super) fn uah_cell(a: Amount) -> Option<Dec0> {
    (!a.is_zero()).then(|| uah(a))
}

/// A non-zero amount in a column `DGdecimal2` (a zero is not written).
pub(super) fn put_amount(column: &mut Column<Dec2>, row: u32, a: Amount) {
    if !a.is_zero() {
        column.set(row, a);
    }
}

/// Builds the return for the request (`params.seaAmount` replaces the amount of п. 200¹.3 ПКУ). The
/// period of the request must be the organization's reporting period: a quarter for a monthly
/// payer, or a month for a ФОП with a quarterly period, is rejected with an error that names the
/// period to use.
pub fn declaration_of(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Declaration> {
    let period = req.period.end();
    let sea = match req.params.get("seaAmount") {
        Some(Value::Null) | None => None,
        Some(v) => Some(
            v.as_str()
                .map(str::to_string)
                .unwrap_or_else(|| v.to_string())
                .parse::<Amount>()
                .map_err(|_| Error::field("params.seaAmount", "Сума за п. 200¹.3 ПКУ — число"))?,
        ),
    };
    super::period::check_registered(ctx, &req.org, &req.period)?;
    let decl = declaration::build(ctx, &req.org, period, sea)?;
    super::period::check_kind(req.period, &decl)?;
    Ok(decl)
}

/// Writes the lines of a return in whole hryvnias by the tags of their columns ([`LINES`];
/// zeros are not written).
pub fn put_lines(d: &mut FormData, decl: &Declaration) {
    for l in &decl.lines {
        if l.code == L19_1.as_str() && decl.negative.is_zero() {
            continue;
        }
        let Some(def) = LINES.iter().find(|def| def.line.as_str() == l.code) else {
            continue;
        };
        for (tag, amount) in [(def.tag_base, l.base), (def.tag_vat, l.vat)] {
            if let Some(tag) = tag
                && let Some(v) = uah_cell(amount)
            {
                d.put(tag, v);
            }
        }
    }
}

/// Whether the return is the last one of a payer whose registration was cancelled: its period ends
/// on the day of the cancellation (п. 184.6 ПКУ). An organization that was no payer in the period had
/// no registration to cancel, so the blank opened for it is not marked.
fn is_last_return(ctx: &ReadCtx<'_>, org: &Id, decl: &Declaration) -> Result<bool> {
    let day_after = module_sdk_ledger::kernel::dates::next_day(decl.span.to());
    if ctx.is_vat_payer(org, day_after)? {
        return Ok(false);
    }
    // A payer of the card has no history of the status before its first document, and a payer
    // registered within the period was none on its first day.
    let (year, month) = (decl.period.year(), decl.period.month());
    Ok(ctx.is_vat_payer(org, decl.span.from())?
        || module_sdk_ledger::tax_profile::vat_return_period_ending_in(ctx, org, year, month)?
            .is_some())
}

/// The values of the return and its annexes.
pub fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    crate::invoices::regforms::require_legal_entity(req)?;
    let c = codes_of(&req.form);
    let decl = declaration_of(ctx, req)?;
    let period = decl.period;
    let span = decl.span;
    let mut main = J0200126::new();
    if span.kind() == module_sdk_ledger::tax_profile::VatPeriodKind::Quarter {
        main.HZM = Some(super::period::quarter_month(period));
    }
    main.HA = is_last_return(ctx, &req.org, &decl)?;
    // Checks that the return equals the month's turnovers of 641 (ПДВ), with the registry rule run
    // at the filing gate (`vat.declaration_matches_ledger`, a single check). A mismatch is a
    // warning the accountant confirms before the export; the errors of the file are those of its
    // XSD, its arithmetic and its details.
    let ledger = crate::vat_return::rules::filing_problems(ctx, &req.org, period)?;
    let mut filled_annexes = Vec::new();
    // Collects the notices of the file itself, each with its code from the catalogue.
    let mut notices: Vec<module_sdk_ledger::notice::Notice> = Vec::new();
    // The form of the return is monthly (Порядок № 21 розд. II п. 1; XSD version 26 has only HZM in
    // the body; реєстр електронних форм ДПС says «місяць»). A quarterly form for a ФОП (п. 202.3
    // ПКУ) is not approved yet, so the old form stays in force (п. 46.6 абз. 2 ПКУ). The file for a
    // quarter is built on it, and the accountant is warned that the DPS may not accept it.
    super::period::warn_quarter_form(&span, &mut notices);
    // Table «Дані уточнюючих розрахунків» (Порядок № 21 розд. V п. 4 пп. 5).
    put_routed(&mut main, &decl, &mut notices);
    if decl.annexes.iter().any(|a| a == "D1") {
        main.HD1 = true;
        // Takes the registration status of table 1.1 on the filing day, which is the date of the
        // file (`HFILL` = `req.today`), not the deadline of the return (Порядок № 21, розд. V п. 3
        // пп. 2, the last paragraph).
        filled_annexes.push(annex_d1(ctx, req, &decl.lines, &span, c.d1, req.today)?);
    }
    if decl.annexes.iter().any(|a| a == "D2") {
        main.HD2 = true;
        filled_annexes.push(annex_d2(&decl, c.d2, &req.taxpayer.ipn));
    }
    if decl.annexes.iter().any(|a| a == "D3") {
        main.HD3 = true;
        let mut d3 = annex_d3(ctx, &decl.settings, &decl.lines, period, c.d3)?;
        put_sea_application(ctx, req, &decl, &mut d3)?;
        filled_annexes.push(d3);
    }
    if decl.annexes.iter().any(|a| a == "D4") {
        main.HD4 = true;
        filled_annexes.push(annex_d4(
            ctx,
            &req.org,
            req.today,
            &span,
            c.d4,
            &mut notices,
        )?);
    }
    if decl.annexes.iter().any(|a| a == "D5")
        && let Some(d5) = crate::vat_return::share_recalc::d5_of(ctx, &req.org, period)?
    {
        main.HD5 = true;
        filled_annexes.push(super::d5_share::annex_d5(&d5, c.d5)?);
    }
    if decl.annexes.iter().any(|a| a == "D6") {
        main.HD6 = true;
        filled_annexes.push(super::d6_complaints::annex_d6(ctx, &req.org, &span, c.d6)?);
    }
    super::period::put_quarter_month(&span, period, &mut filled_annexes);
    let mut d = main.into_data(c.form);
    put_lines(&mut d, &decl);
    let mut filled = Filled::new(d);
    for a in filled_annexes {
        filled = filled.annex(a);
    }
    // Adds the remarks of the return, with their codes. A remark that is an error of the file is
    // given once, as the error. A rejected refund is among the remarks:
    // `vat.refund_above_available` is an error of the data that blocks the export, found by the
    // same function as for the return.
    for n in &decl.remarks {
        filled = filled.notice(n.clone());
    }
    // The findings of the rule `vat.declaration_matches_ledger` with the rule code: an error
    // refuses the export, a remark of the outcome INFO is a warning.
    filled = filled.filing(ledger.findings);
    for n in notices {
        filled = filled.notice(n);
    }
    // The mismatch with the books: exported only on the accountant's confirmation.
    for c in ledger.confirm {
        filled = filled.notice(module_sdk_ledger::notice::Notice::new(
            crate::rules::VatNotice::DeclarationLedgerMismatch,
            c,
        ));
    }
    Ok(filled)
}

/// Table «Дані уточнюючих розрахунків» and line 16.2.
fn put_routed(
    f: &mut J0200126,
    decl: &Declaration,
    notices: &mut Vec<module_sdk_ledger::notice::Notice>,
) {
    for (n, r) in (1u32..).zip(decl.routed_corrections.iter()) {
        f.T2RXXXXG1D.set(n, r.date);
        match r.dps_reg_number {
            Some(num) => {
                f.T2RXXXXG2.set(n, num);
            }
            None => notices.push(module_sdk_ledger::notice::Notice::new(
                crate::rules::VatNotice::CorrectionRegistrationNumberMissing,
                format!(
                    "Уточнюючий розрахунок {} від {}: внесіть реєстраційний номер з квитанції ДПС — він потрібен у таблиці «Дані уточнюючих розрахунків» (рядок 16.2)",
                    r.number,
                    ua_date(r.date)
                ),
            )),
        }
        f.T2RXXXXG31.set(n, r.period.month());
        f.T2RXXXXG32.set(n, r.period.year());
        f.T2RXXXXG4.set(n, r.amount);
    }
    if !decl.routed_corrections.is_empty() {
        let (_, total) = line_amounts(&decl.lines, &L16_2);
        f.R220G4 = uah_cell(total);
    }
}

/// Д2: table 1 — the rows of the negative value.
pub fn annex_d2(decl: &Declaration, code: J0215226Code, own_ipn: &str) -> FormData {
    let mut f = J0215226::new();
    put_layers(&mut f, &decl.d2, own_ipn);
    let v = |line: &Line| line_amounts(&decl.lines, line).1;
    f.R01G6 = uah_cell(v(&L19));
    f.R01G8 = uah_cell(v(&L20_1));
    f.R01G9 = uah_cell(v(&L20_2));
    f.R01G10 = uah_cell(v(&L21));
    f.R02G3 = uah_cell(v(&L20) - v(&L20_1));
    f.into_data(code)
}

/// Writes the rows of table 1 of Д2.
pub fn put_layers(
    f: &mut J0215226,
    layers: &[crate::vat_return::domain::layers::Layer],
    own_ipn: &str,
) {
    for (n, l) in (1u32..).zip(layers.iter()) {
        f.T1RXXXXG2.set(n, l.origin.month());
        f.T1RXXXXG3.set(n, l.origin.year());
        f.T1RXXXXG4.set(
            n,
            Int::code(crate::vat_return::domain::layers::file_ipn(l, own_ipn)),
        );
        f.T1RXXXXG51.set(n, l.drawn.month());
        f.T1RXXXXG52.set(n, l.drawn.year());
        put_amount(&mut f.T1RXXXXG6, n, l.amount);
        put_amount(&mut f.T1RXXXXG8, n, l.debt_offset);
        put_amount(&mut f.T1RXXXXG9, n, l.refund);
        put_amount(&mut f.T1RXXXXG10, n, l.carry);
    }
}

/// Д3, the application for the budget refund: пп. «а» (to the bank account, line 20.2.1) and table
/// 1 of пп. «б» (to pay other taxes, line 20.2.2).
pub fn annex_d3(
    ctx: &ReadCtx<'_>,
    s: &crate::vat_return::registers::settings::ReturnSettings,
    lines: &[declaration::DeclLine],
    period: Period,
    code: J0299826Code,
) -> Result<FormData> {
    Ok(d3_of(ctx, s, lines, period)?.into_data(code))
}

/// The structure of Д3 ([`annex_d3`]).
pub fn d3_of(
    ctx: &ReadCtx<'_>,
    s: &crate::vat_return::registers::settings::ReturnSettings,
    lines: &[declaration::DeclLine],
    period: Period,
) -> Result<J0299826> {
    let v = |line: &Line| line_amounts(lines, line).1;
    let mut f = J0299826::new();
    // The return may carry only the application for the money of the СЕА account.
    if !v(&L20_2).is_zero() || s.sea_application().is_none() {
        f.R0303G2 = Some(Int::from(period.month()));
        f.R0303G3 = Some(Int::from(period.year()));
    }
    let to_account = v(&L20_2_1);
    if !to_account.is_zero() {
        f.R0304G2 = Some(uah(to_account));
        (f.R0305G1S, f.R0305G3S) = refund_account(ctx, s)?;
    }
    let to_taxes = v(&L20_2_2);
    if !to_taxes.is_zero() {
        let mut left = to_taxes;
        for (n, p) in (1u32..).zip(s.refund_payments.iter()) {
            let kbk = ctx
                .catalog_item_opt(&p.tax)?
                .map(|t| {
                    t.data
                        .read(module_sdk_ledger::core_catalogs::TaxData::F.budget_code)
                })
                .transpose()?
                .flatten()
                .map(|c| c.trim().to_string())
                // saturate: a tax that is not found, or has no budget code, gets no code (blank in
                // Д3)
                .unwrap_or_default();
            if !kbk.is_empty() {
                f.T1RXXXXG2.set(n, Int::code(kbk));
            }
            f.T1RXXXXG3S.set(n, p.treasury_account.as_str());
            let a = round(p.amount).min_of(left);
            left -= a;
            f.T1RXXXXG4.set(n, uah(a));
        }
        f.R05G4 = Some(uah(to_taxes));
    }
    Ok(f)
}

/// The bank account of the applications of Д3: its number and the name of the bank, those that the
/// card has.
fn refund_account(
    ctx: &ReadCtx<'_>,
    s: &crate::vat_return::registers::settings::ReturnSettings,
) -> Result<(Option<String>, Option<String>)> {
    let card = match s.refund_bank_account {
        Some(account) => ctx.catalog_item_opt(&account)?,
        None => None,
    };
    let Some(card) = card else {
        return Ok((None, None));
    };
    let f = BankAccountData::F;
    let filled =
        |text: Option<String>| text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    Ok((
        filled(card.data.read(f.iban)?),
        filled(card.data.read(f.bank_name)?),
    ))
}

/// The application for the money of the СЕА account above the sum payable to the budget
/// (п. 200¹.6, 87.1 ПКУ; tables 2 and 3 of Д3): what the account holds, the liabilities of the
/// period (line 18) and the tax debt give what may go back to the bank account.
fn put_sea_application(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    decl: &Declaration,
    d3: &mut FormData,
) -> Result<()> {
    let s = &decl.settings;
    let Some(asked) = s.sea_application() else {
        return Ok(());
    };
    let money = round(match asked.money {
        Some(entered) => entered,
        None => crate::sea::money_on_account(ctx, &req.org, req.today)?,
    });
    let payable = round(line_amounts(&decl.lines, &L18).1);
    let debt = round(s.tax_debt);
    d3.put(J0299826::R06G1, uah(money));
    d3.put(J0299826::R06G2, uah(payable));
    d3.put(J0299826::R06G3, uah(debt));
    d3.put(J0299826::R06G4, uah(money - payable - debt));
    if let Some(to_account) = asked.to_account.filter(|a| a.is_positive()) {
        d3.put(J0299826::R07G1, uah(round(to_account)));
        let (iban, bank) = refund_account(ctx, s)?;
        if let Some(bank) = bank {
            d3.put(J0299826::R07G2S, bank);
        }
        if let Some(iban) = iban {
            d3.put(J0299826::R07G3S, iban);
        }
    }
    if let Some(to_debt) = asked.to_debt.filter(|a| a.is_positive()) {
        d3.put(J0299826::R07G4, uah(round(to_debt)));
    }
    Ok(())
}

pub(super) fn ipn_of(ctx: &ReadCtx<'_>, cp: Option<Id>) -> Result<String> {
    Ok(match cp {
        Some(id) => ctx
            .catalog_item_opt(&id)?
            .map(|i| {
                i.data
                    .read(module_sdk_ledger::core_catalogs::CounterpartyData::F.ipn)
            })
            .transpose()?
            .flatten()
            .map(|s| s.trim().to_string())
            // saturate: a counterparty not found (or without the ІПН) has no ІПН
            .unwrap_or_default(),
        None => String::new(),
    })
}

/// A total of non-zero amounts, rounded to whole hryvnias ([`round`]): the zero total is not
/// written, a total under 50 kopecks is written as 0.
pub(super) fn rounded_cell(a: Amount) -> Option<Dec0> {
    (!a.is_zero()).then(|| uah(round(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_matches_the_schema() {
        assert_eq!(package().problems(), Vec::<String>::new());
        assert_eq!(package_of(&F).problems(), Vec::<String>::new());
    }

    #[test]
    fn whole_hryvnias_round_half_away_from_zero() {
        // Порядок № 21, розд. III п. 4, «за загальними правилами округлення»: 28 166,50 → 28 167;
        // −48,50 → −49.
        assert_eq!(
            uah(Amount::from_scaled(2_816_650)).decimal(),
            rust_decimal_macros::dec!(28167)
        );
        assert_eq!(
            uah(Amount::from_scaled(-4_850)).decimal(),
            rust_decimal_macros::dec!(-49)
        );
        assert_eq!(
            uah(Amount::from_scaled(2_816_649)).decimal(),
            rust_decimal_macros::dec!(28166)
        );
    }
}
