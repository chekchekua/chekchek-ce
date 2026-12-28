//! The appendix ДІЯ (J0115030): the rows of the form by kind of operation and the rates of its
//! taxable rows.

use crate::domain::withdrawal::{Deduction, WithdrawalKind};
use crate::model::norms::{DIIA_CAPITAL_TAX_RATE, DIIA_CAPITAL_TAX_RATE_HIGH};
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::prelude::*;

/// The rows of the appendix ДІЯ (J0115030) that receive a kind of operation: the total row (column
/// 3; `None` when the taxable row is the only one, rows 37–40), the «у тому числі» row that names
/// the kind (if any), and the taxable row with the rate of column 4 (columns 3, 5, 6; rows 39 and
/// 40 have no column 5 in the XSD).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiaRow {
    pub kind: WithdrawalKind,
    /// Row code of the form («1», «14», …).
    pub total: Option<&'static str>,
    pub detail: Option<&'static str>,
    /// The «у тому числі» row holds the whole payment (row 22.4, from which the form subtracts its
    /// own rows 22.4.1–22.4.3), not only its taxable part.
    pub detail_is_payment: bool,
    /// Taxable row («2», «15», …).
    pub taxable: &'static str,
    /// The taxable row has column 5 (the tax on the income of a non-resident).
    pub credit_column: bool,
    /// The rows the form subtracts from the total row («позитивне значення (рядок 3 – рядок 3.1 –
    /// рядок 3.2 – рядок 4 – рядок 5)»), each with the field of the document and of the register
    /// that holds its amount ([`Deduction`]). Empty if the document holds the base only.
    pub deductions: &'static [(Deduction, &'static str)],
}

/// The rates of the tax on withdrawn capital on a date, for column 4 of the taxable rows of the
/// appendix ДІЯ and the decrease in row 41. They come from the norms
/// `closing.diia_capital_tax_rate` (п. 136.8 ПКУ, 9 %) and `closing.diia_capital_tax_rate_high`
/// (п. 136.1, 18 %), never from numbers of the form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiaRates {
    pub standard: Percent,
    pub high: Percent,
}

impl DiaRates {
    /// The rates in force on `date` (the end of the tax period).
    pub fn on(ctx: &dyn PostingReads, date: Date) -> Result<Self> {
        let not_yet = || crate::domain::withdrawal::before_capital_tax(date);
        Ok(DiaRates {
            standard: DIIA_CAPITAL_TAX_RATE.on(ctx, date)?.ok_or_else(not_yet)?,
            high: DIIA_CAPITAL_TAX_RATE_HIGH
                .on(ctx, date)?
                .ok_or_else(not_yet)?,
        })
    }

    /// The rate of `kind` ([`WithdrawalKind::high_rate`]).
    pub fn of(&self, kind: WithdrawalKind) -> Percent {
        if kind.high_rate() {
            self.high
        } else {
            self.standard
        }
    }

    /// The rate of row 41 (the decrease of the tax for returns of funds (property), пп. 137.10.5
    /// ПКУ) is that of п. 136.8 (form J0115030, примітка 3).
    pub fn of_returns(&self) -> Percent {
        self.standard
    }
}

impl DiaRow {
    /// A kind whose whole payment goes to the total row and the base to the taxable one.
    const fn paid(kind: WithdrawalKind, total: &'static str, taxable: &'static str) -> Self {
        DiaRow {
            total: Some(total),
            ..DiaRow::taxed(kind, taxable)
        }
    }

    /// A kind with the taxable row only.
    const fn taxed(kind: WithdrawalKind, taxable: &'static str) -> Self {
        DiaRow {
            kind,
            total: None,
            detail: None,
            detail_is_payment: false,
            taxable,
            credit_column: true,
            deductions: &[],
        }
    }

    const fn detail(self, detail: &'static str) -> Self {
        DiaRow {
            detail: Some(detail),
            ..self
        }
    }

    const fn detail_of_payment(self, detail: &'static str) -> Self {
        DiaRow {
            detail_is_payment: true,
            ..self.detail(detail)
        }
    }

    const fn less(self, deductions: &'static [(Deduction, &'static str)]) -> Self {
        DiaRow { deductions, ..self }
    }

    const fn without_credit(self) -> Self {
        DiaRow {
            credit_column: false,
            ..self
        }
    }

    /// The rate of column 4 of the taxable row on the date of `rates`.
    pub fn rate(&self, rates: &DiaRates) -> Percent {
        rates.of(self.kind)
    }

    /// XSD element of a row and column: `("14.4", 3)` → `R0144G3`.
    pub fn element(row: &str, column: u8) -> String {
        let mut parts = row.split('.');
        // saturate: the rows of the appendix are numbers (constants of the form)
        let head: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let tail: String = parts.collect();
        format!("R{head:03}{tail}G{column}")
    }
}

/// The rows of the appendix ДІЯ by kind (the form J0115030, наказ Мінфіну № 897 у ред. 2024–2025;
/// the subparagraphs of п. 135.2.1 ПКУ are those printed in the form; rows 30–40 checked against
/// J0115030.pdf of the archive `j0100130.arj`). `CFC_ADJUSTED_PROFIT` has no row
/// (the form has none; its tax is line 06.1 КІК of the return — [`CFC_KIND`]) and `OTHER` has
/// none either: the declaration warns and the accountant chooses the row.
const DIA_ROWS: &[DiaRow] = &[
    // 1 «Сума виплачених у звітному періоді дивідендів, у тому числі»; 2 — оподатковувана
    // «позитивне значення (рядок 1 – рядок 1.1 – рядок 1.2 – рядок 1.3)» (пп. 135.2.1.1). The
    // total rows show every payment of the kind, the non-taxable ones in their «у тому числі»
    // rows; here and in rows 14, 16, 18, 24, 28 the total row is the taxable sum plus the rows
    // that the formula of the form subtracts. It is never «every payment of the kind» where the
    // formula would tax a non-taxable one (interest to an ordinary non-resident, aid within 12
    // months, royalty within the limit).
    DiaRow::paid(WithdrawalKind::Dividends, "1", "2").less(&[
        (Deduction::Resident, "1.1"),
        (Deduction::DividendShares, "1.2"),
        (Deduction::DeemedDividends, "1.3"),
    ]),
    // Per the form of the appendix itself, the total row is the whole payment (field
    // `payment`), the deduction rows hold their amounts, and the taxable row is the difference
    // «позитивне значення (рядок 3 − 3.1 − 3.2 − 4 − 5)» etc. A document without `payment` has
    // its base in both rows. 3 — paid to an owner of corporate rights on exit, liquidation,
    // buyback; 6 — taxable (пп. 135.2.1.2, 141.9¹.2.2)
    DiaRow::paid(WithdrawalKind::ParticipantExit, "3", "6").less(&[
        (Deduction::Resident, "3.1"),
        (Deduction::Person, "3.2"),
        (Deduction::Contribution, "4"),
        (Deduction::Acquisition, "5"),
    ]),
    // 7 — redemption of own securities other than shares; 10 — taxable (пп. 135.2.1.2¹,
    // 141.9¹.2.2¹)
    DiaRow::paid(WithdrawalKind::OwnSecuritiesRedemption, "7", "10").less(&[
        (Deduction::Resident, "7.1"),
        (Deduction::Person, "7.2"),
        (Deduction::Acquisition, "8"),
        (Deduction::AcquisitionAbroad, "9"),
    ]),
    // 11 — paid within joint activity; 13 — taxable (пп. 135.2.1.3, 141.9¹.2.3)
    DiaRow::paid(WithdrawalKind::JointActivityPayment, "11", "13").less(&[
        (Deduction::Resident, "11.1"),
        (Deduction::Contribution, "12"),
    ]),
    // 22 «кошти … сплачені нерезиденту», 22.1 «переказом … за кредитами (позиками), що не
    // зараховані на рахунки в українських банках»; 23 = 22.1 + 22.2 + … (пп. 135.2.1.9.1,
    // 141.9¹.2.7 «а»)
    DiaRow::paid(WithdrawalKind::LoanNotCreditedNonresident, "22", "23").detail("22.1"),
    // 22.2 «погашенням визнаних штрафів, пені, неустойки … на користь нерезидентів» (пов'язані
    // особи, переліки КМУ; пп. 135.2.1.9.2, 141.9¹.2.7 «б»)
    DiaRow::paid(WithdrawalKind::PenaltiesNonresident, "22", "23").detail("22.2"),
    // 22.4 «придбанням робіт (послуг)»; 23 = 22.1 + 22.2 + … + (22.4 − 22.4.1 − 22.4.2 − 22.4.3)
    // (пп. 135.2.1.9.4, 141.9¹.2.7 «г»). Rows 22 and 22.4 are every purchase of the document, the
    // exclusions «а»–«в» are in 22.4.1–22.4.3: 22.4.3 is the cost of the electronic services at a
    // fixed prepaid price (ЗІР № 44290).
    DiaRow::paid(WithdrawalKind::ServicesNonresident, "22", "23")
        .detail_of_payment("22.4")
        .less(&[
            (Deduction::ReceivedWithin365, "22.4.1"),
            (Deduction::ResaleAbroad, "22.4.2"),
            (Deduction::ElectronicServices, "22.4.3"),
        ]),
    // 26 — transferred to a non-resident under a commission or agency contract; 27 — taxable
    // «позитивне значення (рядок 26 − 26.1 − 26.2 − 26.3 − 26.4)» (пп. 135.2.1.11, 141.9¹.2.9)
    DiaRow::paid(WithdrawalKind::CommissionNonresident, "26", "27").less(&[
        (Deduction::NonresidentFunds, "26.1"),
        (Deduction::Purchases, "26.2"),
        (Deduction::Sales, "26.3"),
        (Deduction::Securities, "26.4"),
    ]),
    // 14 «проценти … за борговими зобов'язаннями», 14.4 «на користь пов'язаної особи –
    // нерезидента»; 15 — оподатковувана «позитивне значення (рядок 14 – 14.1 – рядок 14.3)»
    // (пп. 135.2.1.4, 135.2.1.5); 14.1, 14.3 — the rows the formula subtracts
    DiaRow::paid(WithdrawalKind::InterestNonresidentRelated, "14", "15")
        .detail("14.4")
        .less(&[(Deduction::Resident, "14.1"), (Deduction::Banks, "14.3")]),
    // The interest of the same rows 14 and 15 without 14.4, which is for a related non-resident
    // only (пп. 135.2.1.4, 135.2.1.5 «б», «в»).
    DiaRow::paid(WithdrawalKind::InterestOther, "14", "15")
        .less(&[(Deduction::Resident, "14.1"), (Deduction::Banks, "14.3")]),
    // 18 «Сума наданої фінансової допомоги, у тому числі»; 19 — оподатковувана «позитивне
    // значення (рядок 18 – 18.1 – 18.4 – 18.5 – 18.6 – 18.7 – 18.8 – 18.9)» (пп. 135.2.1.7);
    // not 18.3 — the aid to an unrelated person within 12 months is not in the
    // base, and the formula would tax it
    DiaRow::paid(WithdrawalKind::FinAidNonresident, "18", "19").less(&[
        (Deduction::Resident, "18.1"),
        (Deduction::Nonprofit, "18.4"),
        (Deduction::SpecialistLoan, "18.5"),
        (Deduction::PersonalIncome, "18.6"),
        (Deduction::ForgivenDebt, "18.7"),
        (Deduction::IrrevocableAid, "18.8"),
        (Deduction::Membership, "18.9"),
    ]),
    // 16 «вартість майна (робіт, послуг), наданого … без висування вимог щодо компенсації,
    // у тому числі»; 17 — оподатковувана «позитивне значення (рядок 16 — 16.1 — 16.2 — 16.3
    // — 16.4 — 16.5)» (пп. 135.2.1.6)
    DiaRow::paid(WithdrawalKind::FreeTransferNonresident, "16", "17").less(&[
        (Deduction::Nonprofit, "16.1"),
        (Deduction::Advertising, "16.2"),
        (Deduction::PersonalIncome, "16.3"),
        (Deduction::FringeBenefits, "16.4"),
        (Deduction::Pension, "16.5"),
    ]),
    // 22 «кошти … сплачені нерезиденту», 22.3 «вкладенням в об'єкти інвестицій … за межами
    // території України»; 23 — оподатковувана (пп. 135.2.1.9)
    DiaRow::paid(WithdrawalKind::InvestmentAbroad, "22", "23").detail("22.3"),
    // 24 «Вартість майна (робіт, послуг), наданого(их) у тому числі», 24.2 «… зарахування
    // коштів … після 365 календарних днів»; 25 — оподатковувана «позитивне значення (рядок 24
    // – 24.1 – 24.3 – 24.4)» (пп. 135.2.1.10); 24 = 24.1 + … + 24.4 (ЗІР № 41253)
    DiaRow::paid(WithdrawalKind::NonresidentOverdue365, "24", "25")
        .detail("24.2")
        .less(&[
            (Deduction::Resident, "24.1"),
            (Deduction::PaidWithin365, "24.3"),
            (Deduction::ProfitTaxPayers, "24.4"),
        ]),
    // 28 «Сума роялті, у тому числі», 28.1 «… в обсязі, що перевищує суму доходів від
    // роялті, збільшену на 4 відсотки чистого доходу»; 29 — оподатковувана «позитивне
    // значення (рядок 28 – 28.7 – 28.8 – 28.9)» (пп. 135.2.1.12, 135.2.1.13);
    // not the royalty within the limit — the formula would tax it
    DiaRow::paid(WithdrawalKind::RoyaltyExcess, "28", "29")
        .detail("28.1")
        .less(&[
            (Deduction::PermanentEstablishment, "28.7"),
            (Deduction::Person, "28.8"),
            (Deduction::Resident, "28.9"),
        ]),
    // 30–32 — contributions to the charter capital, joint activity, trust management (пп. 135.2.1.14, 141.9¹.2.11)
    DiaRow::taxed(WithdrawalKind::CapitalContribution, "30"),
    // 31
    DiaRow::taxed(WithdrawalKind::JointActivityContribution, "31"),
    // 32
    DiaRow::taxed(WithdrawalKind::TrustManagement, "32"),
    // 33 — payments to single tax payers above 20 % of the expenses (пп. 135.2.1.15, 141.9¹.2.12)
    DiaRow::taxed(WithdrawalKind::SingleTaxPaymentsExcess, "33"),
    // 34 — transfers to own accounts abroad (пп. 135.2.1.16, 141.9¹.2.13)
    DiaRow::taxed(WithdrawalKind::OwnAccountsAbroad, "34"),
    // 35 — penalties, damages to a related person (пп. 135.2.1.17, 141.9¹.2.14)
    DiaRow::taxed(WithdrawalKind::PenaltiesRelated, "35"),
    // 36 — finance lease payments for an object not imported within 365 days (пп. 137.10.6)
    DiaRow::taxed(WithdrawalKind::FinanceLeaseNotImported, "36"),
    // 37 — the excess of the arm's-length price over the contract value of what was sold
    // (пп. 141.9¹.2.15, 141.9¹.3; column 17 of the appendix ТЦ), rate 18
    DiaRow::taxed(WithdrawalKind::ArmLengthSale, "37"),
    // 38 — the excess of the contract value of what was purchased over the arm's-length price
    // (column 19 of ТЦ), rate 18
    DiaRow::taxed(WithdrawalKind::ArmLengthPurchase, "38"),
    // 39 — improper advantage to an official (пп. 141.9¹.2.16), rate 18, no column 5
    DiaRow::taxed(WithdrawalKind::ImproperAdvantageOfficial, "39").without_credit(),
    // 40 — improper advantage in a criminal offence (пп. 141.9¹.2.17), rate 18, no column 5
    DiaRow::taxed(WithdrawalKind::ImproperAdvantageCrime, "40").without_credit(),
];

/// The rows of the appendix by kind ([`DIA_ROWS`]).
pub fn dia_rows() -> &'static [DiaRow] {
    DIA_ROWS
}

/// The row of a kind, or `None` if the appendix has no row for it.
pub fn dia_row(kind: WithdrawalKind) -> Option<DiaRow> {
    dia_rows().iter().copied().find(|r| r.kind == kind)
}
