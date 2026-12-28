//! `fop.status.get {org, date?}` — the tax status of a single tax payer on a date
//!  with the use of the income limit (п. 291.4 ПКУ).

use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::ErrorCode;
use module_sdk_ledger::verdict::escalation;
use schemars::JsonSchema;
use serde::Serialize;

use crate::model::rates::YearRates;
use crate::model::status::Timeline;
use crate::queries::council_rate::EarlierRate;
use crate::queries::limit::{self, LimitState};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct StatusInput {
        org: ["required", "uuid"],
        date: ["date"],
    }
}

/// The tax status on a date.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "FopStatus")]
pub struct StatusOutput {
    pub date: Date,
    /// `false` if there is no status on the date (not a payer, before registration, after
    /// termination).
    pub payer: bool,
    /// `SINGLE` (the single tax) or `GENERAL` (the general system).
    pub system: Option<String>,
    /// The group of the single tax: 1, 2 or 3.
    pub group: Option<u8>,
    /// The rate of the 3rd group: `WITH_VAT` (with the VAT paid separately) or `WITHOUT_VAT`.
    pub rate: Option<String>,
    pub vat_payer: bool,
    /// The monthly rate of groups 1–2 set by the local council.
    pub fixed_rate: Option<Amount>,
    /// Why the monthly rate must be checked: it was entered in an earlier year.
    pub fixed_rate_note: Option<String>,
    /// The status in words.
    pub label: Option<String>,
    /// The date the status is valid from.
    pub valid_from: Option<Date>,
    /// The document «Податковий статус».
    pub document: Option<Id>,
    /// The use of the income limit (a single tax payer only).
    pub limit: Option<LimitState>,
}

pub struct StatusGet;

impl Query for StatusGet {
    const NAME: &'static str = "fop.status.get";
    /// The status and the limit of the payer are one screen: the right of the report «Ліміт доходу
    /// платника єдиного податку».
    const ACCESS: Access = Access::report_of("fop.limit_monitor");
    const DESCRIPTION: &'static str =
        "Податковий статус платника єдиного податку на дату і використання ліміту доходу";
    /// No such organization (1004).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound];
    /// The answer remembered (M3 Memo, [`super::kept`]); a computation only when it must be
    /// computed again.
    type Speed = module_sdk_ledger::usecase::FastOrComputes;
    type Input = StatusInput;
    /// [`StatusOutput`] as kept.
    type Output = Value;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<StatusOutput>()
    }

    fn execute<'c>(
        &self,
        input: StatusInput,
        phase: &'c module_sdk_ledger::usecase::Phase<'c>,
    ) -> Result<module_sdk_ledger::usecase::FastOrComputesAnswer<Value>> {
        escalation::fast_or_computes(phase, |ctx| {
            super::require_org(ctx, &input.org)?;
            let date = input
                .date
                .map(Valid::into_inner)
                .unwrap_or_else(|| ctx.today());
            super::kept::status(ctx, &input.org, date)
        })
    }
}

/// The status of `org` on `date` and the use of its limit (the answer of `fop.status.get`).
pub(crate) fn status_on(ctx: &ReadCtx<'_>, org: &Id, date: Date) -> Result<StatusOutput> {
    let t = Timeline::load(ctx, org)?;
    let s = t.on(date).map(OnDate::into_value);
    let year = Year::of(date);
    let rates = match s {
        Some(status) if status.is_single() => Some(YearRates::load(ctx, year)?),
        _ => None,
    };
    let limit = match &rates {
        Some(rates) => Some(limit::limit_state(ctx, org, &t, rates, year, date)?),
        None => None,
    };
    Ok(StatusOutput {
        date,
        payer: s.is_some(),
        system: s.map(|s| {
            if s.is_single() {
                "SINGLE".into()
            } else {
                "GENERAL".into()
            }
        }),
        group: s.and_then(|s| s.group).map(|g| g.number()),
        rate: s.and_then(|s| s.rate).map(|r| r.code().to_string()),
        vat_payer: s.is_some_and(|s| s.vat_payer),
        fixed_rate: s
            .filter(|s| s.group.is_some_and(crate::model::status::Group::is_fixed))
            .zip(rates.as_ref())
            .map(|(s, rates)| s.monthly_rate(rates)),
        // The rate of the new year is in doubt from 1 January, whichever month the accountant works
        // in.
        fixed_rate_note: EarlierRate::of_month(ctx, org, &t, Period::of(date.max(ctx.today())))?
            .map(|rate| rate.what()),
        label: s.map(|s| s.label_on(ctx, date)).transpose()?,
        valid_from: s.map(|s| s.valid_from),
        document: s.map(|s| s.doc),
        limit,
    })
}
