//! Posting of «Коригування надходження» (see the documentation of the type). Per row, for the part
//! of the goods in stock: Dt 631 Ct 281 (a decrease) or Dt 281 Ct 631 (an increase) with the amount
//! of the receipt's batch. The part gone in the year goes where the cost went (the change of the
//! price follows the cost): the red storno of the cost of sales Dt 902 Ct 631, and an issue that is
//! not a sale on its own debit (Dt 92 Ct 631 −…). Goods transferred to another warehouse are the
//! stock of that warehouse (Dt 631 Ct 281 of it), and what was issued there follows that issue.
//! Goods gone in an earlier year, or by an issue whose account a register keeps (a return to the
//! supplier), go to other income / expenses. The VAT is Dt 631 Ct 644 (Dt 644 Ct 631), with the
//! settlements with the supplier and the VAT events of the purchase's first event.

use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::register_side::RegisterAccounts;
use module_sdk_ledger::stock::{ItemMethods, StockMove};
use module_sdk_ledger::typed::{Account, TypedRow};
use module_sdk_ledger::typed::{Kind, Ref};

use super::model::PurchaseAdjustmentTables;
use super::receipt_lines::{RateChange, ReceiptLines};
use super::split::{Lies, follow};
use super::{H, R, is_increase, receipt_of, vat_events_apply};
use crate::documents::codes::PURCHASE_ADJUSTMENT;
use crate::documents::common::{
    Deal, SettlementMove, Side, VatEvents, doc_vat_mode, line_no, load_deal, valued,
};
use crate::model::items::Resolver;
use crate::setup::seed::{
    EQUIVALENT_GAIN_ITEM, EQUIVALENT_LOSS_ITEM, SUPPLIER_DISCOUNT_ITEM, SUPPLIER_MARKUP_ITEM,
};

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc)?;
    let rows = doc.rows(PurchaseAdjustmentTables::F.goods.name());

    let mut changes = Vec::new();
    for row in rows {
        changes.push(Changed::of(row)?);
    }
    for (i, change) in changes.iter().enumerate() {
        if posting.difference {
            posting.equivalent(&mut set, change);
        } else {
            posting.goods(&mut set, change, line_no(i))?;
        }
        posting.tax_credit(&mut set, change);
    }
    posting.debt(&mut set, &changes);
    if posting.with_vat {
        posting.vat_events(&mut set, &changes)?;
    }

    Ok(set)
}

/// The change of the price of a row, with the sign of the change.
struct Changed {
    item: Ref<Item>,
    qty: Qty,
    net: Amount,
    vat: Amount,
    new_price: Price,
}

impl Changed {
    /// Posting follows the recalculation, so every row has its quantity and change.
    fn of(row: &Row) -> Result<Self> {
        Ok(Changed {
            item: row.read_req(R.item)?,
            qty: row.read_req(R.qty)?,
            net: row.read_req(R.amount)?,
            vat: row.read_req(R.vat)?,
            new_price: row.read_req(R.new_price)?,
        })
    }
}

/// The posting of the adjustment `doc`: what its steps share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    deal: Deal,
    receipt: Document,
    warehouse: Ref<Warehouse>,
    res: Resolver,
    chart: Chart,
    methods: ItemMethods,
    registers: RegisterAccounts,
    increase: bool,
    /// The change is the difference of the equivalent of the price ([`super::equivalent`]).
    difference: bool,
    /// The account of the debt to the supplier, 631 or 632.
    payable: Account,
    /// The tax credit changes with the price.
    with_vat: bool,
    /// The item of the income of a decrease for goods gone.
    income: Id,
    /// The item of the expenses of an increase for goods gone.
    expense: Id,
    /// The text of the entries of the goods.
    content: String,
}

/// The content of the entries of a difference of the rate of the equivalent and of a change of the
/// cost of a receipt.
const EQUIVALENT_DIFFERENCE: &str = "Різниця курсу еквівалента ціни на дату оплати";
const COST_CHANGE: &str = "Коригування вартості надходження";

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        let deal = load_deal(ctx, doc, Side::Supplier, "counterparty", "contract")?;
        let receipt = receipt_of(ctx, doc)?;
        let warehouse = doc.header.read_req(H.warehouse)?;
        let res = Resolver::for_posting(ctx)?;
        let chart = ctx.chart()?;
        let payable = Account::parse(
            res.trade().supplier_account(deal.foreign_accounts()),
            &chart,
        )?;
        let difference = super::equivalent::is_difference(&doc.header)?;
        let (what, income, expense) = if difference {
            (
                EQUIVALENT_DIFFERENCE,
                EQUIVALENT_GAIN_ITEM,
                EQUIVALENT_LOSS_ITEM,
            )
        } else {
            (COST_CHANGE, SUPPLIER_DISCOUNT_ITEM, SUPPLIER_MARKUP_ITEM)
        };
        Ok(Posting {
            ctx,
            doc,
            deal,
            receipt,
            warehouse,
            res,
            chart,
            methods: ItemMethods::of(&ctx.policy()?)?,
            registers: RegisterAccounts::load(ctx, &doc.org, doc.date)?,
            increase: is_increase(doc)?,
            difference,
            payable,
            with_vat: vat_events_apply(ctx, doc)?,
            income: ctx.require_catalog_by_code(IncomeItem::CODE, income)?.id,
            expense: ctx.require_catalog_by_code(ExpenseItem::CODE, expense)?.id,
            content: format!("{what}, {}", doc.number),
        })
    }

    /// The change of a row as the difference of the equivalent of the price: other operating
    /// expenses or income, not the cost of the goods. Without a tax credit its VAT goes with it.
    fn equivalent(&self, set: &mut MovementSet, change: &Changed) {
        let amount = if self.with_vat {
            change.net
        } else {
            change.net + change.vat
        };
        if !amount.is_zero() {
            set.entry(self.goods_gone_entry(amount.abs()));
        }
    }

    /// The change of the cost of a row, where the goods of the receipt are now.
    fn goods(&self, set: &mut MovementSet, change: &Changed, line: i64) -> Result<()> {
        let item = change.item.id();
        let accounts = self.res.accounts(self.ctx, &item)?;
        let stock_account = match &accounts.stock {
            Some(code) => Account::parse(code, &self.chart)?,
            None => self.res.trade().goods_stock.clone(),
        };

        // Without VAT of the purchase (a non-payer, a supplier who is not a payer) the VAT of the
        // change is in the cost, as it was in the receipt.
        let cost_change = if self.with_vat {
            change.net
        } else {
            change.net + change.vat
        };
        let parts = follow(
            self.ctx,
            &self.registers,
            self.doc,
            &self.receipt,
            self.methods.of_item(self.ctx.reads(), change.item)?,
            self.warehouse,
            change.item,
            change.qty,
            cost_change,
        )?;

        for part in parts {
            match part {
                // Goods in stock, in the warehouse of the receipt or in one they were transferred
                // to: the change goes into the cost of the receipt's batch there.
                Lies::Stock {
                    warehouse,
                    received,
                    amount,
                } => {
                    let by_kind = [("item", item), ("warehouse", warehouse)];
                    let stock = match received {
                        Some((account, sub)) => StockSide {
                            account: Account::parse(&account, &self.chart)?,
                            sub: Some(sub),
                            by_kind,
                        },
                        None => StockSide {
                            account: stock_account.clone(),
                            sub: None,
                            by_kind,
                        },
                    };
                    set.entry(self.stock_entry(stock, amount.abs()));
                    let mv = if self.increase {
                        StockMove::receipt(warehouse, item)
                    } else {
                        StockMove::issue(warehouse, item)
                    };
                    set.movement(
                        mv.batch(self.receipt.id)
                            .amount(amount.abs())
                            .movement()
                            .line(line),
                    );
                }
                // Goods gone in the year: the change follows the cost (а), on the account and
                // subconto the issue debited (НП(С)БО 9 п. 9). The cost of sales is reversed (for
                // a part sold in a set, the cost of the set), and an issue that is not a sale is
                // corrected on its own account.
                Lies::Sales {
                    account,
                    sub,
                    amount,
                    ..
                }
                | Lies::Account {
                    account,
                    sub,
                    amount,
                    ..
                } => {
                    let account = Account::parse(&account, &self.chart)?;
                    let mut e = GlEntry::between(account, self.payable.clone(), amount)
                        .cr_subs(self.deal.parties())
                        .content(self.content.clone());
                    e.dr_sub = sub;
                    set.entry(e);
                }
                // Covers goods gone in an earlier year (the cost of a closed year is not reversed)
                // and an issue whose account cannot take the change.
                Lies::Earlier(a) | Lies::Other(a) => {
                    set.entry(self.goods_gone_entry(a.abs()));
                }
            }
        }
        Ok(())
    }

    /// The change of the cost of the goods in stock: Dt 281 Ct 631 (an increase) or Dt 631 Ct 281.
    fn stock_entry(&self, stock: StockSide, amount: Amount) -> GlEntry {
        let parties = self.deal.parties();
        let entry = if self.increase {
            let mut e =
                GlEntry::between(stock.account, self.payable.clone(), amount).cr_subs(parties);
            match stock.sub {
                Some(sub) => e.dr_sub = sub,
                None => e = e.dr_by_kind(&self.chart, stock.by_kind),
            }
            e
        } else {
            let mut e =
                GlEntry::between(self.payable.clone(), stock.account, amount).dr_subs(parties);
            match stock.sub {
                Some(sub) => e.cr_sub = sub,
                None => e = e.cr_by_kind(&self.chart, stock.by_kind),
            }
            e
        };
        entry.content(self.content.clone())
    }

    /// The part of the change for goods gone that is not a reversal of the cost of sales: other
    /// operating income (a decrease: Dt 631 Ct 719) or expenses (an increase: Dt 949 Ct 631).
    fn goods_gone_entry(&self, amount: Amount) -> GlEntry {
        let (acc, parties) = (self.res.trade(), self.deal.parties());
        let entry = if self.increase {
            GlEntry::between(acc.other_expense.clone(), self.payable.clone(), amount)
                .dr_subs([self.expense])
                .cr_subs(parties)
        } else {
            GlEntry::between(self.payable.clone(), acc.other_income.clone(), amount)
                .dr_subs(parties)
                .cr_subs([self.income])
        };
        entry.content(self.content.clone())
    }

    /// The VAT of the change: Dt 644 Ct 631 (an increase) or Dt 631 Ct 644.
    fn tax_credit(&self, set: &mut MovementSet, change: &Changed) {
        if !self.with_vat || change.vat.is_zero() {
            return;
        }
        let credit = self.res.trade().vat_credit.clone();
        let (dr, cr) = if self.increase {
            (credit, self.payable.clone())
        } else {
            (self.payable.clone(), credit)
        };
        set.entry(
            GlEntry::between(dr, cr, change.vat.abs())
                .dr_subs(self.deal.parties())
                .cr_subs(self.deal.parties())
                .content(format!(
                    "Коригування податкового кредиту, {}",
                    self.doc.number
                )),
        );
    }

    /// The debt to the supplier in `settlements`.
    fn debt(&self, set: &mut MovementSet, changes: &[Changed]) {
        let total = changes.iter().map(|c| c.net + c.vat).sum::<Amount>().abs();
        if total.is_zero() {
            return;
        }
        let vat = if self.with_vat {
            changes.iter().map(|c| c.vat).sum::<Amount>().abs()
        } else {
            Amount::ZERO
        };
        set.movement(
            SettlementMove::of(&self.deal, Side::Supplier)
                .sign(if self.increase { 1 } else { -1 })
                .valued(valued(CurAmount::uah(total), total))
                .vat(vat)
                .movement(),
        );
    }

    /// The first event of the purchase changes by the change of the price (п. 192.1 ПКУ): a
    /// decrease is the event `RETURN` of the purchases, an increase is `PRICE_INCREASE` (the
    /// shipment of the increase, as in «Коригування реалізації»).
    fn vat_events(&self, set: &mut MovementSet, changes: &[Changed]) -> Result<()> {
        let rates = module_sdk_ledger::vat::VatRates::on(self.ctx, self.doc.date)?;
        let mode = doc_vat_mode(self.ctx, &self.receipt)?;
        let matched = ReceiptLines::before(self.ctx, self.doc, &self.receipt)?.matched(self.doc)?;
        let mut events = VatEvents::default();
        for (change, matched) in changes.iter().zip(matched) {
            let Some(matched) = matched.filter(|_| !change.vat.is_zero()) else {
                continue;
            };
            let parts = matched.change(&rates, change.new_price, mode);
            let sum = |of: fn(&RateChange) -> Amount| parts.iter().map(of).sum::<Amount>();
            if (sum(|p| p.net), sum(|p| p.vat)) == (change.net, change.vat) {
                for part in parts.iter().filter(|p| !p.vat.is_zero()) {
                    events.add(&part.rate, part.net.abs(), part.vat.abs());
                }
            } else {
                // A document of an earlier release: its amounts are of the first row of the item.
                events.add(matched.first_rate(), change.net.abs(), change.vat.abs());
            }
        }

        // A change of the price, not a return of goods: the tax credit falls in its month all the
        // same — line 14 of the VAT return by the adjustment the buyer registers by the filing,
        // else line 15 (пп. «б» пп. 192.1.1 ПКУ; `mod-vat`).
        events.emit_with(
            &rates,
            set,
            &self.deal,
            "IN",
            if self.increase {
                module_sdk_ledger::vat::PRICE_INCREASE
            } else {
                "RETURN"
            },
            PURCHASE_ADJUSTMENT,
            module_sdk_ledger::vat::attrs::VatEventAttrs {
                adjustment_reason: Some(module_sdk_ledger::vat::attrs::AdjustmentReason::Price),
                ..Default::default()
            },
        )
    }
}

/// The stock side of an entry: the analytics of the transfer that received the goods, or those of
/// the account by kind.
struct StockSide {
    account: Account,
    sub: Option<[Option<String>; 3]>,
    by_kind: [(&'static str, Id); 2],
}
