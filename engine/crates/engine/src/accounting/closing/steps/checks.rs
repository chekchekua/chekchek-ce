//! Diagnostic steps with no movements.
//!
//! * `period_checks` (6): preconditions of the closing: documents left as drafts, negative stock
//!   and money balances, balances on the wrong side for the nature of the account (the registry
//!   rule `engine.balance_side_by_kind`), a month that has not ended.
//! * `final_checks` (99): the result of the closing, checked by the registry rules (one check with
//!   `integrity.start`): classes 7 and 9 are closed, 79 is closed when it should be, the sign of
//!   the balances after the closing (class 8, 443, 23, 471, 285 within 282), 00 after the opening,
//!   the registers equal their accounts, the balance sheet balances (the reporting rules of the
//!   financial statements, mod-statements; the totals of the port [`BalanceSheetTotals`] explain an
//!   unbalanced opening).

use crate::prelude::*;

use super::code;
use crate::accounting::closing::gl::end_of;
use crate::accounting::closing::hooks::BalanceSheetTotals;
use crate::accounting::closing::sign_rules;
use crate::accounting::format::{money, period_title};
use crate::accounting::fx::invariants::FX_SETTLEMENT_FIRST_EVENT_RATE;
use crate::accounting::invariants::DOCUMENTS_FOLLOW_TAX_STATUS;
use crate::accounting::invariants::links;
use crate::accounting::invariants::notices::EngineClosingNotice;
use crate::notice::Notice;
use crate::{Gate, RuleScope};

/// The rule of the registry that checks the balance of 00 after the opening
/// (`engine.opening_account_zero`).
const OPENING_ACCOUNT_ZERO: &str = "engine.opening_account_zero";
/// The registry rule for the balance sign by the nature of the accounts.
const BALANCE_SIDE_BY_KIND: &str = "engine.balance_side_by_kind";
/// The rules of a closed month of the core (`engine.closed_month_income_expense_zero`,
/// `engine.closed_year_result_zero`).
const INCOME_EXPENSE_ZERO: &str = "engine.closed_month_income_expense_zero";
const YEAR_RESULT_ZERO: &str = "engine.closed_year_result_zero";
/// The area of the reporting rules (`RuleMeta::area`): those with the closing gate run here.
const REPORTING: &str = "reporting";

/// How many individual documents a diagnostic list shows before summarizing.
const MAX_LISTED: usize = 20;

pub struct PeriodChecks;

impl ClosingStep for PeriodChecks {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        code::PERIOD_CHECKS
    }

    fn label(&self) -> &str {
        "Перевірка передумов закриття"
    }

    /// Right after `cash.control` (5, mod-cash), which opens the closing; before
    /// both had order 5 and the module order decided.
    fn order(&self) -> u32 {
        6
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        let checks = PeriodView {
            names: read.names(),
            read: &read,
            org,
            period,
        };
        let mut out = StepOutcome::default();
        checks.period_not_ended(&mut out);
        checks.drafts(&mut out)?;
        checks.negative_stock(&mut out)?;
        checks.negative_cash(&mut out)?;
        checks.negative_stock_within_month(&mut out)?;
        checks.negative_cash_within_month(&mut out)?;

        // Balances on the wrong side for the nature of the account (an active account with a credit
        // balance, a passive one with a debit balance), per the subconto that keep a balance at the
        // end of the month: the registry rule `engine.balance_side_by_kind` (one check with
        // `integrity.start`). It is a warning: the order of the documents may be wrong, and the
        // month still closes.
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[BALANCE_SIDE_BY_KIND]),
            Gate::Close,
        )?);
        // The documents of the month written under another tax status than that of their date: the
        // return of the month would miss their VAT. The supplies in a currency whose advance was
        // entered or changed after them: their income or goods keep the hryvnias of before.
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[DOCUMENTS_FOLLOW_TAX_STATUS, FX_SETTLEMENT_FIRST_EVENT_RATE]),
            Gate::Close,
        )?);
        out.skipped = out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The month whose preconditions are checked.
struct PeriodView<'a> {
    read: &'a ReadCtx<'a>,
    names: crate::catalog::Names<'a>,
    org: &'a Id,
    period: Period,
}

impl PeriodView<'_> {
    fn period_not_ended(&self, out: &mut StepOutcome) {
        if self.period.last_day() > self.read.today() {
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::PeriodNotEnded,
                    format!(
                        "{} ще не завершився (сьогодні {})",
                        period_title(self.period),
                        kernel::format_date_ua(self.read.today())
                    ),
                )
                .cause("Закриття фіксує стан обліку на кінець місяця; документи, введені пізніше, потребуватимуть перезакриття")
                .into(),
            );
        }
    }

    /// The documents of the month left as drafts.
    fn drafts(&self, out: &mut StepOutcome) -> Result<()> {
        let app = self.read.app();
        let drafts = self.read.all_documents(&DocFilter {
            org: Some(*self.org),
            from: Some(self.period.first_day()),
            to: Some(self.period.last_day()),
            status: Some(DocStatus::Draft),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })?;
        let drafts: Vec<Document> = drafts
            .into_iter()
            .filter(|d| {
                app.document_meta(&d.doc_type)
                    .is_some_and(|m| !m.system && m.postable)
            })
            .collect();
        for d in drafts.iter().take(MAX_LISTED) {
            let title = self
                .read
                .document_title(&d.id)?
                .unwrap_or_else(|| d.number.clone());
            out.diagnostics.push(
                Notice::new(EngineClosingNotice::DocumentNotPosted, format!("Документ «{title}» не проведено"))
                    .cause("Документ збережено як чернетку: він не формує проводок і не впливає на результати закриття")
                    .link(Link::Document { id: d.id })
                    .into(),
            );
        }
        if drafts.len() > MAX_LISTED {
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::DocumentsNotPosted,
                    format!(
                        "Ще {} у періоді",
                        kernel::words::counted(
                            drafts.len() - MAX_LISTED,
                            [
                                "непроведений документ",
                                "непроведені документи",
                                "непроведених документів"
                            ]
                        )
                    ),
                )
                .into(),
            );
        }
        Ok(())
    }

    fn negative_stock(&self, out: &mut StepOutcome) -> Result<()> {
        let at = end_of(self.period);
        for row in self.read.balance(
            "stock",
            self.org,
            at,
            &DimFilter::new(),
            &["warehouse", "item"],
        )? {
            let qty = row.qty(
                crate::accounting::stock::register::StockRecord::F
                    .qty
                    .name(),
            )?;
            if !qty.is_negative() {
                continue;
            }
            // saturate: a row of the register without an item is a key without one (the warning
            // names it)
            let item = row.dim("item").unwrap_or_default().to_string();
            // saturate: a row of the register without a warehouse is a key without one
            let warehouse = row.dim("warehouse").unwrap_or_default().to_string();
            let allow_negative =
                self.read
                    .negative_allowed_on("stock", self.org, self.period.last_day())?;
            let message = format!(
                "Від'ємний залишок «{}» на складі «{}»: {} (сума {})",
                self.names.get(&item),
                self.names.get(&warehouse),
                // Ukrainian notation, as in the print forms: `-3`, `-1,5` (not `-3.000`); the
                // core's message formatting gives the same text as `print::format::qty`.
                crate::accounting::format::qty(qty),
                money(
                    row.amount(
                        crate::accounting::stock::register::StockRecord::F
                            .amount
                            .name()
                    )?
                )
            );
            // The policy decides the kind: two codes, each with its condition.
            let code = if allow_negative {
                EngineClosingNotice::NegativeStock
            } else {
                EngineClosingNotice::NegativeStockBlocked
            };
            out.diagnostics.push(
                Notice::new(code, message)
                    .cause("Списано більше, ніж надійшло: собівартість списання не підтверджена надходженням")
                    .link(links::account_card_of(
                        self.org,
                        self.period.first_day(),
                        self.period.last_day(),
                        crate::acc::GOODS_IN_WAREHOUSE.code(),
                        &item,
                    ))
                    .into(),
            );
        }
        Ok(())
    }

    /// Negative money is a balance below the floor of the key: zero, or minus the overdraft limit of
    /// a bank account with «Овердрафт» (the same floor as the document control, Інструкція № 291
    /// рах. 31).
    fn negative_cash(&self, out: &mut StepOutcome) -> Result<()> {
        let at = end_of(self.period);
        let floor = self.read.app().negative_floor("cash");
        for row in self.read.balance(
            "cash",
            self.org,
            at,
            &DimFilter::new(),
            &["kind", "account", "currency"],
        )? {
            let cur = row.amount(
                crate::accounting::cash::register::CashRecord::F
                    .cur_amount
                    .name(),
            )?;
            if !cur.is_negative() {
                continue;
            }
            if let Some(floor) = floor {
                let dims: serde_json::Map<String, Value> = ["kind", "account", "currency"]
                    .iter()
                    // saturate: a dimension not set in the row is blank
                    .map(|d| (d.to_string(), json!(row.dim(d).unwrap_or_default())))
                    .collect();
                if cur.to_scaled() >= floor(self.read, self.org, &dims)? {
                    continue;
                }
            }
            // saturate: a row of `cash` without a holder is a key without one
            let holder = row.dim("account").unwrap_or_default().to_string();
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::NegativeCash,
                    format!(
                        "Від'ємний залишок коштів «{}» ({}): {}",
                        self.names.get(&holder),
                        // saturate: a row of `cash` without a currency is a key without one
                        row.dim("currency").unwrap_or_default(),
                        crate::accounting::format::amount(cur)
                    ),
                )
                .cause("Витрачено більше коштів, ніж надійшло на рахунок або в касу")
                .into(),
            );
        }
        Ok(())
    }

    /// Negative stock within the month that recovered before its end: the balances at the end do not
    /// show it. Stock is written off only from what was received (П(С)БО 9 «Запаси», п. 16)
    /// (unverified).
    fn negative_stock_within_month(&self, out: &mut StepOutcome) -> Result<()> {
        let stock_spans = self.read.negative_spans(
            "stock",
            self.org,
            self.period.first_day(),
            self.period.last_day(),
        )?;
        for span in &stock_spans {
            let (Some(when), crate::ResValue::Qty(min)) = (within_month(span), &span.min) else {
                continue;
            };
            let item = dim_of(span, "item");
            let message = format!(
                "Від'ємний залишок «{}» на складі «{}» {when}: до {}",
                self.names.get(&item),
                self.names.get(&dim_of(span, "warehouse")),
                crate::accounting::format::qty(*min)
            );
            let allow_negative = self
                .read
                .negative_allowed_on("stock", self.org, span.from)?;
            // The policy decides the kind: two codes, each with its condition.
            let code = if allow_negative {
                EngineClosingNotice::NegativeStockWithinMonth
            } else {
                EngineClosingNotice::NegativeStockWithinMonthBlocked
            };
            let card = links::account_card_of(
                self.org,
                self.period.first_day(),
                self.period.last_day(),
                crate::acc::GOODS_IN_WAREHOUSE.code(),
                &item,
            );
            out.diagnostics.push(
                Notice::new(code, message)
                    .cause("Списання заднім числом або надходження зі скасованим проведенням: товар списано раніше, ніж він надійшов, хоча на кінець місяця залишок відновився")
                    .link(document_of(span, card))
                    .into(),
            );
        }
        Ok(())
    }

    /// Negative money within the month that recovered before its end. Money cannot be spent before it
    /// is received (постанова НБУ від 29.12.2017 № 148) (unverified).
    fn negative_cash_within_month(&self, out: &mut StepOutcome) -> Result<()> {
        let cash_spans = self.read.negative_spans(
            "cash",
            self.org,
            self.period.first_day(),
            self.period.last_day(),
        )?;
        for span in &cash_spans {
            let (Some(when), crate::ResValue::Amount(min)) = (within_month(span), &span.min) else {
                continue;
            };
            let card = links::account_card(
                self.org,
                Some(self.period.first_day()),
                Some(self.period.last_day()),
                "3",
            );
            out.diagnostics.push(
                Notice::new(
                    EngineClosingNotice::NegativeCashWithinMonth,
                    format!(
                        "Від'ємний залишок коштів «{}» ({}) {when}: до {}",
                        self.names.get(&dim_of(span, "account")),
                        dim_of(span, "currency"),
                        crate::accounting::format::amount(*min)
                    ),
                )
                .cause("Кошти витрачено раніше, ніж вони надійшли на рахунок або в касу, хоча на кінець місяця залишок відновився")
                .link(document_of(span, card))
                .into(),
            );
        }
        Ok(())
    }
}

/// When the balance was negative (`None` if it still is at the end of the month).
fn within_month(span: &NegativeSpan) -> Option<String> {
    let until = span.until?;
    Some(if until == span.from {
        kernel::format_date_ua(span.from)
    } else {
        format!(
            "з {} по {}",
            kernel::format_date_ua(span.from),
            kernel::format_date_ua(until)
        )
    })
}

/// The value of a dimension of the span.
fn dim_of(span: &NegativeSpan, dim: &str) -> String {
    span.dims
        .get(dim)
        .and_then(Value::as_str)
        // saturate: a dimension not set in the row is blank
        .unwrap_or_default()
        .to_string()
}

/// The document that made the balance negative, else `fallback`.
fn document_of(span: &NegativeSpan, fallback: Link) -> Link {
    match &span.document {
        Some(d) => Link::Document { id: d.id },
        None => fallback,
    }
}

pub struct FinalChecks;

impl ClosingStep for FinalChecks {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        code::FINAL_CHECKS
    }

    fn label(&self) -> &str {
        "Контрольні перевірки"
    }

    fn order(&self) -> u32 {
        99
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let mut out = StepOutcome::default();
        // The registry rules check that classes 7 and 9 are closed to 79 and 79 to 44 (at the end
        // of the year or monthly), and the sign of the balances after the closing (class 8, 443,
        // 23, 471, 285 within 282); one check with `integrity.start`.
        let mut codes: Vec<&str> = vec![INCOME_EXPENSE_ZERO, YEAR_RESULT_ZERO];
        codes.extend(sign_rules::CODES);
        // The month's foreign currency monetary balances are revalued at the NBU rate of its last
        // day (`engine.fx_monetary_revalued`, НП(С)БО 21 п. 7 а); the step `fx_revaluation` has run
        // before this one. The orchestrator, not this step, checks before the steps whether the
        // previous closed month is current (`engine.closed_month_is_current`,
        // `check_previous_actual`), because the impact report re-closes a chain of changed months
        // in a dry run, where the earlier ones still read «needs re-closing».
        codes.push(crate::accounting::fx::invariants::FX_MONETARY_REVALUED);
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&codes),
            Gate::Close,
        )?);
        // The balance of 00 is checked by the registry rule `engine.opening_account_zero` (one
        // check: the month does not close). The step adds what the balance sheet shows; it is built
        // only when the rule finds the balance, because it reads every account by subconto.
        let opening = cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[OPENING_ACCOUNT_ZERO]),
            Gate::Close,
        )?;
        if !opening.is_empty() {
            let read = cx.read();
            let balance = match read.port::<dyn BalanceSheetTotals>() {
                Some(port) => Some(port.totals(&read, org, period.last_day())?),
                None => None,
            };
            // An individual entrepreneur keeps no balance sheet, so there is nothing to add.
            let fop = read
                .catalog_item_opt(org)?
                .map(|i| crate::core_catalogs::OrgKind::of(&i))
                .transpose()?
                == Some(crate::core_catalogs::OrgKind::Fop);
            // The difference the balance sheet shows, if there is one to show.
            let diff = balance
                .filter(|_| !fop)
                .map(|b| b.assets - b.liabilities)
                .filter(|diff| !diff.is_zero());
            for mut d in opening {
                if let Some(diff) = diff {
                    d.message.push_str(&format!(
                        ", тому актив балансу відрізняється від пасиву на {}",
                        money(diff)
                    ));
                }
                out.diagnostics.push(d);
            }
        }
        // The registers with a ledger mirror equal their accounts at the end of the month (Закон
        // № 996-XIV ст. 9 ч. 3 абз. 2): the rule of the registry, one check.
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[crate::accounting::invariants::REGISTER_MATCHES_LEDGER_MONTH_END]),
            Gate::Close,
        )?);
        // Runs the reporting rules that block the closing: the balance sheet balances
        // (`statements.bs_assets_eq_liabilities` of the financial statements). An application
        // without the statements has no such rule.
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::area(REPORTING),
            Gate::Close,
        )?);
        out.skipped = out.diagnostics.is_empty();
        Ok(out)
    }
}
