//! The VAT reporting period of an organization: a calendar month (п. 202.1 ПКУ) or, for a ФОП
//! registered as a VAT payer, from 01.01.2027, a calendar quarter of its choice (п. 202.3 ПКУ, ред.
//! Закону № 5064-IX). The period is a dated attribute of the «Податковий статус» of the core
//! (`vatPeriod`), and this module is its only reader: the return, its deadlines and the
//! reconciliation with 641 take the period of a date from [`vat_return_period_on`] and
//! [`vat_return_periods`], never a month they choose themselves.
//!
//! Compiler guarantee: [`VatPeriod::Quarter`] carries a [`FopQuarter`] that only [`VatPeriod::of`]
//! builds, and only from [`OrgTax::Fop`], so a quarter for a legal entity cannot be constructed.
//!
//! п. 202.3 ПКУ (Закон № 5064-IX, з 01.01.2027), дослівно: «Фізична особа – підприємець,
//! зареєстрована як платник податку, має право обрати квартальний звітний (податковий) період
//! шляхом подання заяви про обрання звітного (податкового) періоду. Для фізичної особи –
//! підприємця, яка бажає обрати квартальний звітний (податковий) період і протягом 15 календарних
//! днів з дня реєстрації платником податку подала відповідну заяву, першим звітним (податковим)
//! періодом є період, який розпочинається від дня такої реєстрації та закінчується останнім днем
//! першого повного календарного кварталу. Зміна звітного (податкового) періоду здійснюється шляхом
//! подання заяви про обрання звітного (податкового) періоду. Така заява подається за 15 календарних
//! днів до початку календарного кварталу, з якого планується обрання звітного (податкового)
//! періоду, та може бути подана не частіше одного разу протягом року. Для фізичної особи –
//! підприємця, яка обрала квартальний звітний (податковий) період і реєстрація якої платником
//! податку анулюється в інший день, ніж останній день календарного кварталу, останнім звітним
//! (податковим) періодом є період, який розпочинається з першого дня такого кварталу та
//! закінчується днем такого анулювання.»

use chrono::{Datelike, NaiveDate};
use kernel::{Id, Timeline};

use super::rules::{FopTax, OrgTax};
use super::status_doc::{
    StatusReason, StatusVersion, TaxStatusHeader, VatPeriodChoice, timeline, timeline_excluding,
};
use crate::accounting::catalogs::OrgKind;
use crate::accounting::norms::calendar::{
    FilingDeadlines, FilingPeriod, NormCalendar, PaymentCount,
};
use crate::accounting::norms::keys::{VAT_FOP_QUARTER_PERIOD, VAT_PERIOD_APPLICATION_DAYS};
use crate::error::{Error, FieldError, Result};

/// The proof that a quarterly VAT period belongs to a ФОП (п. 202.3 ПКУ): no public constructor,
/// only [`VatPeriod::of`] makes it from [`OrgTax::Fop`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FopQuarter(());

/// The VAT reporting period in force (п. 202.1, 202.3 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VatPeriod {
    /// A calendar month (п. 202.1 ПКУ).
    Month,
    /// A calendar quarter, the choice of a ФОП (п. 202.3 ПКУ).
    Quarter(FopQuarter),
}

/// The kind of a VAT return period, a value for its readers (the XML, the deadlines).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VatPeriodKind {
    Month,
    Quarter,
}

impl VatPeriod {
    /// The period for the profile `tax` with the choice of the document. `None` if not a VAT payer
    /// (the period is not asked for). A quarter for a legal entity is rejected (п. 202.1 ПКУ: a
    /// month; п. 202.3 gives the choice to a ФОП only). A blank choice means the month.
    pub fn of(tax: OrgTax, choice: Option<VatPeriodChoice>) -> Result<Option<Self>, &'static str> {
        if !tax.vat_payer() {
            return Ok(None);
        }
        // saturate: a status written before the period was asked for gets the month of п. 202.1
        // (the field's default)
        match (tax, choice.unwrap_or(VatPeriodChoice::Month)) {
            (_, VatPeriodChoice::Month) => Ok(Some(VatPeriod::Month)),
            (
                OrgTax::Fop(FopTax::General { .. } | FopTax::Single3 { .. }),
                VatPeriodChoice::Quarter,
            ) => Ok(Some(VatPeriod::Quarter(FopQuarter(())))),
            (OrgTax::Fop(FopTax::Single1 | FopTax::Single2), VatPeriodChoice::Quarter) => {
                // Not a VAT payer (`vat_payer()` above): the profile rules make this unreachable.
                Err(NOT_A_PAYER)
            }
            (OrgTax::Legal(_), VatPeriodChoice::Quarter) => Err(LEGAL_QUARTER),
        }
    }

    pub fn kind(self) -> VatPeriodKind {
        match self {
            VatPeriod::Month => VatPeriodKind::Month,
            VatPeriod::Quarter(_) => VatPeriodKind::Quarter,
        }
    }
}

const LEGAL_QUARTER: &str = "Квартальний звітний період з ПДВ може обрати лише фізична особа — підприємець (п. 202.3 ПКУ); для юридичної особи звітний період — календарний місяць (п. 202.1 ПКУ)";
const NOT_A_PAYER: &str =
    "Звітний період з ПДВ обирає платник ПДВ: платники єдиного податку груп 1–2 ним не є";

/// A VAT return period: the dates of one return (п. 202.1, 202.3 ПКУ) and its kind. It proves that
/// it came from this module: its fields are private and only the readers here build it
/// ([`vat_return_period_on`], [`vat_return_period_holding`], [`vat_return_period_of_month`],
/// [`vat_return_periods`]), so a consumer cannot make its own period (one reader).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VatReturnPeriod {
    from: NaiveDate,
    to: NaiveDate,
    kind: VatPeriodKind,
}

impl VatReturnPeriod {
    /// The calendar month of `date` as a period of a month (for a monthly payer, or a month of an
    /// organization that is not a VAT payer, for the figures it asks for).
    fn month_of(date: NaiveDate) -> Self {
        VatReturnPeriod {
            from: month_start(date),
            to: month_end(date),
            kind: VatPeriodKind::Month,
        }
    }

    /// The calendar month of `period`, for the tests of the consumers (a test stub: the code reads
    /// periods from the readers only).
    #[cfg(any(test, feature = "test-stubs"))]
    pub fn month_for_test(period: kernel::Period) -> Self {
        Self::month_of(period.first_day())
    }

    /// The first day (the registration day for the first period of a new payer).
    pub fn from(&self) -> NaiveDate {
        self.from
    }

    /// The last day (the annulment day for the last period).
    pub fn to(&self) -> NaiveDate {
        self.to
    }

    pub fn kind(&self) -> VatPeriodKind {
        self.kind
    }

    /// The base period of the filing deadline (пп. 49.18.1, 49.18.2 ПКУ): a quarter is filed within
    /// 40 calendar days. п. 203.1 ПКУ (20 days) is about the month, and Закон № 5064-IX did not
    /// change it.
    pub fn filing(&self) -> FilingPeriod {
        match self.kind {
            VatPeriodKind::Month => FilingPeriod::Month,
            VatPeriodKind::Quarter => FilingPeriod::Quarter,
        }
    }

    /// The day the deadlines count from: the last calendar day of the month or of the quarter that
    /// holds the end of the period (пп. 49.18.1, 49.18.2 ПКУ: «за останнім календарним днем
    /// звітного (податкового) місяця / кварталу»). For the last period of a payer whose
    /// registration is annulled within the quarter (абз. 4 п. 202.3), it is the end of the quarter,
    /// not the day of the annulment, following the way Порядок № 21 розд. II п. 1 counts the last
    /// monthly period (unverified for a quarter: the Порядок has not been changed yet).
    pub fn deadline_base(&self) -> NaiveDate {
        match self.kind {
            VatPeriodKind::Month => month_end(self.to),
            VatPeriodKind::Quarter => quarter_end(self.to),
        }
    }

    /// The month by which the return is asked for and filed: the last month of its month or quarter
    /// ([`Self::deadline_base`]). It is `PERIOD_MONTH` of the file (наказ № 729: «останній місяць у
    /// звітному періоді … для І, ІІ, ІІІ, ІV кварталів — 3, 6, 9, 12»).
    pub fn key_month(&self) -> kernel::Period {
        kernel::Period::of(self.deadline_base())
    }

    /// The month of [`Self::key_month`] (1–12).
    pub fn end_month(&self) -> u32 {
        self.deadline_base().month()
    }

    /// The calendar quarter of [`Self::key_month`] (1–4).
    pub fn end_quarter(&self) -> u32 {
        (self.deadline_base().month() - 1) / 3 + 1
    }

    /// The filing and payment deadlines (пп. 49.18.1, 49.18.2, п. 49.20, 57.1, 203.2 ПКУ) from
    /// [`Self::deadline_base`].
    pub fn deadlines(&self, cal: &NormCalendar, count: PaymentCount) -> Result<FilingDeadlines> {
        cal.declaration_deadlines(self.filing(), self.deadline_base(), count)
    }

    /// The last day of filing, moved if it falls on a day off (п. 49.20 ПКУ): the only rule for the
    /// deadline of the VAT return.
    pub fn filing_deadline(&self, cal: &NormCalendar) -> Result<NaiveDate> {
        Ok(cal.next_working_day(cal.filing_deadline(self.filing(), self.deadline_base())?))
    }

    /// «I квартал 2027 р.», «березень 2027 р.»: the period in a payment purpose (наказ Мінфіну
    /// № 148, «Додаткова інформація запису»).
    pub fn short_label(&self) -> String {
        let base_day = self.deadline_base();
        match self.kind {
            VatPeriodKind::Month => format!(
                "{} {} р.",
                kernel::Month::of(base_day).label_ua(),
                base_day.year()
            ),
            VatPeriodKind::Quarter => format!(
                "{} квартал {} р.",
                roman(self.end_quarter()),
                base_day.year()
            ),
        }
    }

    /// Whether the period covers its month or quarter from the first day of it to the last: a first
    /// or a last period of a payer may not.
    pub fn is_whole(&self) -> bool {
        let base_day = self.deadline_base();
        let start = match self.kind {
            VatPeriodKind::Month => month_start(base_day),
            VatPeriodKind::Quarter => quarter_start(base_day),
        };
        self.from == start && self.to == base_day
    }

    /// «I квартал 2027 року», «березень 2027 року», a first or a last period with its dates.
    pub fn label(&self) -> String {
        let base_day = self.deadline_base();
        let base = match self.kind {
            VatPeriodKind::Month => format!(
                "{} {} року",
                kernel::Month::of(base_day).label_ua(),
                base_day.year()
            ),
            VatPeriodKind::Quarter => {
                format!(
                    "{} квартал {} року",
                    roman(self.end_quarter()),
                    base_day.year()
                )
            }
        };
        if self.is_whole() {
            base
        } else {
            format!(
                "{base} ({} – {})",
                self.from.format("%d.%m.%Y"),
                self.to.format("%d.%m.%Y")
            )
        }
    }
}

fn roman(q: u32) -> &'static str {
    match q {
        1 => "I",
        2 => "II",
        3 => "III",
        _ => "IV",
    }
}

/// The first day of the calendar quarter of `d`.
pub fn quarter_start(d: NaiveDate) -> NaiveDate {
    kernel::TaxPeriod::quarter_of(kernel::Period::of(d)).first_day()
}

/// The last day of the calendar quarter of `d`.
pub fn quarter_end(d: NaiveDate) -> NaiveDate {
    kernel::TaxPeriod::quarter_of(kernel::Period::of(d)).last_day()
}

fn month_start(d: NaiveDate) -> NaiveDate {
    kernel::Period::of(d).first_day()
}

fn month_end(d: NaiveDate) -> NaiveDate {
    kernel::Period::of(d).last_day()
}

/// Whether `d` is the first day of a calendar quarter.
pub fn is_quarter_start(d: NaiveDate) -> bool {
    quarter_start(d) == d
}

/// The VAT period of a status version (`None` if not a VAT payer).
pub fn period_of(v: &StatusVersion) -> Option<VatPeriod> {
    v.vat_period
}

/// The VAT return period of `org` that holds `date`; `None` if not a VAT payer on `date` (or there
/// is no status). A month is the calendar month of `date`; the first period of a payer registered
/// not on the first day of a month runs to the end of the first full one (пп. «а» п. 202.1 ПКУ). A
/// quarter is the calendar quarter with
/// the rules of п. 202.3 ПКУ: the first period of a payer that chose the quarter on the
/// registration runs from the day of the registration to the end of the first full calendar
/// quarter; the last period ends on the day the payer stops being a payer (the annulment).
pub fn vat_return_period_on(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    date: NaiveDate,
) -> Result<Option<VatReturnPeriod>> {
    let t = Statuses::load(ctx, org)?;
    Ok(on_in(&t, date))
}

/// The «Податковий статус» of an organization, read once for its VAT return periods.
struct Statuses {
    versions: Timeline<StatusVersion>,
    /// The months of the registration, not on their first day, whose own return is marked as filed.
    /// The law asks for one return with the first full month (пп. «а» п. 202.1 ПКУ) and does not say
    /// what to do about such a return: [`FiledMonth`] tells which of the two ways is taken
    /// (temporary).
    filed_months: Vec<(kernel::Period, FiledMonth)>,
}

/// What becomes of the month of a registration not on its first day when a return of this month
/// alone is filed, though the first period of the payer takes in the first full month too (пп. «а»
/// п. 202.1 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FiledMonth {
    /// The month keeps its own return, and the next month has a return of its own.
    Apart,
    /// The return of the first period takes the operations of the month in; the return of the month
    /// alone is corrected to zero by a clarifying calculation (п. 50.1 ПКУ).
    TakenIn,
}

/// The port for the choice between the two ways of [`FiledMonth`] (provided by the VAT module, which
/// reads the filed return and the setting of the accountant).
#[engine_macros::scoped]
pub trait FirstMonthReturn: Send + Sync {
    /// The way for `month`, the month of a registration not on its first day; `None` while no return
    /// of this month alone is marked as filed.
    fn filed_month(
        &self,
        ctx: &dyn crate::posting::BoundedReads,
        org: &Id,
        month: kernel::Period,
    ) -> Result<Option<FiledMonth>>;
}

impl Statuses {
    fn load(ctx: &dyn crate::posting::BoundedReads, org: &Id) -> Result<Self> {
        let versions = timeline(ctx, org)?;
        let mut filed_months = Vec::new();
        for month in partial_first_months(&versions) {
            if let Some(port) = ctx.app().port::<dyn FirstMonthReturn>()
                && let Some(way) = port.filed_month(ctx, org, month)?
            {
                filed_months.push((month, way));
            }
        }
        Ok(Statuses {
            versions,
            filed_months,
        })
    }

    /// The way of `month` ([`FiledMonth`]); `None` when no return of it alone is filed.
    fn filed_month(&self, month: kernel::Period) -> Option<FiledMonth> {
        self.filed_months
            .iter()
            .find(|(filed, _)| *filed == month)
            .map(|(_, way)| *way)
    }
}

/// The months in which a monthly payer was registered not on the first day.
fn partial_first_months(t: &Timeline<StatusVersion>) -> Vec<kernel::Period> {
    let mut out: Vec<kernel::Period> = t
        .versions()
        .filter(|(_, v)| v.vat_period == Some(VatPeriod::Month))
        .filter_map(|(since, _)| super::status_doc::registered_in(t, since))
        .filter(|registered| registered.day() != 1)
        .map(kernel::Period::of)
        .collect();
    out.dedup();
    out
}

/// The first period of a monthly payer registered not on the first day of a month.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FirstMonths {
    /// The period by the law: from the day of the registration to the end of the first full month.
    pub period: VatReturnPeriod,
    /// The way taken when the return of the month of the registration alone is filed.
    pub filed_month: Option<FiledMonth>,
}

/// The first period of `org` whose last month is that of `period`, if it takes in more than that
/// month ([`FirstMonths`]).
pub fn vat_first_months(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    period: &VatReturnPeriod,
) -> Result<Option<FirstMonths>> {
    let s = Statuses::load(ctx, org)?;
    let registered = super::status_doc::registered_in(&s.versions, period.to);
    let first = first_months(&s.versions, registered, period.to)
        .filter(|first| kernel::Period::of(first.from) < period.key_month());
    Ok(first.map(|first| FirstMonths {
        period: first,
        filed_month: s.filed_month(kernel::Period::of(first.from)),
    }))
}

/// The day of the registration whose first return is that of `period`; `None` when the payer had a
/// return before it, or the day of the registration is not known.
pub fn vat_first_return(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    period: &VatReturnPeriod,
) -> Result<Option<NaiveDate>> {
    Ok(first_return_in(&Statuses::load(ctx, org)?, period))
}

/// [`vat_first_return`] over a timeline read once. A payer registered again in the month of its
/// annulment has one return for that month, which goes on after the return before it.
fn first_return_in(s: &Statuses, period: &VatReturnPeriod) -> Option<NaiveDate> {
    let registered = |day| super::status_doc::registered_in(&s.versions, day);
    // The month of the registration kept as a whole month starts before the registration, and the
    // day of an annulment is no longer that of a payer.
    let day = registered(period.from).or_else(|| registered(period.to))?;
    let went_on = kernel::dates::add_days(period.from, -1);
    (day >= period.from && on_in(s, went_on).is_none()).then_some(day)
}

/// [`vat_return_period_on`] over a timeline read once.
fn on_in(t: &Statuses, date: NaiveDate) -> Option<VatReturnPeriod> {
    period_in(t, super::status_doc::registered_in(&t.versions, date), date)
}

/// [`vat_return_period_holding`] over a timeline read once.
fn holding_in(t: &Statuses, date: NaiveDate) -> VatReturnPeriod {
    on_in(t, date).unwrap_or_else(|| VatReturnPeriod::month_of(date))
}

/// [`vat_return_period_on`] over a timeline read once (`registered` is the date of the registration
/// as a VAT payer in force on `date`).
fn period_in(
    s: &Statuses,
    registered: Option<NaiveDate>,
    date: NaiveDate,
) -> Option<VatReturnPeriod> {
    let t = &s.versions;
    let on = t.on(date)?;
    if !on.value().covers(date) {
        return None;
    }
    Some(match on.value().vat_period? {
        VatPeriod::Month => first_months(t, registered, date)
            .filter(|p| s.filed_month(kernel::Period::of(p.from)) != Some(FiledMonth::Apart))
            .unwrap_or_else(|| VatReturnPeriod::month_of(date)),
        VatPeriod::Quarter(_) => quarter_in(t, registered, date),
    })
}

/// The quarterly period that holds `date` (п. 202.3 ПКУ).
fn quarter_in(
    t: &Timeline<StatusVersion>,
    registered: Option<NaiveDate>,
    date: NaiveDate,
) -> VatReturnPeriod {
    let mut from = quarter_start(date);
    let mut to = quarter_end(date);

    // The first period of a payer registered not on the first day of a quarter that chose the
    // quarter on the registration (абз. 2 п. 202.3).
    if let Some(r) = registered
        && !is_quarter_start(r)
        && t.on(r)
            .is_some_and(|v| matches!(v.value().vat_period, Some(VatPeriod::Quarter(_))))
    {
        let first_end = quarter_end(kernel::dates::add_days(quarter_end(r), 1));
        if date >= r && date <= first_end {
            from = r;
            to = first_end;
        }
    }

    // The last period: the payer status ends within it (абз. 4 п. 202.3: «закінчується днем такого
    // анулювання»).
    if let Some(end) = payer_until(t, date)
        && end < to
    {
        to = end;
    }
    VatReturnPeriod {
        from,
        to,
        kind: VatPeriodKind::Quarter,
    }
}

/// The first period of a monthly payer registered not on the first day of a month, when it holds
/// `date`: from the day of the registration to the last day of the first full calendar month (пп.
/// «а» п. 202.1 ПКУ). `None` for any other date.
///
/// It ends earlier on the day of an annulment (п. 184.6), and before a quarter the payer
/// has changed to (unverified: п. 202.3 does not say what the change does to the first period). A
/// payer registered again in the month of its annulment keeps calendar months: the figures of a
/// return are read by the month, and two returns would both take that month.
fn first_months(
    t: &Timeline<StatusVersion>,
    registered: Option<NaiveDate>,
    date: NaiveDate,
) -> Option<VatReturnPeriod> {
    let from = registered.filter(|r| r.day() != 1 && month_start(*r) <= date)?;
    let first_full = month_end(kernel::dates::add_days(month_end(from), 1));
    if date > first_full || payer_before(t, from) {
        return None;
    }

    // Registered again in the month of the annulment: the return of that month takes in both.
    let annulled = payer_until(t, date).map(|day| match payer_again(t, day) {
        true => month_end(day),
        false => day,
    });
    let quarter = t
        .versions()
        .filter(|(since, _)| *since > date)
        .find(|(_, v)| matches!(v.vat_period, Some(VatPeriod::Quarter(_))))
        .map(|(since, _)| kernel::dates::add_days(since, -1));
    let to = [annulled, quarter]
        .into_iter()
        .flatten()
        .fold(first_full, NaiveDate::min);

    Some(VatReturnPeriod {
        from,
        to,
        kind: VatPeriodKind::Month,
    })
}

/// Whether the organization becomes a VAT payer again later in the month of the annulment `day`.
fn payer_again(t: &Timeline<StatusVersion>, day: NaiveDate) -> bool {
    t.versions()
        .any(|(since, v)| since > day && since <= month_end(day) && v.vat_period.is_some())
}

/// Whether the organization was a VAT payer earlier in the month of the registration `registered`:
/// the registration before it was annulled in the same month.
fn payer_before(t: &Timeline<StatusVersion>, registered: NaiveDate) -> bool {
    let start = month_start(registered);
    let annulled = t
        .versions()
        .filter(|(since, _)| *since > start && *since <= registered)
        .any(|(_, v)| v.vat_period.is_none());
    annulled && t.on(start).is_some_and(|v| v.value().vat_period.is_some())
}

/// The day the VAT payer status in force on `date` stops: the date of the first later version that
/// is not a payer's, or the termination of the version. `None` if it continues.
fn payer_until(t: &Timeline<StatusVersion>, date: NaiveDate) -> Option<NaiveDate> {
    let on = t.on(date)?;
    let termination = on.value().termination_date;
    let next_not_payer = t
        .versions()
        .filter(|(from, _)| *from > date)
        .find(|(_, v)| v.vat_period.is_none())
        .map(|(from, _)| from);
    match (termination, next_not_payer) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// The VAT return periods of `org` that touch `[from, to]`, in order (a declaration for each).
pub fn vat_return_periods(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<VatReturnPeriod>> {
    let t = Statuses::load(ctx, org)?;
    Ok(periods_in(&t, from, to))
}

/// [`vat_return_periods`] over a timeline read once.
fn periods_in(t: &Statuses, from: NaiveDate, to: NaiveDate) -> Vec<VatReturnPeriod> {
    let mut out: Vec<VatReturnPeriod> = Vec::new();
    let mut d = from;
    while d <= to {
        match on_in(t, d) {
            Some(p) => {
                if out.last() != Some(&p) {
                    out.push(p);
                }
                d = match p.to.succ_opt() {
                    Some(n) => n,
                    None => break,
                };
            }
            None => {
                // The next version, or the end.
                match t.versions.versions().map(|(f, _)| f).find(|f| *f > d) {
                    Some(next) => d = next,
                    None => break,
                }
            }
        }
    }
    out
}

/// The VAT return period of `org` that is requested by the month `year`-`month`, if any: the period
/// whose [`VatReturnPeriod::key_month`] it is (a month within a payer's quarter has no separate
/// return; the last period, ended by the annulment, is requested by the last month of its quarter).
pub fn vat_return_period_ending_in(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    year: i32,
    month: u32,
) -> Result<Option<VatReturnPeriod>> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)
        .ok_or_else(|| Error::validation(format!("Немає місяця {month}.{year}")))?;
    Ok(ending_in(&Statuses::load(ctx, org)?, first))
}

/// [`vat_return_period_ending_in`] for the month of `first`, over a timeline read once.
fn ending_in(t: &Statuses, first: NaiveDate) -> Option<VatReturnPeriod> {
    let key = kernel::Period::of(first);
    // The periods that the month may request: those from the start of its quarter, and the first
    // period of a new payer, which starts in the quarter before.
    let since = quarter_start(kernel::dates::add_days(quarter_start(first), -1));
    periods_in(t, since, month_end(first))
        .into_iter()
        .rfind(|p| p.key_month() == key)
}

/// What a month means for the VAT return of an organization: the key month of a return period, or a
/// month inside a payer's period whose return is requested by another month. The set is closed: a
/// consumer matches all of it, and a rejection from the reader is an error, never a month to skip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReturnOfMonth {
    /// This return is requested by the month (for a monthly payer or an organization that is not a
    /// VAT payer, its calendar month; for a ФОП, the last month of a quarter).
    Return(VatReturnPeriod),
    /// The month is inside this payer period and has no separate return (a month within a quarter
    /// of a ФОП, п. 202.3 ПКУ, or the month of the registration not on its first day, пп. «а»
    /// п. 202.1).
    InsideOf(VatReturnPeriod),
    /// The month of the registration has a return of its own, filed apart, and its operations are in
    /// the return of the first period `by` ([`FiledMonth::TakenIn`]): the filed return of `own`, its
    /// calendar month, is only corrected to zero.
    TakenIn {
        own: VatReturnPeriod,
        by: VatReturnPeriod,
    },
}

/// What the month `period` is for the VAT return of `org` ([`ReturnOfMonth`]).
pub fn vat_return_of_month(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    period: kernel::Period,
) -> Result<ReturnOfMonth> {
    Ok(of_month_in(&Statuses::load(ctx, org)?, period))
}

/// [`vat_return_of_month`] over a timeline read once.
fn of_month_in(t: &Statuses, period: kernel::Period) -> ReturnOfMonth {
    let first = period.first_day();
    let own = VatReturnPeriod::month_of(first);
    if let Some(p) = ending_in(t, first) {
        return ReturnOfMonth::Return(p);
    }

    let around = periods_in(t, first, period.last_day())
        .into_iter()
        .find(|p| p.key_month() > period);
    match (around, t.filed_month(period)) {
        (Some(by), Some(FiledMonth::TakenIn)) => ReturnOfMonth::TakenIn { own, by },
        (Some(by), Some(FiledMonth::Apart) | None) => ReturnOfMonth::InsideOf(by),
        (None, _) => ReturnOfMonth::Return(own),
    }
}

/// The VAT return period requested by the month `period` (the key of a return, its file and its
/// journal), by [`vat_return_of_month`]. A month inside a payer's period is rejected, naming the
/// period to take.
pub fn vat_return_period_of_month(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    period: kernel::Period,
) -> Result<VatReturnPeriod> {
    match vat_return_of_month(ctx, org, period)? {
        ReturnOfMonth::Return(p) => Ok(p),
        ReturnOfMonth::InsideOf(p) => Err(Error::business(format!(
            "{}: за {} окремої декларації немає, події місяця входять до декларації за {} — оберіть {}",
            match p.kind {
                VatPeriodKind::Month =>
                    "Перший звітний період з ПДВ — від дня реєстрації до кінця першого повного місяця (пп. «а» п. 202.1 ПКУ)",
                VatPeriodKind::Quarter => "Звітний період з ПДВ — квартал (п. 202.3 ПКУ)",
            },
            period.label_ua(),
            p.label(),
            p.key_month().label_ua()
        ))),
        ReturnOfMonth::TakenIn { by, .. } => Err(Error::business(format!(
            "Операції за {month} входять до декларації за {} (пп. «а» п. 202.1 ПКУ) — оберіть {}. Подану окремо декларацію за {month} виправляє «Уточнюючий розрахунок з ПДВ»",
            by.label(),
            by.key_month().label_ua(),
            month = period.label_ua(),
        ))),
    }
}

/// The VAT return period that holds `date`: the payer's period ([`vat_return_period_on`]), else the
/// calendar month of `date` (for an organization that is not a VAT payer on the date or has no
/// «Податковий статус» history). This is the period read by a term counted from «the declaration
/// for the reporting period» (п. 201.10, 200¹.3 ПКУ).
pub fn vat_return_period_holding(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    date: NaiveDate,
) -> Result<VatReturnPeriod> {
    Ok(holding_in(&Statuses::load(ctx, org)?, date))
}

/// The VAT return period that a VAT payment on `date` is for: the last period that ended before
/// `date` (a month, or the quarter of a ФОП, п. 202.3 ПКУ). It is the period of the payment
/// purpose.
pub fn vat_return_period_paid_on(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    date: NaiveDate,
) -> Result<VatReturnPeriod> {
    let t = Statuses::load(ctx, org)?;
    let holding = holding_in(&t, date);
    Ok(holding_in(&t, kernel::dates::add_days(holding.from, -1)))
}

/// The last VAT return period whose return is due by `date` (its filing deadline,
/// [`VatReturnPeriod::filing_deadline`], is not later than `date`): the period before the one that
/// holds `date`, or the one before that. These are the returns «зазначені платником у поданих
/// податкових деклараціях» (п. 200¹.3 ПКУ) by `date`.
pub fn last_declared_period(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    cal: &NormCalendar,
    date: NaiveDate,
) -> Result<VatReturnPeriod> {
    let t = Statuses::load(ctx, org)?;
    let mut p = holding_in(&t, date);
    // A return is due at most a quarter and 40 days after it: a few steps back reach it.
    for _ in 0..4 {
        p = holding_in(&t, kernel::dates::add_days(p.from, -1));
        if p.filing_deadline(cal)? <= date {
            return Ok(p);
        }
    }
    Ok(p)
}

/// Checks the VAT period of a status document (п. 202.3 ПКУ) by its difference from the status in
/// force before it (StatusDiff), not by the reason. Only a ФОП — платник ПДВ may choose a quarter,
/// and only from the date the norm opens it; a change takes effect from the first day of a quarter
/// on an application 15 calendar days before it; a new payer applies within 15 days of the
/// registration; and an application may be filed no more than once a year.
pub fn check_header(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    doc: crate::typed::Ref<crate::accounting::tax_profile::status_doc::TaxStatus>,
    kind: OrgKind,
    date: NaiveDate,
    h: &<TaxStatusHeader as crate::typed::FieldSet>::Draft,
    e: &mut Vec<FieldError>,
) -> Result<()> {
    let f = TaxStatusHeader::F;
    // saturate: a field of the draft that is not filled in yet takes the document's default
    if !h.vat_payer.unwrap_or(false) {
        return Ok(());
    }
    // saturate: a field of the draft that is not filled in yet takes the document's default
    let choice = h.vat_period.unwrap_or(VatPeriodChoice::Month);
    if choice == VatPeriodChoice::Quarter {
        if kind == OrgKind::Legal {
            e.push(FieldError::new(f.vat_period.name(), LEGAL_QUARTER));
            return Ok(());
        }
        if !VAT_FOP_QUARTER_PERIOD.in_force(ctx, date)? {
            e.push(FieldError::new(
                f.vat_period.name(),
                "Квартальний звітний період з ПДВ ФОП може обрати з 01.01.2027 (п. 202.3 ПКУ в ред. Закону № 5064-IX); до того звітний період — календарний місяць (п. 202.1 ПКУ)",
            ));
            return Ok(());
        }
    }
    let others = timeline_excluding(ctx, org, Some(doc))?;
    let choice = PeriodChoice {
        ctx,
        date,
        wanted: match choice {
            VatPeriodChoice::Month => VatPeriodKind::Month,
            VatPeriodChoice::Quarter => VatPeriodKind::Quarter,
        },
        before: others
            .versions()
            .take_while(|(from, _)| *from <= date)
            .last()
            .map(|(_, v)| v.vat_period.map(VatPeriod::kind)),
        registration: matches!(
            h.reason,
            Some(StatusReason::VatRegistration | StatusReason::Registration)
        ),
        applied: h.vat_period_applied_on,
        // saturate: with the field blank, the registration date of the status is its own date
        registered: h.vat_registered_on.unwrap_or(date),
    };
    if let Some(refusal) = choice.before_the_norm()? {
        e.push(refusal);
        return Ok(());
    }

    let application = match choice.before {
        // A payer before: a change of the period is a change (абз. 3 п. 202.3).
        Some(Some(before)) if before != choice.wanted => {
            choice.check_change(e)?;
            choice.applied
        }
        Some(Some(_)) => None,
        // A new payer (not a payer before, or the first status is the registration): the quarter
        // from the registration on an application within 15 days (абз. 2 п. 202.3).
        Some(None) | None
            if choice.wanted == VatPeriodKind::Quarter
                && (choice.before.is_some() || choice.registration) =>
        {
            choice.check_new_payer(e)?;
            choice.applied
        }
        // A status from before the accounting in the program: no application is asked for.
        Some(None) | None => None,
    };
    // «може бути подана не частіше одного разу протягом року»: the year is the calendar year of the
    // application (a provisional decision).
    if let Some(a) = application
        && let Some((other, _)) = applications(&others)
            .into_iter()
            .find(|(d, _)| d.year() == a.year())
    {
        e.push(FieldError::new(
            f.vat_period_applied_on.name(),
            format!(
                "Заяву про обрання звітного періоду з ПДВ подають не частіше одного разу на рік (п. 202.3 ПКУ): у {} році вже подано заяву {}",
                a.year(),
                other.format("%d.%m.%Y")
            ),
        ));
    }
    Ok(())
}

/// The VAT period a status document chooses, against the status in force before it.
struct PeriodChoice<'a> {
    ctx: &'a dyn crate::posting::BoundedReads,
    /// The date of the document.
    date: NaiveDate,
    wanted: VatPeriodKind,
    /// The period of the status before: `None` if there is no status, `Some(None)` for a status of
    /// not a payer.
    before: Option<Option<VatPeriodKind>>,
    /// The reason of the document is a registration (of the organization or as a VAT payer).
    registration: bool,
    /// The date of the application.
    applied: Option<NaiveDate>,
    /// The date of the registration as a VAT payer.
    registered: NaiveDate,
}

impl PeriodChoice<'_> {
    /// «за 15 календарних днів до початку кварталу» / «протягом 15 календарних днів з дня
    /// реєстрації»: the norm on the date of the document, read only when an application is checked
    /// (a change of the period or a quarter of a new payer), never before the norm is in force.
    fn application_days(&self) -> Result<Option<i64>> {
        let days = VAT_PERIOD_APPLICATION_DAYS.on(self.ctx, self.date)?;
        Ok(days.map(|d| d.get()))
    }

    /// The refusal of a quarter applied for before the norm.
    ///
    /// Тимчасово: the application of п. 202.3 ПКУ is filed once the norm is in force (з 01.01.2027,
    /// розд. II п. 1 Закону № 5064-IX; перехідного правила немає). A quarter that starts with this
    /// document (a change to the quarter, or the status before the accounting) is not accepted if
    /// its day of the application (the start of the quarter less the days of the norm) is before
    /// that; the error names the earliest quarter. An application dated before the norm is not
    /// accepted either. A quarter carried over from the status in force is not an application.
    fn before_the_norm(&self) -> Result<Option<FieldError>> {
        let carried = matches!(self.before, Some(Some(VatPeriodKind::Quarter)));
        if self.wanted != VatPeriodKind::Quarter || carried {
            return Ok(None);
        }
        let f = TaxStatusHeader::F;
        let in_force = |on| VAT_FOP_QUARTER_PERIOD.in_force(self.ctx, on);
        let starts_quarter = match self.before {
            Some(Some(_)) | None => !self.registration,
            Some(None) => false,
        };
        if starts_quarter && let Some(days) = self.application_days()? {
            let start = quarter_start(self.date);
            if !in_force(kernel::dates::add_days(start, -days))? {
                // The first quarter whose day of the application the norm covers.
                let mut earliest = start;
                for _ in 0..8 {
                    earliest = kernel::dates::add_days(quarter_end(earliest), 1);
                    if in_force(kernel::dates::add_days(earliest, -days))? {
                        break;
                    }
                }
                return Ok(Some(FieldError::new(
                    f.vat_period.name(),
                    format!(
                        "Квартальний звітний період з {} не обирається: заяву подають за {days} календарних днів до початку кварталу, а п. 202.3 ПКУ діє з 01.01.2027 і перехідного правила не має — найраніше з {} (тимчасове рішення, правило уточнюється)",
                        start.format("%d.%m.%Y"),
                        earliest.format("%d.%m.%Y")
                    ),
                )));
            }
        }
        if let Some(applied) = self.applied
            && !in_force(applied)?
        {
            return Ok(Some(FieldError::new(
                f.vat_period_applied_on.name(),
                format!(
                    "Заяву від {} подано до набрання чинності п. 202.3 ПКУ (з 01.01.2027): за нормою, що ще не діяла, квартальний період не обирається — звітний період лишається місяць, квартал — за заявою, поданою з 01.01.2027 (тимчасове рішення, правило уточнюється)",
                    applied.format("%d.%m.%Y")
                ),
            )));
        }
        Ok(None)
    }

    /// A payer changes the period: from the first day of a quarter, on an application.
    fn check_change(&self, e: &mut Vec<FieldError>) -> Result<()> {
        let f = TaxStatusHeader::F;
        if !is_quarter_start(self.date) {
            let next = kernel::dates::add_days(quarter_end(self.date), 1);
            e.push(FieldError::new(
                "date",
                format!(
                    "Звітний період з ПДВ змінюється з першого числа календарного кварталу (п. 202.3 ПКУ): найближче — {}",
                    next.format("%d.%m.%Y")
                ),
            ));
        }
        let Some(applied) = self.applied else {
            e.push(FieldError::new(
                f.vat_period_applied_on.name(),
                "Вкажіть дату заяви про обрання звітного періоду з ПДВ: зміну періоду робить заява (п. 202.3 ПКУ)",
            ));
            return Ok(());
        };
        // «за 15 календарних днів до початку календарного кварталу»: the application is filed not
        // later than the quarter start less the days of the norm (unverified: чи останній день —
        // 16-те чи 17-те число місяця перед кварталом; узято м'якше прочитання).
        let Some(days) = self.application_days()? else {
            return Ok(());
        };
        let start = quarter_start(self.date);
        let latest = kernel::dates::add_days(start, -days);
        if applied > latest {
            e.push(FieldError::new(
                f.vat_period_applied_on.name(),
                format!(
                    "Заяву про обрання звітного періоду з ПДВ подають за {days} календарних днів до початку кварталу (п. 202.3 ПКУ): для зміни з {} — не пізніше {}",
                    start.format("%d.%m.%Y"),
                    latest.format("%d.%m.%Y")
                ),
            ));
        }
        Ok(())
    }

    /// A new payer chooses the quarter on an application within the days of the norm from the
    /// registration.
    fn check_new_payer(&self, e: &mut Vec<FieldError>) -> Result<()> {
        let Some(days) = self.application_days()? else {
            return Ok(());
        };
        let latest = kernel::dates::add_days(self.registered, days);
        let late = format!(
            "протягом {days} календарних днів з дня реєстрації, не пізніше {} (п. 202.3 ПКУ); пізніше — звітний період місяць, а квартал — з наступного кварталу за заявою",
            latest.format("%d.%m.%Y")
        );
        let text = match self.applied {
            None => format!(
                "Вкажіть дату заяви про обрання квартального звітного періоду: новозареєстрований платник подає її {late}"
            ),
            Some(applied) if applied > latest => format!(
                "Заяву про квартальний звітний період новозареєстрований платник подає {late}"
            ),
            Some(_) => return Ok(()),
        };
        let field = TaxStatusHeader::F.vat_period_applied_on.name();
        e.push(FieldError::new(field, text));
        Ok(())
    }
}

/// The VAT period applications in a timeline: the date of the application of every version that
/// changed a payer's period or chose the quarter on the registration.
fn applications(t: &Timeline<StatusVersion>) -> Vec<(NaiveDate, Id)> {
    let mut out = Vec::new();
    let mut before: Option<Option<VatPeriodKind>> = None;
    for (_, v) in t.versions() {
        let now = v.vat_period.map(VatPeriod::kind);
        let chose = match (before, now) {
            (Some(Some(b)), Some(n)) => b != n,
            (Some(None), Some(VatPeriodKind::Quarter)) => true,
            (None, Some(VatPeriodKind::Quarter)) => matches!(
                v.reason,
                StatusReason::VatRegistration | StatusReason::Registration
            ),
            _ => false,
        };
        if chose && let Some(a) = v.vat_period_applied_on {
            out.push((a, v.doc));
        }
        before = Some(now);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accounting::tax_profile::rules::{LegalTax, Rate3, Single3};

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn quarter_of_a_legal_entity_is_refused() {
        let legal = OrgTax::Legal(LegalTax::General { vat: true });
        assert_eq!(
            VatPeriod::of(legal, Some(VatPeriodChoice::Quarter)),
            Err(LEGAL_QUARTER)
        );
        assert_eq!(
            VatPeriod::of(legal, Some(VatPeriodChoice::Month)),
            Ok(Some(VatPeriod::Month))
        );
        let fop = OrgTax::Fop(FopTax::Single3(Single3::of_rate(Rate3::Vat3)));
        assert!(matches!(
            VatPeriod::of(fop, Some(VatPeriodChoice::Quarter)),
            Ok(Some(VatPeriod::Quarter(_)))
        ));
        let not_payer = OrgTax::Fop(FopTax::General { vat: false });
        assert_eq!(
            VatPeriod::of(not_payer, Some(VatPeriodChoice::Quarter)),
            Ok(None)
        );
    }

    #[test]
    fn quarter_bounds() {
        assert_eq!(quarter_start(d("2027-02-10")), d("2027-01-01"));
        assert_eq!(quarter_end(d("2027-02-10")), d("2027-03-31"));
        assert_eq!(quarter_end(d("2027-11-30")), d("2027-12-31"));
        assert!(is_quarter_start(d("2027-04-01")));
        assert!(!is_quarter_start(d("2027-04-02")));
    }

    #[test]
    fn labels() {
        let q = VatReturnPeriod {
            from: d("2027-01-01"),
            to: d("2027-03-31"),
            kind: VatPeriodKind::Quarter,
        };
        assert_eq!(q.label(), "I квартал 2027 року");
        assert_eq!(q.end_month(), 3);
        let first = VatReturnPeriod {
            from: d("2027-02-10"),
            to: d("2027-06-30"),
            kind: VatPeriodKind::Quarter,
        };
        assert_eq!(
            first.label(),
            "II квартал 2027 року (10.02.2027 – 30.06.2027)"
        );
    }

    /// A legal entity whose status is «payer» or not from each of the dates.
    fn statuses(versions: &[(&str, bool)], filed_months: &[(&str, FiledMonth)]) -> Statuses {
        let version = |from: &str, payer: bool| {
            let tax = OrgTax::Legal(LegalTax::General { vat: payer });
            StatusVersion {
                doc: Id::new(),
                reason: StatusReason::VatRegistration,
                tax,
                vat_registered_on: payer.then(|| d(from)),
                large_taxpayer: false,
                registration_date: None,
                termination_date: None,
                vat_period: VatPeriod::of(tax, None).unwrap(),
                vat_period_applied_on: None,
            }
        };
        Statuses {
            versions: Timeline::new(
                versions
                    .iter()
                    .map(|(from, payer)| (d(from), version(from, *payer))),
            )
            .unwrap(),
            filed_months: filed_months
                .iter()
                .map(|(day, way)| (kernel::Period::of(d(day)), *way))
                .collect(),
        }
    }

    /// The return periods from March to June 2026: «16.03–30.04 (4)», the key month in brackets.
    fn periods(s: &Statuses) -> Vec<String> {
        periods_in(s, d("2026-03-01"), d("2026-06-30"))
            .iter()
            .map(|p| {
                format!(
                    "{}–{} ({})",
                    p.from().format("%d.%m"),
                    p.to().format("%d.%m"),
                    p.key_month().month()
                )
            })
            .collect()
    }

    #[test]
    fn the_first_period_ends_with_the_first_full_month() {
        let s = statuses(&[("2026-03-16", true)], &[]);
        assert_eq!(
            periods(&s),
            ["16.03–30.04 (4)", "01.05–31.05 (5)", "01.06–30.06 (6)"]
        );
        assert_eq!(ending_in(&s, d("2026-03-01")), None);
        let s = statuses(&[("2026-04-01", true)], &[]);
        assert_eq!(
            periods(&s),
            ["01.04–30.04 (4)", "01.05–31.05 (5)", "01.06–30.06 (6)"]
        );
    }

    #[test]
    fn a_partial_month_filed_apart_keeps_its_return() {
        let s = statuses(
            &[("2026-03-16", true)],
            &[("2026-03-16", FiledMonth::Apart)],
        );
        assert_eq!(
            periods(&s)[..2],
            ["01.03–31.03 (3)".to_string(), "01.04–30.04 (4)".to_string()]
        );
    }

    #[test]
    fn a_partial_month_taken_in_has_no_period_of_its_own() {
        let march = kernel::Period::of(d("2026-03-16"));
        let s = statuses(
            &[("2026-03-16", true)],
            &[("2026-03-16", FiledMonth::TakenIn)],
        );
        assert_eq!(periods(&s)[..1], ["16.03–30.04 (4)".to_string()]);
        let ReturnOfMonth::TakenIn { own, by } = of_month_in(&s, march) else {
            panic!("the filed month is taken in by the first period");
        };
        assert_eq!((own.from(), own.to()), (d("2026-03-01"), d("2026-03-31")));
        assert_eq!(by.key_month(), march.next());

        let not_filed = statuses(&[("2026-03-16", true)], &[]);
        assert!(matches!(
            of_month_in(&not_filed, march),
            ReturnOfMonth::InsideOf(_)
        ));
    }

    #[test]
    fn an_annulment_ends_the_first_period() {
        let s = statuses(&[("2026-03-16", true), ("2026-04-10", false)], &[]);
        assert_eq!(periods(&s), ["16.03–10.04 (4)"]);
        let s = statuses(&[("2026-03-16", true), ("2026-03-25", false)], &[]);
        assert_eq!(periods(&s), ["16.03–25.03 (3)"]);
    }

    #[test]
    fn a_payer_registered_again_in_the_month_of_the_annulment_has_one_return_for_it() {
        let versions = [
            ("2026-01-01", true),
            ("2026-04-10", false),
            ("2026-04-20", true),
        ];
        assert_eq!(
            periods(&statuses(&versions, &[]))[..3],
            ["01.03–31.03 (3)", "01.04–30.04 (4)", "01.05–31.05 (5)"].map(String::from)
        );
        let versions = [
            ("2026-03-16", true),
            ("2026-04-10", false),
            ("2026-04-20", true),
        ];
        assert_eq!(
            periods(&statuses(&versions, &[]))[..2],
            ["16.03–30.04 (4)", "01.05–31.05 (5)"].map(String::from)
        );
    }

    #[test]
    fn the_first_return_of_each_registration() {
        let first = |s: &Statuses, key: &str| {
            let period = ending_in(s, d(key)).unwrap();
            first_return_in(s, &period)
        };
        let s = statuses(
            &[
                ("2026-03-16", true),
                ("2026-05-20", false),
                ("2026-07-01", true),
            ],
            &[],
        );
        assert_eq!(first(&s, "2026-04-01"), Some(d("2026-03-16")));
        assert_eq!(first(&s, "2026-05-01"), None);
        assert_eq!(first(&s, "2026-07-01"), Some(d("2026-07-01")));
        assert_eq!(first(&s, "2026-08-01"), None);
        let s = statuses(
            &[("2026-03-16", true)],
            &[("2026-03-16", FiledMonth::Apart)],
        );
        assert_eq!(first(&s, "2026-03-01"), Some(d("2026-03-16")));
        assert_eq!(first(&s, "2026-04-01"), None);
        let s = statuses(
            &[
                ("2026-01-01", true),
                ("2026-04-10", false),
                ("2026-04-20", true),
            ],
            &[],
        );
        assert_eq!(first(&s, "2026-04-01"), None);
    }
}
