//! The share of the qualified income of a resident of Дія Сіті (Закон № 1667-IX,
//! zakon.rada.gov.ua/laws/show/1667-20):
//!
//! * п. 4 ч. 1 ст. 5 — the qualified income of the first three calendar months and of every
//!   following calendar year is «не менш як 90 відсотків» of the total income (parameter
//!   `payroll.diia_min_qualified_share`);
//! * п. 3 ч. 1 ст. 1 — «загальний дохід» is the net revenue from the sale of products (goods,
//!   works, services) and the other operating income in the form of royalties not included in the
//!   net revenue;
//! * п. 5 ч. 1 ст. 1 — «кваліфікований дохід» is the same net revenue and royalties «отриманих у
//!   результаті здійснення видів діяльності, передбачених частиною четвертою статті 5»; ч. 2 ст. 1
//!   takes the net revenue in the meaning of Закон № 996-XIV and the royalty in that of ПКУ
//!   (пп. 14.1.225).
//!
//! From the books: the net revenue is the turnover of 70 by the subconto «Номенклатура», without
//! the closing to 79 (701–703 credit less the debit, that is VAT and excise, and 704); this is the
//! line 2000 of the form 2. The royalties are the credit turnover of 719 less the debit, by the
//! income items marked as royalties. The kind of activity is data: the field [`ACTIVITY_FIELD`] of
//! the item and of the income item. It is that of the subject of the sale, so it belongs to the
//! item; a sale line without it is not qualified and is named in a notice. Not counted at all are
//! the other operating income (71x except royalties), the financial and other income (72x–74x) and
//! the exchange differences (714).
//!
//! The months of the period before the start of the books ([`super::before_books`]) are a part of
//! the total income as well. Their turnovers come from the document «Обороти до початку обліку» by
//! the same rule. An income of theirs without the kind of activity is not known to be qualified or
//! not, so with it, or without the turnovers, the share is not determined
//! ([`ShareVerdict::Open`]).

use std::collections::BTreeMap;

use crate::payroll::model::norms as keys;
use crate::payroll::queries::diia::before_books::{BeforeBooks, IncomeBefore, before_books};
use chrono::NaiveDate;
use module_sdk_ledger::gl::{CorrDetailRow, CorrQuery};
use module_sdk_ledger::kernel::{Exact, Percent, Rounding, Share};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, TypedRow};
use module_sdk_ledger::year_frame::PreStartData;

/// The field of the item and of the income item «Дія Сіті: вид діяльності» (ч. 4 ст. 5 Закону
/// № 1667-IX), added by the extensions of the area ([`DiiaActivityOfItem`],
/// [`DiiaActivityOfIncomeItem`]).
pub const ACTIVITY_FIELD: &str = DiiaActivityOfItem::F.diia_activity.name();
/// The value «not a kind of activity of ч. 4 ст. 5».
pub const NOT_QUALIFIED: &str = "NOT_QUALIFIED";
/// The legislation norm for the minimum share (п. 4 ч. 1 ст. 5), as a fraction: 0,9.
pub const MIN_SHARE_NORM: &str = keys::DIIA_MIN_QUALIFIED_SHARE.code();

/// The kinds of activity of ч. 4 ст. 5 Закону № 1667-IX (п. 1–12) and «не кваліфікований».
pub const DIIA_ACTIVITIES: &[(&str, &str)] = &[
    (
        "IT_PROGRAMMING",
        "п. 1: комп'ютерне програмування, консультування з питань інформатизації, керування комп'ютерним устаткованням",
    ),
    (
        "SOFTWARE_PUBLISHING",
        "п. 2: видання комп'ютерних ігор та іншого програмного забезпечення, надання майнових прав на нього",
    ),
    (
        "ONLINE_SOFTWARE",
        "п. 3: надання програмних продуктів, зокрема ігор, у режимі «онлайн»",
    ),
    (
        "IT_EDUCATION",
        "п. 4: освітня діяльність у галузі інформаційних технологій",
    ),
    (
        "DATA_PROCESSING",
        "п. 5: оброблення даних (крім надання інфраструктури для оброблення даних)",
    ),
    (
        "RESEARCH",
        "п. 6: дослідження та експериментальні розробки у сфері природничих і технічних наук",
    ),
    (
        "SOFTWARE_MARKETING",
        "п. 7: маркетингові кампанії й рекламні послуги з використанням програмного забезпечення",
    ),
    (
        "ESPORTS",
        "п. 8: організація кіберспортивних змагань, кіберспортивні команди й центри",
    ),
    (
        "VIRTUAL_ASSETS",
        "п. 9: послуги, пов'язані з обігом віртуальних активів",
    ),
    ("CYBERSECURITY", "п. 10: забезпечення кібербезпеки"),
    (
        "ROBOTICS",
        "п. 11: проєктування, дослідження, тестування технологій і пристроїв робототехніки",
    ),
    (
        "CMU_OTHER",
        "п. 12: інші види діяльності, визначені Кабінетом Міністрів України",
    ),
    (
        NOT_QUALIFIED,
        "Не кваліфікований (не вид діяльності ч. 4 ст. 5)",
    ),
];

/// The label of a kind of activity, or `None` for an unknown code.
pub fn activity_label(code: &str) -> Option<&'static str> {
    DIIA_ACTIVITIES
        .iter()
        .find(|(c, _)| *c == code)
        .map(|(_, l)| *l)
}

/// Whether a kind of activity is qualified (one of ч. 4 ст. 5).
pub fn is_qualified(code: &str) -> bool {
    code != NOT_QUALIFIED && activity_label(code).is_some()
}

/// The field [`ACTIVITY_FIELD`] of the core items (the subject of a sale; the extension
/// `crate::payroll::extensions::item`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct DiiaActivityOfItem {
    // protected: only the reports on the share of qualified income read it (`qualified_share` —
    // «Частка кваліфікованого доходу», the annual report for Мінцифри and its print) and the
    // warnings of the card. No posting and no payroll tax reads it (the `card_classes::` test with
    // the field filled on every item shows no difference).
    #[field(
        protected,
        label = "Дія Сіті: вид діяльності",
        ctor = enumeration(DIIA_ACTIVITIES),
        meta = |f: module_sdk_ledger::meta::FieldMeta| f.applies(module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::DiiaCityResident)),
        hint = "Для резидента Дія Сіті: чи дохід від реалізації — кваліфікований (ч. 4 ст. 5 Закону № 1667-IX); частка кваліфікованого доходу — не менше 90 % (п. 4 ч. 1 ст. 5)",
        facet = "Податки"
    )]
    pub diia_activity: Option<String>,
}

/// The field [`ACTIVITY_FIELD`] of the core income items (a royalty on 719; the extension
/// `crate::payroll::extensions::income_item`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct DiiaActivityOfIncomeItem {
    #[field(
        label = "Дія Сіті: роялті від виду діяльності",
        ctor = enumeration(DIIA_ACTIVITIES),
        hint = "Лише для статті роялті (пп. 14.1.225 ПКУ) на 719: роялті входить у загальний дохід резидента Дія Сіті, а якщо вид діяльності — з ч. 4 ст. 5 Закону № 1667-IX, то і в кваліфікований (ст. 1 ч. 1 п. 3, 5). Порожньо — стаття не роялті"
    )]
    pub diia_activity: Option<String>,
}

/// What is known of the kind of activity of an income.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum IncomeKind {
    /// The code from [`DIIA_ACTIVITIES`].
    Activity(String),
    /// Sold in the books without the kind of activity: not qualified, with a notice.
    Unmarked,
    /// Before the start of the books without the kind of activity: not known.
    BeforeBooks,
}

/// The income of one kind of activity (or of the lines without a kind).
#[derive(Debug, Clone, PartialEq)]
pub struct ActivityIncome {
    pub kind: IncomeKind,
    /// The net revenue (70x without VAT and the closing to 79).
    pub revenue: Amount,
    /// The royalties on 719.
    pub royalty: Amount,
}

impl ActivityIncome {
    pub fn total(&self) -> Amount {
        self.revenue + self.royalty
    }

    /// Whether the income is qualified, or `None` if it is not known.
    pub fn qualified(&self) -> Option<bool> {
        match &self.kind {
            IncomeKind::Activity(code) => Some(is_qualified(code)),
            IncomeKind::Unmarked => Some(false),
            IncomeKind::BeforeBooks => None,
        }
    }

    pub fn label(&self) -> String {
        match &self.kind {
            // saturate: an optional value that was not entered means none (0 / empty), as the form
            // shows it
            IncomeKind::Activity(code) => activity_label(code).unwrap_or(code).to_string(),
            IncomeKind::Unmarked => {
                "Вид діяльності не вказано (вважається не кваліфікованим)".into()
            }
            IncomeKind::BeforeBooks => {
                "Дохід до початку обліку без виду діяльності (чи кваліфікований — не визначено)"
                    .into()
            }
        }
    }

    /// The place of the line: the order of [`DIIA_ACTIVITIES`], then the lines without a kind.
    fn order(&self) -> usize {
        match &self.kind {
            IncomeKind::Activity(code) => DIIA_ACTIVITIES
                .iter()
                .position(|(x, _)| x == code)
                // saturate: an optional value that was not entered means none (0 / empty), as the
                // form shows it
                .unwrap_or(DIIA_ACTIVITIES.len()),
            IncomeKind::Unmarked => DIIA_ACTIVITIES.len(),
            IncomeKind::BeforeBooks => DIIA_ACTIVITIES.len() + 1,
        }
    }
}

/// What the program says about the requirement for the share.
#[derive(Debug, Clone, PartialEq)]
pub enum ShareVerdict {
    /// The share in percent, rounded to hundredths (the report form has «___,__ відсотків»), and
    /// whether the requirement is met.
    Known { share: Percent, met: bool },
    /// There is no total income.
    NoIncome,
    /// The income of these days before the start of the books is not known in full: the share is
    /// not determined.
    Open(BeforeBooks),
}

/// The share of the qualified income of a period.
#[derive(Debug, Clone, PartialEq)]
pub struct QualifiedShare {
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// By kind of activity in the order of [`DIIA_ACTIVITIES`], the lines without a kind last.
    pub lines: Vec<ActivityIncome>,
    /// The income known to be qualified.
    pub qualified: Amount,
    pub total: Amount,
    pub verdict: ShareVerdict,
    /// The minimum share (90 %, `payroll.diia_min_qualified_share`).
    pub min_share: Share,
    /// The items sold without the kind of activity.
    pub unmarked: Vec<String>,
    /// What the income before the start of the books has instead of an item with the kind of activity.
    pub undetermined: Vec<String>,
}

/// The share of the qualified income of an organization from `from` to `to`.
pub fn qualified_share(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<QualifiedShare> {
    let mut income = Income::default();
    income.add_sales(ctx, org, (from, to))?;
    income.add_royalties(ctx, org, (from, to))?;
    let mut before = before_books(ctx, org, from, to)?;
    if let Some(IncomeBefore::Entered(data)) = before.as_ref().map(|b| &b.income) {
        income.add_before_books(ctx, data)?;
        // Every kind of activity is known: the days before the books are as those in the books.
        before = before.filter(|_| !income.undetermined.is_empty());
    }

    let mut lines: Vec<ActivityIncome> = income.by_kind.into_values().collect();
    lines.sort_by_key(ActivityIncome::order);
    let total: Amount = lines.iter().map(ActivityIncome::total).sum();
    let qualified: Amount = lines
        .iter()
        .filter(|l| l.qualified() == Some(true))
        .map(ActivityIncome::total)
        .sum();

    // Before 01.01.2022 there is no regime of Дія Сіті: the norm is not in force.
    let min_share = keys::DIIA_MIN_QUALIFIED_SHARE
        .on(ctx, from)?
        .ok_or_else(|| Error::business(keys::DIIA_BEFORE_2022))?;
    let verdict = match before {
        Some(days) => ShareVerdict::Open(days),
        None => verdict_of(qualified, total, min_share),
    };

    Ok(QualifiedShare {
        from,
        to,
        lines,
        qualified,
        total,
        verdict,
        min_share,
        unmarked: sorted(income.unmarked),
        undetermined: sorted(income.undetermined),
    })
}

/// The share of an income known in full against the minimum.
fn verdict_of(qualified: Amount, total: Amount, min_share: Share) -> ShareVerdict {
    if !total.is_positive() {
        return ShareVerdict::NoIncome;
    }
    ShareVerdict::Known {
        // The percent to the hundredths, a half away from zero (the form: «___,__ відсотків»).
        share: Percent::new(
            Rounding::Kopeck
                .apply(qualified.decimal() * Percent::HUNDRED.value() / total.decimal()),
        ),
        // The requirement is compared on the exact share, the rounding is of the form only.
        met: qualified.exact() >= total.exact() * Exact::new(min_share.value()),
    }
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    names.dedup();
    names
}

/// The turnover of an income account but for its closing to the financial results.
fn revenue(r: &CorrDetailRow) -> Amount {
    if r.corr
        .starts_with(module_sdk_ledger::acc::FINANCIAL_RESULTS.code())
    {
        Amount::ZERO
    } else {
        r.cr - r.dr
    }
}

/// The subject of a sale: the kind of activity of the item, or the name to show without it.
#[derive(Debug, Clone)]
enum Subject {
    Activity(String),
    NoActivity { name: String },
}

/// The income collected by its kind, with the names of what has no kind of activity.
#[derive(Default)]
struct Income {
    by_kind: BTreeMap<IncomeKind, ActivityIncome>,
    unmarked: Vec<String>,
    undetermined: Vec<String>,
    subjects: BTreeMap<Option<Id>, Subject>,
}

impl Income {
    fn line(&mut self, kind: IncomeKind) -> &mut ActivityIncome {
        self.by_kind
            .entry(kind.clone())
            .or_insert_with(|| ActivityIncome {
                kind,
                revenue: Amount::ZERO,
                royalty: Amount::ZERO,
            })
    }

    /// The subject of a sale by the first subconto of 70.
    fn subject(&mut self, ctx: &ReadCtx<'_>, id: Option<Id>) -> Result<Subject> {
        if let Some(known) = self.subjects.get(&id) {
            return Ok(known.clone());
        }
        let item = match id {
            Some(id) => ctx.catalog_item_opt(&id)?,
            None => None,
        };
        let code = item
            .as_ref()
            .map(|i| i.data.text_at(DiiaActivityOfItem::F.diia_activity))
            .transpose()?
            .filter(|c| !c.is_empty());
        let subject = match (code, item) {
            (Some(code), _) => Subject::Activity(code),
            (None, Some(item)) => Subject::NoActivity { name: item.name },
            (None, None) => Subject::NoActivity {
                name: "рядки без номенклатури".into(),
            },
        };
        self.subjects.insert(id, subject.clone());
        Ok(subject)
    }

    /// The sales revenue of the books by the kind of the activity of the item sold.
    fn add_sales(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        (from, to): (NaiveDate, NaiveDate),
    ) -> Result<()> {
        let account = module_sdk_ledger::acc::SALES_REVENUE.code();
        if ctx.account(account)?.is_none() {
            return Ok(());
        }
        let query = CorrQuery::new(account, from, to).by_subconto(1);
        for r in ctx.corr_turnovers_by_subconto(org, &query)? {
            let v = revenue(&r);
            if v.is_zero() {
                continue;
            }
            let kind = match self.subject(ctx, item_of(r.sub[0].as_deref())?)? {
                Subject::Activity(code) => IncomeKind::Activity(code),
                Subject::NoActivity { name } => {
                    self.unmarked.push(name);
                    IncomeKind::Unmarked
                }
            };
            self.line(kind).revenue += v;
        }
        Ok(())
    }

    /// The royalties of the books by the kind of the activity of the income item.
    fn add_royalties(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        (from, to): (NaiveDate, NaiveDate),
    ) -> Result<()> {
        let account = module_sdk_ledger::acc::OTHER_OPERATING_INCOME_ITEMS.code();
        if ctx.account(account)?.is_none() {
            return Ok(());
        }
        let query = CorrQuery::new(account, from, to).by_subconto(1);
        for r in ctx.corr_turnovers_by_subconto(org, &query)? {
            self.add_royalty(ctx, r.sub[0].as_deref(), revenue(&r))?;
        }
        Ok(())
    }

    fn add_royalty(&mut self, ctx: &ReadCtx<'_>, sub: Option<&str>, v: Amount) -> Result<()> {
        let Some(item) = item_of(sub)? else {
            return Ok(());
        };
        let code = ctx
            .catalog_item_opt(&item)?
            .map(|i| i.data.text_at(DiiaActivityOfIncomeItem::F.diia_activity))
            .transpose()?
            .filter(|c| !c.is_empty());
        // An income item without the field is not a royalty.
        if let Some(code) = code.filter(|_| !v.is_zero()) {
            self.line(IncomeKind::Activity(code)).royalty += v;
        }
        Ok(())
    }

    /// The turnovers «до початку обліку»: they have no corresponding accounts and no closing to 79,
    /// so the net revenue of an item is Кт − Дт of 70.
    fn add_before_books(&mut self, ctx: &ReadCtx<'_>, data: &PreStartData) -> Result<()> {
        let mut sales: BTreeMap<Option<Id>, Amount> = BTreeMap::new();
        for t in &data.turnovers {
            let (sub, net) = (t.subs[0].as_deref(), t.cr - t.dr);
            if t.account
                .starts_with(module_sdk_ledger::acc::SALES_REVENUE.code())
            {
                *sales.entry(item_of(sub)?).or_insert(Amount::ZERO) += net;
            } else if t
                .account
                .starts_with(module_sdk_ledger::acc::OTHER_OPERATING_INCOME_ITEMS.code())
            {
                self.add_royalty(ctx, sub, net)?;
            }
        }

        for (item, net) in sales.into_iter().filter(|(_, net)| !net.is_zero()) {
            let kind = match self.subject(ctx, item)? {
                Subject::Activity(code) => IncomeKind::Activity(code),
                Subject::NoActivity { name } => {
                    self.undetermined.push(name);
                    IncomeKind::BeforeBooks
                }
            };
            self.line(kind).revenue += net;
        }
        Ok(())
    }
}

/// The catalog item of the first subconto of an income account.
fn item_of(sub: Option<&str>) -> Result<Option<Id>> {
    module_sdk_ledger::stored_id(sub, "аналітика рахунку доходу проводки")
}
