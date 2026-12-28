//! The balances of our accounts → the rows of the documents of opening balances: the stock, the
//! money, the settlements with the VAT inside debts and advances, the fixed assets, and every other
//! account in «Залишки по рахунках».

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::core_docs::{
    AccountLine as AccountRow, CashKind, CashLine, OpeningSide, SettlementLine, StockLine,
};
use module_sdk_ledger::kernel::{GrossAmount, Percent, Rounding};
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::opening::{OpeningDebt, debt_vat_default};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account as AccountCode, Ref, SubcontoValue, TypedRow};
use module_sdk_ledger::vat::Kind643;
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::balance_kind;

use super::asset_list::refused_asset;
use super::balances::{AreaHintAt, Group, HiddenArea, Route, position, signed_cur};
use super::documents::{AssetBalance, DocRow, DocTable, Owed, Plan, settlement_account};
use super::{AssetInfo, Run, stock_batches};
use crate::contract::AssetOpeningLine;
use crate::model::SubcontoKind;
use crate::report::{Issue, MigrationNotice as N, Noticed};

/// The account of the VAT of an advance received (643, ПКУ п. 187.1).
const VAT_OF_ADVANCE_RECEIVED: &str = acc::TAX_LIABILITIES.code();
/// The account of the VAT credit of an advance issued (644, ПКУ п. 198.6).
const VAT_OF_ADVANCE_ISSUED: &str = acc::TAX_CREDIT.code();

/// The VAT of the advances among the balances: Dt 643 / Ct 644 of the same counterparty and contract
/// as the advance.
struct AdvanceVat<'g> {
    groups: &'g [Group],
    /// «ПДВ авансу» of «Вид залишку ПДВ». A 643 balance of another kind is not the VAT of an advance
    /// (644 has no kind).
    advance_kind: Id,
    /// The basic rate on the date of the balances (the row «основна» of the list `vat_rates`).
    rate: Percent,
    /// The counterparties and contracts whose 643 has gone into an advance.
    used: Vec<(Option<Id>, Option<Id>)>,
}

impl<'g> AdvanceVat<'g> {
    fn among(ctx: &ReadCtx<'_>, groups: &'g [Group], date: NaiveDate) -> Result<Self> {
        let kind = Kind643::Advance;
        Ok(AdvanceVat {
            groups,
            advance_kind: balance_kind::kind_ref(ctx, kind)?.id(),
            rate: VatRates::on(ctx, date)?.standard_percent()?,
            used: Vec::new(),
        })
    }

    fn is_of_advance(&self, vat: &Group) -> bool {
        vat.subs[2].is_none_or(|kind| kind == self.advance_kind)
    }

    /// The VAT balance on `account` of the counterparty and the contract of `advance`.
    fn of(&self, advance: &Group, account: &str, credit: bool) -> Amount {
        self.groups
            .iter()
            .find(|g| {
                g.account == account
                    && g.subs[..2] == advance.subs[..2]
                    && self.is_of_advance(g)
                    && g.cur.is_none()
                    && g.amount.is_negative() == credit
            })
            // saturate: an advance without its VAT in the file is one without VAT
            .map_or(Amount::ZERO, |g| g.amount.abs())
    }

    /// The balances of 643 that no advance received has taken.
    fn unused(&self) -> impl Iterator<Item = &'g Group> {
        self.groups.iter().filter(|g| {
            g.account == VAT_OF_ADVANCE_RECEIVED
                && !g.amount.is_negative()
                && self.is_of_advance(g)
                && !self.used.contains(&(g.subs[0], g.subs[1]))
        })
    }
}

impl Run<'_> {
    /// Routes the groups into rows of the documents.
    pub(super) fn plan(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        groups: &[Group],
        date: NaiveDate,
    ) -> Result<Plan> {
        let mut plan = Plan::default();
        let mut vat = AdvanceVat::among(&ctx.read(), groups, date)?;
        for g in groups {
            let Some(account) = self.chart.get(&g.account).cloned() else {
                continue;
            };
            let debit = !g.amount.is_negative();
            match self.route(&account) {
                Route::Stock => plan.opening.extend(self.stock_lines(&account, g, date)),
                Route::Cash if debit => plan.opening.push(money_line(&account, CashKind::Cash, g)),
                Route::Bank if debit => plan.opening.push(money_line(&account, CashKind::Bank, g)),
                Route::Customer => {
                    let row = self.settlement_line(
                        &ctx.read(),
                        g,
                        OpeningSide::Customer,
                        date,
                        &mut vat,
                    )?;
                    plan.opening.extend(row);
                }
                Route::Supplier => {
                    let row = self.settlement_line(
                        &ctx.read(),
                        g,
                        OpeningSide::Supplier,
                        date,
                        &mut vat,
                    )?;
                    plan.opening.extend(row);
                }
                route @ (Route::AssetCost | Route::AssetDepreciation) => {
                    self.asset_balance(&mut plan, &account, g, route);
                }
                // The own funds of a ФОП are the difference of the balances (run/fop.rs).
                Route::Cash | Route::Bank | Route::Accounts
                    if self.org_fop() && g.account == super::fop::OWN_FUNDS_ACCOUNT =>
                {
                    // saturate: the first balance of own funds in the file starts the sum
                    let net = self.fop_file_own_funds.unwrap_or(Amount::ZERO) - g.amount;
                    self.fop_file_own_funds = Some(net);
                }
                // A credit balance of money and every other account go to «Залишки по рахунках».
                Route::Cash | Route::Bank | Route::Accounts => {
                    plan.opening.push(self.account_line(g));
                }
            }
        }
        self.warn_unused_vat(&vat);
        self.asset_rows(&mut plan);
        Ok(plan)
    }

    /// The stock balance of an item in a warehouse, a row per batch (`run/stock_batches.rs`). A
    /// credit balance of the stock is an error.
    fn stock_lines(&mut self, account: &Account, g: &Group, date: NaiveDate) -> Vec<DocRow> {
        if g.amount.is_negative() {
            self.report.error(g.issue(
                "negative_stock",
                format!(
                    "кредитове (від'ємне) сальдо запасів на рахунку {} не переноситься — виправте залишок у BAS",
                    g.account
                ),
            ));
            return Vec::new();
        }
        self.area_profile_hint(HiddenArea::Stock, AreaHintAt::Place(&g.place));

        let item = subconto(account, g, SubcontoKind::Item).map(Ref::new);
        let warehouse = subconto(account, g, SubcontoKind::Warehouse).map(Ref::new);
        let row = |qty: Qty, amount: Amount| {
            let f = StockLine::F;
            let mut row = Row::new();
            row.write_opt(f.warehouse, warehouse);
            row.write_opt(f.item, item);
            row.write(f.qty, qty);
            row.write(f.amount, amount);
            row.write_opt(f.account, Some(AccountCode::new(g.account.clone())));
            row
        };
        if g.batches.len() > 1
            && let Some(batches) = stock_batches::by_receipt(&g.batches, date)
        {
            let rows = batches.into_iter().enumerate();
            return rows
                .map(|(layer, b)| {
                    let row = row(b.qty, b.amount);
                    DocRow::new(DocTable::Stock, &g.account, row, b.place.clone()).in_layer(layer)
                })
                .collect();
        }
        if g.rows > 1 && g.extra {
            self.warn_merged_batches(g, item, warehouse);
        }
        vec![g.doc_row(DocTable::Stock, row(g.qty.abs(), g.amount.abs()))]
    }

    fn warn_merged_batches(
        &mut self,
        g: &Group,
        item: Option<Ref<Item>>,
        warehouse: Option<Ref<Warehouse>>,
    ) {
        let item = self.name_of(item.map(|r| r.id()));
        let warehouse = self.name_of(warehouse.map(|r| r.id()));
        let price = g
            .amount
            .abs()
            .unit_price(g.qty.abs())
            .map(|p| p.to_string())
            // saturate: a zero quantity has no price
            .unwrap_or_default();
        self.report.notice(g.notice(
            N::BatchesMerged,
            format!(
                "{} партії «{item}» на складі «{warehouse}» зведено в одну: {} на {}, {} за одиницю — далі ФІФО рахує від середньої ціни залишку. Щоб перенести партії окремо, кожна у файлі має мати одну дату надходження («Партія від 05.11.2025») і додатні кількість та суму",
                g.rows,
                module_sdk_ledger::format::qty(g.qty.abs()),
                module_sdk_ledger::kernel::format_amount_ua(g.amount.abs()),
                price.replace('.', ",")
            ),
        ));
    }

    /// The debt or the advance of a counterparty, with the VAT inside it.
    fn settlement_line(
        &mut self,
        ctx: &ReadCtx<'_>,
        g: &Group,
        side: OpeningSide,
        date: NaiveDate,
        vat: &mut AdvanceVat<'_>,
    ) -> Result<Option<DocRow>> {
        let [Some(counterparty), contract, _] = g.subs else {
            return Ok(None);
        };
        // A debt is Dt for a customer and Ct for a supplier; an advance or overpayment is the
        // opposite side.
        let owed = match (side, g.amount.is_negative()) {
            (OpeningSide::Customer, false) | (OpeningSide::Supplier, true) => Owed::Debt,
            (OpeningSide::Customer, true) | (OpeningSide::Supplier, false) => Owed::Advance,
        };
        let vat_amount = match (owed, side) {
            _ if !self.org_vat_payer => Amount::ZERO,
            (Owed::Debt, _) => debt_vat_default(
                ctx,
                &OpeningDebt {
                    org_vat_payer: self.org_vat_payer,
                    counterparty: &counterparty,
                    contract: contract.as_ref(),
                    side: side.code(),
                    currency: g.cur.as_ref().map(|c| &c.card),
                    amount: g.amount.abs(),
                    on: date,
                },
            )?,
            (Owed::Advance, OpeningSide::Customer) => self.vat_of_received(g, vat),
            (Owed::Advance, OpeningSide::Supplier) => vat.of(g, VAT_OF_ADVANCE_ISSUED, true),
        };

        let amount = match owed {
            Owed::Debt => g.amount.abs(),
            Owed::Advance => -g.amount.abs(),
        };
        let f = SettlementLine::F;
        let mut row = Row::new();
        row.write(f.counterparty, Ref::new(counterparty));
        row.write(f.side, side);
        row.write(f.amount, amount);
        row.write(f.vat_amount, vat_amount);
        row.write_opt(f.contract, contract.map(Ref::new));
        if let Some(c) = g.cur {
            row.write(f.currency, Ref::new(c.card));
            let cur = signed_cur(c, amount.is_negative()).amount;
            row.write_cur_opt(f.cur_amount, Some(cur));
        }
        // «Введення залишків» picks the default account by the counterparty, not the currency:
        // 362 / 632 for a nonresident, 361 / 631 for a domestic party, even in a foreign currency.
        // Any other account is stored explicitly.
        let foreign = module_sdk_ledger::settlements::foreign_accounts(ctx, &counterparty)?;
        if g.account != settlement_account(side, owed, foreign) {
            row.write_opt(f.account, Some(AccountCode::new(g.account.clone())));
        }
        Ok(Some(g.doc_row(DocTable::Settlements, row)))
    }

    /// The VAT of an advance received: Dt 643 of the same contract (ПКУ п. 187.1). Warns if it is not
    /// the VAT inside the advance at the basic rate, to the kopeck (п. 4 абз. 2 Порядку № 1307).
    fn vat_of_received(&mut self, advance: &Group, vat: &mut AdvanceVat<'_>) -> Amount {
        let found = vat.of(advance, VAT_OF_ADVANCE_RECEIVED, false);
        if found.is_zero() {
            return found;
        }
        vat.used.push((advance.subs[0], advance.subs[1]));

        let gross = advance.amount.abs();
        let expected = GrossAmount::from_amount(gross)
            .split_vat(vat.rate, Rounding::Kopeck)
            .vat();
        if found != expected {
            self.report.notice(advance.notice(
                N::AdvanceVatMismatch,
                format!(
                    "ПДВ з авансу {} (сальдо 643) не дорівнює {} × 20/120 = {} (ПКУ п. 187.1)",
                    module_sdk_ledger::kernel::format_amount_ua(found),
                    module_sdk_ledger::kernel::format_amount_ua(gross),
                    module_sdk_ledger::kernel::format_amount_ua(expected)
                ),
            ));
        }
        found
    }

    /// Warns about a 643 balance with no advance received on the same contract.
    fn warn_unused_vat(&mut self, vat: &AdvanceVat<'_>) {
        for g in vat.unused() {
            self.report.notice(g.notice(
                N::VatWithoutAdvance,
                "сальдо 643 без авансу одержаного (681) того самого договору — перенесено як є",
            ));
        }
    }

    /// A row of «Залишки по рахунках».
    fn account_line(&mut self, g: &Group) -> DocRow {
        let f = AccountRow::F;
        let mut row = Row::new();
        row.write(f.account, AccountCode::new(g.account.clone()));
        for (field, s) in [f.sub1, f.sub2, f.sub3].into_iter().zip(g.subs) {
            row.write_opt(field, s.map(SubcontoValue::Ref));
        }
        let side = if g.amount.is_negative() { f.cr } else { f.dr };
        row.write(side, g.amount.abs());
        if !g.qty.is_zero() {
            row.write_opt(f.qty, Some(g.qty.abs()));
        }
        if let Some(c) = g.cur {
            row.write(f.currency, Ref::new(c.card));
            row.write_cur_opt(f.cur_amount, Some(c.amount.abs()));
        }

        if g.account == VAT_OF_ADVANCE_ISSUED && !g.amount.is_negative() {
            self.report.notice(g.notice(
                N::VatUnconfirmed,
                "дебетове сальдо 644 (податковий кредит без зареєстрованої ПН) перенесено як є — перевірте його після реєстрації ПН",
            ));
        }
        g.doc_row(DocTable::Accounts, row)
    }

    /// Adds a balance of 10x–12x (the cost) or 13x (the depreciation) to its asset.
    fn asset_balance(&mut self, plan: &mut Plan, account: &Account, g: &Group, route: Route) {
        self.area_profile_hint(HiddenArea::Assets, AreaHintAt::Place(&g.place));
        let Some(asset) = subconto(account, g, SubcontoKind::FixedAsset) else {
            return;
        };
        let balance = plan.assets.entry(asset).or_default();
        if route == Route::AssetCost {
            balance.cost += g.amount;
            balance.cost_place.get_or_insert(g.place.clone());
        } else {
            balance.accumulated += -g.amount;
            balance.acc_place.get_or_insert(g.place.clone());
        }
    }

    /// Rows of `assets.opening`: amounts from the balances of 10x–13x or from the list.
    fn asset_rows(&mut self, plan: &mut Plan) {
        let listed = self
            .assets
            .keys()
            .filter(|id| !plan.assets.contains_key(*id));
        let ids: Vec<Id> = plan.assets.keys().chain(listed).copied().collect();
        let has_balances = !plan.assets.is_empty();

        let mut tax_default = false;
        for id in ids {
            let balance = plan.assets.get(&id).cloned();
            let Some(row) = self.asset_line(id, balance, has_balances) else {
                continue;
            };
            tax_default |= row.tax_by_default;
            plan.opening_assets.push(row.row);
        }
        if tax_default {
            self.report.notice(Noticed::of(N::TaxAmountsDefault, Issue {
                message: "накопичена податкова амортизація у файлах не задана — у введенні залишків ОЗ вона дорівнює бухгалтерському зносу, коли податкові вартість, метод, строк і ліквідаційна вартість картки ті самі, інакше — плановій за податковим строком картки (перевірте, якщо в BAS вона відрізнялася)".into(),
                ..Default::default()
            }));
        }
    }

    /// The row of one asset: `None` if it has no cost on the date or no date of commissioning.
    fn asset_line(
        &mut self,
        id: Id,
        balance: Option<AssetBalance>,
        has_balances: bool,
    ) -> Option<AssetLine> {
        let info = self.assets.get(&id).cloned();
        let name = self.name_of(Some(id));
        let place = balance
            .as_ref()
            .and_then(|b| b.cost_place.clone().or(b.acc_place.clone()))
            .or_else(|| info.as_ref().map(|i| i.place.clone()))
            // saturate: a place not in the balances has none
            .unwrap_or_default();
        let (cost, accumulated) = match (&balance, &info) {
            (Some(b), info) => {
                if let Some(info) = info {
                    self.check_asset_amounts(&name, info, b);
                }
                (b.cost, b.accumulated)
            }
            (None, Some(i)) if !has_balances => (
                // saturate: a blank cost in the file counts as zero
                i.cost.unwrap_or(Amount::ZERO),
                // saturate: a blank accumulated depreciation in the file counts as zero
                i.accumulated.unwrap_or(Amount::ZERO),
            ),
            (None, _) => (Amount::ZERO, Amount::ZERO),
        };
        if cost.is_zero() {
            if info.is_some() {
                self.report.notice(place.notice_at(N::AssetWithoutBalance,
                    format!("«{name}»: залишку первісної вартості немає — картку створено, у введення залишків ОЗ не включено"),
                ));
            }
            return None;
        }
        let commissioned = info.as_ref().and_then(|i| i.commissioned_on);
        let (Some(info), Some(commissioned)) = (info, commissioned) else {
            if self.is_refused_asset(&name) {
                self.report.error(refused_asset(&place, &name));
                return None;
            }
            self.report.error(place.at(
                "asset_card_missing",
                format!("необоротний актив «{name}»: невідома дата введення в експлуатацію — додайте файл зі списком ОЗ (дата введення, строк, метод)"),
            ));
            return None;
        };

        let f = AssetOpeningLine::F;
        let mut row = Row::new();
        row.write(f.asset, Ref::new(id));
        row.write(f.commissioned_on, commissioned);
        row.write(f.cost, cost);
        row.write(f.accumulated, accumulated);
        // If the file gives no accumulated tax depreciation, it stays empty, and «Введення залишків
        // необоротних активів» fills it by its own rule: the accounting one when the tax estimates
        // match the accounting ones, otherwise the planned one by the tax estimates, with a warning.
        // The document and the import share this rule; whether to block the row for a payer of the
        // differences is an open question.
        // saturate: a blank tax cost takes the accounting one (the hint of the field)
        row.write(f.tax_cost, info.tax_cost.unwrap_or(cost));
        row.write_opt(f.tax_accumulated, info.tax_accumulated);
        // The limits of п. 138.2 абз. 4, 5 ПКУ before the balances.
        let nonzero = |v: Option<Amount>| v.filter(|v| !v.is_zero());
        row.write_opt(f.prior_writedowns, nonzero(info.prior_writedowns));
        row.write_opt(f.prior_impairment, nonzero(info.prior_impairment));
        Some(AssetLine {
            row: DocRow::new(DocTable::Assets, &id.to_string(), row, place),
            tax_by_default: info.tax_accumulated.is_none(),
        })
    }

    /// The amounts of an asset in the list must be those of the balances.
    fn check_asset_amounts(&mut self, name: &str, info: &AssetInfo, balance: &AssetBalance) {
        for (given, actual, what) in [
            (info.cost, balance.cost, "первісна вартість"),
            (info.accumulated, balance.accumulated, "знос"),
        ] {
            let Some(given) = given.filter(|g| *g != actual) else {
                continue;
            };
            self.report.error(info.place.at(
                "asset_amount_mismatch",
                format!(
                    "«{name}»: {what} у списку ОЗ {} не дорівнює сальдо {}",
                    module_sdk_ledger::kernel::format_amount_ua(given),
                    module_sdk_ledger::kernel::format_amount_ua(actual)
                ),
            ));
        }
    }

    /// The name of an item the run has read (blank for one it has not).
    pub(super) fn name_of(&self, id: Option<Id>) -> String {
        self.cache
            .values()
            .flatten()
            .find(|item| Some(item.id) == id)
            .map(|item| item.name.clone())
            // saturate: a key not seen yet has none in the cache
            .unwrap_or_default()
    }
}

/// The row of an asset and whether its accumulated tax depreciation is left to the document.
struct AssetLine {
    row: DocRow,
    tax_by_default: bool,
}

impl Group {
    fn issue(&self, code: &str, text: impl AsRef<str>) -> Issue {
        let mut issue = self.place.at(code, text);
        issue.account = Some(self.account.clone());
        issue
    }

    fn notice(&self, code: N, text: impl AsRef<str>) -> Noticed {
        Noticed::of(code, self.issue("", text))
    }

    fn doc_row(&self, table: DocTable, row: Row) -> DocRow {
        DocRow::new(table, &self.account, row, self.place.clone())
    }
}

/// The value of the group at the position the account keeps `kind` in. The route has made sure that
/// the account keeps it.
fn subconto(account: &Account, g: &Group, kind: SubcontoKind) -> Option<Id> {
    position(account, kind).and_then(|i| g.subs.get(i).copied().flatten())
}

/// A debit balance of a bank account or a cash desk.
fn money_line(account: &Account, kind: CashKind, g: &Group) -> DocRow {
    let f = CashLine::F;
    let mut row = Row::new();
    row.write(f.kind, kind);
    row.write(f.amount, g.amount.abs());
    row.write_opt(f.account, Some(AccountCode::new(g.account.clone())));
    match kind {
        CashKind::Bank => {
            let holder = subconto(account, g, SubcontoKind::BankAccount);
            row.write_opt(f.bank_account, holder.map(Ref::new));
        }
        CashKind::Cash => {
            let holder = subconto(account, g, SubcontoKind::CashDesk);
            row.write_opt(f.cash_desk, holder.map(Ref::new));
        }
    }
    if let Some(c) = g.cur {
        row.write(f.currency, Ref::new(c.card));
        row.write_cur_opt(f.cur_amount, Some(c.amount.abs()));
    }
    g.doc_row(DocTable::Cash, row)
}
