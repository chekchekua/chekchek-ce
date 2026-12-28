//! «Ліміт доходу платника єдиного податку» `fop.limit_monitor` (п. 291.4 ПКУ): the cumulative
//! income by month against the limit of the group, the date of the excess.

use module_sdk_ledger::kernel::{Percent, Year};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRow as TypedRow, ReportRowValues};

use super::params::{BookMode, IncomeBookParams, YearParams, value_of};
use super::{nz, payer_line, read_year, typed_row, year_range};
use crate::model::rates::YearRates;
use crate::model::settings::INCOME_LIMIT_WARNING_PERCENT;
use crate::model::status::{Group, RateClass, Timeline};
use crate::model::visibility::for_single_tax;
use crate::queries::opening::{self, Opening};
use crate::queries::{income, limit};

/// A month of «Ліміт доходу».
#[derive(TypedRow, Debug, Clone, Default, PartialEq)]
struct LimitRow {
    #[column(label = "Місяць")]
    month: Option<String>,
    #[column(label = "Група")]
    group: Option<String>,
    #[column(label = "Дохід за місяць, грн")]
    income: Option<Amount>,
    #[column(label = "Дохід з початку року, грн")]
    cumulative: Option<Amount>,
    #[column(label = "Ліміт, грн")]
    limit: Option<Amount>,
    /// What is left of the limit at the end of the month: a state, 0,00 when used up.
    #[column(label = "Залишок ліміту, грн", state)]
    remaining: Option<Amount>,
    #[column(label = "Використано, %")]
    share: Option<String>,
    #[column(label = "Примітка")]
    note: Option<String>,
}

/// «Ліміт доходу» (п. 291.4 ПКУ): cumulative income by month against the limit of the group.
pub struct LimitMonitor;

impl LimitMonitor {
    /// Report code.
    pub const CODE: &'static str = "fop.limit_monitor";
}

impl Report for LimitMonitor {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(Self::CODE, "Ліміт доходу платника єдиного податку")
            .keywords(&[
                "ліміт доходу",
                "дохід ФОП",
                "дохід з початку року",
                "залишок ліміту",
            ])
            .params(YearParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, year) = read_year(params)?;
        let t = Timeline::load(ctx, &org)?;
        let rates = YearRates::load(ctx, year)?;
        let mut r = ReportResult::new(
            "Ліміт доходу платника єдиного податку",
            payer_line(ctx, &org, &t, year)?,
            LimitRow::columns(),
        );
        let (from, to) = year_range(year);
        let mut months = Months {
            ctx,
            org,
            year,
            timeline: &t,
            rates: &rates,
            rows: income::income_rows(ctx, &org, from, to)?,
            platform: limit::platform_income(ctx, &org, from, to)?,
            opening: opening::of_year(ctx, &org, year)?,
            warn_from: INCOME_LIMIT_WARNING_PERCENT.get(ctx)?,
            cumulative: Amount::ZERO,
            warned: false,
        };
        for period in year.first_period().through(year.last_period()) {
            let line = months.line(period)?;
            r.rows.push(months.with_drill(&line));
        }

        let st = limit::limit_state(ctx, &org, &t, &rates, year, to)?;
        if st.limit.is_some() {
            r.notices(limit::platform_income_notice(ctx, &org, to)?);
        }
        if let Some(d) = st.exceeded_on {
            let line = LimitRow {
                month: Some("Дата перевищення".into()),
                note: Some(format!(
                    "{}; обов'язковий перехід з {}",
                    d.format("%d.%m.%Y"),
                    st.transition_on
                        .map(|t| t.format("%d.%m.%Y").to_string())
                        // saturate: no transition shows blank
                        .unwrap_or_default()
                )),
                ..Default::default()
            };
            r.rows.push(typed_row(0, &line).style(RowStyle::Total));
        }
        r.totals = typed_row(
            0,
            &LimitRow {
                cumulative: Some(months.cumulative),
                ..Default::default()
            },
        )
        .cells;
        Ok(r)
    }
}

/// The months of the report, counted one after another from the start of the year.
struct Months<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: Id,
    year: Year,
    timeline: &'a Timeline,
    rates: &'a YearRates,
    rows: Vec<StoredMovement>,
    /// The income through digital platforms received not as an entrepreneur: it counts toward the
    /// limit and is not in the book (п. 292.17 ПКУ).
    platform: Vec<(Date, Amount)>,
    /// The income before the start of accounting (document «Вступні дані єдиного податку»).
    opening: Option<Opening>,
    warn_from: Percent,
    /// The income since the start of the year.
    cumulative: Amount,
    /// The remark on the approaching limit is given once.
    warned: bool,
}

impl Months<'_, '_> {
    fn line(&mut self, period: Period) -> Result<LimitRow> {
        let platform = self.platform_of(period);
        let income = self.income_of(period)? + platform;
        self.cumulative += income;
        let group = self.group_in(period);
        let mut line = LimitRow {
            month: Some(period.label_ua()),
            // saturate: a month without a status shows blank
            group: Some(group.map(|g| g.number().to_string()).unwrap_or_default()),
            income: nz(income),
            cumulative: nz(self.cumulative),
            note: (!platform.is_zero()).then(|| {
                format!(
                    "у т. ч. через цифрові платформи не як підприємець — {} грн (не в книзі доходів)",
                    module_sdk_ledger::format::amount(platform)
                )
            }),
            ..Default::default()
        };

        // The limit of the year (in 2023, after the 2 % regime, it is proportional, пп. 9-1.4.3).
        let limit = match group {
            Some(g) => {
                limit::group_limit(self.ctx, &self.org, self.timeline, self.rates, g, self.year)?
            }
            None => None,
        };
        if let Some(limit) = limit {
            self.compare(&mut line, limit);
        }
        Ok(line)
    }

    /// The group of the month: of its last day, or else of its first; before the start of
    /// accounting, the group on the day of the start.
    fn group_in(&self, period: Period) -> Option<Group> {
        let t = self.timeline;
        t.single_on(period.last_day())
            .or(t.single_on(period.first_day()))
            .or_else(|| {
                self.opening
                    .as_ref()
                    .filter(|o| o.start > period.last_day())
                    .and_then(|o| t.single_on(o.start))
            })
            .and_then(|s| s.value().group)
    }

    /// The income of the month that counts toward the limit.
    fn income_of(&self, period: Period) -> Result<Amount> {
        let mut income = Amount::ZERO;
        for m in self.rows.iter().filter(|m| period.contains(m.moment.date)) {
            // Under пп. 9-1.4.1 п. 9-1 підрозд. 8 розд. XX ПКУ the income of the 2 % regime
            // does not count toward the limit.
            if income::record(m)?.rate_class == Some(RateClass::R2) {
                continue;
            }
            // A refund of an advance of an earlier year does not count in this year.
            income += income::year_signed_income(m, self.year)?;
        }

        // saturate: with no opening data, there is nothing before the books
        let before_books = self.opening.as_ref().map_or(Amount::ZERO, |o| {
            o.income_between(period.first_day(), period.last_day())
        });
        Ok(income + before_books)
    }

    /// The income through digital platforms of the month ([`limit::platform_income`]).
    fn platform_of(&self, period: Period) -> Amount {
        self.platform
            .iter()
            .filter(|(date, _)| period.contains(*date))
            .fold(Amount::ZERO, |sum, (_, amount)| sum + *amount)
    }

    /// How much of the limit is used and left, with a remark when it is exceeded or near.
    fn compare(&mut self, line: &mut LimitRow, limit: Amount) {
        let share = limit::share_of(self.cumulative, limit);
        line.limit = nz(limit);
        line.remaining = Some(limit - self.cumulative);
        line.share = Some(share.value().to_string().replace('.', ","));
        let state = if self.cumulative > limit {
            "ліміт перевищено (п. 293.4 ПКУ)".to_string()
        } else if share >= self.warn_from && !self.warned {
            self.warned = true;
            format!("використано понад {} %", self.warn_from.value().normalize())
        } else {
            return;
        };
        line.note = Some(match line.note.take() {
            Some(platform) => format!("{state}; {platform}"),
            None => state,
        });
    }

    /// The row of the month; its income opens the income book by days.
    fn with_drill(&self, line: &LimitRow) -> ReportRow {
        let book = IncomeBookParams {
            year: YearParams::of(self.org, self.year),
            mode: Some(BookMode::Daily),
        };
        typed_row(0, line).drill(
            LimitRow::F.income.name(),
            Drill::report(super::IncomeBook::CODE, value_of(&book)),
        )
    }
}

/// Where the report appears in the menu, in order. Registered with the report as `Menu::place`: the
/// metadata do not place the type.
pub(crate) fn placements() -> [Placement; 1] {
    [Placement::new("main", "reports", 60)
        .label("Ліміт доходу")
        .visible(for_single_tax())]
}
