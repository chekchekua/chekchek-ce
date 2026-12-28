//! A payer's tax calendar: the obligations of a year with their deadlines and payments
//! (`fop.tax_calendar`, RPC `fop.calendar.get`).
//!
//! The same functions as the closing steps compute the amounts from the data, so the calendar is
//! right before the months are closed. Payments are the debit turnovers of the tax accounts by the
//! subconto `tax` (payment: Дт 641/642/651 Кт 311), allocated to the obligations of the tax in the
//! order of their deadlines.

use module_sdk_ledger::acc;
use module_sdk_ledger::xml::ReportPeriod;
use module_sdk_ledger::xml::filing;
use std::collections::BTreeMap;

use chrono::Datelike;
use module_sdk_ledger::calendar::{NormCalendar, PaymentCount};
use module_sdk_ledger::closing::{accounting_start, recorded_closed_months};
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::{Year, dates};
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::Serialize;

use crate::documents::fop_declaration::DeclForm;
use crate::domain::calendar;
use crate::domain::decl_period::DeclPeriod;
use crate::model::policy::{EsvSchedule, FopPolicy, payment_count};
use crate::model::rates::{FOP_GENERAL_ADVANCE_DAY, YearRates};
use crate::model::status::{Group, Timeline, org_kind};
use crate::model::taxes::FopTax;
use crate::queries::council_rate::EarlierRate;
use crate::queries::declaration::declaration_owed;
use crate::queries::{esv, esv_debt, fixed_month, general, minimum_tax, opening, payments};

/// One line of the calendar.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "FopObligation")]
pub struct Obligation {
    pub due: Date,
    /// `single_tax`, `military_levy`, `esv`, `pdfo`, `declaration`.
    #[schemars(with = "String")]
    pub kind: ObligationKind,
    pub label: String,
    pub period: String,
    /// [`Obligation::period`] as a reporting period, for the reporting calendar.
    #[serde(skip)]
    #[schemars(skip)]
    pub owed_for: ReportPeriod,
    /// Code of the tax (catalog `tax`); empty for a declaration.
    #[serde(serialize_with = "tax_code")]
    #[schemars(with = "String")]
    pub tax: Option<FopTax>,
    /// The item of the catalog `tax` for a new payment; none for a declaration.
    pub tax_item: Option<Id>,
    pub accrued: Amount,
    pub paid: Amount,
    pub balance: Amount,
    /// The amount may still change: it follows from the income of the period, some month of which is
    /// not closed yet.
    pub estimated: bool,
    /// `PAID`, `OVERDUE` or `DUE`; with nothing accrued and nothing paid, `PENDING` before the
    /// deadline and `NONE` after it; for a declaration, `FILED` (its filing is in the journal of
    /// submissions), otherwise `DUE` or `PAST`.
    pub status: ObligationStatus,
    /// For a declaration, the report whose filing in the journal of submissions decides `FILED`.
    #[serde(skip)]
    #[schemars(skip)]
    pub report: Option<(&'static str, module_sdk_ledger::xml::ReportPeriod)>,
}

impl Obligation {
    /// The state in words; the amount of a tax that may still change is named preliminary.
    pub fn state_label(&self) -> String {
        let label = self.status.label();
        let to_pay = matches!(
            self.status,
            ObligationStatus::Due | ObligationStatus::Overdue
        );
        if self.estimated && to_pay {
            format!("{label}, попередньо")
        } else {
            label.to_string()
        }
    }
}

/// The period an obligation is owed for: its words in the calendar and the reporting period.
struct Owed {
    label: String,
    period: ReportPeriod,
}

impl Owed {
    fn month(month: Period) -> Self {
        Owed {
            label: month.label_ua(),
            period: ReportPeriod::month(month),
        }
    }

    fn quarter(month: Period) -> Self {
        Owed {
            label: quarter_label(month),
            period: ReportPeriod::quarter_of(month),
        }
    }

    fn year(year: Year) -> Self {
        Owed {
            label: format!("{year} рік"),
            period: ReportPeriod::year(year),
        }
    }

    /// The cumulative period of a declaration.
    fn declared(dp: DeclPeriod, year: Year) -> Self {
        Owed {
            label: dp.label_of(year),
            period: dp.report_period(year),
        }
    }
}

/// What an obligation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObligationKind {
    SingleTax,
    MilitaryLevy,
    Esv,
    Pdfo,
    Declaration,
}

impl ObligationKind {
    /// The order of the obligations due on one day: the tax first (the largest payment), then the
    /// levy, ЄСВ, ПДФО and the declaration (the panel shows the first few).
    fn rank(self) -> u8 {
        match self {
            ObligationKind::SingleTax => 0,
            ObligationKind::MilitaryLevy => 1,
            ObligationKind::Esv => 2,
            ObligationKind::Pdfo => 3,
            ObligationKind::Declaration => 4,
        }
    }
}

/// The state of an obligation today; the label is what the column «Стан» of the report shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, module_sdk_ledger::CodeEnum)]
pub enum ObligationStatus {
    #[value(code = "PAID", label = "сплачено")]
    Paid,
    #[value(code = "OVERDUE", label = "прострочено")]
    Overdue,
    #[value(code = "DUE", label = "очікується")]
    Due,
    /// Nothing accrued and nothing paid before the deadline.
    #[value(code = "PENDING", label = "очікується")]
    Pending,
    /// Nothing accrued and nothing paid after the deadline.
    #[value(code = "NONE", label = "не нараховано")]
    None,
    /// A declaration after its deadline.
    #[value(code = "PAST", label = "строк минув")]
    Past,
    /// A filed declaration, as shown by the receipt, the marker of the document or of the report,
    /// or the opening data (`module_sdk_ledger::xml::filing`).
    #[value(code = "FILED", label = "подано")]
    Filed,
}

module_sdk_ledger::labelled_codes!(ObligationStatus, "FopObligationStatus");

/// The tax code of an obligation as the JSON carries it (empty for a declaration).
fn tax_code<S: serde::Serializer>(
    tax: &Option<FopTax>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    // saturate: a blank tax serializes blank
    s.serialize_str(tax.map_or("", FopTax::code))
}

/// An obligation before the payments are allocated ([`calendar`] sets the status).
fn ob(
    due: Date,
    kind: ObligationKind,
    label: String,
    owed: Owed,
    tax: Option<FopTax>,
    accrued: Amount,
) -> Obligation {
    Obligation {
        due,
        kind,
        label,
        period: owed.label,
        owed_for: owed.period,
        tax,
        tax_item: None,
        accrued,
        paid: Amount::ZERO,
        balance: accrued,
        estimated: false,
        status: ObligationStatus::Pending,
        report: None,
    }
}

/// The report under which the declaration of `dp` of `year` is in the journal of submissions: the
/// form that the declaration document names (`DeclForm`).
fn declaration_report(
    form: DeclForm,
    dp: DeclPeriod,
    year: Year,
) -> Option<(&'static str, module_sdk_ledger::xml::ReportPeriod)> {
    dp.tax_period(year)
        .map(|p| (form.code(), ReportPeriod::from(p)))
}

/// The day by which an advance of groups 1–2 that falls due on a day off is paid: the term is not
/// moved forward (ЗІР 126.05 № 43309), so it is the last working day before it, which the ДПС tax
/// calendar shows. `None` on a working day.
fn paid_before_day_off(cal: &NormCalendar, due: Date) -> Option<String> {
    (!cal.is_working_day(due)).then(|| {
        format!(
            "сплатити до {}, {} — вихідний",
            cal.previous_working_day(due).format("%d.%m"),
            due.format("%d.%m")
        )
    })
}

/// The hints of a row of the calendar in brackets after its name.
fn in_brackets(hints: impl IntoIterator<Item = String>) -> String {
    let hints: Vec<String> = hints.into_iter().collect();
    if hints.is_empty() {
        String::new()
    } else {
        format!(" ({})", hints.join("; "))
    }
}

/// Whether the declaration of `year` is already filed by F0103309, the form of the quarterly term:
/// it is the declaration of the year whatever form the year has by its statuses.
pub(crate) fn filed_by_quarterly_form(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    year: Year,
) -> Result<bool> {
    let report = declaration_report(DeclForm::F0103309, DeclPeriod::Year, year);
    let book = filing::book(ctx, org)?;
    Ok(report.is_some_and(|(form, period)| book.state(form, &period, None).is_filed()))
}

/// Obligations of a year (before payments).
fn raw(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Vec<Obligation>> {
    let timeline = Timeline::load(ctx, org)?;
    if timeline
        .periods(year.first_day(), year.last_day())
        .is_empty()
    {
        return Ok(Vec::new());
    }

    let payer = Payer::load(ctx, org, timeline, year)?;
    let rates = YearRates::load(ctx, year)?;
    let schedule = FopPolicy::of(ctx, org, year.last_day())?.esv_schedule;
    let mut out = Vec::new();
    for month in year.first_period().through(year.last_period()) {
        payer.fixed_month(month, &mut out)?;
        if let Some(dp) = DeclPeriod::of_month(month.month()) {
            payer.group_3_quarter(month, dp, &rates, &mut out)?;
            payer.general_quarter(month, &mut out)?;
        }
        payer.own_esv(month, schedule, &mut out)?;
    }
    payer.minimum_tax(&mut out)?;
    payer.opening_debts(&mut out)?;
    merge_same(&mut out);
    payer.annual_declaration(&mut out)?;
    payer.general_declaration(&mut out)?;
    Ok(out)
}

/// The filed declarations of the quarters of `year`, with the day of the latest filing, a clarifying
/// one included.
fn filed_quarters(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: Year,
    legal: bool,
) -> Result<Vec<(DeclPeriod, Date)>> {
    let form = if legal {
        DeclForm::J0103509
    } else {
        DeclForm::F0103309
    };
    let book = filing::book(ctx, org)?;
    let mut out = Vec::new();
    for dp in [
        DeclPeriod::Q1,
        DeclPeriod::H1,
        DeclPeriod::M9,
        DeclPeriod::Year,
    ] {
        let Some((form, period)) = declaration_report(form, dp, year) else {
            continue;
        };
        let state = book.state(form, &period, None);
        if state.is_filed() {
            // A filing without its day has nothing recorded after the period.
            let day = match state.filed_on() {
                Some(day) => day,
                None => dp.end(year),
            };
            out.push((dp, day));
        }
    }
    Ok(out)
}

/// The payer whose obligations of a year are listed.
struct Payer<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    year: Year,
    timeline: Timeline,
    /// A legal entity on the single tax.
    legal: bool,
    /// How the policy counts the days of a payment.
    count: PaymentCount,
    cal: NormCalendar,
    /// The first day of the books, if it is known.
    books_from: Option<Date>,
    /// The months closed in the program.
    closed: Vec<Period>,
    /// The filed declarations of the quarters of the year, with the day of the latest filing.
    filed: Vec<(DeclPeriod, Date)>,
}

impl<'a, 'c> Payer<'a, 'c> {
    fn load(ctx: &'a ReadCtx<'c>, org: &'a Id, timeline: Timeline, year: Year) -> Result<Self> {
        let legal = org_kind(ctx, org)? == OrgKind::Legal;
        Ok(Payer {
            ctx,
            org,
            year,
            timeline,
            legal,
            count: payment_count(ctx, org, year.last_day())?,
            cal: NormCalendar::load(ctx)?,
            books_from: accounting_start(ctx, org)?,
            closed: recorded_closed_months(ctx, org)?,
            filed: filed_quarters(ctx, org, year, legal)?,
        })
    }

    /// An obligation whose amount follows from the income of its period: it is an estimate until
    /// every month of the period in the books is closed. A month before the first tax status has no
    /// income of the entrepreneur, and nobody closes it.
    fn by_income(&self, o: Obligation) -> Obligation {
        let has_status = |m: Period| {
            let periods = self.timeline.periods(m.first_day(), m.last_day());
            !periods.is_empty()
        };
        let estimated = o
            .owed_for
            .start()
            .through(o.owed_for.end())
            .any(|m| !self.before_books(m) && has_status(m) && !self.closed.contains(&m));
        Obligation { estimated, ..o }
    }

    /// Whether the month was over before the books: its obligations are known only from the opening
    /// balances ([`Payer::opening_debts`]).
    fn before_books(&self, month: Period) -> bool {
        self.books_from
            .is_some_and(|start| month.last_day() < start)
    }

    /// The single tax and the military levy of groups 1–2 for a month.
    fn fixed_month(&self, month: Period, out: &mut Vec<Obligation>) -> Result<()> {
        if self.legal {
            return Ok(());
        }
        // A month before the start of the books: its obligations are the facts of the opening data.
        let accrued = fixed_month::fixed_month(self.ctx, self.org, &self.timeline, month)?
            .or_before_start(|_| None);
        let Some(accrued) = accrued else {
            return Ok(());
        };

        let due = calendar::monthly_advance(&self.cal, month)?;
        let day_off = paid_before_day_off(&self.cal, due);
        let tax_due = accrued.single_tax + accrued.excess_tax;
        if !tax_due.is_zero() {
            let rate = if accrued.single_tax.is_positive() {
                EarlierRate::of_month(self.ctx, self.org, &self.timeline, month)?
            } else {
                None
            };
            let hints = rate.map(|r| r.hint()).into_iter().chain(day_off.clone());
            let label = format!(
                "Єдиний податок групи {}{}",
                accrued.group,
                in_brackets(hints)
            );
            let tax = ob(
                due,
                ObligationKind::SingleTax,
                label,
                Owed::month(month),
                Some(FopTax::SingleTaxFop),
                tax_due,
            );
            out.push(if accrued.excess_tax.is_zero() {
                tax
            } else {
                self.by_income(tax)
            });
        }
        if !accrued.military_levy.is_zero() {
            out.push(ob(
                due,
                ObligationKind::MilitaryLevy,
                format!("Військовий збір ФОП{}", in_brackets(day_off)),
                Owed::month(month),
                Some(FopTax::MilitaryLevyFop),
                accrued.military_levy,
            ));
        }
        Ok(())
    }

    /// The single tax, the military levy and the declaration of group 3 for the quarter that ends
    /// with `month`.
    fn group_3_quarter(
        &self,
        month: Period,
        dp: DeclPeriod,
        rates: &YearRates,
        out: &mut Vec<Obligation>,
    ) -> Result<()> {
        let in_group_3 = self
            .timeline
            .periods(month.quarter_start().first_day(), month.last_day())
            .iter()
            .any(|(_, _, s)| s.group == Some(Group::G3));
        if !in_group_3 {
            return Ok(());
        }

        // The tax of the declarations (a later refund of an advance changes the period of the
        // receipt through a clarifying declaration, and so does a correction once it is filed).
        let year = self.year;
        let declared = |dp: DeclPeriod| {
            let filed = self.filed.iter().find(|(of, _)| *of == dp);
            declaration_owed(self.ctx, self.org, year, dp, filed.map(|(_, day)| *day))
        };
        let now = declared(dp)?;
        // Without a previous declaration nothing was declared before.
        let (tax_before, levy_before) = match dp.prev() {
            Some(prev) => {
                let prev = declared(prev)?;
                (prev.g3_tax(rates), prev.levy_accrued())
            }
            None => (Amount::ZERO, Amount::ZERO),
        };
        let deadline = calendar::quarterly(&self.cal, month.last_day(), self.count)?;
        let (tax, levy, levy_label, form) = if self.legal {
            (
                FopTax::SingleTaxLegal,
                FopTax::MilitaryLevyLegal,
                "Військовий збір юридичної особи групи 3",
                DeclForm::J0103509,
            )
        } else {
            (
                FopTax::SingleTaxFop,
                FopTax::MilitaryLevyFop,
                "Військовий збір ФОП групи 3",
                DeclForm::F0103309,
            )
        };
        // The tax of the quarter (row 14 = 12 − 13), not of the cumulative period.
        out.push(self.by_income(ob(
            deadline.pay,
            ObligationKind::SingleTax,
            "Єдиний податок групи 3".into(),
            Owed {
                label: dp.quarter_label(year),
                period: ReportPeriod::quarter_of(month),
            },
            Some(tax),
            now.g3_tax(rates) - tax_before,
        )));
        // The military levy of group 3, legal entities included; it is due 10 days after the
        // declaration deadline (пп. 1.11 п. 16¹ підрозд. 10 розд. XX ПКУ).
        out.push(self.by_income(ob(
            deadline.pay,
            ObligationKind::MilitaryLevy,
            levy_label.into(),
            Owed {
                label: dp.quarter_label(year),
                period: ReportPeriod::quarter_of(month),
            },
            Some(levy),
            now.levy_accrued() - levy_before,
        )));
        out.push(Obligation {
            report: declaration_report(form, dp, year),
            ..ob(
                deadline.submit,
                ObligationKind::Declaration,
                format!("Декларація платника ЄП за {}", dp.label_of(year)),
                Owed::declared(dp, year),
                None,
                Amount::ZERO,
            )
        });
        Ok(())
    }

    /// The ПДФО and the military levy of the general system for the quarter that ends with `month`:
    /// the advances, and for the 4th quarter the year.
    fn general_quarter(&self, month: Period, out: &mut Vec<Obligation>) -> Result<()> {
        let quarter = (month.quarter_start(), month);
        if self.legal || !general::taxed_in(self.ctx, self.org, &self.timeline, quarter)? {
            return Ok(());
        }

        let year = self.year;
        let now = general::general_tax(self.ctx, self.org, month.last_day())?;
        let (pdfo_before, levy_before) =
            general::given_before(self.ctx, self.org, &self.timeline, month)?;
        let year_end = month.month() == 12;
        let due = if year_end {
            Some(calendar::general_annual(&self.cal, year, self.count)?.pay)
        } else {
            // Before 01.01.2016 there was no quarterly advance from the income book (Закон
            // № 909-VIII), so the quarter has no advance (`GENERAL_ADVANCE_BEFORE_2016`).
            FOP_GENERAL_ADVANCE_DAY
                .on(self.ctx, month.next().first_day())?
                .map(|day| calendar::general_advance(&self.cal, day, month))
                .transpose()?
        };
        let Some(due) = due else {
            return Ok(());
        };
        let owed = || {
            if year_end {
                Owed::year(year)
            } else {
                Owed::quarter(month)
            }
        };
        out.push(self.by_income(ob(
            due,
            ObligationKind::Pdfo,
            "ПДФО ФОП (загальна система)".into(),
            owed(),
            Some(FopTax::PdfoFop),
            now.pdfo - pdfo_before,
        )));
        out.push(self.by_income(ob(
            due,
            ObligationKind::MilitaryLevy,
            "Військовий збір ФОП на загальній системі".into(),
            owed(),
            Some(FopTax::MilitaryLevyFopGeneral),
            now.military_levy - levy_before,
        )));
        Ok(())
    }

    /// ЄСВ за себе: of the quarter that ends with `month`, or of the month by the policy.
    fn own_esv(
        &self,
        month: Period,
        schedule: EsvSchedule,
        out: &mut Vec<Obligation>,
    ) -> Result<()> {
        if self.legal {
            return Ok(());
        }
        let monthly = schedule == EsvSchedule::Monthly;
        if !monthly && !month.is_quarter_end() {
            return Ok(());
        }

        let first = if monthly {
            month
        } else {
            month.quarter_start()
        };
        let mut esv = Amount::ZERO;
        for m in first.through(month).filter(|m| !self.before_books(*m)) {
            if let Some(e) = esv::esv_month(self.ctx, self.org, &self.timeline, m)? {
                esv += e.esv;
            }
        }
        if esv.is_zero() {
            return Ok(());
        }
        let (due, owed) = if monthly {
            // The monthly schedule of the policy: «до 20 числа» of the next month, the day of
            // ч. 8 ст. 9 Закону № 2464-VI (`calendar::esv_quarter`), i.e. not later than the 19th.
            (
                calendar::esv_due(&self.cal, month.next())?,
                Owed::month(month),
            )
        } else {
            (
                calendar::esv_quarter(&self.cal, month)?,
                Owed::quarter(month),
            )
        };
        let esv = ob(
            due,
            ObligationKind::Esv,
            "ЄСВ за себе".into(),
            owed,
            Some(FopTax::EsvSelf),
            esv,
        );
        // On the single tax the contribution is of the minimum, whatever the income is.
        let by_income = first
            .through(month)
            .any(|m| general::general_in(&self.timeline, m));
        out.push(if by_income { self.by_income(esv) } else { esv });
        Ok(())
    }

    /// The increase of the single tax of the year by the minimum tax liability of agricultural land
    /// (row 14.2 of the declaration of a ФОП, row 11 of that of a legal entity; п. 297-1.7 ПКУ).
    fn minimum_tax(&self, out: &mut Vec<Obligation>) -> Result<()> {
        let year = self.year;
        let increase = minimum_tax::increase(self.ctx, self.org, &self.timeline, year)?;
        let Some(increase) = increase.filter(|v| v.is_positive()) else {
            return Ok(());
        };
        let tax = if self.legal {
            FopTax::SingleTaxLegal
        } else {
            FopTax::SingleTaxFop
        };
        out.push(ob(
            minimum_tax::deadlines(self.ctx, self.org, &self.timeline, year)?.pay,
            ObligationKind::SingleTax,
            "Єдиний податок: різниця мінімального податкового зобов'язання".into(),
            Owed::year(year),
            Some(tax),
            increase,
        ));
        Ok(())
    }

    /// The annual declaration of property status and income of a ФОП who was on the general system in
    /// the year (п. 177.11, пп. 49.18.4 ПКУ). The program does not prepare the form, so no report
    /// tells that it is filed: the row is the deadline.
    fn general_declaration(&self, out: &mut Vec<Obligation>) -> Result<()> {
        let year = self.year;
        let months = (year.first_period(), year.last_period());
        if self.legal || !general::taxed_in(self.ctx, self.org, &self.timeline, months)? {
            return Ok(());
        }

        let deadline = calendar::general_annual(&self.cal, year, self.count)?;
        out.push(ob(
            deadline.submit,
            ObligationKind::Declaration,
            format!("Декларація про майновий стан і доходи за {year} рік"),
            Owed::year(year),
            None,
            Amount::ZERO,
        ));
        Ok(())
    }

    /// The declaration of a year of groups 1–2.
    fn annual_declaration(&self, out: &mut Vec<Obligation>) -> Result<()> {
        let year = self.year;
        let on_single_tax = || {
            self.timeline
                .periods(year.first_day(), year.last_day())
                .iter()
                .any(|(_, _, s)| s.is_single())
        };
        if self.legal || !on_single_tax() {
            return Ok(());
        }
        if self.timeline.quarterly_year(year) {
            return self.changed_year_declaration(out);
        }

        let form = if filed_by_quarterly_form(self.ctx, self.org, year)? {
            DeclForm::F0103309
        } else {
            DeclForm::F0103407
        };
        let deadline = calendar::annual(&self.cal, year, self.count)?;
        out.push(Obligation {
            report: declaration_report(form, DeclPeriod::Year, year),
            ..ob(
                deadline.submit,
                ObligationKind::Declaration,
                format!("Декларація платника ЄП за {year} рік ({})", form.code()),
                Owed::year(year),
                None,
                Amount::ZERO,
            )
        });
        Ok(())
    }

    /// The declaration of a year in which a payer of groups 1–2 went to group 2 or left the single
    /// tax: it is due in the quarterly term and replaces the annual one (пп. 296.5.1 ПКУ). It covers
    /// the year to the end of the last quarter on the single tax. A quarter in group 3 has its own
    /// row ([`Payer::group_3_quarter`]).
    fn changed_year_declaration(&self, out: &mut Vec<Obligation>) -> Result<()> {
        let year = self.year;
        let periods = self.timeline.periods(year.first_day(), year.last_day());
        let Some((_, to, last)) = periods.iter().rfind(|(_, _, s)| s.is_single()) else {
            return Ok(());
        };
        let end = Period::of(*to).quarter_end();
        let Some(dp) = DeclPeriod::of_month(end.month()) else {
            return Ok(());
        };
        if last.group == Some(Group::G3) {
            return Ok(());
        }

        let deadline = calendar::quarterly(&self.cal, end.last_day(), self.count)?;
        out.push(Obligation {
            report: declaration_report(DeclForm::F0103309, dp, year),
            ..ob(
                deadline.submit,
                ObligationKind::Declaration,
                format!("Декларація платника ЄП за {} (F0103309)", dp.label_of(year)),
                Owed::declared(dp, year),
                None,
                Amount::ZERO,
            )
        });
        Ok(())
    }

    /// The debts of the payer's taxes in the opening balances (Дт 00 Кт 641 / 642 / 651 by the
    /// subconto `tax`, document «Введення залишків»): obligations of the periods before the start
    /// of accounting that are still unpaid. They are due by the deadline of the last period that
    /// ended on or before the date of the balances: the declaration of the 3rd group (п. 295.3 ПКУ,
    /// пп. 1.11 п. 16¹ підрозд. 10 розд. XX ПКУ), or the quarter of ЄСВ за себе (ч. 8 ст. 9 Закону
    /// № 2464-VI); other taxes are due on the first day of accounting. A payment of the year covers
    /// them first, in the order of the deadlines, like any other obligation.
    fn opening_debts(&self, out: &mut Vec<Obligation>) -> Result<()> {
        for own in FopTax::ALL {
            // A tax not seeded or without an account has no balances.
            let Some(card) = own.find(self.ctx)? else {
                continue;
            };
            for (date, amount) in self.opening_credits(&card)? {
                if !amount.is_positive() {
                    continue;
                }
                let debt = OpeningDebt {
                    own,
                    name: &card.name,
                    date,
                    amount,
                };
                if own == FopTax::EsvSelf {
                    self.opening_esv(&debt, out)?;
                } else {
                    self.opening_tax(&debt, out)?;
                }
            }
        }
        Ok(())
    }

    /// The balances of the tax on the credit side of the opening balances, by date.
    fn opening_credits(&self, tax: &CatalogItem) -> Result<BTreeMap<Date, Amount>> {
        let account = module_sdk_ledger::core_catalogs::tax_account(tax)?;
        let id = tax.id.to_string();
        let mut by_date: BTreeMap<Date, Amount> = BTreeMap::new();
        for e in self.ctx.gl_entries(&EntryQuery {
            org: Some(*self.org),
            to: Some(self.year.last_day()),
            dr: Some(acc::OPENING_BALANCES.code().into()),
            cr: Some(account),
            ..Default::default()
        })? {
            if e.entry.cr_sub[0].as_deref() == Some(id.as_str()) {
                *by_date.entry(e.moment.date).or_default() += e.entry.amount;
            }
        }
        Ok(by_date)
    }

    /// The opening debt of ЄСВ за себе. The contributions for the months of the start quarter before
    /// the start (from the opening data) belong to that quarter and are due after it (ч. 8 ст. 9
    /// Закону № 2464-VI), so they are not an overdue debt of the quarter before. Only the rest of
    /// the balance belongs to the quarter before.
    fn opening_esv(&self, debt: &OpeningDebt<'_>, out: &mut Vec<Obligation>) -> Result<()> {
        let current = esv_debt::opening_of_quarter(self.ctx, self.org, &self.timeline, debt.date)?
            .min_of(debt.amount);
        if current.is_positive() {
            let quarter = Period::of(debt.date).quarter_start().next().next();
            let due = calendar::esv_quarter(&self.cal, quarter)?;
            // It goes by the year of its quarter, as the ЄСВ of the quarter does (`own_esv`),
            // whatever the year of the deadline: the calendar of the next year carries it.
            if quarter.year() == self.year.get() {
                out.push(ob(
                    due,
                    ObligationKind::Esv,
                    // The same row as the ЄСВ of the quarter (`own_esv`), so the quarter has one
                    // obligation (3 804,68 + 1 902,34 = 5 707,02).
                    "ЄСВ за себе".into(),
                    Owed::quarter(quarter),
                    Some(debt.own),
                    current,
                ));
            }
        }

        let rest = debt.amount - current;
        if !rest.is_positive() {
            return Ok(());
        }
        let quarter = debt.last_quarter();
        let due = calendar::esv_quarter(&self.cal, quarter)?;
        if self.year.contains(due) {
            out.push(ob(
                due,
                ObligationKind::Esv,
                debt.label(),
                Owed::quarter(quarter),
                Some(debt.own),
                rest,
            ));
        }
        Ok(())
    }

    /// The opening debt of another tax: of the last quarter of group 3 by its declaration, otherwise
    /// due on the first day of accounting.
    ///
    /// The tax of group 3 for the months of the start quarter before the start (from the opening
    /// data) belongs to that quarter (п. 294.1 ПКУ). The obligation of the quarter includes it, so
    /// only the rest of the balance is a debt of the quarter before.
    fn opening_tax(&self, debt: &OpeningDebt<'_>, out: &mut Vec<Obligation>) -> Result<()> {
        let start = dates::next_day(debt.date);
        let group_3 = self.legal
            || self
                .timeline
                .on(start)
                .map(OnDate::into_value)
                .is_some_and(|s| s.group == Some(Group::G3));
        let (kind, by_declaration) = match debt.own {
            FopTax::SingleTaxFop | FopTax::SingleTaxLegal => (ObligationKind::SingleTax, group_3),
            FopTax::MilitaryLevyFop | FopTax::MilitaryLevyLegal => {
                (ObligationKind::MilitaryLevy, group_3)
            }
            FopTax::MilitaryLevyFopGeneral => (ObligationKind::MilitaryLevy, false),
            FopTax::PdfoFop => (ObligationKind::Pdfo, false),
            FopTax::EsvSelf => (ObligationKind::Esv, false),
        };
        let amount = if by_declaration {
            debt.amount - self.tax_before_start(debt)?.min_of(debt.amount)
        } else {
            debt.amount
        };
        if !amount.is_positive() {
            return Ok(());
        }

        let (due, owed) = if by_declaration {
            let quarter = debt.last_quarter();
            let label = DeclPeriod::of_month(quarter.month())
                .map(|dp| dp.label_of(quarter.year_of()))
                .unwrap_or_else(|| quarter_label(quarter));
            (
                calendar::quarterly(&self.cal, quarter.last_day(), self.count)?.pay,
                Owed {
                    label,
                    period: ReportPeriod::quarter_of(quarter),
                },
            )
        } else {
            (
                start,
                Owed {
                    label: format!("до {}", module_sdk_ledger::kernel::format_date_ua(start)),
                    period: ReportPeriod::month(Period::of(debt.date)),
                },
            )
        };
        if self.year.contains(due) {
            out.push(ob(due, kind, debt.label(), owed, Some(debt.own), amount));
        }
        Ok(())
    }

    /// The part of the opening debt of group 3 accrued for the months of the start quarter before
    /// the start, by the opening data.
    fn tax_before_start(&self, debt: &OpeningDebt<'_>) -> Result<Amount> {
        let start = dates::next_day(debt.date);
        let Some(opening) = opening::of_year(self.ctx, self.org, Year::of(start))? else {
            return Ok(Amount::ZERO);
        };
        let quarter = Period::of(start).quarter_start().next().next();
        let (tax, levy) = opening.accrued_before_start(quarter);

        Ok(match debt.own {
            FopTax::SingleTaxFop | FopTax::SingleTaxLegal => tax,
            FopTax::MilitaryLevyFop | FopTax::MilitaryLevyLegal => levy,
            FopTax::MilitaryLevyFopGeneral | FopTax::PdfoFop | FopTax::EsvSelf => Amount::ZERO,
        })
    }
}

/// The debt of a tax on a date of the opening balances.
struct OpeningDebt<'a> {
    own: FopTax,
    name: &'a str,
    date: Date,
    amount: Amount,
}

impl OpeningDebt<'_> {
    /// The last month of the last quarter that ended on the date of the balances or before it.
    fn last_quarter(&self) -> Period {
        let month = Period::of(self.date);
        if month.is_quarter_end() && self.date == month.last_day() {
            month
        } else {
            month.quarter_start().prev()
        }
    }

    fn label(&self) -> String {
        format!("{} — борг на початок обліку", self.name)
    }
}

/// «2 квартал 2026».
fn quarter_label(month: Period) -> String {
    format!("{} квартал {}", month.quarter(), month.year())
}

/// One obligation per tax, period and deadline: the ЄСВ contributions for the months of the start
/// quarter before the start (the opening debt) are merged into the ЄСВ of the quarter.
fn merge_same(list: &mut Vec<Obligation>) {
    let mut out: Vec<Obligation> = Vec::with_capacity(list.len());
    for o in list.drain(..) {
        match out.iter_mut().find(|x| {
            x.kind == o.kind
                && x.tax == o.tax
                && x.due == o.due
                && x.period == o.period
                && x.label == o.label
        }) {
            Some(x) => {
                x.accrued += o.accrued;
                x.balance += o.balance;
            }
            None => out.push(o),
        }
    }
    *list = out;
}

/// The calendar of a year: the obligations of the year, those of the years before whose deadline is
/// in this one (ЄСВ of the 4th quarter in January, the tax and the declaration of the year in
/// spring), and every tax still unpaid after its deadline, whatever its year: a debt is in the
/// calendar until it is paid.
pub fn calendar(ctx: &ReadCtx<'_>, org: &Id, year: Year) -> Result<Vec<Obligation>> {
    // A year before the books was the business of the previous accounting: its debts are in the
    // opening balances, which are obligations of the first year.
    let start = first_year(ctx, org)?;
    let in_books = |year: &Year| start.is_some_and(|start| start <= *year);
    let mut years: Vec<Year> = std::iter::successors(year.prev(), |y| y.prev())
        .take_while(in_books)
        .collect();
    years.reverse();

    let mut list = Vec::new();
    for past in years {
        list.extend(in_order_of_payment(raw(ctx, org, past)?));
    }
    let own_from = list.len();
    list.extend(in_order_of_payment(raw(ctx, org, year)?));
    allocate(ctx, org, year, &mut list)?;

    let own = list.split_off(own_from);
    list.retain(|o| o.due.year() >= year.get() || o.status == ObligationStatus::Overdue);
    list.extend(own);
    list.sort_by(|a, b| a.due.cmp(&b.due).then(a.kind.rank().cmp(&b.kind.rank())));
    Ok(list)
}

/// The obligations of a year in the order in which payments cover them.
fn in_order_of_payment(mut list: Vec<Obligation>) -> Vec<Obligation> {
    list.sort_by(|a, b| a.due.cmp(&b.due).then(a.kind.rank().cmp(&b.kind.rank())));
    list
}

/// The first year with obligations: the year of the start of the books, or of the first status when
/// the organization names no start.
fn first_year(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Year>> {
    if let Some(start) = accounting_start(ctx, org)? {
        return Ok(Some(Year::of(start)));
    }
    let timeline = Timeline::load(ctx, org)?;
    Ok(timeline
        .records
        .iter()
        .map(|s| Year::of(s.valid_from))
        .min())
}

/// Allocates the payments of each tax to its obligations and sets the statuses. `list` holds the
/// obligations of the books through `year`, the oldest first: a payment covers the earliest debt of
/// its tax (п. 87.9 ПКУ; ЄСВ — ч. 6 ст. 25 Закону № 2464-VI), and what is over is paid ahead.
fn allocate(ctx: &ReadCtx<'_>, org: &Id, year: Year, list: &mut [Obligation]) -> Result<()> {
    let mut items: BTreeMap<FopTax, Id> = BTreeMap::new();
    let mut left: BTreeMap<FopTax, Amount> = BTreeMap::new();
    for tax in FopTax::ALL {
        // A tax not seeded has no payments to enter.
        if let Some(card) = tax.find(ctx)? {
            items.insert(tax, card.id);
        }
        let first_owed = list
            .iter()
            .filter(|o| o.tax == Some(tax))
            .map(|o| o.owed_for.first_day())
            .min();
        let from = match first_owed {
            Some(day) => day.min(year.first_day()),
            None => year.first_day(),
        };
        // 31 December of the next year
        let to = dates::add_years(year.last_day(), 1);
        left.insert(tax, payments::tax_paid(ctx, org, tax, from, to)?);
    }

    let today = ctx.today();
    // The filing of the declarations comes from the journal of submissions, the same state as the
    // grid of «Регламентована звітність» and the document.
    let book = filing::book(ctx, org)?;
    for o in list {
        o.tax_item = o.tax.and_then(|own| items.get(&own).copied());
        if o.kind == ObligationKind::Declaration {
            let filed = o
                .report
                .is_some_and(|(form, period)| book.state(form, &period, None).is_filed());
            o.status = if filed {
                ObligationStatus::Filed
            } else if o.due < today {
                ObligationStatus::Past
            } else {
                ObligationStatus::Due
            };
            continue;
        }
        if let Some(left) = o.tax.and_then(|t| left.get_mut(&t)) {
            let take = (*left).min_of(o.accrued.max_of(Amount::ZERO));
            *left -= take;
            o.paid = take;
        }
        o.balance = o.accrued - o.paid;
        o.status = tax_status(o, today);
    }
    Ok(())
}

/// The state of a tax obligation. Nothing accrued and nothing paid is not «сплачено»: before its
/// deadline the obligation is expected, after it there was nothing to pay. (Otherwise the single
/// tax of a quarter not closed yet would show «0,00 / 0,00 / сплачено».)
fn tax_status(o: &Obligation, today: Date) -> ObligationStatus {
    let nothing = o.accrued.is_zero() && o.paid.is_zero();
    if nothing && o.due >= today {
        ObligationStatus::Pending
    } else if nothing {
        ObligationStatus::None
    } else if !o.balance.is_positive() {
        ObligationStatus::Paid
    } else if o.due < today {
        ObligationStatus::Overdue
    } else {
        ObligationStatus::Due
    }
}
