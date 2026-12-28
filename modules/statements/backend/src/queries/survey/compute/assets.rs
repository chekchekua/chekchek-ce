//! The stocks (гр. 11–16 of section 3, section 7) and the non-current assets (section 8) of
//! № 1-підприємництво.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::{OpeningSide, opening_side};

use super::{AssetMoves, Survey, starts_any};
use crate::queries::survey::attrs::{Attrs, asset_rows};

/// The year of the form: the day before it, its last day and its entries.
pub(super) struct FormYear<'a> {
    pub before: NaiveDate,
    pub to: NaiveDate,
    pub entries: &'a [StoredGlEntry],
}

impl FormYear<'_> {
    /// The balances entered in the year: the start of the year in the first year in the program.
    fn opening(&self, accounts: &[&str]) -> Amount {
        self.entries.iter().fold(Amount::ZERO, |v, e| {
            let g = &e.entry;
            match opening_side(g) {
                Some(OpeningSide::Debit) if starts_any(&g.dr, accounts) => v + g.amount,
                Some(OpeningSide::Credit) if starts_any(&g.cr, accounts) => v - g.amount,
                _ => v,
            }
        })
    }
}

/// How a document disposes of an asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Disposal {
    /// A transfer to 286 or a sale (943): «продаж».
    Sale,
    /// A write-off to 976: «ліквідація».
    Liquidation,
}

/// The original cost of the asset cards (10, 11, 12, 16) at the end of a day by card.
pub(super) fn asset_balances(
    ctx: &ReadCtx<'_>,
    org: &Id,
    date: NaiveDate,
) -> Result<BTreeMap<String, Amount>> {
    let mut out = BTreeMap::new();
    for prefix in ["10", "11", "12"] {
        if ctx.account(prefix)?.is_none() {
            continue;
        }
        for r in ctx.account_balance(
            org,
            &AccountQuery::new(prefix).by_subconto(1),
            MomentBound::end_of_day(date),
        )? {
            if let Some(c) = &r.sub[0] {
                *out.entry(c.clone()).or_default() += r.net();
            }
        }
    }
    Ok(out)
}

fn net_at(ctx: &ReadCtx<'_>, org: &Id, prefixes: &[&str], date: NaiveDate) -> Result<Amount> {
    let mut v = Amount::ZERO;
    for p in prefixes {
        if ctx.account(p)?.is_some() {
            v += ctx.account_net(org, &AccountQuery::new(p), MomentBound::end_of_day(date))?;
        }
    }
    Ok(v)
}

/// The stocks of section 3 (гр. 11–16) and of section 7.
pub(super) fn stocks(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: &FormYear<'_>,
    s: &mut Survey,
) -> Result<()> {
    let pair = |accounts: &[&str]| -> Result<(Amount, Amount)> {
        Ok((
            net_at(ctx, org, accounts, year.before)? + year.opening(accounts),
            net_at(ctx, org, accounts, year.to)?,
        ))
    };
    s.wip = pair(&["23", "25"])?;
    s.finished = pair(&["26", "27"])?;
    s.goods = pair(&["281", "282", "283", "284"])?;
    s.materials_stock = pair(&["20", "22"])?;
    Ok(())
}

/// Section 8: the balances by card and the movements of the year.
pub(super) fn non_current_assets(
    ctx: &ReadCtx<'_>,
    org: &Id,
    year: &FormYear<'_>,
    s: &mut Survey,
    a: &mut Attrs,
) -> Result<()> {
    let mut section = Section8 {
        ctx,
        chart: ctx.chart()?,
        disposals: disposals(year.entries),
        s,
        a,
    };
    section.add_balances(org, year)?;
    for e in year.entries {
        let g = &e.entry;
        // The balances entered in the year belong to the start of the year.
        if let Some(side) = opening_side(g) {
            section.add_opening(g, side)?;
            continue;
        }
        if g.dr.starts_with(acc::FINANCIAL_RESULTS.code())
            || g.cr.starts_with(acc::FINANCIAL_RESULTS.code())
        {
            continue;
        }
        section.add_receipt(g)?;
        section.add_disposal(g, e.recorder_id)?;
        section.add_depreciation(g)?;
    }
    Ok(())
}

/// The kind of the disposal by document; a document with a sale is a sale.
fn disposals(entries: &[StoredGlEntry]) -> HashMap<Id, Disposal> {
    let mut kinds = HashMap::new();
    for e in entries.iter().filter(|e| is_asset(&e.entry.cr)) {
        let dr = &e.entry.dr;
        if starts_any(dr, &["286", "943"]) {
            kinds.insert(e.recorder_id, Disposal::Sale);
        } else if dr.starts_with(acc::NONCURRENT_ASSET_WRITE_OFF.code()) {
            kinds.entry(e.recorder_id).or_insert(Disposal::Liquidation);
        }
    }
    kinds
}

fn is_revaluation(account: &str) -> bool {
    starts_any(account, &["411", "412", "975"])
}

fn is_wear(account: &str) -> bool {
    account.starts_with(acc::DEPRECIATION.code())
}

fn is_investment(account: &str) -> bool {
    account.starts_with(acc::CAPITAL_INVESTMENTS.code())
}

/// The rows of section 8 as they are filled.
struct Section8<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    chart: Chart,
    disposals: HashMap<Id, Disposal>,
    s: &'a mut Survey,
    a: &'a mut Attrs,
}

impl Section8<'_, '_> {
    /// The row of a ledger side.
    fn row(&mut self, account: &str, sub: &Option<String>) -> Result<&mut AssetMoves> {
        let row = asset_row(self.ctx, self.a, &self.chart, account, sub)?;
        Ok(self.s.assets.entry(row).or_default())
    }

    fn add_balances(&mut self, org: &Id, year: &FormYear<'_>) -> Result<()> {
        for (date, start) in [(year.before, true), (year.to, false)] {
            for prefix in ["10", "11", "12", "16", "13", "15", "286"] {
                if self.ctx.account(prefix)?.is_none() {
                    continue;
                }
                let by_card = AccountQuery::new(prefix).by_subconto(1);
                let at = MomentBound::end_of_day(date);
                for r in self.ctx.account_balance(org, &by_card, at)? {
                    let m = self.row(&r.account, &r.sub[0])?;
                    match (is_wear(&r.account), start) {
                        (false, true) => m.start += r.dr - r.cr,
                        (false, false) => m.end += r.dr - r.cr,
                        (true, true) => m.wear_start += r.cr - r.dr,
                        (true, false) => m.wear_end += r.cr - r.dr,
                    }
                }
            }
        }
        Ok(())
    }

    fn add_opening(&mut self, g: &GlEntry, side: OpeningSide) -> Result<()> {
        let (account, sub, v) = match side {
            OpeningSide::Debit => (&g.dr, &g.dr_sub[0], g.amount),
            OpeningSide::Credit => (&g.cr, &g.cr_sub[0], Amount::ZERO - g.amount),
        };
        if is_wear(account) {
            self.row(account, sub)?.wear_start -= v;
        } else if is_asset(account) {
            self.row(account, sub)?.start += v;
        }
        Ok(())
    }

    fn add_receipt(&mut self, g: &GlEntry) -> Result<()> {
        if !is_asset(&g.dr) || is_asset_same_kind(&g.cr, &g.dr) {
            return Ok(());
        }
        let used = self.a.asset(self.ctx, &g.dr_sub[0], &g.dr)?.used;
        let m = self.row(&g.dr, &g.dr_sub[0])?;
        if is_revaluation(&g.cr) {
            m.revaluation += g.amount;
            return Ok(());
        }
        m.received += g.amount;
        if !used && !is_investment(&g.dr) {
            m.received_new += g.amount;
        }
        Ok(())
    }

    fn add_disposal(&mut self, g: &GlEntry, recorder: Id) -> Result<()> {
        if !is_asset(&g.cr) || is_asset_same_kind(&g.dr, &g.cr) {
            return Ok(());
        }
        let kind = self
            .disposals
            .get(&recorder)
            .copied()
            .filter(|_| !is_investment(&g.cr));
        let m = self.row(&g.cr, &g.cr_sub[0])?;
        if is_revaluation(&g.dr) {
            m.revaluation -= g.amount;
            return Ok(());
        }
        m.disposed += g.amount;
        match kind {
            Some(Disposal::Sale) => m.sold += g.amount,
            Some(Disposal::Liquidation) => m.liquidated += g.amount,
            None => {}
        }
        Ok(())
    }

    /// The depreciation accrued (гр. 14 / 13): the credit of 13 for the year, the capitalised too,
    /// without the revaluation of the wear (the impairment, Дт 972, is no depreciation).
    fn add_depreciation(&mut self, g: &GlEntry) -> Result<()> {
        if is_wear(&g.cr)
            && !starts_any(&g.dr, &["13", "972"])
            && !is_revaluation(&g.dr)
            && !is_asset(&g.dr)
        {
            self.row(&g.cr, &g.cr_sub[0])?.depreciation += g.amount;
        }
        Ok(())
    }
}

/// Whether `account` is one of the original cost or investment accounts of section 8.
fn is_asset(account: &str) -> bool {
    starts_any(account, &["10", "11", "12", "15", "16", "286"])
}

/// Whether a move is between accounts of the same kind (a transfer from 15 to 10 is a receipt on 10
/// and a disposal from 15; a transfer between sub-accounts of 10 is not a receipt).
fn is_asset_same_kind(other: &str, account: &str) -> bool {
    let group = |a: &str| -> &'static str {
        if a.starts_with("15") {
            "15"
        } else if a.starts_with("286") {
            "286"
        } else if starts_any(a, &["10", "11", "12", "16"]) {
            "assets"
        } else {
            ""
        }
    };
    let g = group(account);
    !g.is_empty() && group(other) == g
}

/// The section 8 row for a ledger side: capital investments (15) go to 1400, assets held for sale
/// (286) to 1500, accumulated depreciation (13) to the row of its card, and assets to the row of
/// the kind on the card.
fn asset_row(
    ctx: &ReadCtx<'_>,
    a: &mut Attrs,
    chart: &Chart,
    account: &str,
    sub: &Option<String>,
) -> Result<String> {
    if account.starts_with(acc::CAPITAL_INVESTMENTS.code()) {
        return Ok("1400".into());
    }
    if account.starts_with(acc::ASSETS_HELD_FOR_SALE.code()) {
        return Ok("1500".into());
    }
    let has_card = chart.get(account).is_some_and(|found| {
        found
            .subconto_index(module_sdk_ledger::assets::FIXED_ASSET)
            .is_some()
    });
    let sub = if has_card { sub } else { &None };
    if account.starts_with(acc::DEPRECIATION.code()) && sub.is_none() {
        let by = match account.get(..3) {
            Some(a) if acc::INTANGIBLE_ASSET_AMORTIZATION.is(a) => "1300",
            Some(a) if acc::BIOLOGICAL_ASSET_DEPRECIATION.is(a) => "1170",
            Some(a) if acc::INVESTMENT_PROPERTY_DEPRECIATION.is(a) => "1200",
            Some(a) if acc::OTHER_TANGIBLE_ASSET_DEPRECIATION.is(a) => "1190",
            _ => "1140",
        };
        return Ok(by.into());
    }
    if account.starts_with(acc::LONG_TERM_BIOLOGICAL_ASSETS.code()) {
        return Ok(
            if account.starts_with(acc::PLANT_BIOLOGICAL_ASSETS_AT_FAIR_VALUE.code())
                || account.starts_with(acc::PLANT_BIOLOGICAL_ASSETS_AT_COST.code())
            {
                "1170".into()
            } else {
                "1180".into()
            },
        );
    }
    let card = a.asset(ctx, sub, account)?;
    Ok(asset_rows(card.kind).0.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asset_moves_between_kinds() {
        assert!(is_asset_same_kind("104", "1041"));
        assert!(!is_asset_same_kind("152", "104"));
        assert!(is_asset_same_kind("152", "154"));
        assert!(!is_asset_same_kind("631", "104"));
    }
}
