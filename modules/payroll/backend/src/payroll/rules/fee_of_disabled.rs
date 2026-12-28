//! `payroll.esv_fee_of_disabled`: the ESV of an act of a performer with a disability is charged at
//! the general rate. The rate 8,41 % (ч. 13 ст. 8 Закону № 2464-VI) is of the wages and the
//! benefits of an employee; Інструкція № 449 (розд. III п. 2 пп. 5) lists its payments, and the
//! fee of a civil-law contract is not among them.
//!
//! The earlier versions of the program charged the fee at 8,41 %. A closed month is not
//! rewritten, so the rule lists every such act with what is charged, what is due and the difference:
//! the accountant charges the difference in an open month and corrects the return. An act of an
//! open month is posted again. `Cl·Warn`: the step «Перевірка зарплати» tells the act of its month,
//! the integrity check — the acts of all months; the step also names the acts of the earlier
//! months ([`notice_of_earlier`]).

use module_sdk_ledger::RuleMeta;
use module_sdk_ledger::kernel::{Percent, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::{
    Area, Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome,
};
use serde::Serialize;

use crate::domain::text::fmt_amount;
use crate::hr::{Employee, PersonInfo};
use crate::payroll::documents::gph_act::{ESV_ROWS, GPH_ACT, GphActHeader, GphEsvLine};
use crate::payroll::model::rates::Rates;
use crate::payroll::rules::notices::PayrollClosingNotice;

/// Code of `payroll.esv_fee_of_disabled`.
pub const FEE_OF_DISABLED: &str = "payroll.esv_fee_of_disabled";

/// The version the rule appears in.
const SINCE: &str = "0.24.4";

/// A month of an act charged below the rate of the fee.
struct Short {
    act: Id,
    title: String,
    employee: Id,
    performer: String,
    action: Period,
    base: Amount,
    charged: Amount,
    charged_rate: Percent,
    due: Amount,
    rate: Percent,
}

impl Short {
    fn difference(&self) -> Amount {
        self.due - self.charged
    }
}

/// The months of the posted acts of `org` dated from `from` to `to` whose contribution is charged
/// below the rate of the fee.
fn short_months(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Option<Date>,
    to: Option<Date>,
) -> Result<Vec<Short>> {
    let acts = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![GPH_ACT.into()]),
        status: Some(DocStatus::Posted),
        from,
        to,
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for act in acts {
        let Some(performer) = act.header.read(GphActHeader::F.employee)? else {
            continue;
        };
        let emp = Employee::load(ctx, &performer.id())?;
        let person = PersonInfo::of(ctx, &emp)?;
        months_of(ctx, org, &act, &emp, &person, &mut out)?;
    }
    Ok(out)
}

/// Adds the short months of one act.
fn months_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    act: &Document,
    emp: &Employee,
    person: &PersonInfo,
    out: &mut Vec<Short>,
) -> Result<()> {
    let f = GphEsvLine::F;
    for row in act.rows(ESV_ROWS.name()) {
        let (Some(action), Some(charged_rate)) =
            (row.read(f.action_period)?, row.read(f.rate_percent)?)
        else {
            continue;
        };
        if !person.disabled_on(emp, action.last_day()) {
            continue;
        }
        let rate = Rates::of_month(ctx, org, action)?.esv_percent_for(emp, true);
        if charged_rate >= rate {
            continue;
        }
        let base = row.read_req(f.base_delta)?;
        out.push(Short {
            act: act.id,
            title: ctx
                .document_title(&act.id)?
                .unwrap_or_else(|| act.number.clone()),
            employee: emp.id,
            performer: emp.name.clone(),
            action,
            base,
            charged: row.read_req(f.esv)?,
            charged_rate,
            due: base.percent(rate, Rounding::Kopeck),
            rate,
        });
    }
    Ok(())
}

/// The acts named in one notice; the rest is told by the total.
const NAMED: usize = 10;

/// The notice of the closing of month `p` about the acts of the earlier months. The program cannot
/// tell whether the difference is already charged by an entry, so the notice says what to compare.
pub(crate) fn notice_of_earlier(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Option<Notice>> {
    let short = short_months(ctx, org, None, Some(p.prev().last_day()))?;
    if short.is_empty() {
        return Ok(None);
    }
    let total: Amount = short.iter().map(Short::difference).sum();
    let mut named: Vec<String> = short
        .iter()
        .take(NAMED)
        .map(|s| {
            format!(
                "{} ({}), {} — {}",
                s.performer,
                s.title,
                s.action.label_ua(),
                fmt_amount(s.difference())
            )
        })
        .collect();
    if short.len() > NAMED {
        named.push(format!("ще {}", short.len() - NAMED));
    }
    Ok(Some(Notice::new(
        PayrollClosingNotice::EsvFeeOfDisabledEarlier,
        format!(
            "ЄСВ за актами осіб з інвалідністю в попередніх місяцях нараховано менше на {}: {}. Ставка для винагороди загальна, а не 8,41 %. Якщо різницю ще не донараховано, донарахуйте її в цьому місяці, подайте виправлення в додатку 1 до податкового розрахунку з кодом типу нарахувань 2, сплатіть внесок і пеню",
            fmt_amount(total),
            named.join("; "),
        ),
    )))
}

/// A rate as the text shows it («8,41 %»).
fn percent(rate: Percent) -> String {
    format!(
        "{} %",
        rate.value().normalize().to_string().replace('.', ",")
    )
}

/// `payroll.esv_fee_of_disabled`.
pub struct FeeOfDisabled;

impl Invariant for FeeOfDisabled {
    fn code(&self) -> &str {
        FEE_OF_DISABLED
    }

    fn label(&self) -> &str {
        "ЄСВ з винагороди за актом особі з інвалідністю нараховано за загальною ставкою, а не за ставкою працівника з інвалідністю"
    }

    fn norm(&self) -> &str {
        "Закон № 2464-VI ст. 8 ч. 5 абз. 1 (22 %), ч. 13 (8,41 % — для працюючих осіб з інвалідністю); Інструкція № 449 розд. III п. 2 пп. 5 (перелік виплат за ставкою 8,41 % — без винагород за цивільно-правовими договорами); Порядок № 4, додаток 1, код 26"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(
                "Інструкція № 449",
                "розд. III п. 2 пп. 5",
                2026,
                12,
                25,
            ))
            .also(Basis::verified(
                "Закон № 2464-VI",
                "ст. 8 ч. 5, 13",
                2026,
                12,
                25,
            ))
            .area("payroll")
            .level(Level::L3)
            // A closed month keeps what was charged, so the rule tells and does not stop.
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since(SINCE)
            .cost(Cost::PerOrgPeriod)
            .legal_paths(&[GPH_ACT])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        let short = short_months(&ctx.read, org, area.from, area.to)?;
        for s in &short {
            out.push(finding(s)?);
        }
        Ok(())
    }
}

/// What a finding is about: the month of an act.
#[derive(Serialize)]
struct ShortKey {
    act: Id,
    month: Period,
}

/// The numbers of a finding.
#[derive(Serialize)]
struct ShortDetails {
    employee: Id,
    month: Period,
    base: Amount,
    rate: Percent,
    charged: Amount,
    due: Amount,
    difference: Amount,
}

/// The finding of one month of an act.
fn finding(s: &Short) -> Result<Finding> {
    let difference = s.difference();
    Ok(Finding::new(format!(
        "{} ({}), {}: ЄСВ з винагороди {} нараховано за ставкою {} — {}, а за ставкою {} має бути {}; нараховано менше на {}",
        s.performer,
        s.title,
        s.action.label_ua(),
        fmt_amount(s.base),
        percent(s.charged_rate),
        fmt_amount(s.charged),
        percent(s.rate),
        fmt_amount(s.due),
        fmt_amount(difference),
    ))
    .document(s.act)
    .key(serde_json::to_value(ShortKey {
        act: s.act,
        month: s.action,
    })?)
    .magnitude(difference.decimal())
    .cause("Знижена ставка ЄСВ діє лише для зарплати й допомог працівника з інвалідністю. Винагорода за цивільно-правовим договором до переліку таких виплат не входить (Інструкція № 449, розд. III п. 2 пп. 5)")
    .fix("Якщо місяць відкритий, проведіть акт повторно. Закриті місяці програма не змінює: донарахуйте різницю у відкритому місяці, подайте виправлення в додатку 1 до податкового розрахунку з кодом типу нарахувань 2, сплатіть внесок і пеню")
    .link(Link::Document { id: s.act })
    .details(serde_json::to_value(ShortDetails {
        employee: s.employee,
        month: s.action,
        base: s.base,
        rate: s.rate,
        charged: s.charged,
        due: s.due,
        difference,
    })?))
}
