//! What «Продаж валюти» posts (see the module documentation): the currency sent to the bank at its
//! book value, the hryvnias credited with the result of the sale, and the commission.

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{Holder, MoneyNature};
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::fx::activity;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, FxRate, Period, Valued};
use module_sdk_ledger::kinds::{CashFlowItem, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{Currencies, FieldSet, Kind, Ref};

use super::COST_ITEM;
use super::model::CurrencySaleHeader;
use crate::documents::common::{check_available, holder_subs, seeded_ref};
use crate::documents::currency_exchange::{
    ChartSides, CommissionDay, Entered, Exchange, ExchangeResult, PurchaseFigures, day_moment,
    exchange_account, posting_figures,
};
use crate::documents::currency_purchase::{Commission, Transit, commission_entry};

/// The entries and the movements of the sale.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let sale = Sale::load(ctx, doc)?;
    let mut set = MovementSet::new();
    sale.sent(ctx, &mut set)?;
    if let Some(day) = sale.completed {
        sale.credited(ctx, day, &mut set)?;
    }
    sale.commission(ctx, &mut set)?;
    Ok(set)
}

struct Sale<'a> {
    doc: &'a Document,
    header: CurrencySaleHeader,
    /// The currency account the bank debits.
    source: Holder,
    /// The hryvnia account the bank credits.
    target: Holder,
    /// The day the bank credited the hryvnias; `None` while the currency is in transit.
    completed: Option<Date>,
    commission_day: CommissionDay,
    figures: PurchaseFigures,
    commercial_rate: FxRate,
    /// The currency sold at its value at the НБУ rate of the day it leaves the account.
    sold: Valued,
    item: Option<Ref<CashFlowItem>>,
    /// 334 with the cash-flow item: the currency waits on it for the hryvnias.
    transit: acc::Side,
}

impl<'a> Sale<'a> {
    fn load(ctx: &PostingCtx<'_>, doc: &'a Document) -> Result<Sale<'a>> {
        let header = CurrencySaleHeader::read_in(&doc.header, &Currencies::of(ctx))?;
        let source = exchange_account(ctx, doc, header.currency_account)?;
        let target = exchange_account(ctx, doc, header.bank_account)?;
        let entered = Entered::of(ctx, doc)?;
        let figures = posting_figures(ctx, doc, &entered, &source.currency)?;
        let commercial_rate = figures.commercial_rate.ok_or_else(|| {
            Error::field(
                CurrencySaleHeader::F.commercial_rate.name(),
                "Курс продажу має бути більшим за нуль",
            )
        })?;
        let currency = figures.currency_amount;
        check_available(ctx, &source, currency.amount())?;
        let sold = Valued::new(currency, at_nbu_rate(ctx, currency, doc.date)?)
            .ok_or_else(|| Error::internal("the currency of a sale is the hryvnia"))?;
        let item = seeded_ref::<CashFlowItem>(ctx, "currency_exchange")?;
        Ok(Sale {
            doc,
            header,
            source,
            target,
            completed: entered.settlement().completed_on(doc.date),
            commission_day: entered.commission_day(),
            figures,
            commercial_rate,
            sold,
            item,
            transit: acc::CASH_IN_TRANSIT_FOREIGN.with(item),
        })
    }

    /// Дт 334 Кт 312. The calculator `fx_money` brings the sold part of the balance to the НБУ rate
    /// of the date (НП(С)БО 21 п. 8).
    fn sent(&self, ctx: &PostingCtx<'_>, set: &mut MovementSet) -> Result<()> {
        let currency = self.sold.cur();
        let code = currency.currency();
        set.entry(
            GlEntry::credit_only(&self.source.gl, self.sold.uah())
                .dr_side(&self.transit)
                .cr_subs(holder_subs(&self.source, self.item))
                .dr_cur(currency)
                .cr_cur(currency)
                .content(format!(
                    "Перераховано на продаж {} {code} за курсом НБУ {}",
                    format::amount(currency.amount()),
                    format::rate(ctx.rate(code.as_str())?)
                )),
        );
        // A sale of currency is an exchange, no income (ПКУ п. 292.11).
        set.regs.extend(
            self.source
                .valued_movement(-1, self.sold, MoneyNature::Exchange)?,
        );
        Ok(())
    }

    /// Дт 311 Кт 334 on the day the bank credited the hryvnias, with the exchange difference of the
    /// currency in transit and the result of the sale.
    fn credited(&self, ctx: &PostingCtx<'_>, day: Date, set: &mut MovementSet) -> Result<()> {
        let f = &self.figures;
        let currency = f.currency_amount;
        let code = currency.currency();
        let at = day_moment(self.doc, day);
        if day != self.doc.date {
            let days = [self.doc.date, day];
            transit_fx(ctx, set, currency, days, f.nbu_amount, at)?;
        }

        // The bank credits the proceeds less the commission it withholds out of them.
        let credited = if self.commission_day.in_transit() {
            f.uah_amount - f.commission
        } else {
            f.uah_amount
        };
        set.entry(
            GlEntry::debit_only(&self.target.gl, credited)
                .dr_subs(holder_subs(&self.target, self.item))
                .cr_side(&self.transit)
                // The currency leaves 334 with the hryvnias that the bank paid for it.
                .cr_cur(currency)
                .at(at)
                .content(format!(
                    "Зараховано від продажу {} {code} за курсом {}",
                    format::amount(currency.amount()),
                    format::rate(self.commercial_rate.rate())
                )),
        );
        if let Some(entry) = self.result(ctx)? {
            set.entry(entry.at(at));
        }
        if self.commission_apart() && f.commission.is_positive() {
            // The hryvnias of the commission of the earlier month close against the proceeds.
            let fee =
                acc::CASH_IN_TRANSIT_FOREIGN.with(seeded_ref::<CashFlowItem>(ctx, "bank_fees")?);
            set.entry(
                acc::entry(fee.clone(), fee, f.commission)
                    .cr_cur(CurAmount::zero(code))
                    .at(at)
                    .content("Комісію банку, утриману минулого місяця, зараховано з виручки"),
            );
        }
        set.regs.extend(
            self.target
                .valued_movement(1, Valued::in_uah(credited), MoneyNature::Exchange)?
                .at(at),
        );
        Ok(())
    }

    /// The result of the sale is only the difference with the book value.
    fn result(&self, ctx: &PostingCtx<'_>) -> Result<Option<GlEntry>> {
        let income = item_or_seeded(ctx, self.header.income_item, "currency_sale")?;
        let cost = item_or_seeded(ctx, self.header.expense_item, COST_ITEM)?;
        let result = ExchangeResult::of_figures(Exchange::Sale, &self.figures);
        Ok(result.entry(
            &self.transit,
            Some(self.figures.currency_amount.currency()),
            (
                acc::CURRENCY_TRADING_INCOME.with(income),
                "Різниця між курсом продажу і курсом НБУ (дохід від продажу валюти)",
            ),
            (
                acc::CURRENCY_TRADING_EXPENSES.with(cost),
                "Різниця між курсом НБУ і курсом продажу (витрати на продаж валюти)",
            ),
        ))
    }

    /// Whether the bank withheld the commission in transit in a month before that of the credit
    /// ([`Transit::Apart`]).
    fn commission_apart(&self) -> bool {
        match self.commission_day {
            CommissionDay::Transit(day) => self
                .completed
                .is_none_or(|credited| Period::of(credited) != Period::of(day)),
            CommissionDay::Debit | CommissionDay::Unknown => false,
        }
    }

    /// The expense of the commission. Withheld out of the proceeds, it is no movement of the
    /// account.
    fn commission(&self, ctx: &PostingCtx<'_>, set: &mut MovementSet) -> Result<()> {
        let amount = self.figures.commission;
        if !amount.is_positive() {
            return Ok(());
        }
        let transit = if self.commission_apart() {
            Transit::Apart
        } else {
            Transit::Currency(self.figures.currency_amount.currency())
        };
        commission_entry(
            ctx,
            self.doc,
            set,
            Commission {
                amount,
                day: self.commission_day,
                item: self.header.fee_expense_item,
                account: &self.target,
                transit,
                content: "Комісія банку за продаж валюти",
            },
        )?;
        if !self.commission_day.in_transit() {
            set.regs.extend(self.target.valued_movement(
                -1,
                Valued::in_uah(amount),
                MoneyNature::BankFee,
            )?);
        }
        Ok(())
    }
}

/// The item chosen, otherwise the seeded one.
fn item_or_seeded<K: Kind>(
    ctx: &dyn PostingReads,
    chosen: Option<Ref<K>>,
    code: &str,
) -> Result<Option<Ref<K>>> {
    match chosen {
        Some(i) => Ok(Some(i)),
        None => seeded_ref::<K>(ctx, code),
    }
}

/// `cur` in hryvnias at the НБУ rate of `day`.
fn at_nbu_rate(ctx: &dyn PostingReads, cur: CurAmount, day: Date) -> Result<Amount> {
    let rate = ctx.rate(cur.currency().as_str(), day)?;
    let rate =
        FxRate::entered(cur.currency(), rate).map_err(|e| Error::validation(e.to_string()))?;
    Ok(FxRate::convert(rate, cur)?)
}

/// The exchange difference of the currency `cur` in transit since `sent`, on the day `day` the
/// exchange is completed: its value `book` at the НБУ rate of the day minus the value the books
/// have for it — of the last balance sheet date passed in transit (the closing of the month has
/// revalued 334 to it, НП(С)БО 21 п. 7 «а»), otherwise of the day it left the account.
fn transit_difference(
    ctx: &dyn PostingReads,
    cur: CurAmount,
    sent: Date,
    day: Date,
    book: Amount,
) -> Result<Amount> {
    let month_end = kernel::dates::prev_day(Period::of(day).first_day());
    // No balance sheet date passed in transit: the books hold the value of the day it left the
    // account.
    let valued = month_end.max(sent);
    Ok(book - at_nbu_rate(ctx, cur, valued)?)
}

/// The entry of [`transit_difference`] on 334 (always operating — 714 / 945, НП(С)БО 21 п. 8
/// абз. 2: money), hryvnias only in the currency, with the item «Вплив зміни валютних курсів» of
/// the cash flow (line 3410), as the difference of the money written off (`fx_money`).
fn transit_fx(
    ctx: &dyn PostingReads,
    set: &mut MovementSet,
    cur: CurAmount,
    [sent, day]: [Date; 2],
    book: Amount,
    at: kernel::Moment,
) -> Result<()> {
    let diff = transit_difference(ctx, cur, sent, day, book)?;
    let transit =
        acc::CASH_IN_TRANSIT_FOREIGN.with(seeded_ref::<CashFlowItem>(ctx, "fx_revaluation")?);
    let zero = CurAmount::zero(cur.currency());
    let content = format!(
        "Курсова різниця валюти в дорозі: {} {} на {}",
        format::amount(cur.amount()),
        cur.currency(),
        kernel::format_date_ua(day)
    );
    if diff.is_positive() {
        let gain = seeded_ref::<IncomeItem>(ctx, activity::GAIN_ITEM)?;
        set.entry(
            acc::entry(transit, acc::OPERATING_EXCHANGE_GAINS.with(gain), diff)
                .dr_cur(zero)
                .at(at)
                .content(content),
        );
    } else if diff.is_negative() {
        let loss = seeded_ref::<ExpenseItem>(ctx, activity::LOSS_ITEM)?;
        set.entry(
            acc::entry(acc::OPERATING_EXCHANGE_LOSSES.with(loss), transit, -diff)
                .cr_cur(zero)
                .at(at)
                .content(content),
        );
    }
    Ok(())
}
