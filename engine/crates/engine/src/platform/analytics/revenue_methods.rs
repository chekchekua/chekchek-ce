//! How the revenue of a cost object is recognized, with its dates: the records of the registers
//! `cost_object_revenue_methods` and `cost_object_estimates` (НП(С)БО 15 п. 10–14, 25.1). The key is
//! (the organization, the cost object in `d1`), the period is the date the record applies from. A
//! change is a change of an estimate, so past months are not recomputed (НП(С)БО 6 п. 6–8): the
//! period lock rejects a record in a closed period. Without a record the revenue is recognized by
//! the acts.

use chrono::{Datelike, NaiveDate};
use kernel::{Amount, Id};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::registers::{COST_OBJECT_ESTIMATES, COST_OBJECT_REVENUE_METHODS};
use crate::error::{Error, FieldError, Result};
use crate::typed::{AnyItemRef, FieldEnum};

/// The way the revenue of a cost object is recognized: a closed list.
#[derive(
    FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema,
)]
pub enum RevenueMethod {
    /// The revenue comes with the documents only: the conditions of п. 10 are not met, or an act
    /// closes the services of every period.
    #[default]
    #[serde(rename = "BY_ACTS")]
    #[value(code = "BY_ACTS", label = "За актами")]
    ByActs,
    /// п. 10–11: the price × the share of the costs incurred in the expected total costs.
    #[serde(rename = "STAGE_OF_COMPLETION")]
    #[value(code = "STAGE_OF_COMPLETION", label = "За ступенем завершеності")]
    StageOfCompletion,
    /// п. 13: the revenue in the amount of the costs that the customer will reimburse.
    #[serde(rename = "RECOVERABLE_COSTS")]
    #[value(
        code = "RECOVERABLE_COSTS",
        label = "У сумі витрат, що будуть відшкодовані"
    )]
    RecoverableCosts,
    /// п. 10–11: the hours worked × the price of an hour of the contract.
    #[serde(rename = "HOURLY")]
    #[value(code = "HOURLY", label = "За відпрацьованими годинами")]
    Hourly,
}

/// The value of a `cost_object_revenue_methods` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct MethodRecord {
    pub revenue_method: RevenueMethod,
    /// `HOURLY`: the price of an hour without VAT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub hour_price: Option<Amount>,
    /// `HOURLY`: the services provided before the date and not billed by an act yet, without VAT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub unbilled_before: Option<Amount>,
}

/// The value of a `cost_object_estimates` record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EstimateRecord {
    #[schemars(with = "String")]
    pub expected_costs: Amount,
}

/// A record with the date it applies from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dated<T> {
    pub from: NaiveDate,
    pub value: T,
}

/// The methods of `object` in `org`, by date.
pub fn methods(
    r: &dyn crate::posting::BoundedReads,
    org: &Id,
    object: AnyItemRef,
) -> Result<Vec<Dated<MethodRecord>>> {
    history(r, COST_OBJECT_REVENUE_METHODS, org, object)
}

/// The cost objects of `org` that have a method, in the order of their first records.
pub fn objects(r: &dyn crate::posting::BoundedReads, org: &Id) -> Result<Vec<Id>> {
    let mut out: Vec<Id> = Vec::new();
    for rec in r.info_history(COST_OBJECT_REVENUE_METHODS, Some(org), &[])? {
        let id = crate::stored_id(
            rec.dims[0].as_deref(),
            "об'єкт витрат способу визнання доходу",
        )?;
        if let Some(id) = id
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    Ok(out)
}

/// The expected total costs of `object` in `org`, by date.
pub fn estimates(
    r: &dyn crate::posting::BoundedReads,
    org: &Id,
    object: AnyItemRef,
) -> Result<Vec<Dated<EstimateRecord>>> {
    history(r, COST_OBJECT_ESTIMATES, org, object)
}

fn history<T: serde::de::DeserializeOwned>(
    r: &dyn crate::posting::BoundedReads,
    register: &str,
    org: &Id,
    object: AnyItemRef,
) -> Result<Vec<Dated<T>>> {
    let key = object.to_string();
    let mut out = Vec::new();
    for rec in r.info_history(register, Some(org), &[&key])? {
        out.push(Dated {
            from: rec.period,
            value: serde_json::from_value(rec.value)
                .map_err(|e| Error::internal(format!("{register}, об'єкт витрат {key}: {e}")))?,
        });
    }
    out.sort_by_key(|p| p.from);
    Ok(out)
}

/// The record in force on `date`.
pub fn in_force<T>(records: &[Dated<T>], date: NaiveDate) -> Option<&Dated<T>> {
    records.iter().rfind(|r| r.from <= date)
}

/// Writes the method of `object` from `from`, the first day of a month: the closing recognizes the
/// revenue by months. The errors of the fields are returned together (1001).
pub(crate) fn set_method(
    ctx: &mut crate::ctx::WriteCtx<'_>,
    org: &Id,
    from: NaiveDate,
    object: AnyItemRef,
    record: &MethodRecord,
) -> Result<()> {
    let mut errors = super::prices::cost_object_errors(&ctx.read(), org, object)?;
    if from.day() != 1 {
        errors.push(FieldError::new(
            "validFrom",
            "Спосіб визнання доходу діє з першого дня місяця: дохід без акта нараховує закриття місяця",
        ));
    }

    let hourly = record.revenue_method == RevenueMethod::Hourly;
    match record.hour_price {
        None if hourly => errors.push(FieldError::new(
            "hourPrice",
            "Укажіть ціну години без ПДВ: дохід — відпрацьовані години × ціна години",
        )),
        Some(p) if hourly && !p.is_positive() => errors.push(FieldError::new(
            "hourPrice",
            "Ціна години — сума без ПДВ, більша за нуль",
        )),
        Some(_) if !hourly => errors.push(FieldError::new(
            "hourPrice",
            "Ціна години потрібна лише для способу «За відпрацьованими годинами»",
        )),
        Some(_) | None => {}
    }
    if let Some(sum) = record.unbilled_before
        && (!hourly || sum.is_negative())
    {
        errors.push(FieldError::new(
            "unbilledBefore",
            "Надані й не виставлені до цієї дати послуги — невід'ємна сума без ПДВ, лише для способу «За відпрацьованими годинами»",
        ));
    }
    Error::check(errors)?;

    ctx.set_core_info(
        COST_OBJECT_REVENUE_METHODS,
        Some(org),
        from,
        &[&object.to_string()],
        serde_json::to_value(record)?,
    )
}

/// Writes the expected total costs of `object` from `from`.
pub(crate) fn set_estimate(
    ctx: &mut crate::ctx::WriteCtx<'_>,
    org: &Id,
    from: NaiveDate,
    object: AnyItemRef,
    expected_costs: Amount,
) -> Result<()> {
    let mut errors = super::prices::cost_object_errors(&ctx.read(), org, object)?;
    if !expected_costs.is_positive() {
        errors.push(FieldError::new(
            "expectedCosts",
            "Очікувані загальні витрати — сума, більша за нуль (НП(С)БО 15 п. 11)",
        ));
    }
    Error::check(errors)?;
    ctx.set_core_info(
        COST_OBJECT_ESTIMATES,
        Some(org),
        from,
        &[&object.to_string()],
        serde_json::to_value(EstimateRecord { expected_costs })?,
    )
}
