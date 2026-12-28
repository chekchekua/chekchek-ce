//! The income no deduction is taken from ([`Protected`]; ст. 73 Закону № 1404-VIII, ст. 129 КЗпП).
//! It is left out of the base of the writs and of the orders of the employer and of the base of the
//! limits ([`super::base::Earnings::levied`]).

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::DeductionOrder;
use super::base::in_alimony_base;
use crate::payroll::calc::AccrualRow;
use crate::payroll::documents::sick_leave::{SickCause, SickLeaveHeader};
use crate::payroll::domain::rules::DeductionGroup;
use crate::payroll::model::catalogs::accrual_kind::{ExemptRule, Kinds, Method};

/// The protected income of an employee in the rows of a payment.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Protected {
    /// All of it: left out of the base of the writs and of the orders of the employer and of the
    /// base of their own limits ([`Protected::spared_by`]).
    pub all: Amount,
    /// The part of it in the alimony base (Перелік № 146): the benefit for the care of a sick child.
    pub in_alimony: Amount,
}

impl Protected {
    pub fn of(ctx: &dyn BoundedReads, kinds: &Kinds, rows: &[AccrualRow], emp: Id) -> Result<Self> {
        let mut out = Protected::default();
        for row in rows.iter().filter(|r| r.employee == emp) {
            let (part, whole) = protected_part(ctx, kinds, row)?;
            out.all += part;
            if whole && in_alimony_base(kinds, row) {
                out.in_alimony += part;
            }
        }
        Ok(out)
    }

    pub fn add(&mut self, other: Protected) {
        self.all += other.all;
        self.in_alimony += other.in_alimony;
    }

    /// What is left out of the base of the limit of all the deductions together. An alimony is taken
    /// from the benefit for the care of a sick child too, and a limit without that benefit would
    /// stop it; a provisional decision.
    pub fn of_ceiling(&self, with_alimony: bool) -> Amount {
        if with_alimony {
            self.outside_alimony()
        } else {
            self.all
        }
    }

    /// The part no alimony is taken from, neither the current one nor the arrears.
    fn outside_alimony(&self) -> Amount {
        self.all - self.in_alimony
    }

    /// What of it the deductions of `group` are not taken from. The arrears of alimony are taken
    /// from the benefit for the care of a sick child, as the current alimony is: a provisional
    /// decision.
    pub fn spared_by(&self, group: DeductionGroup) -> Protected {
        match group {
            DeductionGroup::Damage | DeductionGroup::Writ | DeductionGroup::Article127 => *self,
            DeductionGroup::AlimonyDebt => Protected {
                all: self.outside_alimony(),
                in_alimony: Amount::ZERO,
            },
            DeductionGroup::Alimony | DeductionGroup::Voluntary => Protected::default(),
        }
    }
}

pub(super) fn with_alimony<'a>(orders: impl IntoIterator<Item = &'a DeductionOrder>) -> bool {
    orders.into_iter().any(|o| {
        matches!(
            o.kind.group(),
            DeductionGroup::Alimony | DeductionGroup::AlimonyDebt
        )
    })
}

/// The part of an accrual row that no deduction is taken from, and whether it is the whole row: the
/// severance (ч. 1 п. 1 ст. 73), the maternity benefit (п. 5), the benefit for the care of a sick
/// child (п. 10), the burial aid (п. 12) and the part of a material aid that is not taxed (ч. 2
/// п. 1).
fn protected_part(
    ctx: &dyn BoundedReads,
    kinds: &Kinds,
    row: &AccrualRow,
) -> Result<(Amount, bool)> {
    let kind = kinds.require(&row.kind)?;
    let whole = match (kind.method, kind.exempt) {
        (Method::Severance | Method::Maternity, _) | (_, Some(ExemptRule::BurialAid)) => true,
        (Method::SickEmployer | Method::SickPfu, _) => for_sick_child(ctx, row)?,
        (_, Some(ExemptRule::AnnualAid)) => return Ok((row.exempt, false)),
        _ => false,
    };
    Ok(if whole {
        (row.amount, true)
    } else {
        (Amount::ZERO, false)
    })
}

fn for_sick_child(ctx: &dyn BoundedReads, row: &AccrualRow) -> Result<bool> {
    let Some(source) = row.source else {
        return Ok(false);
    };
    let sick_leave = ctx.document(&source)?;
    let cause = sick_leave.header.read(SickLeaveHeader::F.cause)?;
    Ok(cause == Some(SickCause::ChildCare))
}
