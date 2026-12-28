//! The derived GL entries of an issue ([`CostingRun::cost_entries`]).

use module_sdk_ledger::accounts::Account;
use module_sdk_ledger::fields::value;
use module_sdk_ledger::kernel::Currency;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{DR_CURRENCY, FixedSpec};

use super::CostingRun;
use crate::domain::costing::{
    DrCurrencyAttrs, Portion, ReceiveSpec, ReverseIncome, SplitSpec, StockKey, Target,
};

/// `false` books the debit by amount only. In messages the field is named after the flag on the
/// store card.
const DEBIT_QTY: &str = "debitQty";
const DEBIT_QTY_LABEL: &str = "Облік за номенклатурою (АТТ)";

impl CostingRun<'_, '_, '_> {
    /// The derived GL entries of an issue. An issue or a transfer gets one entry Dt `dr_account` Ct
    /// the account of the key. A receipt valued by the issue gets the entry of the product (the
    /// cost without the waste) and one entry per returnable waste; entries that carry nothing are
    /// left out.
    pub(super) fn cost_entries(
        &self,
        key: &StockKey,
        req: &StoredCostingRequest,
        portions: &[Portion],
        target: Option<&Target>,
    ) -> Result<Vec<GlEntry>> {
        let r = &req.request;
        let credit = self.chart.get(&r.cr_account);
        let issue = IssueEntries {
            run: self,
            req,
            total: portions.iter().map(|p| p.amount).sum(),
            debit: self.chart.get(&r.dr_account),
            credit,
            credit_subs: self.layout(key.register)?.subs(credit, key),
        };
        let mut entries = match target {
            Some(Target::Receive(spec)) => match &spec.fixed {
                Some(fixed) => return issue.regrading(spec, fixed),
                None => issue.product(spec)?,
            },
            Some(Target::Split(spec)) => issue.split(spec)?,
            Some(Target::Transfer(to)) => vec![issue.transfer(to)?],
            None => match ReverseIncome::of(r)? {
                Some(income) => issue.reversed_income(&income)?,
                None => vec![issue.expense()?],
            },
        };
        entries.retain(|e| !e.is_empty());
        Ok(entries)
    }
}

/// The issue whose entries are built.
struct IssueEntries<'r, 'c, 't, 'a> {
    run: &'r CostingRun<'c, 't, 'a>,
    req: &'r StoredCostingRequest,
    /// The cost of the issue.
    total: Amount,
    debit: Option<&'r Account>,
    credit: Option<&'r Account>,
    credit_subs: [Option<String>; 3],
}

impl IssueEntries<'_, '_, '_, '_> {
    /// An issue to expenses. Its debit is the one of the request as the core resolved it: its slots,
    /// cost object and set.
    fn expense(&self) -> Result<GlEntry> {
        let r = &self.req.request;
        let entry = self.entry()?.dr_resolved_of(r);
        self.quantities_and_currency(entry, "Списання запасів за собівартістю")
    }

    /// The return of goods received free of charge: their income in red up to the income of the
    /// returned units, with the whole quantity, and the cost above it to the debit of the request.
    fn reversed_income(&self, income: &ReverseIncome) -> Result<Vec<GlEntry>> {
        let r = &self.req.request;
        let content = self.content_or("Повернення безоплатно отриманих запасів");
        let back = self.total.min(income.limit);
        let mut red = self.run.entry(&r.cr_account, &income.account, -back)?;
        red.dr_sub = self.credit_subs.clone();
        red.cr_sub = [income.sub.clone(), None, None];
        if quantitative(self.credit) {
            red = red.dr_qty(-r.qty);
        }
        let mut above = self
            .run
            .entry(&r.dr_account, &r.cr_account, self.total - back)?
            .dr_resolved_of(r);
        above.cr_sub = self.credit_subs.clone();
        Ok(vec![
            self.describe(red, &content),
            self.describe(above, &content),
        ])
    }

    /// A transfer to another place.
    fn transfer(&self, to: &StockKey) -> Result<GlEntry> {
        let mut entry = self.entry()?;
        entry.dr_sub = self.debit_subs(to)?;
        self.quantities_and_currency(entry, "Переміщення запасів")
    }

    /// The entry of the whole cost by the accounts of the request.
    fn entry(&self) -> Result<GlEntry> {
        let r = &self.req.request;
        let mut entry = self.run.entry(&r.dr_account, &r.cr_account, self.total)?;
        entry.cr_sub = self.credit_subs.clone();
        Ok(entry)
    }

    fn quantities_and_currency(&self, mut entry: GlEntry, content: &str) -> Result<GlEntry> {
        let r = &self.req.request;
        let attr = |key: &str| r.attrs.as_ref().and_then(|a| a.get(key));
        // `debitQty: false` books the debit by amount only (282 of a kiosk without item
        // accounting); a blank value books it by quantity; a value that is not a yes/no mark is an
        // error.
        let by_qty = value::boolean(DEBIT_QTY, DEBIT_QTY_LABEL, attr(DEBIT_QTY))?;
        if by_qty != Some(false) && quantitative(self.debit) {
            entry = entry.dr_qty(r.qty);
        }
        if quantitative(self.credit) {
            entry = entry.cr_qty(r.qty);
        }

        // `attrs.drCurrency: {"currency": "USD", "amount": "100"}`: the debit is a currency account,
        // and the request names its currency amount. A return to the supplier under a currency
        // contract reduces the debt on 632 in currency at the cost of the goods.
        if let Some((code, amount)) = DrCurrencyAttrs::of(attr(DR_CURRENCY))? {
            entry = entry.dr_cur_read(Currency::parse(&code), amount);
        }
        Ok(self.describe(entry, &self.content_or(content)))
    }

    /// The entries of a receipt valued by the issue: the product at the cost without the returnable
    /// waste, then each waste. A negative product is a state that is not final yet: the entry waits
    /// for the next pass of the key, the run refuses it when the worklist is empty
    /// ([`CostingRun::refuse_waste_excess`]).
    fn product(&self, spec: &ReceiveSpec) -> Result<Vec<GlEntry>> {
        let r = &self.req.request;
        let waste: Amount = spec.less.iter().map(|w| w.amount).sum();
        let cost = (self.total - waste).max_of(Amount::ZERO);

        let mut entry = self.run.entry(&r.dr_account, &r.cr_account, cost)?;
        entry.dr_sub = self.debit_subs(&spec.key)?;
        entry.cr_sub = self.credit_subs.clone();
        let entry = self.received(entry, spec.qty);
        let content = self.content_or("Оприбуткування продукції з переробки");
        let mut entries = vec![self.describe(entry, &content)];

        for w in &spec.less {
            let debit = self.run.chart.get(&w.account);
            let mut entry = self.run.entry(&w.account, &r.cr_account, w.amount)?;
            entry.dr_sub = self.run.layout(w.key.register)?.subs(debit, &w.key);
            entry.cr_sub = self.credit_subs.clone();
            if quantitative(debit) && w.qty.is_positive() {
                entry = entry.dr_qty(w.qty);
            }
            entries.push(self.describe(entry, "Оприбуткування зворотних відходів"));
        }
        Ok(entries)
    }

    /// The entries of a split issue: each part Dt its account at its share of the cost, then the rest
    /// Dt the expense of the request. The quantity issued goes on the first part.
    fn split(&self, spec: &SplitSpec) -> Result<Vec<GlEntry>> {
        let r = &self.req.request;
        let (amounts, rest) =
            self.run
                .split_amounts(spec, self.req, self.total, self.req.moment)?;
        let content = self.content_or("Розукомплектування");
        let mut entries = Vec::with_capacity(spec.parts.len() + 1);
        for (i, (part, amount)) in spec.parts.iter().zip(amounts).enumerate() {
            let debit = self.run.chart.get(&part.account);
            let mut entry = self.run.part_entry(part, &r.cr_account, amount)?;
            entry.cr_sub = self.credit_subs.clone();
            if quantitative(debit) {
                entry = entry.dr_qty(part.qty);
            }
            if i == 0 && quantitative(self.credit) {
                entry = entry.cr_qty(r.qty);
            }
            entries.push(self.describe(entry, &content));
        }
        if !rest.is_zero() {
            let mut entry = self
                .run
                .entry(&r.dr_account, &r.cr_account, rest)?
                .dr_resolved_of(r);
            entry.cr_sub = self.credit_subs.clone();
            entries.push(self.describe(entry, "Витрати набору, що не повертаються"));
        }
        Ok(entries)
    }

    /// The entries of a receipt at a fixed amount (a regrading in a count, Положення № 879,
    /// розд. IV п. 5). The smaller of the cost and the amount goes Dt the account of the received
    /// goods [its subconto] Ct the account of the issued goods. An excess of the cost goes Dt the
    /// loss account Ct the account of the issued goods (a shortage beyond the norms); an excess of
    /// the amount goes Dt the account of the received goods Ct the income account.
    fn regrading(&self, spec: &ReceiveSpec, fixed: &FixedSpec) -> Result<Vec<GlEntry>> {
        let r = &self.req.request;
        let received_subs = self.debit_subs(&spec.key)?;

        let offset = self.total.min_of(fixed.amount);
        let mut entry = self.run.entry(&r.dr_account, &r.cr_account, offset)?;
        entry.dr_sub = received_subs.clone();
        entry.cr_sub = self.credit_subs.clone();
        let entry = self.received(entry, spec.qty);
        let mut entries = vec![self.describe(entry, &self.content_or("Залік пересортиці"))];

        if self.total > fixed.amount {
            let loss = self.total - fixed.amount;
            let mut entry = self.run.entry(&fixed.loss_account, &r.cr_account, loss)?;
            entry.dr_sub = fixed.loss_sub.clone();
            entry.cr_sub = self.credit_subs.clone();
            entries.push(self.describe(entry, "Сумова різниця пересортиці — нестача понад норми"));
        } else if fixed.amount > self.total {
            let income = fixed.amount - self.total;
            let mut entry = self
                .run
                .entry(&r.dr_account, &fixed.income_account, income)?;
            entry.dr_sub = received_subs;
            entry.cr_sub = fixed.income_sub.clone();
            entries
                .push(self.describe(entry, "Перевищення вартості лишку пересортиці над нестачею"));
        }
        Ok(entries)
    }

    /// The debit subcontos of goods that arrive at `to`: those the request names, or the place.
    fn debit_subs(&self, to: &StockKey) -> Result<[Option<String>; 3]> {
        let named = &self.req.request.dr_sub;
        if named.iter().any(Option::is_some) {
            return Ok(named.clone());
        }
        Ok(self.run.layout(to.register)?.subs(self.debit, to))
    }

    /// The quantities of a receipt valued by the issue: `qty` received for the quantity issued.
    fn received(&self, mut entry: GlEntry, qty: Qty) -> GlEntry {
        if quantitative(self.debit) && qty.is_positive() {
            entry = entry.dr_qty(qty);
        }
        if quantitative(self.credit) {
            entry = entry.cr_qty(self.req.request.qty);
        }
        entry
    }

    /// The content the request names, or `default` for a blank one.
    fn content_or(&self, default: &str) -> String {
        let named = &self.req.request.content;
        if named.trim().is_empty() {
            default.to_string()
        } else {
            named.clone()
        }
    }

    fn describe(&self, entry: GlEntry, content: &str) -> GlEntry {
        entry
            .content(content)
            .line(self.req.request.line_no)
            .at(self.req.moment)
    }
}

fn quantitative(account: Option<&Account>) -> bool {
    account.is_some_and(|a| a.quantitative)
}
