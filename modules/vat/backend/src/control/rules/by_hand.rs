//! `vat.manual_liabilities_have_invoice` — the liabilities of п. 198.5, ст. 199 ПКУ charged by a
//! manual operation have their consolidated tax invoice. `vat.compensating_liabilities` judges the
//! ones the documents tell as events and stops the closing; a manual operation tells none, and only
//! the accountant knows what it charges, so this rule warns.

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Area, Basis, CheckCtx, Finding, Gate, Invariant, InvariantKind, Level, Link, Outcome, RuleMeta,
};

use super::coverage::PKU;
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::tax_invoice::by_hand;

/// The key of a finding: the month of the liabilities.
#[derive(serde::Serialize)]
struct MonthKey {
    month: Period,
}

pub const MANUAL_LIABILITIES_HAVE_INVOICE: &str = "vat.manual_liabilities_have_invoice";

/// `vat.manual_liabilities_have_invoice`.
pub struct ManualLiabilitiesHaveInvoice;

impl Invariant for ManualLiabilitiesHaveInvoice {
    fn code(&self) -> &str {
        MANUAL_LIABILITIES_HAVE_INVOICE
    }

    fn label(&self) -> &str {
        "ПЗ за п. 198.5, 199.1 ПКУ, нараховані ручною операцією, мають ПН"
    }

    fn norm(&self) -> &str {
        "ПКУ п. 198.5, 199.1 (ПЗ і зведена ПН); Порядок № 1307 п. 11 (зведена ПН — не пізніше останнього дня місяця)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(PKU, "п. 198.5", 2026, 11, 1))
            .also(Basis::verified(PKU, "п. 199.1", 2026, 11, 1))
            .also(Basis::new(
                "Порядок заповнення податкової накладної (наказ Мінфіну № 1307)",
                "п. 11",
            ))
            .area("vat")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since("0.24.4")
            .cost(module_sdk_ledger::Cost::PerOrgPeriod)
            .accounts(&[acc::TAXES.code()])
            .legal_paths(&[TAX_INVOICE])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        for month in super::months(ctx, org, area)? {
            let Some(found) = by_hand::uninvoiced(&ctx.read, org, month)? else {
                continue;
            };
            let mut finding = Finding::new(found.text(&ctx.read)?)
                .org(*org)
                .at(month.last_day())
                .key(serde_json::to_value(MonthKey { month })?)
                .cause("Ручна операція проводок ПДВ не пов'язує з податковою накладною, тож «Сформувати ПН за період» її не складе, а рядок 4.1 декларації буде менший за оборот 641")
                .fix(by_hand::DRAW_UP);
            if let Some(operation) = found.operations.first() {
                finding = finding.link(Link::Document { id: operation.id });
            }
            out.push(finding);
        }
        Ok(())
    }
}
