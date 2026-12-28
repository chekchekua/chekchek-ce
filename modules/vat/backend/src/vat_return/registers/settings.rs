//! The payer's choices for the VAT return of a period: the amount of п. 200¹.3 ПКУ at the filing,
//! the VAT tax debt that the negative value repays (line 20.1, п. 200.4 «а» ПКУ) and the budget
//! refund claimed (line 20.2: to the bank account in 20.2.1, as payment of other taxes in 20.2.2;
//! Д3, п. 200.4 «б», п. 200.7 ПКУ). Stored per organization and month in `pri_vat_return_settings`;
//! a period without settings claims nothing.

use module_sdk_ledger::own;
use module_sdk_ledger::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// A refund in payment of another tax (line 20.2.2, table 1 of Д3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "VatRefundPayment")]
pub struct RefundPayment {
    /// Item of the catalog «Податки» (its `budgetCode` is the КБК of Д3).
    pub tax: Id,
    /// Account of the Treasury (IBAN).
    pub treasury_account: String,
    pub amount: Amount,
}

/// What the payer asks to do with the money of the СЕА account at the filing (Д3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
#[schemars(rename = "VatSeaFunds")]
pub struct SeaFunds {
    /// The money on the account; blank: its balance in the books.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub money: Option<Amount>,
    /// The part asked back to the bank account of the refund (п. 200¹.6 ПКУ, table 3 of Д3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_account: Option<Amount>,
    /// The part given to repay the tax debt (п. 87.1 ПКУ, Д3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_debt: Option<Amount>,
}

/// Table 3 of Д4, for an enterprise of a public association of persons with disabilities that
/// supplies under an exemption (Порядок № 21 розд. III п. 14), in whole percent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
#[schemars(rename = "VatDisabledShares")]
pub struct DisabledShares {
    /// Such persons in the average headcount of the previous period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub staff: Option<u32>,
    /// Their pay in the labour costs of the period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payroll: Option<u32>,
    /// The costs of processing in the price of the goods made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processing: Option<u32>,
}

// How the first period of a payer registered not on the first day of a month is declared when the
// return of the month of the registration alone is filed (пп. «а» п. 202.1 ПКУ). Kept in the
// settings of the first full month. Plain comments, to stay within `MODULE_FULL_BUDGET`: the method
// `vat.declarationSettings.set` describes the values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[schemars(rename = "VatFirstPeriodWay")]
pub enum FirstPeriodWay {
    // One return for the whole first period; the one filed apart is corrected to zero.
    Whole,
    // The return of the first full month alone; the one filed apart stays.
    Apart,
}

/// The settings of the return of a period.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", default)]
#[schemars(rename = "VatReturnSettings")]
pub struct ReturnSettings {
    /// The amount of п. 200¹.3 ПКУ at the filing (replaces the simulated СЕА ПДВ).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sea_amount: Option<Amount>,
    /// The tax debt on VAT at the filing (line 20.1 is the lesser of it and line 20).
    pub tax_debt: Amount,
    /// The budget refund to the bank account (line 20.2.1).
    pub refund_to_account: Amount,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refund_bank_account: Option<Id>,
    /// The budget refund in payment of other taxes (line 20.2.2).
    pub refund_payments: Vec<RefundPayment>,
    /// The money of the СЕА account; `None`: nothing is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sea_funds: Option<SeaFunds>,
    /// The indicators of table 3 of Д4; `None`: not entered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_shares: Option<DisabledShares>,
    // The way of the first period; `None`: the program takes it from what is filed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_period: Option<FirstPeriodWay>,
}

impl ReturnSettings {
    /// The payer's application for the money of the СЕА account (table 2 of Д3), if some of it goes
    /// to the bank account or to the debt.
    pub fn sea_application(&self) -> Option<&SeaFunds> {
        self.sea_funds.as_ref().filter(|f| {
            [f.to_account, f.to_debt]
                .into_iter()
                .flatten()
                .any(Amount::is_positive)
        })
    }

    /// The amount claimed on line 20.2.2.
    pub fn to_other_taxes(&self) -> Amount {
        self.refund_payments.iter().map(|p| p.amount).sum()
    }

    /// The amount claimed on line 20.2.
    pub fn refund(&self) -> Amount {
        self.refund_to_account + self.to_other_taxes()
    }

    pub fn is_empty(&self) -> bool {
        *self == ReturnSettings::default()
    }
}

/// The settings of `period` (empty when none were saved).
pub fn load(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    period: Period,
) -> Result<ReturnSettings> {
    // Read as the rows of the organization: a remembered read that asked for the way of the first
    // period is kept until the settings change.
    let body: Option<String> = ctx.own_tables_of(org).first(
        "SELECT body FROM pri_vat_return_settings WHERE org_id = :org AND period = :period",
        &[(":period", &period)],
        |r| r.get(0),
    )?;
    match body {
        Some(b) => serde_json::from_str(&b)
            .map_err(|e| Error::internal(format!("налаштування декларації з ПДВ: {e}"))),
        None => Ok(ReturnSettings::default()),
    }
}

/// Stores the settings of `period` (empty settings delete the row).
pub fn save(ctx: &mut WriteCtx<'_>, org: &Id, period: Period, s: &ReturnSettings) -> Result<()> {
    let body = if s.is_empty() {
        None
    } else {
        Some(
            serde_json::to_string(s)
                .map_err(|e| Error::internal(format!("налаштування декларації з ПДВ: {e}")))?,
        )
    };
    let now = ctx.app().now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string();
    // The return settings of a period are an input of that period from its first day.
    ctx.write_rows(
        crate::model::schema::RETURN_SETTINGS,
        Some(org),
        ChangeFrom::Date(period.first_day()),
        |table| match &body {
            None => table.execute(
                "DELETE FROM pri_vat_return_settings WHERE org_id = ?1 AND period = ?2",
                own::params![org, period],
            ),
            Some(body) => table.execute(
                "INSERT INTO pri_vat_return_settings (org_id, period, body, updated_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (org_id, period) DO UPDATE SET body = excluded.body,
                     updated_at = excluded.updated_at",
                own::params![org, period, body, now],
            ),
        },
    )?;
    ctx.notify(crate::VatEntity::ReturnSettings, *org, "CHANGED");
    Ok(())
}
