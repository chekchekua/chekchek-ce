//! Form № 3-н, the cash flow statement by the indirect method: the result before tax, adjusted
//! for the non-cash items and for the changes of the working capital lines of the balance sheet.
//! Sections II and III come from the direct method, which is also the control of section I.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::format::money;
use module_sdk_ledger::gl::CorrQuery;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::is_opening_entry;

use super::{Cache, FX_ACCOUNTS, INTEREST_ACCOUNT, is_asset_sale, is_cash};
use crate::model::PROFIT_TAX_ITEM;
use crate::model::edition::{Edition, Side};
use crate::model::policy::InterestActivity;
use crate::queries::compute::{
    Part, StatementColumn, SubCodes, apply_formulas, balance_parts, needs_split, signed_by,
};
use crate::rules::notices::StatementsNotice as N;
use module_sdk_ledger::core_catalogs::{CashFlowActivity, CashFlowKind};
use module_sdk_ledger::fx::REVALUATION as FX_REVALUATION;

/// Accounts of non-cash non-operating corresponding entries excluded from the changes of the
/// working capital lines («Правило Δ для оборотних статей»).
const NON_OPERATING_CORR: &[&str] = &[
    acc::OPENING_BALANCES.code(),
    acc::FIXED_ASSETS.code(),
    acc::OTHER_TANGIBLE_ASSETS.code(),
    acc::INTANGIBLE_ASSETS.code(),
    acc::DEPRECIATION.code(),
    acc::LONG_TERM_INVESTMENTS.code(),
    acc::CAPITAL_INVESTMENTS.code(),
    acc::LONG_TERM_BIOLOGICAL_ASSETS.code(),
    acc::DEFERRED_TAX_ASSETS.code(),
    acc::LONG_TERM_RECEIVABLES.code(),
    acc::GOODWILL.code(),
    acc::REGISTERED_CAPITAL.code(),
    acc::REVALUATION_CAPITAL.code(),
    acc::ADDITIONAL_CAPITAL.code(),
    acc::RESERVE_CAPITAL.code(),
    acc::RETAINED_EARNINGS.code(),
    acc::WITHDRAWN_CAPITAL.code(),
    acc::UNPAID_CAPITAL.code(),
    acc::LONG_TERM_LOANS.code(),
    acc::LONG_TERM_BILLS_ISSUED.code(),
    acc::BONDS.code(),
    acc::LONG_TERM_LEASE_LIABILITIES.code(),
    acc::DEFERRED_TAX_LIABILITIES.code(),
    acc::OTHER_LONG_TERM_LIABILITIES.code(),
    acc::SHORT_TERM_LOANS.code(),
    acc::CURRENT_PORTION_OF_LONG_TERM_DEBT.code(),
    acc::DIVIDENDS_PAYABLE.code(),
    acc::ACCRUED_INTEREST.code(),
];

/// Accounts whose correspondence with 13 is not the depreciation of the period (line 3505): the
/// write-offs, the revaluation and the impairment losses.
const NOT_DEPRECIATION_CORR: &[&str] = &[
    acc::FIXED_ASSETS.code(),
    acc::OTHER_TANGIBLE_ASSETS.code(),
    acc::INTANGIBLE_ASSETS.code(),
    acc::DEPRECIATION.code(),
    acc::REVALUATION_CAPITAL.code(),
    acc::FINANCIAL_RESULTS.code(),
    acc::IMPAIRMENT_LOSSES.code(),
];

/// The balance sheet lines (form 1) of each working capital line of form 3-н:
/// `(line of 3-н, balance lines, sign)`. The sign is −1 for assets (an increase reduces the cash)
/// and +1 for liabilities.
const WORKING_CAPITAL: &[(&str, &[&str], i64)] = &[
    ("3551", &["1100"], -1),
    ("3552", &["1110"], -1),
    ("3553", &["1125"], -1),
    ("3554", &["1130", "1135", "1140", "1145", "1155"], -1),
    ("3556", &["1170"], -1),
    ("3557", &["1190"], -1),
    ("3561", &["1615"], 1),
    ("3562", &["1620"], 1),
    ("3563", &["1625"], 1),
    ("3564", &["1630"], 1),
    // 3566 — доходи майбутніх періодів, 3567 — інші поточні зобов'язання (НП(С)БО 1,
    // додаток 3, ред. наказу № 624 від 07.11.2023; коду 3565 немає)
    ("3566", &["1665"], 1),
    ("3567", &["1635", "1640", "1645", "1690"], 1),
];

/// Income and expense accounts whose turnovers line 3520 of form 3-н takes out of the result
/// (the non-operating and non-cash items; 712 / 943 — only the sale of non-current assets).
const RESULT_IN_3520: &[&str] = &[
    acc::EQUITY_PARTICIPATION_INCOME.code(),
    acc::FINANCIAL_INVESTMENT_SALES_INCOME.code(),
    acc::IMPAIRMENT_REVERSAL_INCOME.code(),
    acc::DONATED_ASSETS_INCOME.code(),
    acc::OTHER_INCOME_ITEMS.code(),
    acc::EQUITY_PARTICIPATION_LOSSES.code(),
    acc::COST_OF_INVESTMENTS_SOLD.code(),
    acc::IMPAIRMENT_LOSSES.code(),
    acc::NONCURRENT_ASSET_MARKDOWN.code(),
    acc::NONCURRENT_ASSET_WRITE_OFF.code(),
];

/// The «у тому числі» line of 3520 an account of [`RESULT_IN_3520`] goes to (НП(С)БО 1, додаток
/// 3 «Перелік додаткових статей», ред. наказу № 624 від 07.11.2023): 3521 участь у
/// капіталі (72, 96), 3523 реалізація необоротних активів, утримуваних для продажу (712 / 943 зі
/// статтями продажу і вибуття — П(С)БО 27: необоротні активи продаються через 286; unverified), 3524
/// реалізація фінансових інвестицій (741, 971), 3526 зменшення (відновлення) корисності (742,
/// 972). 3522 «зміна справедливої вартості» не має своєї статті серед них (unverified); 745, 746,
/// 975, 976 — лише в 3520.
fn line_3520_detail(prefix: &str) -> Option<&'static str> {
    Some(match prefix {
        "72" | "96" => "3521",
        "712" | "943" => "3523",
        "741" | "971" => "3524",
        "742" | "972" => "3526",
        _ => return None,
    })
}

/// An analytics item: the kind of the subconto and the code.
type ItemOf = (&'static str, &'static str);

/// The accounts whose turnovers go to line 3520: `(prefix, sign, item)`. The sign is −1 for income
/// (taken out of the result) and +1 for expenses (added back). The item limits the account to the sale of non-current assets. Keep in step with
/// [`RESULT_IN_3520`].
const NON_CASH_RESULTS: &[(&str, i64, Option<ItemOf>)] = &[
    ("72", -1, None),
    ("741", -1, None),
    ("742", -1, None),
    ("745", -1, None),
    ("746", -1, None),
    ("96", 1, None),
    ("971", 1, None),
    ("972", 1, None),
    ("975", 1, None),
    ("976", 1, None),
    ("712", -1, Some(("income_item", "asset_sale"))),
    ("943", 1, Some(("expense_item", "asset_disposal"))),
];

/// Accounts left out of the working capital entirely: dividends payable (shown in 3355) and
/// interest payable (expense added back in 3540, payments in 3360 / 3585).
const WC_EXCLUDED_ACCOUNTS: &[&str] =
    &[acc::DIVIDENDS_PAYABLE.code(), acc::ACCRUED_INTEREST.code()];

type Sub = [Option<String>; 3];

/// An account and its analytics as the balance of the edition splits them.
type Key = (String, Sub);

/// A working capital line of form 3-н and the balance sheet lines that form it.
struct ExpandedLine {
    line: &'static str,
    /// The account lines of form 1 with their signs.
    parts: Vec<(i64, String)>,
    /// −1 for assets, +1 for liabilities.
    sign: i64,
}

impl ExpandedLine {
    /// An amount as a change of the cash: an increase of an asset reduces it.
    fn cash_effect(&self, change: Amount) -> Amount {
        if self.sign < 0 { -change } else { change }
    }
}

/// The account lines of a balance sheet line with their signs: a formula line is replaced by
/// its components (form 1: 1100 = 1101 + 1102 + 1103 + 1104).
fn expand_line(ed: &Edition, line: &str, sign: i64, out: &mut Vec<(i64, String)>, depth: usize) {
    match ed.formula(line) {
        Some(terms) if depth < 16 => {
            for (k, c) in terms {
                expand_line(ed, c, sign * k, out, depth + 1);
            }
        }
        _ => out.push((sign, line.to_string())),
    }
}

/// Inputs of the indirect method.
pub struct IndirectInputs<'a> {
    pub entries: &'a [StoredGlEntry],
    pub period: (NaiveDate, NaiveDate),
    /// Form 1 edition (the working capital lines and its mapping).
    pub balance: &'a Edition,
    /// Ф2 2290 (signed result before tax) and 2250 (financial expenses), exact.
    pub result_before_tax: Amount,
    pub finance_costs: Amount,
    pub direct: &'a StatementColumn,
    /// Exact line 1165 of the balance sheet at the end of the period.
    pub cash_end: Amount,
}

/// Form № 3-н for `from..=to`: values signed (+ надходження, − видаток).
pub fn indirect(
    ctx: &ReadCtx<'_>,
    org: &Id,
    inp: &IndirectInputs<'_>,
    ed: &Edition,
) -> Result<StatementColumn> {
    let mut form = Indirect::new(ctx, org, inp)?;

    form.col.values.insert("3500".into(), inp.result_before_tax);
    form.depreciation()?;
    form.provisions();
    let interest_paid = form.exchange_differences_and_payments()?;
    form.non_cash_results()?;
    form.col.add("3540", "95", inp.finance_costs);
    if !interest_paid.is_zero() {
        form.col.add("3585", INTEREST_ACCOUNT, interest_paid);
    }

    let mut working_capital = form.working_capital_changes()?;
    form.exclude_non_operating(&mut working_capital)?;
    form.put_working_capital(&working_capital);

    form.sections_of_direct_method(ed);
    apply_formulas(&ed.lines, &mut form.col.values);

    form.controls();
    Ok(form.col)
}

/// Form № 3-н being filled.
struct Indirect<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    inp: &'a IndirectInputs<'a>,
    /// The day before the period.
    before: NaiveDate,
    chart: Chart,
    cache: Cache,
    codes: SubCodes,
    col: StatementColumn,
}

impl<'a, 'c> Indirect<'a, 'c> {
    fn new(ctx: &'a ReadCtx<'c>, org: &'a Id, inp: &'a IndirectInputs<'a>) -> Result<Self> {
        let (from, to) = inp.period;
        let before = from
            .pred_opt()
            .ok_or_else(|| Error::internal(format!("немає дня перед {from}")))?;

        Ok(Indirect {
            ctx,
            org,
            inp,
            before,
            chart: ctx.chart()?,
            cache: Cache::new(org, to),
            codes: SubCodes::default(),
            col: StatementColumn::default(),
        })
    }

    /// Line 3505, depreciation: the credit turnover of 13 except write-offs, revaluation and the
    /// impairment losses (Дт 972: П(С)БО 28). The latter are added back in 3520 with the other
    /// non-operating expenses, so counting them here as well would add them twice.
    fn depreciation(&mut self) -> Result<()> {
        let (from, to) = self.inp.period;
        let mut total = Amount::ZERO;

        if self.ctx.account(acc::DEPRECIATION.code())?.is_some() {
            let account = acc::DEPRECIATION.account();
            for r in self.ctx.movement_turnovers(self.org, &account, from, to)? {
                if !starts_with_any(r.corr(), NOT_DEPRECIATION_CORR) {
                    total += r.cr();
                }
            }
        }

        self.col.add("3505", "13", total);
        Ok(())
    }

    /// Line 3510, the change of provisions (47, credit balance) from the entries of the period.
    /// Opening balances entered in the period (Дт / Кт 00) are left out, because they are not a
    /// change of the year; the working capital lines and the cash at the beginning (3405) treat
    /// them the same way.
    fn provisions(&mut self) {
        let mut change = Amount::ZERO;

        for e in self.inp.entries {
            let g = &e.entry;
            if is_opening_entry(g) {
                continue;
            }
            match (
                g.dr.starts_with(acc::PROVISIONS.code()),
                g.cr.starts_with(acc::PROVISIONS.code()),
            ) {
                (false, true) => change += g.amount,
                (true, false) => change -= g.amount,
                _ => {}
            }
        }

        self.col.add("3510", "47", change);
    }

    /// Line 3515 (unrealized exchange differences: the step fx, or entries of the fx item on cash)
    /// and line 3580 (the profit tax paid). Returns the interest paid on loans used in operating
    /// activity, for line 3585; the rest stays in 3360 of section III (taken from the direct
    /// method).
    fn exchange_differences_and_payments(&mut self) -> Result<Amount> {
        let (gains, losses) = FX_ACCOUNTS.split_at(2);
        let mut interest_paid = Amount::ZERO;

        for e in self.inp.entries {
            let g = &e.entry;
            if self.is_exchange_difference(e)? {
                if starts_with_any(&g.cr, gains) {
                    self.col.add("3515", &g.cr, -g.amount);
                }
                if starts_with_any(&g.dr, losses) {
                    self.col.add("3515", &g.dr, g.amount);
                }
            }

            let payment = is_cash(&g.cr) && !is_cash(&g.dr);
            if !payment {
                continue;
            }
            if g.dr.starts_with(acc::TAXES.code()) && self.is_profit_tax(&g.dr, &g.dr_sub)? {
                self.col.add("3580", &g.dr, g.amount);
            }
            if g.dr.starts_with(INTEREST_ACCOUNT)
                && self
                    .cache
                    .interest_activity(self.ctx, &self.chart, &g.dr, &g.dr_sub)?
                    == InterestActivity::Operating
            {
                interest_paid += g.amount;
            }
        }

        Ok(interest_paid)
    }

    /// An entry of the revaluation of foreign currency, or one whose cash flow item is of kind fx.
    fn is_exchange_difference(&mut self, e: &StoredGlEntry) -> Result<bool> {
        let g = &e.entry;
        let mut fx_entry = e.source == FX_REVALUATION;

        for (account, sub) in [(&g.dr, &g.dr_sub), (&g.cr, &g.cr_sub)] {
            if fx_entry || !is_cash(account) {
                continue;
            }
            if let Some(id) = self
                .chart
                .get(account)
                .and_then(|a| a.subconto_index("cash_flow_item"))
                .and_then(|i| sub.get(i).cloned().flatten())
            {
                fx_entry = self
                    .cache
                    .item(self.ctx, &id)?
                    .is_some_and(|item| item.kind == Some(CashFlowKind::Fx));
            }
        }

        Ok(fx_entry)
    }

    /// The tax of the subconto of a tax account is the profit tax.
    fn is_profit_tax(&mut self, account: &str, sub: &Sub) -> Result<bool> {
        let code = self.codes.of(self.ctx, &self.chart, account, sub, "tax")?;
        Ok(code.as_deref() == Some(PROFIT_TAX_ITEM))
    }

    /// Line 3520: −(non-operating income) + (non-operating expenses), without the closing to 79.
    fn non_cash_results(&mut self) -> Result<()> {
        let (from, to) = self.inp.period;

        for (prefix, sign, item) in NON_CASH_RESULTS.iter().copied() {
            if self.ctx.account(prefix)?.is_none() {
                continue;
            }
            let q = CorrQuery::new(prefix, from, to).by_subconto(3);
            for r in self.ctx.movement_turnovers_by_subconto(self.org, &q)? {
                if r.corr().starts_with(acc::FINANCIAL_RESULTS.code()) {
                    continue;
                }
                if let Some((kind, code)) = item
                    && self
                        .codes
                        .of(self.ctx, &self.chart, r.account(), r.sub(), kind)?
                        .as_deref()
                        != Some(code)
                {
                    continue;
                }

                // Income is credit less debit (taken with −), an expense is debit less credit.
                let v = if sign < 0 {
                    -(r.cr() - r.dr())
                } else {
                    r.dr() - r.cr()
                };
                self.col.add("3520", r.account(), v);
                if let Some(detail) = line_3520_detail(prefix) {
                    self.col.add(detail, r.account(), v);
                }
            }
        }

        Ok(())
    }

    /// The changes of the working capital lines between the two balances of the period.
    fn working_capital_changes(&mut self) -> Result<WorkingCapital> {
        let (_, to) = self.inp.period;
        let begin = balance_parts(self.ctx, self.org, self.before, self.inp.balance)?;
        let end = balance_parts(self.ctx, self.org, to, self.inp.balance)?;

        let mut wc = WorkingCapital::of(self.inp.balance);
        for part in &begin {
            self.count_balance(&mut wc, part, BalanceDate::Begin)?;
        }
        for part in &end {
            self.count_balance(&mut wc, part, BalanceDate::End)?;
        }

        Ok(wc)
    }

    /// Counts a balance part on its working capital lines: with a minus at the beginning of the
    /// period, with a plus at its end.
    fn count_balance(
        &mut self,
        wc: &mut WorkingCapital,
        p: &Part,
        date: BalanceDate,
    ) -> Result<()> {
        if self.outside_working_capital(&p.account, &p.sub)? {
            return Ok(());
        }
        let balance = self.inp.balance;
        let Some(rule) = balance.try_map_rule(&p.account, |kind| {
            self.codes
                .of(self.ctx, &self.chart, &p.account, &p.sub, kind)
        })?
        else {
            return Ok(());
        };

        for (line, dr, cr) in [
            (&rule.dr_line, p.dr, Amount::ZERO),
            (&rule.cr_line, Amount::ZERO, p.cr),
        ] {
            if (dr.is_zero() && cr.is_zero()) || !wc.has(line) {
                continue;
            }
            let v = signed_by(balance.normal_side(line)?, dr, cr);
            wc.change(
                line,
                match date {
                    BalanceDate::Begin => -v,
                    BalanceDate::End => v,
                },
            );
        }

        if p.dr == p.cr {
            return Ok(());
        }
        let place = Place {
            dr_line: rule.dr_line.clone(),
            cr_line: rule.cr_line.clone(),
            side: if p.dr > p.cr { Side::Dr } else { Side::Cr },
        };
        let key = (p.account.clone(), p.sub.clone());
        // The side of the balance at the end wins over the one at the beginning.
        match date {
            BalanceDate::Begin => {
                wc.places.entry(key).or_insert(place);
            }
            BalanceDate::End => {
                wc.places.insert(key, place);
            }
        }
        Ok(())
    }

    /// The account is not working capital at all: [`WC_EXCLUDED_ACCOUNTS`] and the profit tax
    /// (paid in 3580).
    fn outside_working_capital(&mut self, account: &str, sub: &Sub) -> Result<bool> {
        if starts_with_any(account, WC_EXCLUDED_ACCOUNTS) {
            return Ok(true);
        }
        let taxes = account.starts_with(acc::TAXES.code())
            || account.starts_with(acc::MANDATORY_PAYMENTS.code());
        Ok(taxes && self.is_profit_tax(account, sub)?)
    }

    /// Takes the effect of the non-operating entries out of the working capital lines.
    fn exclude_non_operating(&mut self, wc: &mut WorkingCapital) -> Result<()> {
        for e in self.inp.entries {
            let g = &e.entry;
            let sides = [
                (&g.dr, &g.dr_sub, &g.cr, &g.cr_sub, Side::Dr),
                (&g.cr, &g.cr_sub, &g.dr, &g.dr_sub, Side::Cr),
            ];

            let mut contract_non_operating = false;
            for (account, sub, ..) in &sides {
                contract_non_operating |=
                    self.cache
                        .contract_activity(self.ctx, &self.chart, account, sub)?
                        != CashFlowActivity::Operating;
            }

            for (account, sub, corr, corr_sub, side) in sides {
                if account.is_empty() || self.outside_working_capital(account, sub)? {
                    continue;
                }
                let non_operating = (contract_non_operating && !is_operating_result(corr))
                    || starts_with_any(corr, NON_OPERATING_CORR)
                    || is_asset_sale(self.ctx, &self.chart, &mut self.codes, corr, corr_sub)?;
                if !non_operating {
                    continue;
                }
                let Some(line) = self.line_of(wc, account, sub)?.filter(|l| wc.has(l)) else {
                    continue;
                };
                let effect = if self.inp.balance.normal_side(&line)? == side {
                    g.amount
                } else {
                    -g.amount
                };
                wc.change(&line, -effect);
            }
        }

        Ok(())
    }

    /// The balance sheet line of an account with its analytics: by the side of its balance, the
    /// credit one when it has no balance on either date.
    fn line_of(&mut self, wc: &WorkingCapital, account: &str, sub: &Sub) -> Result<Option<String>> {
        if let Some(place) = wc.places.get(&self.key_of(account, sub)) {
            return Ok(Some(place.line().to_string()));
        }
        let rule = self.inp.balance.try_map_rule(account, |kind| {
            self.codes.of(self.ctx, &self.chart, account, sub, kind)
        })?;
        Ok(rule.map(|rule| rule.cr_line.clone()))
    }

    /// The key of an account in [`WorkingCapital::places`]: with as many analytics as the balance
    /// is split by.
    fn key_of(&self, account: &str, sub: &Sub) -> Key {
        let split = needs_split(self.inp.balance, &self.chart, account).or_else(|| {
            self.chart
                .get(account)
                .filter(|a| a.kind == AccountKind::ActivePassive)
                .map(|a| a.subconto.len())
        });
        // saturate: the balance of an account that is neither split nor active-passive is not
        // keyed by analytics
        let levels = split.unwrap_or(0);

        let mut kept = Sub::default();
        for (i, v) in sub.iter().enumerate().take(levels) {
            kept[i] = v.clone();
        }
        (account.to_string(), kept)
    }

    /// Lines 3551–3567 from the changes of their balance sheet lines.
    fn put_working_capital(&mut self, wc: &WorkingCapital) {
        for expanded in &wc.lines {
            let mut delta = Amount::ZERO;
            for (k, balance_line) in &expanded.parts {
                let change = wc.change_of(balance_line);
                let part = if *k < 0 { -change } else { change };
                delta += part;
                self.col
                    .add(expanded.line, balance_line, expanded.cash_effect(part));
            }
            self.col
                .values
                .entry(expanded.line.to_string())
                .or_insert(expanded.cash_effect(delta));
        }
    }

    /// Sections II–III and the cash lines from the direct method.
    fn sections_of_direct_method(&mut self, ed: &Edition) {
        for l in ed.value_lines() {
            let c = l.code.as_str();
            let in_ii_iii = ("3200".."3400").contains(&c);
            if in_ii_iii || matches!(c, "3405" | "3410") {
                self.col
                    .values
                    .insert(c.to_string(), self.inp.direct.value(c));
                if let Some(cs) = self.inp.direct.contributions.get(c) {
                    self.col.contributions.insert(c.to_string(), cs.clone());
                }
            }
            self.col.values.entry(c.to_string()).or_default();
        }
    }

    /// The two controls of the form: line 3415 against the balance sheet (наказ Мінфіну від
    /// 11.04.2013 № 476: ф. 3-н р. 3415 = ф. 1 р. 1165, гр. 4), and C2, line 3195 against the direct
    /// method. The interest of the operating loans is in 3190 of the direct method and in 3585
    /// here.
    fn controls(&mut self) {
        let direct_operating = self.inp.direct.value("3195");
        let indirect_operating = self.col.value("3195");
        let end = self.col.value("3415");

        if end != self.inp.cash_end {
            self.col.diagnostics.push(
            Notice::new(
                N::CashFlowBalanceMismatch,
                format!(
                    "Рядок 3415 «Залишок коштів на кінець року» {} не дорівнює рядку 1165 балансу {} (різниця {})",
                    money(end),
                    money(self.inp.cash_end),
                    money(end - self.inp.cash_end)
                ),
            )
            .cause("Чистий рух коштів від операційної діяльності за непрямим методом (рядок 3195) не збігається з прямим розрахунком: частину операцій не віднесено до інвестиційної чи фінансової діяльності")
            .into(),
        );
        }
        if indirect_operating != direct_operating {
            self.col.diagnostics.push(
            Notice::new(
                N::IndirectMismatch,
                format!(
                    "Рядок 3195 за непрямим методом {} не дорівнює рядку 3195 за прямим методом {} (різниця {})",
                    money(indirect_operating),
                    money(direct_operating),
                    money(indirect_operating - direct_operating)
                ),
            )
            .cause("Негрошові операції інвестиційної або фінансової діяльності враховано як зміну оборотних статей")
            .into(),
        );
        }
    }
}

/// The date of a balance that the change of the working capital is counted between.
#[derive(Clone, Copy)]
enum BalanceDate {
    Begin,
    End,
}

/// Where an account with its analytics stands in the balance sheet.
struct Place {
    dr_line: String,
    cr_line: String,
    side: Side,
}

impl Place {
    fn line(&self) -> &str {
        match self.side {
            Side::Dr => &self.dr_line,
            Side::Cr => &self.cr_line,
        }
    }
}

/// The working capital lines of the balance sheet and their changes for the period.
struct WorkingCapital {
    lines: Vec<ExpandedLine>,
    places: HashMap<Key, Place>,
    changes: BTreeMap<String, Amount>,
}

impl WorkingCapital {
    fn of(balance: &Edition) -> WorkingCapital {
        let lines = WORKING_CAPITAL
            .iter()
            .map(|&(line, balance_lines, sign)| {
                let mut parts = Vec::new();
                for l in balance_lines {
                    expand_line(balance, l, 1, &mut parts, 0);
                }
                ExpandedLine { line, parts, sign }
            })
            .collect();

        WorkingCapital {
            lines,
            places: HashMap::new(),
            changes: BTreeMap::new(),
        }
    }

    /// The balance sheet line is one of the working capital lines.
    fn has(&self, line: &str) -> bool {
        self.lines
            .iter()
            .any(|expanded| expanded.parts.iter().any(|(_, l)| l == line))
    }

    fn change(&mut self, line: &str, amount: Amount) {
        *self.changes.entry(line.to_string()).or_default() += amount;
    }

    fn change_of(&self, line: &str) -> Amount {
        // saturate: a working capital line with no change in the year has no part
        self.changes.get(line).copied().unwrap_or_default()
    }
}

/// An operating income or expense account. One accrued under a non-operating contract (the
/// minimum-base VAT of a sale of a non-current asset, Дт 949 Кт 643; a service expensed under an
/// investing contract, Дт 92 Кт 631) is in the result 3500 and is not taken out in 3520. Its
/// settlement therefore stays in the working capital, or the result would lose it. In a sale of
/// non-current assets, on the contrary, the result is taken out in 3520 and the proceeds are in
/// 3205 / 3200, so the receivable and the VAT of the sale are not working capital.
fn is_operating_result(account: &str) -> bool {
    matches!(account.chars().next(), Some('7' | '8' | '9'))
        && !account.starts_with(acc::FINANCIAL_RESULTS.code())
        && !starts_with_any(account, RESULT_IN_3520)
}

fn starts_with_any(account: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| account.starts_with(p))
}
