//! The provider of `module_sdk_ledger::tax_profile::FirstMonthReturn`: what becomes of a return of the
//! month of the registration filed apart, though the first period of the payer takes in the first
//! full month too (пп. «а» п. 202.1 ПКУ).
//!
//! The return of the first period declares the operations «такого звітного (податкового) періоду»
//! (п. 200.1 ПКУ), and an error of a filed return is corrected by a clarifying calculation (п. 50.1),
//! so a filed month that gave tax to pay is taken in, and its own return is corrected to zero.
//! Temporary, no norm speaks of such a return:
//!
//! * a filed month with a negative value (or nothing) keeps its return: the decrease of line 21 would
//!   go to line 16.2 of the return of the month of the calculation (Порядок № 21 розд. VI п. 5),
//!   though line 21 was carried nowhere;
//! * when both returns are filed, the filed ones are not touched, unless the first one is already
//!   corrected to zero;
//! * the accountant may choose the other way in the settings of the return
//!   ([`FirstPeriodWay`]).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::{FiledMonth, FirstMonthReturn};
use module_sdk_ledger::xml::{ReportPeriod, filing};

use crate::vat_return::domain::lines::L18;
use crate::vat_return::queries::filed::{DECLARATION_FORMS, corrected_to_zero, return_alone};
use crate::vat_return::registers::settings::{self, FirstPeriodWay};

/// [`FirstMonthReturn`] over the journal of submissions and the settings of the return.
pub struct FiledFirstMonth;

impl FirstMonthReturn for FiledFirstMonth {
    fn filed_month(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        month: Period,
    ) -> Result<Option<FiledMonth>> {
        if !module_sdk_ledger::xml::in_app(ctx.app()) {
            return Ok(None);
        }
        // Only a return of the month itself: a quarter of an earlier registration may end with it.
        let journal = filing::book(ctx, org)?;
        let is_filed = |of: Period| {
            let of = ReportPeriod::month(of);
            DECLARATION_FORMS
                .iter()
                .any(|form| journal.state(form, &of, None).is_filed())
        };
        if !is_filed(month) {
            return Ok(None);
        }

        // A return marked as filed without a file has no figures to correct.
        let payable = return_alone(ctx, org, month)?.is_some_and(|r| r.vat(&L18).is_positive());
        if !payable {
            return Ok(Some(FiledMonth::Apart));
        }

        let full_month = month.next();
        let way = match settings::load(ctx, org, full_month)?.first_period {
            Some(FirstPeriodWay::Whole) => FiledMonth::TakenIn,
            Some(FirstPeriodWay::Apart) => FiledMonth::Apart,
            None if !is_filed(full_month) => FiledMonth::TakenIn,
            None if corrected_to_zero(ctx, org, month)? => FiledMonth::TakenIn,
            None => FiledMonth::Apart,
        };
        Ok(Some(way))
    }
}
