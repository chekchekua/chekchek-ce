//! Form № 3, the cash flow statement by the direct method: every movement of the cash on the line
//! of its cash flow item, with the rules of the parent module for the entries without one.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{CashFlowActivity, CashFlowKind};
use module_sdk_ledger::format::money;
use module_sdk_ledger::fx::REVALUATION as FX_REVALUATION;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::year_frame::{PreStartData, is_opening_entry};

use super::{Cache, FX_ACCOUNTS, INTEREST_ACCOUNT, Item, infer, is_cash, pre_start_flows};
use crate::model::PROFIT_TAX_ITEM;
use crate::model::edition::Edition;
use crate::model::policy::InterestActivity;
use crate::queries::compute::{StatementColumn, apply_formulas};
use crate::rules::notices::StatementsNotice as N;

/// Inputs of the direct method.
pub struct DirectInputs<'a> {
    pub entries: &'a [StoredGlEntry],
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// The exact line 1165 of the balance sheet on the day before `from`.
    pub cash_begin: Amount,
    /// The exact line 1165 on `to`.
    pub cash_end: Amount,
    /// The turnovers «до початку обліку» of the months of the year before the start of the books.
    pub pre_start: Option<&'a PreStartData>,
}

/// Builds form № 3 (direct method) for `from..=to`.
pub fn direct(
    ctx: &ReadCtx<'_>,
    org: &Id,
    inp: &DirectInputs<'_>,
    ed: &Edition,
) -> Result<StatementColumn> {
    let mut form = Direct::new(ctx, org, inp)?;

    for e in inp.entries {
        form.entry(e)?;
    }
    form.overdraft()?;
    form.cash_at_beginning()?;

    for l in ed.value_lines() {
        form.col.values.entry(l.code.clone()).or_default();
    }
    apply_formulas(&ed.lines, &mut form.col.values);

    form.remarks_on_items();
    form.cache.contract_diagnostics(&mut form.col.diagnostics);
    form.balance_control();
    Ok(form.col)
}

/// Form № 3 being filled.
struct Direct<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: &'a Id,
    inp: &'a DirectInputs<'a>,
    chart: Chart,
    cache: Cache,
    col: StatementColumn,
    /// The opening balances of the cash entered in the period.
    opening_cash: Amount,
    /// The lines inferred from the corresponding account.
    inferred: BTreeMap<&'static str, Inferred>,
    /// The movements with neither an item nor a typical corresponding account.
    missing: Vec<Missing>,
    /// The movements of an item «internal» against an account that is not cash.
    mismatch: Vec<Mismatch>,
}

struct Inferred {
    amount: Amount,
    count: usize,
    first: Id,
}

struct Missing {
    amount: Amount,
    recorder: Id,
    receipt: bool,
}

struct Mismatch {
    item: String,
    corr: String,
    amount: Amount,
    recorder: Id,
}

/// A movement of the cash: the entry seen from its cash side.
struct Movement<'e> {
    receipt: bool,
    amount: Amount,
    recorder: Id,
    /// The corresponding account and its analytics.
    corr: &'e str,
    corr_sub: &'e [Option<String>; 3],
    item: Option<Item>,
}

impl Movement<'_> {
    /// The line of a receipt or of a payment.
    fn either(&self, receipt: &'static str, payment: &'static str) -> &'static str {
        if self.receipt { receipt } else { payment }
    }

    /// «Інші надходження» 3095 or «Інші витрачання» 3190.
    fn other_line(&self) -> &'static str {
        self.either("3095", "3190")
    }
}

/// The line of a movement by its item or its corresponding account.
struct LineChoice {
    line: String,
    /// The activity is settled: the contract does not move the line to section II.
    settled: bool,
}

impl LineChoice {
    fn open(line: impl Into<String>) -> LineChoice {
        LineChoice {
            line: line.into(),
            settled: false,
        }
    }

    fn settled(line: impl Into<String>) -> LineChoice {
        LineChoice {
            line: line.into(),
            settled: true,
        }
    }
}

impl<'a, 'c> Direct<'a, 'c> {
    fn new(ctx: &'a ReadCtx<'c>, org: &'a Id, inp: &'a DirectInputs<'a>) -> Result<Self> {
        Ok(Direct {
            ctx,
            org,
            inp,
            chart: ctx.chart()?,
            cache: Cache::new(org, inp.to),
            col: StatementColumn::default(),
            opening_cash: Amount::ZERO,
            inferred: BTreeMap::new(),
            missing: Vec::new(),
            mismatch: Vec::new(),
        })
    }

    /// Puts an entry of the period on its line, with the «у тому числі» lines.
    fn entry(&mut self, e: &StoredGlEntry) -> Result<()> {
        let g = &e.entry;
        let (dr_cash, cr_cash) = (is_cash(&g.dr), is_cash(&g.cr));
        // Movements between cash accounts are internal.
        if dr_cash == cr_cash {
            return Ok(());
        }
        // The opening balances entered in the period (Дт 30/31 Кт 00) are not movements: they are
        // the cash at the beginning of the history kept in the program (line 3405).
        if is_opening_entry(g) {
            self.opening_cash += if dr_cash { g.amount } else { -g.amount };
            return Ok(());
        }

        let m = self.movement(e, dr_cash)?;
        if is_revaluation(e, &m) {
            // Line 3410: a receipt with a plus, a payment with a minus.
            let v = if m.receipt { m.amount } else { -m.amount };
            self.col.add("3410", m.corr, v);
            return Ok(());
        }

        let line = self.line_of(&m)?;
        self.col.add(&line, m.corr, m.amount);
        self.memo_lines(&m, &line)
    }

    /// The entry from its cash side, with the cash flow item.
    fn movement<'e>(&mut self, e: &'e StoredGlEntry, receipt: bool) -> Result<Movement<'e>> {
        let g = &e.entry;
        let (cash, cash_sub, corr, corr_sub) = if receipt {
            (&g.dr, &g.dr_sub, &g.cr, &g.cr_sub)
        } else {
            (&g.cr, &g.cr_sub, &g.dr, &g.dr_sub)
        };
        let item = match self
            .chart
            .get(cash)
            .and_then(|a| a.subconto_index("cash_flow_item"))
            .and_then(|i| cash_sub.get(i).cloned().flatten())
        {
            Some(id) => self.cache.item(self.ctx, &id)?,
            None => None,
        };

        Ok(Movement {
            receipt,
            amount: g.amount,
            recorder: e.recorder_id,
            corr,
            corr_sub,
            item,
        })
    }

    /// The line of a movement: by its item or the corresponding account, corrected by the use of
    /// the loan and by the contract.
    fn line_of(&mut self, m: &Movement<'_>) -> Result<String> {
        let LineChoice { line, settled } = match &m.item {
            Some(item) => self.line_of_item(m, item),
            None => LineChoice::open(self.line_without_item(m)),
        };

        // Interest paid (Дт 684) on a loan used in operating activity does not go to 3360
        // «Витрачання на сплату відсотків» (МР № 433 п. 4.33: that line is only for borrowed
        // capital used in financing activity) but to 3190 «Інші витрачання», because form № 3 has
        // no line for the interest of operating activity (п. 4.6.25, 4.7.11).
        if !m.receipt
            && line == "3360"
            && m.corr.starts_with(INTEREST_ACCOUNT)
            && self
                .cache
                .interest_activity(self.ctx, &self.chart, m.corr, m.corr_sub)?
                == InterestActivity::Operating
        {
            return Ok("3190".to_string());
        }

        // An operating line (section I) under a contract of investing activity moves to 3205 / 3260
        // (НП(С)БО 1, розд. I: придбання і реалізація необоротних активів).
        if !settled
            && line.as_str() < "3200"
            && self
                .cache
                .contract_activity(self.ctx, &self.chart, m.corr, m.corr_sub)?
                == CashFlowActivity::Investing
        {
            return Ok(m.either("3205", "3260").to_string());
        }

        Ok(line)
    }

    fn line_of_item(&mut self, m: &Movement<'_>, item: &Item) -> LineChoice {
        if item.kind == Some(CashFlowKind::Internal) {
            self.mismatch.push(Mismatch {
                item: item.name.clone(),
                corr: m.corr.to_string(),
                amount: m.amount,
                recorder: m.recorder,
            });
            return LineChoice::settled(m.other_line());
        }

        let own_line = if m.receipt {
            &item.line_in
        } else {
            &item.line_out
        };
        let line = if item.code == "loans" {
            // A compatibility item resolved by the corresponding account.
            let granted = m.corr.starts_with(acc::OTHER_LONG_TERM_RECEIVABLES.code())
                || m.corr.starts_with(acc::OTHER_DEBTORS.code());
            if granted {
                m.either("3230", "3275").to_string()
            } else {
                m.either("3305", "3350").to_string()
            }
        } else if own_line.is_empty() {
            // saturate: with no item line and no inference, use «Інші надходження» 3095 / «Інші
            // платежі» 3190
            let line = infer(m.corr, m.receipt).unwrap_or(m.other_line());
            line.to_string()
        } else {
            own_line.clone()
        };

        match item.activity {
            Some(CashFlowActivity::Operating) | None => LineChoice::open(line),
            Some(CashFlowActivity::Investing | CashFlowActivity::Financing) => {
                LineChoice::settled(line)
            }
        }
    }

    /// The line of a movement without an item: by the corresponding account, otherwise «Інші …».
    fn line_without_item(&mut self, m: &Movement<'_>) -> &'static str {
        let Some(line) = infer(m.corr, m.receipt) else {
            self.missing.push(Missing {
                amount: m.amount,
                recorder: m.recorder,
                receipt: m.receipt,
            });
            return m.other_line();
        };

        let inferred = self.inferred.entry(line).or_insert(Inferred {
            amount: Amount::ZERO,
            count: 0,
            first: m.recorder,
        });
        inferred.amount += m.amount;
        inferred.count += 1;
        line
    }

    /// The «у тому числі» lines: the taxes by the tax of the corresponding account (641, 642), and
    /// 3011 of the item.
    fn memo_lines(&mut self, m: &Movement<'_>, line: &str) -> Result<()> {
        if m.corr.starts_with(acc::TAXES.code())
            || m.corr.starts_with(acc::MANDATORY_PAYMENTS.code())
        {
            let code = self
                .cache
                .codes
                .of(self.ctx, &self.chart, m.corr, m.corr_sub, "tax")?;
            let memo = match (line, code.as_deref()) {
                ("3115", Some(PROFIT_TAX_ITEM)) => Some("3116"),
                ("3115", Some("vat")) => Some("3117"),
                ("3115", _) => Some("3118"),
                ("3005", Some("vat")) => Some("3006"),
                _ => None,
            };
            if let Some(memo) = memo {
                self.col.add(memo, m.corr, m.amount);
            }
        }

        if m.item.as_ref().is_some_and(|i| i.memo == "3011") && line == "3010" {
            self.col.add("3011", m.corr, m.amount);
        }
        Ok(())
    }

    /// The change of the overdraft: credit balances of 31 by bank account are not cash (line
    /// 1600), so their increase is a borrowing and their decrease a repayment.
    fn overdraft(&mut self) -> Result<()> {
        let from = self.inp.from;
        let before = from
            .pred_opt()
            .ok_or_else(|| Error::internal(format!("немає дня перед {from}")))?;
        let change = self.overdraft_on(self.inp.to)? - self.overdraft_on(before)?;

        let account = acc::BANK_ACCOUNTS.code();
        if change.is_positive() {
            self.col.add("3305", account, change);
        } else if change.is_negative() {
            self.col.add("3350", account, -change);
        }
        Ok(())
    }

    fn overdraft_on(&self, date: NaiveDate) -> Result<Amount> {
        let account = acc::BANK_ACCOUNTS.code();
        if self.ctx.account(account)?.is_none() {
            return Ok(Amount::ZERO);
        }
        Ok(self
            .ctx
            .account_balance(
                self.org,
                &AccountQuery::new(account).by_subconto(1),
                MomentBound::end_of_day(date),
            )?
            .iter()
            .map(|r| r.cr)
            .sum())
    }

    /// Line 3405. The cash flows of the months before the start of the books go on their lines, and
    /// the beginning of the year is then the cash on 1 January, that is, the opening balances less
    /// these flows.
    fn cash_at_beginning(&mut self) -> Result<()> {
        let from = self.inp.from;
        let pre_net = match self.inp.pre_start {
            Some(pre) => pre_start_flows(self.ctx, &mut self.cache, pre, from, &mut self.col)?,
            None => Amount::ZERO,
        };

        let opening = self.inp.cash_begin + self.opening_cash;
        let begin = opening - pre_net;
        if self.inp.pre_start.is_some() && begin.is_negative() {
            self.col.diagnostics.push(
            Notice::new(
                N::PreStartCashNegative,
                format!(
                    "Залишок коштів на {} вийшов від'ємним ({}): вступні залишки коштів {} мінус рух коштів до початку обліку {}",
                    module_sdk_ledger::kernel::format_date_ua(from),
                    money(begin),
                        money(opening),
                    money(pre_net)
                ),
            )
            .cause("Рух коштів до початку обліку внесено не повністю або з помилкою")
            .into(),
        );
        }
        self.col.values.insert("3405".into(), begin);
        Ok(())
    }

    /// The remarks on the movements whose line was not chosen by the item.
    fn remarks_on_items(&mut self) {
        for (line, i) in &self.inferred {
            self.col.diagnostics.push(
            Notice::new(
                N::CashFlowItemInferred,
                format!(
                    "Рядок {line}: {} рух(и) коштів без статті руху грошових коштів на суму {} — рядок визначено за кореспондуючим рахунком",
                    i.count,
                    money(i.amount)
                ),
            )
            .link(Link::Document { id: i.first })
            .into(),
        );
        }
        for m in &self.missing {
            self.col.diagnostics.push(
            Notice::new(
                N::CashFlowItemMissing,
                format!(
                    "Рух коштів {} без статті руху грошових коштів і без типової кореспонденції показано в рядку {}",
                    money(m.amount),
                    if m.receipt { "3095 «Інші надходження»" } else { "3190 «Інші витрачання»" }
                ),
            )
            .link(Link::Document { id: m.recorder })
            .into(),
        );
        }
        for m in &self.mismatch {
            self.col.diagnostics.push(
            Notice::new(
                N::CashFlowInternalMismatch,
                format!(
                    "Стаття «{}», але кореспонденція з рахунком {} ({}): оберіть статтю руху коштів",
                    m.item,
                    m.corr,
                    money(m.amount)
                ),
            )
            .cause("Перекази між власними рахунками — це рух між рахунками грошових коштів; кореспонденція з іншим рахунком — реальний рух коштів")
            .link(Link::Document { id: m.recorder })
            .into(),
        );
        }
    }

    /// Line 3415 must equal line 1165 of the balance sheet.
    fn balance_control(&mut self) {
        let end = self.col.value("3415");
        let cash_end = self.inp.cash_end;
        if end != cash_end {
            self.col.diagnostics.push(
            Notice::new(
                N::CashFlowBalanceMismatch,
                format!(
                    "Рядок 3415 «Залишок коштів на кінець року» {} не дорівнює рядку 1165 балансу {} (різниця {})",
                    money(end),
                    money(cash_end),
                    money(end - cash_end)
                ),
            )
            .cause("Рахунок грошових коштів не потрапив до звіту або рахунок рядка 1165 не належить до грошових коштів")
            .into(),
        );
        }
    }
}

/// The revaluation of the currency cash: the closing step, or an item of kind fx against an
/// account of the exchange differences.
fn is_revaluation(e: &StoredGlEntry, m: &Movement<'_>) -> bool {
    e.source == FX_REVALUATION
        || m.item
            .as_ref()
            .is_some_and(|i| i.kind == Some(CashFlowKind::Fx))
            && FX_ACCOUNTS.iter().any(|p| m.corr.starts_with(p))
}
