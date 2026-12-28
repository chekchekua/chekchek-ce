//! The notice of the closing about the acts of the periods closed before the update that took the
//! taxes a payment withheld from a debt no act stands for
//! ([`crate::model::changed_rules::ADVANCE_OVER_DEBT`]). Such an act withheld less than the tax of
//! its fee. A closed month is not rewritten, so the accountant withholds the difference in an open
//! month (ПКУ пп. 168.1.1; Закон № 996-XIV ст. 9 ч. 5).

use std::collections::BTreeSet;

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::fixed_through;
use module_sdk_ledger::typed::TypedRow;

use crate::domain::text::fmt_amount;
use crate::hr::Employee;
use crate::model::changed_rules::ADVANCE_OVER_DEBT;
use crate::payroll::documents::gph_act::advance::Allocations;
use crate::payroll::documents::gph_act::{GPH_ACT, GphActHeader};
use crate::payroll::rules::notices::PayrollClosingNotice;

/// The acts named in the notice; the rest is told by the total.
const NAMED: usize = 10;

/// The notice of the closing of month `p` about the acts of the months closed before the update.
/// The program cannot tell whether the difference is already withheld by an entry.
pub(crate) fn notice_of_earlier(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Option<Notice>> {
    let Some(last) = fixed_through(ctx, org, &ADVANCE_OVER_DEBT)? else {
        return Ok(None);
    };
    if p.last_day() <= last {
        return Ok(None);
    }
    let acts = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![GPH_ACT.into()]),
        status: Some(DocStatus::Posted),
        to: Some(last),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;

    let mut allocations = Allocations::default();
    let mut seen = BTreeSet::new();
    let mut named = Vec::new();
    let (mut pdfo, mut levy) = (Amount::ZERO, Amount::ZERO);
    for act in &acts {
        let Some(performer) = act.header.read(GphActHeader::F.employee)? else {
            continue;
        };
        if !seen.insert(performer.id()) {
            continue;
        }
        let over = &allocations.of(ctx, org, performer)?.over;
        if over.is_empty() {
            continue;
        }
        let name = Employee::load(ctx, &performer.id())?.name;
        let tax: Amount = over.iter().map(|o| o.pdfo + o.military_levy).sum();
        pdfo += over.iter().map(|o| o.pdfo).sum();
        levy += over.iter().map(|o| o.military_levy).sum();
        named.push(format!("{name} — {}", fmt_amount(tax)));
    }
    if named.is_empty() {
        return Ok(None);
    }

    if named.len() > NAMED {
        let rest = named.len() - NAMED;
        named.truncate(NAMED);
        named.push(format!("ще {rest}"));
    }
    Ok(Some(Notice::new(
        PayrollClosingNotice::ActTookTaxesOfDebt,
        format!(
            "Акти місяців, закритих або поданих у звітності до оновлення програми, зарахували як аванс податки, утримані під час виплати боргу із залишків: ПДФО {}, військовий збір {} ({}). З винагороди за цими актами податку утримано менше на цю суму. Проводок цих місяців програма не змінює: якщо зайве ще не сторновано, введіть у цьому місяці «Операцію» Дт 641 Кт 663 і Дт 642 Кт 663 на ці суми зі знаком «мінус» і сплатіть податки. Нарахований податок у додатку 4ДФ за місяць акта правильний",
            fmt_amount(pdfo),
            fmt_amount(levy),
            named.join("; "),
        ),
    )))
}
