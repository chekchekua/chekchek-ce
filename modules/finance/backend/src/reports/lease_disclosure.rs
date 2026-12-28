//! «Розкриття інформації про оренду» (`finance.lease_disclosure`): the minimum lease payments of
//! finance leases and their present value by term (up to 1 year, 1–5 years, over 5 years; the bands
//! of НП(С)БО 14 розд. V п. 1 пп. 2) and the future finance cost.

use crate::model::norms::{LEASE_BAND_LONG_MONTHS, LEASE_BAND_SHORT_MONTHS};
use chrono::Months;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, Exact, FxRate, Rounding};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    FieldEnum, FieldSet, Ref, ReportParams, ReportRow, ReportRowValues, ReportTotals,
};

use super::read_params;
use crate::domain::interest::monthly_rate;
use crate::model::SECTION;
use crate::model::at::At;
use crate::model::contract;
use crate::model::fin_kind::FinKind;
use crate::queries::accrual;
use crate::queries::balances::debt;
use crate::queries::timeline::Timeline;
use crate::registers::DebtPart;
use crate::rules::notices::FinanceNotice;

/// Code of the report.
pub const LEASE_DISCLOSURE: &str = "finance.lease_disclosure";

pub struct LeaseDisclosure;

/// Terms of the disclosure: up to 1 year, from 1 to 5 years, over 5 years after the date
/// (НП(С)БО 14 розд. V п. 1 пп. 2).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    #[value(code = "up_to_1y", label = "До одного року")]
    UpToOneYear,
    #[value(code = "1y_5y", label = "Від одного до п'яти років")]
    OneToFiveYears,
    #[value(code = "over_5y", label = "Понад п'ять років")]
    OverFiveYears,
}

/// The bands of the disclosure: `(code, label)`.
pub const BANDS: &[(&str, &str)] = Band::OPTIONS;

/// The disclosure parameters: the organization and a balance date.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct DisclosureParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату балансу")]
    pub date: Date,
}

/// The disclosure columns: one band of a lease, in hryvnias.
#[derive(ReportRow, Debug, Clone, PartialEq)]
pub struct DisclosureRow {
    #[column(label = "Договір")]
    pub contract: String,
    #[column(label = "Строк (код)")]
    pub band: String,
    #[column(label = "Строк")]
    pub band_label: String,
    #[column(label = "Мінімальні орендні платежі")]
    pub payments: Amount,
    #[column(label = "Теперішня вартість на дату балансу")]
    pub present_value: Amount,
    #[column(label = "Фінансові витрати майбутніх періодів")]
    pub finance_cost: Amount,
}

/// The totals of the disclosure (hryvnias: the currency leases at the rate of the date).
#[derive(ReportTotals, Debug, Clone, PartialEq)]
#[totals(of = DisclosureRow)]
pub struct DisclosureTotals {
    pub payments: Amount,
    pub present_value: Amount,
    pub finance_cost: Amount,
}

impl Report for LeaseDisclosure {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(LEASE_DISCLOSURE, "Розкриття інформації про оренду")
            // Lease accounting by a lessee or a lessor follows НП(С)БО 14. A ФОП keeps no
            // accounting (Закон № 996-XIV ст. 2 ч. 1), so the menu does not offer the report to a
            // ФОП; `meta.sections {all}` still lists it.
            .params(DisclosureParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: DisclosureParams = read_params(params)?;
        let (org, date) = (p.org.id(), p.date);
        let bounds = BandBounds::on(ctx, date)?;
        let mut r = ReportResult::new(
            "Розкриття інформації про оренду",
            format!(
                "Фінансова оренда в орендаря на {} (НП(С)БО 14, розд. V)",
                kernel::format_date_ua(date)
            ),
            DisclosureRow::columns(),
        );
        let f = DisclosureRow::F;
        let (mut payments, mut present_value) = (Amount::ZERO, Amount::ZERO);
        let mut foreign: Vec<String> = Vec::new();
        for c in contract::of_org(ctx, &org)? {
            if c.kind != FinKind::LeaseInFinance {
                continue;
            }
            let lease = Lease::load(ctx, &c, date)?;
            let bands = lease.bands(&bounds)?;
            // The notes are in hryvnias (Закон № 996-XIV ст. 5; НП(С)БО 1 розд. II п. 1). A lease
            // liability in a foreign currency is a monetary item, so its payments and present value
            // are shown at the NBU rate of the balance date (НП(С)БО 21 п. 7 пп. «а»), never added
            // to hryvnias as they are. The balance date rate applies to these two only: the cost of
            // the object, its depreciation and the expenses of the period stay at the rate of the
            // operation (НП(С)БО 21 п. 7 пп. «б», п. 5).
            let fx = c.rate_on(ctx, date)?;
            if c.is_foreign() {
                foreign.push(format!(
                    "{} — {} за курсом {}",
                    c.name,
                    c.currency(),
                    fx.rate()
                        .decimal()
                        .normalize()
                        .to_string()
                        .replace('.', ",")
                ));
            }
            for shown in lease.in_hryvnias(bands, fx)? {
                payments += shown.payments;
                present_value += shown.present_value;
                r.rows.push(
                    ReportRow::new(0)
                        .cell(f.contract.name(), &c.name)
                        .cell(f.band.name(), shown.band.code())
                        .cell(f.band_label.name(), shown.band.label())
                        .amount(f.payments.name(), shown.payments)
                        .amount(f.present_value.name(), shown.present_value)
                        .amount(f.finance_cost.name(), shown.payments - shown.present_value),
                );
            }
        }
        if !foreign.is_empty() {
            r.notice(Notice::new(
                FinanceNotice::LeaseDisclosureCurrencyRate,
                format!(
                    "Договори в іноземній валюті — у гривні за курсом НБУ на {} (НП(С)БО 21 п. 7 пп. «а»): {}.",
                    kernel::format_date_ua(date),
                    foreign.join("; ")
                ),
            ));
        }
        r.set_totals(&DisclosureTotals {
            payments,
            present_value,
            finance_cost: payments - present_value,
        });
        Ok(r)
    }
}

/// The last days of the bands «до одного року» and «від одного до п'яти років» (НП(С)БО 14 розд. V
/// п. 1 пп. 2), norms taken on the balance date.
struct BandBounds {
    short: Date,
    long: Date,
}

impl BandBounds {
    fn on(ctx: &ReadCtx<'_>, date: Date) -> Result<BandBounds> {
        // saturate: the last representable date has no months after it
        let after = |months: u32| date.checked_add_months(Months::new(months)).unwrap_or(date);
        Ok(BandBounds {
            short: after(LEASE_BAND_SHORT_MONTHS.on(ctx, date)?),
            long: after(LEASE_BAND_LONG_MONTHS.on(ctx, date)?),
        })
    }

    fn of(&self, payment: Date) -> Band {
        if payment <= self.short {
            Band::UpToOneYear
        } else if payment <= self.long {
            Band::OneToFiveYears
        } else {
            Band::OverFiveYears
        }
    }
}

/// The payments of a lease in a band and their present value, in the currency of the contract; the
/// present value is not rounded.
struct BandValue {
    band: Band,
    payments: Amount,
    present_value: Exact,
}

/// The same in hryvnias, as the row shows it.
struct ShownBand {
    band: Band,
    payments: Amount,
    present_value: Amount,
}

/// A finance lease on the balance date.
struct Lease<'a> {
    contract: &'a contract::FinContract,
    date: Date,
    timeline: Timeline,
    /// The liability on the date: the principal with the interest accrued up to it, including the
    /// interest that the month closing has not posted yet.
    carrying: CurAmount,
}

impl<'a> Lease<'a> {
    fn load(ctx: &ReadCtx<'_>, c: &'a contract::FinContract, date: Date) -> Result<Lease<'a>> {
        let at = At::end_of(date);
        let timeline = Timeline::load(ctx, c, at)?;
        let principal = debt(ctx, c, DebtPart::Principal, at)?.owed();
        let interest = debt(ctx, c, DebtPart::Interest, at)?.owed();
        let unaccrued: Amount = accrual::pending(ctx, c, &timeline, date, at)?
            .iter()
            .map(|p| p.amount)
            .sum();
        let carrying = principal
            .checked_add(interest)?
            .checked_add(c.cur(unaccrued))?;
        Ok(Lease {
            contract: c,
            date,
            timeline,
            carrying,
        })
    }

    /// НП(С)БО 14 розд. V п. 1 пп. 2: the payments and their present value «на дату балансу», by
    /// term. The k-th payment after the date is discounted by (1 + i)^k at the implicit monthly rate
    /// to the start of the interest period the date falls in, then grown to the date by
    /// (1 + i × e/D), where e/D is the share of the period passed, as interest for part of a period
    /// is accrued (`Timeline::period_target`); on a payment day nothing is grown.
    fn bands(&self, bounds: &BandBounds) -> Result<Vec<BandValue>> {
        let monthly = monthly_rate(self.contract.terms.rate);
        let one = Exact::from(Amount::from_int(1));
        let mut factor = one + monthly * elapsed_share(&self.timeline, self.date)?;
        let mut bands: Vec<BandValue> = Vec::new();
        for row in self.timeline.rows.iter().filter(|r| r.date > self.date) {
            factor = factor.checked_div(one + monthly).ok_or_else(|| {
                Error::internal("розкриття оренди: коефіцієнт дисконтування платежу")
            })?;
            let band = bounds.of(row.date);
            let value = Exact::from(row.total) * factor;
            match bands.last_mut() {
                Some(last) if last.band == band => {
                    last.payments += row.total;
                    last.present_value += value;
                }
                _ => bands.push(BandValue {
                    band,
                    payments: row.total,
                    present_value: value,
                }),
            }
        }
        Ok(bands)
    }

    /// The bands at the rate of the balance date. The present value of the last band takes the rest
    /// of the liability at the date, so the bands add up to the balance sheet (531, 611 and 684) to
    /// the kopeck (absorbing the rounding of the schedule and of the accrual).
    fn in_hryvnias(&self, bands: Vec<BandValue>, fx: FxRate) -> Result<Vec<ShownBand>> {
        let carrying = fx.convert(self.carrying)?;
        let count = bands.len();
        let mut shown = Vec::with_capacity(count);
        let mut before = Amount::ZERO;
        for (k, value) in bands.into_iter().enumerate() {
            let present_value = if k + 1 == count && carrying.is_positive() {
                carrying - before
            } else {
                // Rounded once, after the conversion.
                (value.present_value * Exact::from(fx.rate())).round(Rounding::Kopeck)
            };
            before += present_value;
            shown.push(ShownBand {
                band: value.band,
                payments: fx.convert(self.contract.cur(value.payments))?,
                present_value,
            });
        }
        Ok(shown)
    }
}

/// The share of the interest period of the first payment after `date` that has passed by the
/// end of `date`: the days from the start of the period through the date over the days of the
/// period — the proportion the interest of a part of a period is accrued by
/// (`Timeline::period_target`). Zero when the period starts after the date (the date is a
/// payment day) or there is no payment after it.
fn elapsed_share(tl: &Timeline, date: Date) -> Result<Exact> {
    let period = tl
        .next_row(date)
        .and_then(|next| tl.periods.iter().find(|p| p.payment == Some(next.date)));
    let Some((start, end)) = period.and_then(|p| p.end.map(|end| (p.start, end))) else {
        return Ok(Exact::ZERO);
    };
    let all = (end - start).num_days();
    if all <= 0 {
        return Ok(Exact::ZERO);
    }
    let passed = ((date - start).num_days() + 1).clamp(0, all);
    Exact::from(Amount::from_int(passed))
        .checked_div(Exact::from(Amount::from_int(all)))
        .ok_or_else(|| Error::internal("розкриття оренди: частка процентного періоду"))
}

/// Where the report appears in the menu, in order. Registered with the report as `Menu::place`: the
/// metadata do not place the type.
pub(crate) fn placements() -> [Placement; 1] {
    [Placement::new(SECTION, "reports", 230).visible(Visibility::legal_entity())]
}
