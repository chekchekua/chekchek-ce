//! The acts whose tax-free part of the insurance premiums another act of the month has changed.
//!
//! The limit is a share of the fee by all the acts of the month (ПКУ пп. 164.2.16 «г»), and an act
//! counts it from those posted by then: the next one raises the limit, so the first has withheld
//! too much. A posted act is not rewritten: both say what the first one must tax ([`notices`]), and
//! saving it again computes its taxes anew. Until then it is posted again as it is
//! ([`is_the_only_change`]).

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::GphActHeader;
use super::advance::act_amount;
use super::insurance::{Premiums, acts_of_month, taxed_of};
use crate::domain::text::{fmt_amount, fmt_date};
use crate::hr::Employee;
use crate::payroll::calc::T_ESV;
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::rules::notices::PayrollDocNotice;

/// Whether the taxes of the act differ from those computed now (`fresh`) by the taxed premiums
/// alone.
pub(super) fn is_the_only_change(act: &Document, fresh: &Document) -> Result<bool> {
    Ok(act.tables.get(T_ESV) == fresh.tables.get(T_ESV) && taxed_of(act)? != taxed_of(fresh)?)
}

/// The acts of the month of `act`, itself too, that tax the premiums not as all of them together
/// require.
pub(super) fn notices(ctx: &dyn BoundedReads, act: &Document) -> Result<Vec<Notice>> {
    let f = GphActHeader::F;
    let Some(performer) = act.header.read(f.employee)? else {
        return Ok(Vec::new());
    };
    let performer = Employee::load(ctx, &performer.id())?;
    let kinds = Kinds::load(ctx)?;
    let acts = acts_of_month(ctx, act, &performer)?;

    let month = Period::of(act.date).label_ua();
    let mut out = Vec::new();
    for one in &acts {
        let is_this = one.id == act.id;
        if !is_this && act_amount(one, f.insurance_premium)?.is_zero() {
            continue;
        }
        let fee = act_amount(one, f.amount)?;
        let due = Premiums::among(ctx, one, &acts, (&performer, &kinds), fee, ctx.explain())?;
        let (taxed, due) = (taxed_of(one)?, due.sums().taxed());
        if taxed == due {
            continue;
        }

        let (which, what_to_do) = if is_this {
            (String::new(), "Перерахуйте документ і запишіть його")
        } else {
            (
                format!(" № {} від {}", one.number, fmt_date(one.date)),
                "Відкрийте той акт, перерахуйте й запишіть його",
            )
        };
        let text = format!(
            "В акті{which} оподатковано {} грн страхових платежів, а за всіма актами за {month} має бути {} грн. {what_to_do}: зміняться ПДФО, військовий збір і сума до виплати",
            fmt_amount(taxed),
            fmt_amount(due),
        );
        out.push(Notice::on(
            PayrollDocNotice::InsuranceLimitChanged,
            f.insurance_premium.error(text),
        ));
    }
    Ok(out)
}
