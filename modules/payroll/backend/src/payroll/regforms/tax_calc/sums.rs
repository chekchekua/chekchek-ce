//! The first step of [`TaxCalc::build`](super::TaxCalc::build): what the month's accrual documents
//! give the annexes ([`MonthSums`]). The accrual rows give the income of 4ДФ and the accruals of Д1,
//! the rows of the taxes give графи 4а, 5а of 4ДФ, the rows of the ESV give the base and the
//! contribution of Д1.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use super::staff::{ReportMonth, Staff, StaffRecord};
use super::{Cause, DfRow, amount_of, d1_row_group, df_accrued, df_parts};
use crate::hr::Employee;
use crate::payroll::calc::taxes::PartRates;
use crate::payroll::calc::vacation_storno::is_storno;
use crate::payroll::calc::{AccrualRow, T_ESV, T_TAXES, accrual_rows, doc_period};
use crate::payroll::documents::payroll_accrual::model::{EsvLine, TaxLine};
use crate::payroll::domain::rules;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, Method, Receipt};
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::model::rates::Rates;
use crate::payroll::queries::diia;
use crate::payroll::registers::payroll_accruals::history_bound;
use crate::payroll::registers::payroll_taxes::{posted_parts, tax, tax_facts};

/// An employee and the month of action of the ESV accruals: the key of a group of Д1 rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct RecordMonth {
    pub employee: Id,
    pub action: Period,
}

/// What makes a separate Д1 row of an employee in a month of action.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::payroll::regforms) struct D1Key {
    /// Графа 08, the code of the category of the insured person.
    pub category: String,
    /// Графа 09, the accrual type (КТН).
    pub ktn: String,
    /// Row of section I.
    pub esv_row: String,
    pub cause: Cause,
}

/// ESV of a record and a month of action summed over the documents of the month.
#[derive(Debug, Clone, Copy)]
pub(super) struct EsvAcc {
    pub delta: Amount,
    pub min_add: Amount,
    /// How much the report's documents change the month's addition up to the minimum wage (Д1 графа
    /// 18 of a past month holds the change, not the new addition).
    pub min_change: Amount,
    pub esv: Amount,
    pub rate: Percent,
    /// A document charged the Дія Сіті minimum contribution (the note of its ESV line).
    pub diia: bool,
}

impl EsvAcc {
    fn zero(rate: Percent) -> Self {
        EsvAcc {
            delta: Amount::ZERO,
            min_add: Amount::ZERO,
            min_change: Amount::ZERO,
            esv: Amount::ZERO,
            rate,
            diia: false,
        }
    }
}

/// The month's accrual documents summed for the annexes.
#[derive(Default)]
pub(super) struct MonthSums {
    /// 4ДФ: accrued income and taxes by employee and income code.
    pub df: BTreeMap<(Id, IncomeFeature), DfRow>,
    /// The Дія Сіті preferential part of the 4ДФ income.
    pub df_pref: BTreeMap<(Id, IncomeFeature), Amount>,
    /// The ESV-able accruals of Д1.
    pub d1: BTreeMap<RecordMonth, BTreeMap<D1Key, Amount>>,
    /// The Дія Сіті preferential part of them.
    pub d1_pref: BTreeMap<RecordMonth, BTreeMap<D1Key, Amount>>,
    /// Past months with a difference for lower-paid work: their rows carry no days in labour
    /// relations, because the report of that month stated them.
    pub no_days_months: BTreeSet<RecordMonth>,
    pub esv: BTreeMap<RecordMonth, EsvAcc>,
    /// The kind of the social tax benefit applied to the employee.
    pub psp_kind: BTreeMap<Id, String>,
    /// Section I of the return ([`super::TaxCalc::section1`]).
    pub section1: BTreeMap<String, Amount>,
}

impl MonthSums {
    /// Sums the documents `docs` of the month; the employees of their rows are read into `staff`.
    pub fn read(
        month: ReportMonth<'_, '_>,
        docs: &[Document],
        staff: &mut Staff<'_, '_>,
    ) -> Result<Self> {
        let sources = docs
            .iter()
            .map(|doc| AccrualSource::read(doc, month.p))
            .collect::<Result<Vec<_>>>()?;

        let mut reader = SumsReader {
            month,
            causes: RecalcCauses::of(month, &sources)?,
            rates: None,
            sums: MonthSums::default(),
        };
        for source in &sources {
            for row in &source.rows {
                reader.add_accrual(row, staff)?;
            }
            reader.add_withheld_taxes(source.doc)?;
            reader.add_charged_esv(source.doc, staff)?;
        }
        reader.storno_to_zero(&sources);
        Ok(reader.sums)
    }
}

/// An accrual document of the month with its rows.
struct AccrualSource<'d> {
    doc: &'d Document,
    rows: Vec<AccrualRow>,
}

impl<'d> AccrualSource<'d> {
    fn read(doc: &'d Document, p: Period) -> Result<Self> {
        // saturate: the action period of a document that names none is the month of the form or of
        // the document (the register's rule)
        let month = doc_period(doc)?.unwrap_or(p);
        Ok(AccrualSource {
            doc,
            rows: accrual_rows(doc, month)?,
        })
    }
}

/// Why the salary of earlier months is recalculated in the month of the report.
struct RecalcCauses(BTreeMap<RecordMonth, BTreeSet<Cause>>);

impl RecalcCauses {
    fn of(month: ReportMonth<'_, '_>, sources: &[AccrualSource<'_>]) -> Result<Self> {
        let mut causes: BTreeMap<RecordMonth, BTreeSet<Cause>> = BTreeMap::new();
        for row in sources.iter().flat_map(|s| &s.rows) {
            let method = month.kinds.require(&row.kind)?.method;
            if method == Method::Retro && row.esv_period() < month.p {
                causes
                    .entry(RecordMonth {
                        employee: row.employee,
                        action: row.esv_period(),
                    })
                    .or_default()
                    .insert(Cause::of(method, row.source, month.absences, false));
            }
        }
        Ok(RecalcCauses(causes))
    }

    /// Whether the month's salary is recalculated only by the time of a vacation, sickness or
    /// maternity leave (and so is its indexation).
    fn by_time(&self, key: RecordMonth) -> bool {
        self.0
            .get(&key)
            .is_some_and(|causes| causes.iter().all(|c| *c == Cause::Time))
    }
}

struct SumsReader<'a, 'r> {
    month: ReportMonth<'a, 'r>,
    causes: RecalcCauses,
    /// The rates of the month, read for the first taxable income.
    rates: Option<Rates>,
    sums: MonthSums,
}

impl SumsReader<'_, '_> {
    /// Adds an accrual row to the income of 4ДФ and to the accruals of Д1.
    fn add_accrual(&mut self, row: &AccrualRow, staff: &mut Staff<'_, '_>) -> Result<()> {
        // Without its kind the income would be missing from the report, so an unknown kind is an
        // error.
        let kind = self.month.kinds.require(&row.kind)?;
        let record = staff.load(&row.employee)?;
        let preferential = kind.diia_preferential && diia::is_specialist(&record.emp);

        self.add_income(kind, row, (&record.emp, &record.info.rnokpp))?;
        if preferential && (kind.pdfo || kind.military_levy) {
            add(
                &mut self.sums.df_pref,
                (row.employee, kind.income_feature),
                row.amount,
            );
        }
        if kind.esv {
            self.add_esv_accrual(kind, row, record, preferential);
        }
        Ok(())
    }

    /// Adds the row to графа 3а of 4ДФ. Income the employee already has (per diem above the norm,
    /// income in kind) is paid when accrued: графа 3 = графа 3а.
    fn add_income(
        &mut self,
        kind: &AccrualKind,
        row: &AccrualRow,
        (emp, rnokpp): (&Employee, &str),
    ) -> Result<()> {
        if df_parts(kind, row).is_empty() {
            return Ok(());
        }

        let received = kind.receipt() != Receipt::Payroll;
        let (ctx, p) = (self.month.ctx, self.month.p);
        let parts = {
            let rates = self.month_rates()?.of_person(ctx, emp, p)?;
            df_accrued(kind, row, &PartRates::general(&rates))
        };
        for (code, accrued) in parts {
            let df = self.df_row(row.employee, rnokpp, code);
            df.accrued += accrued;
            if received {
                df.paid += accrued;
            }
        }
        Ok(())
    }

    fn month_rates(&mut self) -> Result<&Rates> {
        if self.rates.is_none() {
            self.rates = Some(Rates::on(self.month.ctx, self.month.p.first_day())?);
        }
        self.rates
            .as_ref()
            .ok_or_else(|| Error::internal("ставки місяця розрахунку не прочитано"))
    }

    fn df_row(&mut self, employee: Id, rnokpp: &str, code: IncomeFeature) -> &mut DfRow {
        self.sums
            .df
            .entry((employee, code))
            .or_insert_with(|| DfRow::new(employee, rnokpp, code))
    }

    /// Adds the row to section I and to the accruals of its Д1 row.
    fn add_esv_accrual(
        &mut self,
        kind: &AccrualKind,
        row: &AccrualRow,
        record: &StaffRecord,
        preferential: bool,
    ) {
        let action = row.esv_period();
        let at = RecordMonth {
            employee: row.employee,
            action,
        };
        let past = action < self.month.p;
        if past && kind.method == Method::LowerPaidDifference {
            self.sums.no_days_months.insert(at);
        }
        add(&mut self.sums.section1, kind.esv_row.clone(), row.amount);

        // A recalculation of an earlier month's time by a vacation, sickness or maternity leave is
        // a row of its own.
        let cause = if past {
            let by_time = self.causes.by_time(at);
            Cause::of(kind.method, row.source, self.month.absences, by_time)
        } else {
            Cause::Other
        };
        let key = D1Key {
            category: kind.zo_category_for(record.disabled_in(action)),
            ktn: accrual_type(kind.method, past).to_string(),
            esv_row: d1_row_group(&kind.esv_row),
            cause,
        };
        if preferential {
            add(
                self.sums.d1_pref.entry(at).or_default(),
                key.clone(),
                row.amount,
            );
        }
        add(self.sums.d1.entry(at).or_default(), key, row.amount);
    }

    /// Adds the document's withholdings to графи 4а, 5а of 4ДФ, by employee and by the income
    /// features it posted.
    fn add_withheld_taxes(&mut self, doc: &Document) -> Result<()> {
        let posted = posted_parts(self.month.ctx, self.month.org, AnyDocRef(doc.id))?;
        let f = TaxLine::F;
        for row in doc.rows(T_TAXES) {
            let Some(employee) = row.read(f.employee)?.map(|e| e.id()) else {
                continue;
            };
            let pdfo = amount_of(row, f.pdfo)?;
            let military_levy = amount_of(row, f.military_levy)?;
            let psp_kind = row.read_or_default(f.psp_kind)?;
            if !psp_kind.is_empty() && amount_of(row, f.psp)?.is_positive() {
                self.sums.psp_kind.insert(employee, psp_kind);
            }

            // The parts of the employee's taxes by income feature that the document posted (what
            // was withheld, not a recalculation from today's cards and norms). If nothing was
            // posted for the employee, the taxes count as taxes on the wages.
            let parts = match posted.get(&employee) {
                Some(parts) => parts.clone(),
                None => rules::pdfo_by_code(&[], pdfo, military_levy),
            };
            for (code, part) in parts.iter() {
                let df = self.df_row(employee, "", code);
                df.pdfo_accrued += part.pdfo;
                df.ml_accrued += part.military_levy;
            }
        }
        Ok(())
    }

    /// The storno of the vacation pay granted in advance decreases графа 3а of the month of the
    /// dismissal to zero at most, like the taxes of the payroll
    /// ([`crate::payroll::calc::vacation_storno`]). A payroll that withheld the taxes with a minus
    /// (an earlier version of the program) keeps its row: its return is filed.
    fn storno_to_zero(&mut self, sources: &[AccrualSource<'_>]) {
        for storno in sources
            .iter()
            .flat_map(|s| &s.rows)
            .filter(|r| is_storno(r))
        {
            let key = (storno.employee, IncomeFeature::WAGES);
            let Some(row) = self.sums.df.get_mut(&key) else {
                continue;
            };
            let as_filed = row.pdfo_accrued.is_negative() || row.ml_accrued.is_negative();
            if row.accrued.is_negative() && !as_filed {
                row.accrued = Amount::ZERO;
                if let Some(preferential) = self.sums.df_pref.get_mut(&key) {
                    *preferential = Amount::ZERO;
                }
            }
        }
    }

    /// Adds the document's ESV lines to the base and the contribution of their month of action.
    fn add_charged_esv(&mut self, doc: &Document, staff: &mut Staff<'_, '_>) -> Result<()> {
        let f = EsvLine::F;
        for row in doc.rows(T_ESV) {
            let (Some(employee), Some(action)) = (
                row.read(f.employee)?.map(|e| e.id()),
                row.read(f.action_period)?,
            ) else {
                continue;
            };
            // The rate the calculation wrote. A line without one takes the employee's rate from the
            // norm of the month of action (ч. 5, 13, 14 ст. 8 Закону № 2464-VI).
            let rate = match row.read(f.rate_percent)? {
                Some(rate) => rate,
                None => {
                    let rates = Rates::of_month(self.month.ctx, self.month.org, action)?;
                    let record = staff.load(&employee)?;
                    rates.esv_percent_for(&record.emp, record.disabled_in(action))
                }
            };
            let total_base = amount_of(row, f.total_base)?;
            let delta = if row.contains_key(f.base_delta.name()) {
                amount_of(row, f.base_delta)?
            } else {
                total_base - self.charged_before(employee, action, doc)?
            };

            // The addition before this document: the effective base before it minus the month's
            // accruals before it (`accrued` counts all documents, `base` this one).
            let accrued_before =
                (amount_of(row, f.accrued)? - amount_of(row, f.base)?).max_of(Amount::ZERO);
            let min_before = ((total_base - delta) - accrued_before).max_of(Amount::ZERO);
            let min_add = amount_of(row, f.min_add)?;

            let acc = self
                .sums
                .esv
                .entry(RecordMonth { employee, action })
                .or_insert(EsvAcc::zero(rate));
            acc.delta += delta;
            acc.min_add += min_add;
            acc.min_change += min_add - min_before;
            acc.esv += amount_of(row, f.esv)?;
            acc.rate = rate;
            acc.diia |= row.read(f.note)?.as_deref() == Some(diia::ESV_NOTE);
        }
        Ok(())
    }

    /// Effective ESV base of a month of action charged before a document (for documents written
    /// before the `baseDelta` column existed).
    fn charged_before(&self, employee: Id, action: Period, doc: &Document) -> Result<Amount> {
        Ok(tax_facts(
            self.month.ctx,
            self.month.org,
            Some(&Ref::new(employee)),
            history_bound(doc),
            Some(AnyDocRef(doc.id)),
        )?
        .iter()
        .filter(|t| t.tax == tax::ESV && t.action == action)
        .map(|t| t.base)
        .sum())
    }
}

/// Д1 графа 09, the accrual type (КТН) of an accrual; `past`: its month of action is before the
/// month of the report.
///
/// Порядок № 4 (ред. № 243), Д1 графа 09: «Суми, нараховані за дні щорічних та додаткових
/// відпусток, вносяться до графи 16 … із зазначенням відповідного місяця лише в сумі, що припадає
/// на дні відпустки у цьому місяці, з кодом типу нарахувань 10». So every vacation pay, the days of
/// the accrual month included, has a КТН 10 row of its own (the criterion is the kind of payment,
/// not the month it belongs to), and the parts for the next months are rows of those months. КТН 1
/// is винагорода за роботу, строк виконання якої перевищує календарний місяць (ч. 2 ст. 7 Закону
/// № 2464-VI), and a wage accrued after a dismissal (set later, on the finished row). Another
/// back-dated wage is in the row of the accrual month (`esv_period`, no КТН). Sick pay of earlier
/// months makes rows of those months with КЗО 29 / 36 and no КТН. The change of the difference up to
/// the minimum wage of such a month gets its own row with КТН 13 ([`super::super::ktn13`]).
///
/// КТН 1 also covers the pay «після звільнення … згідно з рішенням суду — середню заробітну плату
/// за вимушений прогул» (Порядок № 4, перелік КТН, код 1) and, by the same «зазначений порядок» of
/// абз. 2 ч. 2 ст. 7 Закону № 2464-VI, the difference for lower-paid work (the accepted method,
/// unverified).
fn accrual_type(method: Method, past: bool) -> &'static str {
    if method == Method::Vacation {
        "10"
    } else if past && method.esv_by_months() {
        "1"
    } else {
        ""
    }
}

/// Adds `amount` to the sum of `key`.
fn add<K: Ord>(sums: &mut BTreeMap<K, Amount>, key: K, amount: Amount) {
    *sums.entry(key).or_insert(Amount::ZERO) += amount;
}
