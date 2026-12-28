//! The rows of annex 4ДФ ([`super::DfRow`]) after their income and taxes are summed: the dates of
//! hire and dismissal ([`add_card_columns`]), one row per person and income code
//! ([`merge_by_person`]), the rows without sums ([`drop_empty`]), and the income outside the
//! payroll ([`other_income_rows`]).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::core_catalogs::CounterpartyData;
use module_sdk_ledger::kernel::requisites;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow as _;

use super::staff::Staff;
use super::{DfRow, psp_code};
use crate::domain::count::Tally;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::regforms::self_employed::{SelfEmployedFlow, self_employed_flows};
use crate::payroll::rules::notices::PayrollFormNotice;

/// Fills графи 7, 8 (hired and dismissed in the month) and 9 (the social tax benefit, on the wages
/// only), and the person of a row whose card has no РНОКПП, with the passport in
/// графа 2.
pub(super) fn add_card_columns(
    rows: &mut [DfRow],
    psp_kind: &BTreeMap<Id, String>,
    staff: &mut Staff<'_, '_>,
    p: Period,
) -> Result<()> {
    for row in rows {
        let record = staff.load(&row.employee)?;
        if row.rnokpp.is_empty() {
            row.person = record.emp.person_key();
            row.rnokpp = record.info.tax_number().to_string();
        }
        let tl = &record.tl;
        row.hired = tl
            .employment_start(p.last_day())
            .filter(|start| p.contains(*start));
        row.dismissed = tl
            .employment_end(p.first_day())
            .filter(|end| p.contains(*end));
        if row.income_code.is_wages()
            && let Some(kind) = psp_kind.get(&row.employee)
        {
            row.psp_code = psp_code(kind).to_string();
        }
    }
    Ok(())
}

/// Merges the records of one natural person. 4ДФ is kept by person: one person's records (the main
/// place of work and an internal combined job) with the same income code and the same hire /
/// dismissal dates form one row (Порядок, наказ МФУ № 4 у ред. № 243, 4ДФ: a person has several
/// rows only for repeated hiring and dismissal in the period, графи 7, 8).
pub(super) fn merge_by_person(rows: impl IntoIterator<Item = DfRow>) -> Vec<DfRow> {
    let mut merged: Vec<DfRow> = Vec::new();
    for row in rows {
        match merged.iter_mut().find(|m| m.same_row(&row)) {
            Some(known) => known.absorb(row),
            None => merged.push(row),
        }
    }
    merged
}

/// Adds the income outside the payroll. A person has one row per income code (Порядок № 4, розд. IV),
/// so the interest of a lender paid as a civil contract (ознака 102) joins the person's row of a
/// civil contract; a row with the dates of hiring or dismissal stays apart.
pub(super) fn add_other(rows: &mut Vec<DfRow>, other: Vec<DfRow>) {
    for row in other {
        let same = rows.iter_mut().find(|r| {
            r.rnokpp == row.rnokpp
                && r.income_code == row.income_code
                && r.hired.is_none()
                && r.dismissed.is_none()
        });
        match same {
            Some(known) => known.absorb(row),
            None => rows.push(row),
        }
    }
}

impl DfRow {
    fn same_row(&self, other: &DfRow) -> bool {
        self.person == other.person
            && self.income_code == other.income_code
            && self.hired == other.hired
            && self.dismissed == other.dismissed
    }

    fn absorb(&mut self, other: DfRow) {
        self.accrued += other.accrued;
        self.paid += other.paid;
        self.pdfo_accrued += other.pdfo_accrued;
        self.pdfo_paid += other.pdfo_paid;
        self.ml_accrued += other.ml_accrued;
        self.ml_paid += other.ml_paid;
        if self.psp_code.is_empty() {
            self.psp_code = other.psp_code;
        }
    }

    fn is_empty(&self) -> bool {
        [
            self.accrued,
            self.paid,
            self.pdfo_accrued,
            self.pdfo_paid,
            self.ml_accrued,
            self.ml_paid,
        ]
        .iter()
        .all(|sum| sum.is_zero())
    }
}

/// Leaves out a row with nothing in any column (a first half storned in the month by maternity
/// leave: accrued and withheld, then reversed, never paid) when the person has other rows (Порядок
/// № 4, 4ДФ: as many rows as the person has income codes).
pub(super) fn drop_empty(rows: &mut Vec<DfRow>) {
    let with_income: BTreeSet<String> = rows
        .iter()
        .filter(|r| !r.is_empty())
        .map(|r| r.person.clone())
        .collect();
    rows.retain(|r| !r.is_empty() || !with_income.contains(&r.person));
}

/// The persons with wages accrued in the month (рядок 092).
#[derive(Debug, Clone, Copy)]
pub(super) struct WagePersons {
    pub women: i64,
    pub men: i64,
}

impl WagePersons {
    pub fn count(rows: &[DfRow], staff: &Staff<'_, '_>) -> Result<Self> {
        let mut female: BTreeMap<&str, bool> = BTreeMap::new();
        for row in rows {
            if row.income_code.is_wages() && row.accrued.is_positive() {
                let sex = staff.get(&row.employee)?.info.female_for_reports();
                female.insert(&row.person, sex);
            }
        }
        let women = female.values().filter(|f| **f).tally();
        Ok(WagePersons {
            women,
            men: female.values().tally() - women,
        })
    }

    pub fn all(self) -> i64 {
        self.women + self.men
    }
}

/// The 4ДФ rows of a month outside the payroll, with their warnings and errors. Their графи 4 and 5
/// hold the tax due with the income paid until [`super::super::transferred`] puts the actual
/// transfer to the budget there.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OtherIncome {
    pub rows: Vec<DfRow>,
    /// Notices of the catalogue: warnings, and errors of a row that cannot be filed (the kind
    /// of the code refuses the export).
    pub notices: Vec<Notice>,
}

/// Ознака доходу 157 — «Дохід, виплачений самозайнятій особі» (дод. 2 Порядку № 4).
pub const SELF_EMPLOYED_CODE: IncomeFeature = IncomeFeature::SELF_EMPLOYED;

/// Month `p`'s 4ДФ rows for income of individuals that the payroll does not accrue:
///
/// * **ознака 157**: the ФОП suppliers (`counterparty.kind = FOP`), from the ledger by the core's
///   settlement accounts ([`self_employed_flows`]). Its графа 3а is accrued in the month (the act,
///   the receipt, with the VAT), графа 3 paid in the month (Порядок № 4 розд. II п. 4 пп. 2:
///   «відображення у графі 3а є обов'язковим незалежно від того, виплачені такі доходи чи ні», the
///   norm settles it), графи 4а, 4, 5а, 5 are the ПДФО and the military levy withheld from the ФОП,
///   0 if the ФОП gave a copy of the state registration document (п. 177.8 ПКУ; without it, a
///   warning: the tax agent withholds the taxes);
/// * **ознака 109**: the dividends of the participants who are individuals, from the port «Доходи
///   фізичних осіб» (`module_sdk_ledger::ports::PersonIncome`, the finance module): графи 3а, 4а,
///   5а in the month of the decision, графа 3 in the month of the payment (ПКУ пп. 170.5.4);
/// * the interest of the lenders who are individuals, from the same port (ПКУ пп. 170.4.1, 170.4.3),
///   with the ознака of the accounting policy.
///
/// Графи 4 and 5 of every row are the actual transfer to the budget (Порядок № 4, розд. II,
/// підрозд. 2, п. 4), as for the payroll.
///
/// A row needs the individual's РНОКПП (графа 2). Without it the row is left out and the form gets
/// an error (the calculation is not filed with an invented code).
pub fn other_income_rows(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<OtherIncome> {
    let mut out = OtherIncome::default();
    for flow in self_employed_flows(ctx, org, p.first_day(), p.last_day())? {
        out.add_self_employed(ctx, p, &flow)?;
    }
    // Asks every module that pays income to natural persons (`Many`; if there are none, there are
    // no rows).
    for module in ctx.contributions::<dyn module_sdk_ledger::ports::PersonIncome>() {
        for income in module.item().rows(ctx, org, p)? {
            out.add_income(ctx, income)?;
        }
    }
    Ok(out)
}

/// What the row of a ФОП does not say by itself. The reduction of the income above the accrued of
/// the month ([`SelfEmployedFlow::shown`]) is in no row, so the accountant confirms it with its
/// documents before the export; a return above the payments gives графа 3 a minus.
fn minus_notices(
    ctx: &ReadCtx<'_>,
    name: &str,
    p: Period,
    flow: &SelfEmployedFlow,
) -> Result<Vec<Notice>> {
    let amount = module_sdk_ledger::kernel::format_amount_ua;
    let mut out = Vec::new();
    if flow.accrued.is_negative() {
        let mut documents = Vec::new();
        for id in &flow.reduced_by {
            documents.extend(ctx.document_title(id)?);
        }

        out.push(Notice::new(
            PayrollFormNotice::DfFopReductionNotShown,
            format!(
                "4ДФ, ознака доходу 157: ФОП «{name}» за {} — зменшення нарахованого доходу {} грн не показано: повернення й коригування покупки більші за нараховане йому в цьому місяці, а графа 3а від'ємною не буває. Дохід зменшили: {}. Перевірте дату й кореспонденцію цих документів",
                p.label_ua(),
                amount(-flow.accrued),
                documents.join("; ")
            ),
        ));
    }
    if flow.paid.is_negative() {
        out.push(Notice::new(
            PayrollFormNotice::DfFopPaymentReturned,
            format!(
                "4ДФ, ознака доходу 157: ФОП «{name}» за {} повернув на {} грн більше, ніж йому виплачено. Графа 3 його рядка матиме знак «–»: звірте повернення з банківською випискою",
                p.label_ua(),
                amount(-flow.paid)
            ),
        ));
    }
    Ok(out)
}

impl OtherIncome {
    /// Adds the income of a ФОП supplier (ознака 157).
    fn add_self_employed(
        &mut self,
        ctx: &ReadCtx<'_>,
        p: Period,
        flow: &SelfEmployedFlow,
    ) -> Result<()> {
        let supplier = ctx.catalog_item(&flow.counterparty)?;
        let rnokpp = supplier.data.text_at(CounterpartyData::F.edrpou)?;
        if requisites::check_rnokpp(&rnokpp).is_err() {
            self.notices.push(Notice::new(
                PayrollFormNotice::DfRnokppMissing,
                format!(
                    "4ДФ, ознака доходу 157: у картці контрагента-ФОП «{}» не вказано правильний РНОКПП (поле «ЄДРПОУ / РНОКПП»), а за {} йому нараховано {} грн і виплачено {} грн. Заповніть РНОКПП і сформуйте розрахунок знову",
                    supplier.name,
                    p.label_ua(),
                    module_sdk_ledger::kernel::format_amount_ua(flow.accrued),
                    module_sdk_ledger::kernel::format_amount_ua(flow.paid)
                ),
            ));
            return Ok(());
        }
        if !module_sdk_ledger::core_catalogs::fop_registration_confirmed(
            &supplier.data,
            p.last_day(),
        )? && flow.pdfo.is_zero()
        {
            self.notices.push(Notice::new(
                PayrollFormNotice::DfFopRegistrationUnconfirmed,
                format!(
                    "4ДФ, ознака доходу 157: у картці ФОП «{}» не зазначено підтвердження державної реєстрації (витяг з ЄДР). Податки не утримуються лише тоді, коли ФОП надав копію документа про державну реєстрацію (п. 177.8 ПКУ); без неї податковий агент утримує з доходу ПДФО і військовий збір. Внесіть номер і дату витягу в картку контрагента або утримайте податки",
                    supplier.name
                ),
            ));
        }

        self.notices
            .extend(minus_notices(ctx, &supplier.name, p, flow)?);
        let accrued = flow.shown();
        if (accrued, flow.paid) == (Amount::ZERO, Amount::ZERO)
            && (flow.pdfo, flow.military_levy) == (Amount::ZERO, Amount::ZERO)
        {
            return Ok(());
        }

        self.rows.push(DfRow {
            accrued,
            paid: flow.paid,
            pdfo_accrued: flow.pdfo,
            pdfo_paid: flow.pdfo,
            ml_accrued: flow.military_levy,
            ml_paid: flow.military_levy,
            ..DfRow::new(flow.counterparty, &rnokpp, SELF_EMPLOYED_CODE)
        });
        Ok(())
    }

    /// Adds the income that another module paid to an individual.
    fn add_income(
        &mut self,
        ctx: &ReadCtx<'_>,
        income: module_sdk_ledger::ports::PersonIncomeRow,
    ) -> Result<()> {
        if requisites::check_rnokpp(&income.rnokpp).is_err() {
            let name = ctx.catalog_item(&income.counterparty)?.name;
            self.notices.push(Notice::new(
                PayrollFormNotice::DfRnokppMissing,
                format!(
                    "4ДФ, ознака доходу {}: у картці контрагента «{name}» не вказано правильний РНОКПП. Заповніть його і сформуйте розрахунок знову",
                    income.income_code
                ),
            ));
            return Ok(());
        }
        // Every port provider takes its code from a constant of the directory (109 for dividends,
        // the `INCOME_CODE` of the sale of movable property), so a code outside it is a defect of
        // the provider, not of the accountant's data.
        let Some(code) = IncomeFeature::parse(&income.income_code) else {
            return Err(Error::internal(format!(
                "4ДФ: «{}» — не ознака доходу з довідника (три цифри)",
                income.income_code
            )));
        };

        self.rows.push(DfRow {
            accrued: income.accrued,
            paid: income.paid,
            pdfo_accrued: income.pdfo_accrued,
            pdfo_paid: income.pdfo_paid,
            ml_accrued: income.ml_accrued,
            ml_paid: income.ml_paid,
            ..DfRow::new(income.counterparty, &income.rnokpp, code)
        });
        Ok(())
    }
}
