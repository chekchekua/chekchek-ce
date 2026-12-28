//! What «Купівля валюти» posts (see the module documentation): the hryvnias sent to the bank, the
//! currency credited with the result of the purchase, and the commission.

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::{Holder, MoneyNature};
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{FxRate, Valued};
use module_sdk_ledger::kinds::{CashFlowItem, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{Account, Currencies, FieldSet, Kind, Ref};

use super::model::CurrencyPurchaseHeader;
use super::{Commission, Transit, commission_entry};
use crate::documents::common::{check_available, holder_subs, seeded_ref};
use crate::documents::currency_exchange::{
    ChartSides, Entered, Exchange, ExchangeResult, PurchaseFigures, day_moment, exchange_account,
    posting_figures,
};
use crate::model::policy::CashPolicy;

/// The entries and the movements of the purchase.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let purchase = Purchase::load(ctx, doc)?;
    let mut set = MovementSet::new();
    set.entry(purchase.sent());
    // The currency and the result — on the day the bank credited it, at its НБУ rate.
    if let Some(day) = purchase.entered.settlement().completed_on(doc.date) {
        purchase.credited(ctx, day_moment(doc, day), &mut set)?;
    }
    purchase.commission(ctx, &mut set)?;
    // A purchase of currency is an exchange (ПКУ п. 292.11).
    set.regs.extend(purchase.source.valued_movement(
        -1,
        Valued::in_uah(purchase.figures.uah_amount),
        MoneyNature::Exchange,
    )?);
    Ok(set)
}

struct Purchase<'a> {
    doc: &'a Document,
    header: CurrencyPurchaseHeader,
    /// The hryvnia account the bank debits.
    source: Holder,
    /// The currency account the bank credits.
    target: Holder,
    entered: Entered,
    figures: PurchaseFigures,
    commercial_rate: FxRate,
    item: Option<Ref<CashFlowItem>>,
    /// 333 with the cash-flow item: the hryvnias wait on it for the currency.
    transit: acc::Side,
    policy: CashPolicy,
}

impl<'a> Purchase<'a> {
    fn load(ctx: &PostingCtx<'_>, doc: &'a Document) -> Result<Purchase<'a>> {
        let header = CurrencyPurchaseHeader::read_in(&doc.header, &Currencies::of(ctx))?;
        let source = exchange_account(ctx, doc, header.bank_account)?;
        let target = exchange_account(ctx, doc, header.currency_account)?;
        let entered = Entered::of(ctx, doc)?;
        let figures = posting_figures(ctx, doc, &entered, &target.currency)?;
        let commercial_rate = figures.commercial_rate.ok_or_else(|| {
            Error::field(
                CurrencyPurchaseHeader::F.commercial_rate.name(),
                "Курс купівлі має бути більшим за нуль",
            )
        })?;
        check_available(ctx, &source, figures.uah_amount + figures.commission)?;
        let item = seeded_ref::<CashFlowItem>(ctx, "currency_exchange")?;
        Ok(Purchase {
            doc,
            header,
            source,
            target,
            entered,
            figures,
            commercial_rate,
            item,
            transit: acc::CASH_IN_TRANSIT_UAH.with(item),
            policy: CashPolicy::for_org(ctx, &doc.org, doc.date)?,
        })
    }

    /// Дт 333 Кт 311: the hryvnias of the purchase, with the commission if the bank withholds it on
    /// a later day.
    fn sent(&self) -> GlEntry {
        let f = &self.figures;
        let with_commission =
            f.commission.is_positive() && self.entered.commission_day().in_transit();
        let (amount, commission) = if with_commission {
            (
                f.uah_amount + f.commission,
                format!(", разом з комісією банку {}", format::amount(f.commission)),
            )
        } else {
            (f.uah_amount, String::new())
        };
        GlEntry::credit_only(&self.source.gl, amount)
            .dr_side(&self.transit)
            .cr_subs(holder_subs(&self.source, self.item))
            .content(format!(
                "Перераховано на купівлю {} {} за курсом {}{commission}",
                format::amount(f.currency_amount.amount()),
                f.currency_amount.currency(),
                format::rate(self.commercial_rate.rate()),
            ))
    }

    /// Дт 312 Кт 333 at the НБУ rate of the day, with the result of the purchase.
    fn credited(
        &self,
        ctx: &PostingCtx<'_>,
        at: kernel::Moment,
        set: &mut MovementSet,
    ) -> Result<()> {
        let f = &self.figures;
        let bought = f.currency_amount;
        set.entry(
            GlEntry::debit_only(&self.target.gl, f.nbu_amount)
                .dr_subs(holder_subs(&self.target, self.item))
                .cr_side(&self.transit)
                .dr_cur(bought)
                .at(at)
                .content(format!(
                    "Зараховано {} {} за курсом НБУ {}",
                    format::amount(bought.amount()),
                    bought.currency(),
                    format::rate(f.nbu_rate.rate())
                )),
        );
        if let Some(entry) = self.result(ctx)? {
            set.entry(entry.at(at));
        }

        let valued = Valued::new(bought, f.nbu_amount)
            .ok_or_else(|| Error::internal("the currency of a purchase is the hryvnia"))?;
        set.regs.extend(
            self.target
                .valued_movement(1, valued, MoneyNature::Exchange)?
                .at(at),
        );
        Ok(())
    }

    /// The result of the purchase is only the difference with the book value (the same rule as for
    /// the sale, [`ExchangeResult`]).
    fn result(&self, ctx: &PostingCtx<'_>) -> Result<Option<GlEntry>> {
        let result = ExchangeResult::of_figures(Exchange::Purchase, &self.figures);
        if result == ExchangeResult::Even {
            return Ok(None);
        }
        let loss_item = match self.header.expense_item {
            Some(item) => Some(item),
            None => seeded_ref::<ExpenseItem>(ctx, "currency_purchase")?,
        };
        let income_item = match self.header.income_item {
            Some(item) => Some(item),
            None => seeded_ref::<IncomeItem>(ctx, "currency_sale")?,
        };

        let chart = ctx.chart()?;
        let loss = Account::parse(self.policy.currency_purchase_loss_account.code(), &chart)?;
        let loss_subs: Vec<(&str, String)> = loss_item
            .iter()
            .map(|item| (ExpenseItem::CODE, item.to_string()))
            .collect();
        // 711 «Дохід від купівлі-продажу іноземної валюти» (Інструкція 291)
        Ok(result.entry(
            &self.transit,
            None,
            (
                acc::CURRENCY_TRADING_INCOME.with(income_item),
                "Різниця між курсом НБУ і курсом купівлі (дохід від купівлі валюти)",
            ),
            (
                acc::Side::by_kind(&chart, &loss, &loss_subs),
                "Різниця між курсом купівлі і курсом НБУ (витрати)",
            ),
        ))
    }

    /// The hryvnia account is debited by the commission on the day of the debit whatever the day
    /// of the expense.
    fn commission(&self, ctx: &PostingCtx<'_>, set: &mut MovementSet) -> Result<()> {
        let amount = self.figures.commission;
        if !amount.is_positive() {
            return Ok(());
        }
        set.regs.extend(self.source.valued_movement(
            -1,
            Valued::in_uah(amount),
            MoneyNature::BankFee,
        )?);
        commission_entry(
            ctx,
            self.doc,
            set,
            Commission {
                amount,
                day: self.entered.commission_day(),
                item: self.header.fee_expense_item,
                account: &self.source,
                transit: Transit::Hryvnias,
                content: "Комісія банку за купівлю валюти",
            },
        )
    }
}
