//! Step 17 `fop.staff_check` «ФОП: обмеження 1–2 груп»: checks the employees of groups 1–2 and the
//! buyers of the 2nd group's services (пп. 1, 2 п. 291.4, пп. 298.2.3 ПКУ).

use module_sdk_ledger::acc;
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::typed::{Kind, Ref};
use module_sdk_ledger::{Gate, RuleScope};

use super::date;
use crate::domain::calendar;
use crate::model::status::{Group, Timeline};
use crate::model::visibility::{for_fop, for_fop_groups_1_2};
use crate::queries::income;
use crate::queries::income::record;
use crate::registers::fop_tax_status::GROUP_STAFF_LIMITS;

pub struct StaffCheck;

impl ClosingStep for StaffCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        "fop.staff_check"
    }
    fn label(&self) -> &str {
        "ФОП: обмеження 1–2 груп (працівники, покупці послуг)"
    }
    /// A ФОП only: a legal entity pays no ЄСВ за себе, files no ПДФО of an entrepreneur and is
    /// never of groups 1–2 (пп. 1–3 п. 291.4 ПКУ).
    fn applies(&self) -> Option<Visibility> {
        Some(for_fop())
    }
    fn concerns(&self) -> Option<(Visibility, &'static str)> {
        Some((for_fop_groups_1_2(), "єдиний податок груп 1–2"))
    }
    fn order(&self) -> u32 {
        17
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = cx.read();
        let t = Timeline::load(&ctx, org)?;
        let groups: Vec<Group> = t
            .periods(period.first_day(), period.last_day())
            .iter()
            .filter_map(|(_, _, s)| s.group.filter(|g| g.is_fixed() && s.is_single()))
            .collect();
        if groups.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let mut out = StepOutcome::default();
        if groups.contains(&Group::G2) {
            g2_buyers(&ctx, org, &t, period, &mut out)?;
        }
        // The employees of the 1st and the 2nd group (пп. 1, 2 п. 291.4 ПКУ): the rule of the
        // registry `fop.group_staff_limits` (one check).
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[GROUP_STAFF_LIMITS]),
            Gate::Close,
        )?);
        Ok(out)
    }
}

/// A counterparty on the general system of taxation (not an individual): a buyer of services
/// a FOP of the 2nd group may not serve (пп. 2 п. 291.4 ПКУ).
fn general_payer(ctx: &ReadCtx<'_>, id: &Id) -> Result<Option<CatalogItem>> {
    use module_sdk_ledger::core_catalogs::{
        CounterpartyData, CounterpartyKind, CounterpartyTaxSystem,
    };
    // A subconto that is no item (deleted) is no counterparty.
    let Some(item) = ctx.catalog_item_opt(id)? else {
        return Ok(None);
    };
    if item.catalog_type != Counterparty::CODE {
        return Ok(None);
    }
    let data = item.data_draft::<CounterpartyData>().strict()?;
    Ok((data.kind != Some(CounterpartyKind::Person)
        && data.tax_system == Some(CounterpartyTaxSystem::General))
    .then_some(item))
}

/// The income accounts of the services sold: 703, and the accounts that the card of a service may
/// name instead (713 of a lease, 719).
const SERVICE_INCOME: [&str; 3] = [
    acc::REVENUE_SERVICES.code(),
    acc::OPERATING_LEASE_INCOME.code(),
    acc::OTHER_OPERATING_INCOME_ITEMS.code(),
];

/// Whether the counterparty bought only goods (Кт 701 / 702, no services) from the beginning of
/// the year: the 2nd group may sell goods to anyone, the restriction is about services.
fn goods_only_buyer(
    ctx: &ReadCtx<'_>,
    org: &Id,
    cp: Ref<Counterparty>,
    period: Period,
) -> Result<bool> {
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Date::from_ymd_opt(period.year(), 1, 1),
        to: Some(period.last_day()),
        account: Some(acc::CUSTOMERS.code().into()),
        sub_filter: [Some(cp.to_string()), None, None],
        ..Default::default()
    })?;
    let goods = entries.iter().any(|e| {
        e.entry
            .cr
            .starts_with(module_sdk_ledger::acc::REVENUE_FINISHED_GOODS.code())
            || e.entry
                .cr
                .starts_with(module_sdk_ledger::acc::REVENUE_GOODS.code())
    });
    let services = entries
        .iter()
        .any(|e| SERVICE_INCOME.iter().any(|a| e.entry.cr.starts_with(a)));
    Ok(goods && !services)
}

/// The 2nd group serves only single tax payers and the population (пп. 2 п. 291.4 ПКУ). This is
/// checked both on sales of services (Дт 361 Кт 703, 713, 719) and on income book receipts, because
/// most FOPs of the 2nd group keep cash-basis records without sales documents (п. 292.6 ПКУ). A
/// violation obliges the payer to move to the 3rd group from the first day of the month following
/// the quarter of the violation (пп. 298.2.3 п. 298.2 ПКУ).
fn g2_buyers(
    ctx: &ReadCtx<'_>,
    org: &Id,
    t: &Timeline,
    period: Period,
    out: &mut StepOutcome,
) -> Result<()> {
    let in_g2 =
        |d: Date| t.single_on(d).map(OnDate::into_value).and_then(|s| s.group) == Some(Group::G2);
    let transition = date(calendar::next_quarter_start(period.last_day()));
    let cause = "ФОП групи 2 надає послуги лише платникам єдиного податку та населенню (пп. 2 п. 291.4 ПКУ); \
                 у разі порушення платник зобов'язаний перейти до групи 3 з першого числа місяця, наступного за кварталом порушення (пп. 298.2.3 п. 298.2 ПКУ)";
    let mut seen: Vec<Id> = Vec::new();
    let mut sales = Vec::new();
    for income in SERVICE_INCOME {
        sales.extend(ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(period.first_day()),
            to: Some(period.last_day()),
            cr: Some(income.into()),
            ..Default::default()
        })?);
    }
    let chart = ctx.chart()?;
    for e in sales {
        let of_customer = e.entry.dr.starts_with(acc::CUSTOMERS.code());
        if !e.entry.cr.starts_with(acc::REVENUE_SERVICES.code()) && !of_customer {
            // The kopecks of the VAT (Дт 641 Кт 719) and other income without a buyer.
            continue;
        }
        // A sale by a Z-report names no buyer: 333 of a card payment is kept by the cash flow item,
        // the money of the desk by the desk. Its buyers are the population.
        let Some(slot) = chart
            .get(&e.entry.dr)
            .and_then(|a| a.subconto_index(Counterparty::CODE))
        else {
            continue;
        };
        // A blank subconto is no buyer to check.
        let what = "аналітика «Контрагент» рахунку розрахунків з покупцем";
        let stored = e.entry.dr_sub.get(slot).and_then(Option::as_deref);
        let Some(cp) = module_sdk_ledger::stored_id(stored, what)? else {
            continue;
        };
        if seen.contains(&cp) || !in_g2(e.moment.date) {
            continue;
        }
        let Some(item) = general_payer(ctx, &cp)? else {
            continue;
        };
        seen.push(cp);
        out.diagnostics.push(
            Notice::new(
                FopNotice::G2ServiceToGeneral,
                format!(
                    "Послуги надано {} — платнику на загальній системі оподаткування. Якщо це так, з {transition} ви зобов'язані перейти до групи 3",
                    item.name
                ),
            )
            .cause(cause)
            .link(Link::Document { id: e.recorder_id })
            .into(),
        );
    }
    for m in income::income_rows(ctx, org, period.first_day(), period.last_day())? {
        let r = record(&m)?;
        if !r.kind.is_income() || !r.amount.is_positive() || !in_g2(m.moment.date) {
            continue;
        }
        let Some(cp) = r.counterparty.map(|c| c.id()) else {
            continue;
        };
        if seen.contains(&cp) {
            continue;
        }
        let Some(item) = general_payer(ctx, &cp)? else {
            continue;
        };
        seen.push(cp);
        if goods_only_buyer(ctx, org, Ref::new(cp), period)? {
            continue;
        }
        out.diagnostics.push(
            Notice::new(
                FopNotice::G2ServiceToGeneral,
                format!(
                    "{} отримано {} грн від {} — платника на загальній системі оподаткування. Якщо це оплата послуг, з {transition} ви зобов'язані перейти до групи 3",
                    date(m.moment.date),
                    format::amount(r.amount),
                    item.name
                ),
            )
            .cause(cause)
            .link(Link::Document { id: m.recorder_id })
            .into(),
        );
    }
    Ok(())
}
