//! The part of `consignment.checks` about the goods of committents: we are the commission agent.
//!
//! * `committent_not_reported` (warning): goods of a committent are sold, and the month ends without
//!   «Звіт комітентові» for them (ЦКУ ст. 1022 ч. 1), so our fee is not in the income;
//! * `committent_vat_differs` (warning): the credit balance of 644 with a committent is not the VAT
//!   of its goods left on 024 ([`crate::documents::committent`]): its tax invoice for the goods, or
//!   its adjustment for a return or another price, is not entered.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DimValue, Ref};
use module_sdk_ledger::vat::VatRates;

use crate::documents::committent::Committent;
use crate::documents::common::Prices;
use crate::documents::held_stock::Held;
use crate::registers::committent_sales::{COMMITTENT_SALES, F};
use crate::rules::notices::ConsignmentNotice;

/// A committent and a contract of commission.
type Deal = (Ref<Counterparty>, Ref<Contract>);

/// The goods of committents on 024 by contract: the item and its value.
type GoodsHeld = BTreeMap<Deal, Vec<(Ref<Item>, Amount)>>;

/// Adds the notices of the month; `false` if there are no goods of committents.
pub(super) fn run(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    out: &mut StepOutcome,
) -> Result<bool> {
    let at = MomentBound::end_of_day(period.last_day());
    let not_reported = not_reported(ctx, org, at, out)?;
    let held = held(ctx, org, at)?;
    vat_of_held(ctx, org, period, &held, out)?;
    Ok(not_reported || !held.is_empty())
}

/// The goods sold and not reported at the end of the month, by contract.
fn not_reported(
    ctx: &ReadCtx<'_>,
    org: &Id,
    at: MomentBound,
    out: &mut StepOutcome,
) -> Result<bool> {
    let mut deals: BTreeMap<Deal, Amount> = BTreeMap::new();
    for r in ctx.balance(
        COMMITTENT_SALES,
        org,
        at,
        &DimFilter::new(),
        &[F.counterparty.name(), F.contract.name()],
    )? {
        let amount = r.amount(F.amount.name())?;
        if r.qty(F.qty.name())?.is_zero() && amount.is_zero() {
            continue;
        }
        let (Some(cp), Some(contract)) = (
            Ref::<Counterparty>::from_dim(F.counterparty.name(), r.dim(F.counterparty.name()))?,
            Ref::<Contract>::from_dim(F.contract.name(), r.dim(F.contract.name()))?,
        ) else {
            continue;
        };
        *deals.entry((cp, contract)).or_default() += amount;
    }
    let names = ctx.names();
    for ((cp, contract), amount) in &deals {
        out.diagnostics.push(
            Notice::new(
                ConsignmentNotice::CommittentNotReported,
                format!(
                    "{}, договір «{}»: продано товарів на {}, а у «Звіті комітентові» їх немає — винагорода не потрапила в дохід",
                    names.get(&cp.id().to_string()),
                    names.get(&contract.id().to_string()),
                    module_sdk_ledger::format::money(*amount)
                ),
            )
            .into(),
        );
    }
    Ok(!deals.is_empty())
}

/// The goods of committents on 024 at the end of the month, by contract: the item and its value.
fn held(ctx: &ReadCtx<'_>, org: &Id, at: MomentBound) -> Result<GoodsHeld> {
    let mut out: GoodsHeld = BTreeMap::new();
    let query = AccountQuery::new(Held::Goods.account()).by_subconto(3);
    for r in ctx.account_balance(org, &query, at)? {
        let (Some(item), Some(cp), Some(contract)) = (
            Ref::<Item>::from_dim("item", r.sub[0].as_deref())?,
            Ref::<Counterparty>::from_dim("counterparty", r.sub[1].as_deref())?,
            Ref::<Contract>::from_dim("contract", r.sub[2].as_deref())?,
        ) else {
            continue;
        };
        out.entry((cp, contract)).or_default().push((item, r.net()));
    }
    Ok(out)
}

/// Compares the credit balance of 644 with the VAT of the goods left on 024.
fn vat_of_held(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    held: &GoodsHeld,
    out: &mut StepOutcome,
) -> Result<()> {
    let end = period.last_day();
    let rates = VatRates::on(ctx, end)?;
    let names = ctx.names();
    for ((cp, contract), goods) in held {
        if !Committent::on(ctx, org, end, *cp, *contract)?.gives_credit() {
            continue;
        }
        let mut expected = Amount::ZERO;
        for (item, value) in goods {
            let rate = module_sdk_ledger::vat::item_rate_of(ctx, *item, &rates)?;
            expected += Prices::vat_in(&rates, *value, Some(rate));
        }
        let query = AccountQuery::new(acc::TAX_CREDIT.code())
            .sub(0, cp.id())
            .sub(1, contract.id());
        let credited = -ctx.account_net(org, &query, MomentBound::end_of_day(end))?;
        // The goods and the tax invoice are rounded by different totals: a difference below 1 грн is
        // not a missing document.
        if (credited - expected).abs() < Amount::from_int(1) {
            continue;
        }
        out.diagnostics.push(
            Notice::new(
                ConsignmentNotice::CommittentVatDiffers,
                format!(
                    "{}, договір «{}»: ПДВ непроданих товарів на 024 — {}, а кредитове сальдо 644 — {}",
                    names.get(&cp.id().to_string()),
                    names.get(&contract.id().to_string()),
                    module_sdk_ledger::format::money(expected),
                    module_sdk_ledger::format::money(credited)
                ),
            )
            .cause("Не внесено вхідну податкову накладну комітента на передані товари або його розрахунок коригування — на повернення чи іншу ціну продажу")
            .into(),
        );
    }
    Ok(())
}
