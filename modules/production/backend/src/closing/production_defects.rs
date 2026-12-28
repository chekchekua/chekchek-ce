//! Step `production.defects` (33) writes off the month-end balance of 24 «Брак у виробництві» of
//! every (division, product): the losses within the norms (technological) to the cost of the
//! product (Дт 23 [defects, division, product]), the losses above the norms to the cost of sales
//! (Дт 901, or 903 for a division of services; НП(С)БО 16 п. 11). The defect acts of the month
//! decide the kind. Every act brings its own loss: its cost of the defect less whatever reduces the
//! losses of that same defect (the recovery from the culprit, the claim to the supplier, the waste
//! taken to stock), all of which the act credits to 24 (Інструкція № 291, рахунок 24: «суми
//! зменшення втрат від браку продукції … вартість утримання з винуватців браку»). Only what no act
//! accounts for (the opening balance) is divided between the kinds in proportion to the cost of the
//! acts. The costs of the repairs come from other documents (a requisition on 24): they are the loss of
//! the fixable defects.
//!
//! A (division, product) with a final defect of the shop is left to its level step when the defect
//! waits for the actual cost (the act was posted without a planned cost) or the product has output
//! in the month: the actual cost of a unit is known only there, so the level step values the defect
//! and then writes 24 off by the same rules ([`split_by_norm`], [`write_off`]). The same applies to a (division, product) with a final defect found in the
//! warehouse: the act took the cost from the stock, and the level step that corrects the batches of
//! the product writes 24 off after the costing has revalued the act.

use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use super::repair_costs::{self, RepairLoss};
use super::{Articles, codes_from_final_check, level_codes_from, link_card, money, step};
use crate::domain::calc::{Sub, allocate};
use crate::model::divisions::{DivisionSettings, OutputKind};
use crate::queries::month_data::{DefectActRec, DefectValue, MonthData};
use module_sdk_ledger::acc;

pub struct DefectsStep;

impl ClosingStep for DefectsStep {
    /// 2: the defects of a product with output are left to its level step.
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        step::DEFECTS
    }

    fn label(&self) -> &str {
        "Виробництво: списання втрат від браку"
    }

    fn order(&self) -> u32 {
        33
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn posts_to(&self) -> &[&str] {
        const {
            &[
                acc::PRODUCTION.code(),
                acc::PRODUCTION_DEFECTS.code(),
                acc::COST_OF_FINISHED_GOODS_SOLD.code(),
                acc::COST_OF_SERVICES.code(),
            ]
        }
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if !module_sdk_ledger::closing::applicability::module_runs(
            &read,
            crate::model::MODULE,
            org,
            period,
        )? {
            return Ok(StepOutcome::skipped());
        }
        let mut exclude = codes_from_final_check(read.app());
        exclude.extend(level_codes_from(1));
        exclude.push(step::DEFECTS);
        let data = MonthData::load(&read, org, period, &exclude)?;
        let mut out = StepOutcome::default();
        let pending: Vec<((Sub, Sub), Amount)> = data
            .ledger
            .bal24
            .iter()
            .filter(|(_, a)| !a.is_zero())
            .map(|(k, a)| (k.clone(), *a))
            .collect();
        if pending.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let articles = Articles::load(&read)?;
        let chart = read.chart()?;
        let names = read.names();
        for ((d, p), s) in pending {
            // A defect waiting for the actual cost is valued and closed by the level step; so is a
            // defect taken from the warehouse: the level step corrects the batches it came from.
            let key = (d.clone(), p.clone());
            if data.defects_closed_by_level(&key) || data.defects_from_warehouse(&key) {
                continue;
            }
            let settings = data.settings(&d)?;
            // saturate: a key without a product shows blank
            let pname = p.as_deref().map(|x| names.get(x)).unwrap_or_default();
            if s.is_negative() {
                out.diagnostics
                    .push(negative_balance(org, period, &settings.name, &pname, s)?);
                continue;
            }
            let acts = data
                .defect_acts
                .get(&(d.clone(), p.clone()))
                .cloned()
                // saturate: a key without movements has a zero balance
                .unwrap_or_default();
            let shares = act_shares(&data, &key, &acts, |a| booked_cost(&data, &key, a));
            let titles = (settings.name.as_str(), pname.as_str());
            let loss = split_with_repairs(&data, (&key, titles), s, &shares, &mut out)?;
            if loss.has_negative_part() {
                out.diagnostics
                    .push(act_exceeds(org, period, &settings.name, &pname)?);
                continue;
            }
            write_off(
                &chart,
                &articles,
                &data,
                DefectTarget {
                    division: &d,
                    product: &p,
                    name: &pname,
                },
                loss,
                &mut out.movements,
            )?;
        }
        if out.movements.gl.is_empty() && out.diagnostics.is_empty() {
            out.skipped = true;
        }
        Ok(out)
    }
}

/// The diagnostic of a credit balance of 24: the recoveries, claims and waste exceed the cost
/// of the defect.
pub(super) fn negative_balance(
    org: &Id,
    period: Period,
    division: &str,
    product: &str,
    balance: Amount,
) -> Result<Diagnostic> {
    Ok(Diagnostic::from(Notice::new(ProductionNotice::DefectNegative, format!(
            "{division}: на рахунку 24 за «{product}» кредитове сальдо {} — утримання, претензії й відходи більші за вартість браку",
            money(-balance)
        )).link(link_card(org, period, acc::PRODUCTION_DEFECTS.code(), None)?)))
}

/// The diagnostic for an act whose recovery, claim or waste exceeds its own cost of the defect: the
/// excess is not part of another act's loss and cannot reduce it.
pub(super) fn act_exceeds(
    org: &Id,
    period: Period,
    division: &str,
    product: &str,
) -> Result<Diagnostic> {
    Ok(Diagnostic::from(Notice::new(ProductionNotice::DefectNegative, format!(
            "{division}: за «{product}» утримання, претензії й відходи за актом про брак більші за вартість браку цього акта — різниця не зменшує втрат за іншими актами"
        )).link(link_card(org, period, acc::PRODUCTION_DEFECTS.code(), None)?)))
}

/// One defect act of a (division, product) as the write-off of 24 sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ActShare {
    /// «У межах норм».
    pub within: bool,
    /// The repaired units of a fixable defect: the costs of the repairs are its loss.
    pub repaired: Option<Qty>,
    /// The act's cost of the defect (its debits to 24, or the valuation at the closing).
    pub cost: Exact,
    /// What the act credits to 24: the recovery from the culprit, the claim, the waste.
    pub reduced: Exact,
}

/// The cost of the defect an act booked to 24 itself (its debits of 24 in the month).
pub(super) fn booked_cost(data: &MonthData, key: &(Sub, Sub), act: &DefectActRec) -> Exact {
    data.ledger
        .debit24
        .get(key)
        .and_then(|m| m.get(&act.id))
        .copied()
        // saturate: an act without a debit of 24 has none
        .unwrap_or(Amount::ZERO)
        .exact()
}

/// The acts of a (division, product) with their cost (`cost`) and their own credits to 24.
pub(super) fn act_shares<'d>(
    data: &MonthData,
    key: &(Sub, Sub),
    acts: impl IntoIterator<Item = &'d DefectActRec>,
    cost: impl Fn(&DefectActRec) -> Exact,
) -> Vec<ActShare> {
    let credits = data.ledger.credit24.get(key);
    acts.into_iter()
        .map(|a| ActShare {
            within: a.within,
            repaired: (a.value == DefectValue::Repair).then_some(a.qty),
            cost: cost(a),
            reduced: credits
                .and_then(|m| m.get(&a.id))
                .copied()
                // saturate: an act without credits has none
                .unwrap_or(Amount::ZERO)
                .exact(),
        })
        .collect()
}

/// The loss from a defect. A part is negative when an act reduces by more than its cost.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Loss {
    /// It goes to the cost of the product.
    pub within_norm: Amount,
    /// It goes to the cost of sales.
    pub over_norm: Amount,
}

impl Loss {
    pub fn has_negative_part(&self) -> bool {
        self.within_norm.is_negative() || self.over_norm.is_negative()
    }
}

/// The split of a debit balance of 24 with the costs of the repairs of the month, and the notices on
/// what the documents leave open: the costs without an act on a defect, the costs divided between the
/// acts by the quantities.
pub(super) fn split_with_repairs(
    data: &MonthData,
    (key, titles): (&(Sub, Sub), (&str, &str)),
    balance: Amount,
    acts: &[ActShare],
    out: &mut StepOutcome,
) -> Result<Loss> {
    let repairs = RepairLoss::of(&data.repairs(key), acts)?;
    let loss = split_by_norm(balance, acts, &repairs)?;
    out.diagnostics
        .extend(repair_costs::notices(data, key, titles, &repairs));

    let without_act = balance - repairs.within - repairs.over;
    if acts.is_empty() && !without_act.is_zero() {
        let (division, product) = titles;
        let of = match product {
            "" => "без виробу".to_string(),
            _ => format!("«{product}»"),
        };
        out.diagnostics.push(Diagnostic::from(Notice::new(
            ProductionNotice::DefectWithoutAct,
            format!(
                "{division}: витрати на брак {of} {} без акта про брак у місяці віднесено на собівартість реалізації як наднормативні",
                money(without_act)
            ),
        )));
    }
    Ok(loss)
}

/// Splits a debit balance of 24 into the parts within and above the norms (Інструкція № 291,
/// рахунок 24). Every act adds its own loss (its cost less its own reductions) to the part of its
/// kind, and the costs of the `repairs` add theirs ([`RepairLoss`]). The rest of the balance (the
/// opening balance, the costs that belong to no act) is divided in proportion to the cost of the
/// acts; if the costs are zero, the kind of the last act decides, and without an act of the month the
/// rest is above the norms. A part is negative when an act reduces by more than its cost, and the
/// caller reports it.
pub(super) fn split_by_norm(
    balance: Amount,
    acts: &[ActShare],
    repairs: &RepairLoss,
) -> Result<Loss> {
    let sum = |within: bool, f: fn(&ActShare) -> Exact| -> Exact {
        acts.iter().filter(|a| a.within == within).map(f).sum()
    };
    let own = |within: bool| sum(within, |a| a.cost - a.reduced).round(Rounding::Kopeck);
    let (own_norm, own_excess) = (own(true) + repairs.within, own(false) + repairs.over);
    let rest = balance - own_norm - own_excess;
    let (wn, we) = (sum(true, |a| a.cost), sum(false, |a| a.cost));
    let (rest_norm, rest_excess) = if rest.is_zero() {
        (Amount::ZERO, Amount::ZERO)
    } else if wn.is_zero() && we.is_zero() {
        // Without an act of the month nothing says that the loss is technological.
        if acts.last().is_some_and(|a| a.within) {
            (rest, Amount::ZERO)
        } else {
            (Amount::ZERO, rest)
        }
    } else {
        match allocate(rest, &[wn, we])?.as_slice() {
            [norm, excess] => (*norm, *excess),
            _ => {
                return Err(Error::internal(
                    "розподіл залишку рахунку 24 на дві частини",
                ));
            }
        }
    };
    Ok(Loss {
        within_norm: own_norm + rest_norm,
        over_norm: own_excess + rest_excess,
    })
}

/// The (division, product) whose balance of 24 is written off, with the product name for the
/// content of the entries.
#[derive(Debug, Clone, Copy)]
pub(super) struct DefectTarget<'a> {
    pub division: &'a Sub,
    pub product: &'a Sub,
    pub name: &'a str,
}

/// The account of the costs above the norms of a division: the cost of sales, 901, or 903 for a
/// division of services (НП(С)БО 16 п. 11).
pub(super) fn excess_account(
    data: &MonthData,
    settings: &DivisionSettings,
) -> module_sdk_ledger::typed::Account {
    match settings.output_kind {
        OutputKind::Services => acc::COST_OF_SERVICES.account(),
        OutputKind::Products => data.policy.defect_excess_account.account(),
    }
}

/// Writes off the balance of 24 of a (division, product), split into the parts within and above the
/// norms: within the norms to the cost of the product (Дт 23
/// [Втрати від браку, division, product]), above them to the cost of sales (Дт 901 / 903; НП(С)БО
/// 16 п. 11).
pub(super) fn write_off(
    chart: &Chart,
    articles: &Articles,
    data: &MonthData,
    target: DefectTarget<'_>,
    loss: Loss,
    movements: &mut MovementSet,
) -> Result<()> {
    let DefectTarget {
        division: d,
        product: p,
        name: pname,
    } = target;
    let settings = data.settings(d)?;
    let product_subs = |article: Option<&Id>| -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        if let Some(a) = article {
            v.push((ExpenseItem::CODE, a.to_string()));
        }
        if let Some(x) = d {
            v.push((Division::CODE, x.clone()));
        }
        if let Some(x) = p {
            v.push((Item::CODE, x.clone()));
        }
        v
    };
    if !loss.within_norm.is_zero() {
        movements.entry(
            GlEntry::between(
                acc::PRODUCTION.account(),
                acc::PRODUCTION_DEFECTS.account(),
                loss.within_norm,
            )
            .dr_by_kind(
                chart,
                crate::domain::calc::sub_ids(&product_subs(Some(&articles.defects)))?,
            )
            .cr_by_kind(chart, crate::domain::calc::sub_ids(&product_subs(None))?)
            .content(format!(
                "Втрати від браку в межах норм — до собівартості «{pname}»"
            )),
        );
    }
    if !loss.over_norm.is_zero() {
        let mut e = GlEntry::between(
            excess_account(data, &settings),
            acc::PRODUCTION_DEFECTS.account(),
            loss.over_norm,
        )
        .cr_by_kind(chart, crate::domain::calc::sub_ids(&product_subs(None))?)
        .content(format!(
            "Наднормативні втрати від браку «{pname}» — до собівартості реалізації"
        ));
        if let Some(x) = p {
            e = e.dr_subs([x.clone()]);
        }
        movements.entry(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amt(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn loss(within_norm: Amount, over_norm: Amount) -> Loss {
        Loss {
            within_norm,
            over_norm,
        }
    }

    fn act(within: bool, cost: &str, reduced: &str) -> ActShare {
        ActShare {
            within,
            repaired: None,
            cost: amt(cost).exact(),
            reduced: amt(reduced).exact(),
        }
    }

    fn repairs(within: Amount, over: Amount) -> RepairLoss {
        RepairLoss {
            within,
            over,
            ..RepairLoss::default()
        }
    }

    #[test]
    fn the_repairs_are_the_loss_of_the_fixable_defects() {
        // a final defect above the norms 200,00; the repairs 22,50 within them
        let acts = [act(false, "200", "0")];
        let of_repairs = repairs(amt("22.5"), Amount::ZERO);
        assert_eq!(
            split_by_norm(amt("222.5"), &acts, &of_repairs).unwrap(),
            loss(amt("22.5"), amt("200"))
        );
    }

    #[test]
    fn only_the_costs_of_the_named_acts_stay_within_the_norms_without_acts_of_the_month() {
        let of_repairs = repairs(amt("10"), Amount::ZERO);
        assert_eq!(
            split_by_norm(amt("25"), &[], &of_repairs).unwrap(),
            loss(amt("10"), amt("15"))
        );
    }

    #[test]
    fn a_recovery_reduces_the_loss_of_its_own_act() {
        // 30,00 within the norms; 10,00 above them less 8,00 from the culprit
        let acts = [act(true, "30", "0"), act(false, "10", "8")];
        assert_eq!(
            split_by_norm(amt("32"), &acts, &RepairLoss::default()).unwrap(),
            loss(amt("30"), amt("2"))
        );
    }

    #[test]
    fn the_rest_of_the_balance_follows_the_costs_of_the_acts() {
        // 20,00 of the opening balance, no reductions: 30 : 10
        let acts = [act(true, "30", "0"), act(false, "10", "0")];
        assert_eq!(
            split_by_norm(amt("60"), &acts, &RepairLoss::default()).unwrap(),
            loss(amt("45"), amt("15"))
        );
    }

    #[test]
    fn zero_costs_follow_the_last_act() {
        assert_eq!(
            split_by_norm(
                amt("12.5"),
                &[act(true, "0", "0"), act(false, "0", "0")],
                &RepairLoss::default()
            )
            .unwrap(),
            loss(Amount::ZERO, amt("12.5"))
        );
        assert_eq!(
            split_by_norm(amt("12.5"), &[], &RepairLoss::default()).unwrap(),
            loss(Amount::ZERO, amt("12.5"))
        );
    }

    #[test]
    fn a_recovery_above_the_cost_of_its_act_is_negative() {
        let acts = [act(true, "30", "0"), act(false, "10", "15")];
        let split = split_by_norm(amt("25"), &acts, &RepairLoss::default()).unwrap();
        assert_eq!(split, loss(amt("30"), amt("-5")));
        assert!(split.has_negative_part());
    }
}
