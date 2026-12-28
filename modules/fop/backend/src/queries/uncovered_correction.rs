//! What a correction of the income of a commission agent could not take out of it. A refund takes the
//! latest receipts of a buyer, so an advance that turned out to be for the goods of a committent may
//! be in the income only in part, and the receipts of an earlier year are of another declaration.
//! The program guesses no receipt: it names the sum.

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, RegisterRecord};

use crate::calculators::agent_money::{CALC, CorrectedPayment};
use crate::domain::classify::Class;
use crate::model::status::{Timeline, org_kind};
use crate::queries::income::{self, money_of};
use crate::registers::INCOME;
use crate::registers::fop_income::IncomeKind;
use crate::registers::fop_income_src::{INCOME_SRC, IncomeSrcRecord};
use crate::rules::notices::FopNotice;

/// The warnings of the corrections recorded on the days `(from, to)`.
pub fn notices(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    (from, to): (Date, Date),
) -> Result<Vec<Notice>> {
    let days = |register| {
        MovementQuery::new(register, *org)
            .after(MomentBound::start_of_day(from))
            .through(MomentBound::end_of_day(to))
    };
    let mut out = Vec::new();
    for m in ctx.movements(&days(INCOME_SRC).source(CALC))? {
        let r = IncomeSrcRecord::from_reg_row(&m.row)?;
        let Some(of) = m.attr::<CorrectedPayment>()? else {
            continue;
        };
        let due = -(of.goods + of.fee);
        let Some(buyer) = r.counterparty.filter(|_| due.is_positive()) else {
            continue;
        };
        if !in_income(ctx, org, t, &of, buyer)? {
            continue;
        }

        let mut taken = Amount::ZERO;
        for row in ctx.movements(&days(INCOME).recorder(m.recorder_id))? {
            let same = row
                .attr::<CorrectedPayment>()?
                .is_some_and(|c| c.payment == of.payment);
            let rec = income::record(&row)?;
            if same && rec.kind == IncomeKind::Correction && rec.counterparty == Some(buyer) {
                taken -= rec.gross;
            }
        }
        if taken < due {
            out.push(notice(ctx, &m, &of, (due, due - taken))?);
        }
    }
    Ok(out)
}

/// Whether the payment is income of the single tax: one the accountant took out of it, or made
/// before it, has nothing to correct.
fn in_income(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    of: &CorrectedPayment,
    buyer: Ref<module_sdk_ledger::kinds::Counterparty>,
) -> Result<bool> {
    let kind = org_kind(ctx, org)?;
    let single = t
        .on(of.paid)
        .map(OnDate::into_value)
        .is_some_and(|s| s.commission_income(kind));
    if !single {
        return Ok(false);
    }
    let money = money_of(ctx, org, kind, AnyDocRef(of.payment))?;
    Ok(money
        .iter()
        .any(|(f, class)| matches!(class, Class::Income(_)) && f.counterparty == Some(buyer)))
}

fn notice(
    ctx: &ReadCtx<'_>,
    m: &StoredMovement,
    of: &CorrectedPayment,
    (due, left): (Amount, Amount),
) -> Result<Notice> {
    let by = match ctx.document_title(&m.recorder_id)? {
        Some(title) => format!(" («{title}»)"),
        None => String::new(),
    };
    let paid = module_sdk_ledger::kernel::format_date_ua(of.paid);
    Ok(Notice::new(
        FopNotice::IncomeCorrectionNotCovered,
        format!(
            "Дохід за оплатою від {paid} треба зменшити на {} грн{by}, а {} грн зменшити нема з чого: вони лишилися в доході, можливо, минулого року",
            format::amount(due),
            format::amount(left)
        ),
    )
    .cause("Дохід комісіонера — лише винагорода (п. 292.4 ПКУ), але повернення цьому покупцеві вже зменшило дохід за тією самою оплатою, а інших його оплат цього року не вистачає")
    .link(Link::Document { id: m.recorder_id }))
}
