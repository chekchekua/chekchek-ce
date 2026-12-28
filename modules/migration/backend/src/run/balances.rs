//! The balances of the files: every row on our account (`run/line.rs`), the rows with the same
//! account, subconto and currency summed, the route by our account into the rows of the documents
//! (`run/plan.rs`), and the controls of the result.

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::acc;
use module_sdk_ledger::core_docs::OpeningBalance;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kernel::words;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use super::Run;
use super::chart::Mapped;
use super::documents::{DocRow, DocTable};
use super::line::AccountMap;
use super::stock_batches::Batch;
use crate::model::SubcontoKind;
use crate::report::{Issue, MigrationNotice as N, Noticed, Place};
use crate::sheet::{BalanceRow, Sheet};

/// The subconto values of a row by the positions of our account: the items found or created.
pub(super) type Subs = [Option<Id>; 3];

/// Where a balance of our account goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Stock,
    Cash,
    Bank,
    Customer,
    Supplier,
    AssetCost,
    AssetDepreciation,
    Accounts,
}

/// The accounts of the settlements with customers: 361, 362 and the advances received 681.
const CUSTOMER: [&str; 3] = [
    acc::DOMESTIC_CUSTOMERS.code(),
    acc::FOREIGN_CUSTOMERS.code(),
    acc::ADVANCES_RECEIVED.code(),
];
/// The accounts of the settlements with suppliers: 631, 632 and the advances issued 371.
const SUPPLIER: [&str; 3] = [
    acc::SUPPLIERS.code(),
    acc::FOREIGN_SUPPLIERS.code(),
    acc::ADVANCES_ISSUED.code(),
];

/// The position of a kind of subconto on an account.
pub(super) fn position(account: &Account, kind: SubcontoKind) -> Option<usize> {
    account.subconto.iter().position(|k| k == kind.code())
}

impl Run<'_> {
    pub(super) fn route(&self, account: &Account) -> Route {
        let a = account.code.as_str();
        let has = |k: SubcontoKind| position(account, k).is_some();
        if account.quantitative
            && has(SubcontoKind::Item)
            && has(SubcontoKind::Warehouse)
            && a.starts_with('2')
        {
            Route::Stock
        } else if a.starts_with("30") && has(SubcontoKind::CashDesk) {
            Route::Cash
        } else if a.starts_with("31") && has(SubcontoKind::BankAccount) {
            Route::Bank
        } else if CUSTOMER.contains(&a) {
            Route::Customer
        } else if SUPPLIER.contains(&a) {
            Route::Supplier
        } else if has(SubcontoKind::FixedAsset)
            && (a.starts_with("10") || a.starts_with("11") || a.starts_with("12"))
        {
            Route::AssetCost
        } else if has(SubcontoKind::FixedAsset) && a.starts_with("13") {
            Route::AssetDepreciation
        } else {
            Route::Accounts
        }
    }
}

/// A row's foreign currency: its card in the database and the amount in it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct InCurrency {
    /// The card of the currency.
    pub(super) card: Id,
    /// The amount in the currency (zero when the file gives none).
    pub(super) amount: CurAmount,
}

/// A balance row after the account map and the resolution of its subconto.
#[derive(Debug, Clone)]
pub(super) struct Line {
    pub(super) place: Place,
    pub(super) account: String,
    /// The items by the positions of our account.
    pub(super) subs: Subs,
    /// Dr − Cr, in hryvnias.
    pub(super) amount: Amount,
    pub(super) qty: Option<Qty>,
    /// A currency account's foreign currency (НП(С)БО 21 п. 4–7); `None` for hryvnias.
    pub(super) cur: Option<InCurrency>,
    /// Values beyond the subconto of our account (batches, documents of settlements).
    pub(super) extra: bool,
    /// Those values and the ones of levels that are not transferred, normalized.
    pub(super) other: Vec<String>,
}

/// Lines with the same key, summed.
#[derive(Debug, Clone)]
pub(super) struct Group {
    pub(super) place: Place,
    pub(super) account: String,
    pub(super) subs: Subs,
    pub(super) amount: Amount,
    pub(super) qty: Qty,
    /// The sum in the currency of the key, signed as `amount`.
    pub(super) cur: Option<InCurrency>,
    pub(super) rows: usize,
    pub(super) extra: bool,
    /// The rows by the values beyond the subconto of our account; their sums make the group.
    pub(super) batches: Vec<Batch>,
}

impl Group {
    /// The group of its first line.
    fn of(l: &Line, cur: Option<InCurrency>) -> Group {
        let mut group = Group {
            place: l.place.clone(),
            account: l.account.clone(),
            subs: l.subs,
            amount: l.amount,
            qty: signed_qty(l.qty, l.amount.is_negative()),
            cur,
            rows: 1,
            extra: l.extra,
            batches: Vec::new(),
        };
        group.add_batch(l);
        group
    }

    fn add_batch(&mut self, l: &Line) {
        let qty = signed_qty(l.qty, l.amount.is_negative());
        match self.batches.iter_mut().find(|b| b.names == l.other) {
            Some(b) => {
                b.amount += l.amount;
                b.qty += qty;
            }
            None => self.batches.push(Batch {
                place: l.place.clone(),
                names: l.other.clone(),
                amount: l.amount,
                qty,
            }),
        }
    }
}

fn signed_qty(q: Option<Qty>, negative: bool) -> Qty {
    // saturate: a blank quantity in the file counts as none
    let q = q.unwrap_or(Qty::ZERO).abs();
    if negative { -q } else { q }
}

/// The sum in the currency with the sign of the hryvnia amount of its row.
pub(super) fn signed_cur(c: InCurrency, negative: bool) -> InCurrency {
    let a = c.amount.abs();
    InCurrency {
        card: c.card,
        amount: if negative {
            CurAmount::new(-a.amount(), a.currency())
        } else {
            a
        },
    }
}

/// Sums the lines with the same key (our account, subconto, currency) as Dt − Cr and drops the keys
/// whose sum is zero. Currency amounts are added only within their currency.
fn aggregate(lines: Vec<Line>) -> Result<Vec<Group>> {
    let mut groups: Vec<Group> = Vec::new();
    let mut index: std::collections::HashMap<(String, Subs, Option<Id>), usize> = HashMap::new();
    for l in lines {
        let negative = l.amount.is_negative();
        let cur = l.cur.map(|c| signed_cur(c, negative));
        let key = (l.account.clone(), l.subs, l.cur.map(|c| c.card));
        match index.get(&key) {
            Some(&i) => {
                let g = &mut groups[i];
                g.amount += l.amount;
                g.qty += signed_qty(l.qty, negative);
                if let (Some(sum), Some(c)) = (g.cur.as_mut(), cur) {
                    sum.amount = sum.amount.checked_add(c.amount)?;
                }
                g.rows += 1;
                g.extra |= l.extra;
                g.add_batch(&l);
            }
            None => {
                index.insert(key, groups.len());
                groups.push(Group::of(&l, cur));
            }
        }
    }
    groups.retain(|g| !g.amount.is_zero());
    Ok(groups)
}

/// What tells one row of items from another in a sheet: the account of the file, the items found and
/// the values that are not transferred.
type ItemRowKey = (String, usize, String, Subs, Option<Id>, Vec<String>);

/// The rows of items already read, by what the file says of them.
#[derive(Default)]
struct ItemRows(std::collections::HashMap<ItemRowKey, usize>);

impl ItemRows {
    /// The earlier row of the sheet with the same analytics as this one, if there is one.
    fn earlier(&mut self, row: &BalanceRow, line: &Line) -> Option<usize> {
        let key = (
            row.file.clone(),
            row.sheet,
            row.account.clone(),
            line.subs,
            line.cur.map(|c| c.card),
            line.other.clone(),
        );
        match self.0.entry(key) {
            Entry::Occupied(first) => Some(*first.get()),
            Entry::Vacant(free) => {
                free.insert(row.row);
                None
            }
        }
    }
}

impl Run<'_> {
    /// Two rows of one item. BAS has one row for one card of its catalog, so two rows with the same
    /// analytics are two cards with one name. The unit of stock accounting is its name or a uniform
    /// group (НП(С)БО 9 п. 7): only the enterprise may decide that the two are one, and their
    /// quantities may be in different units.
    fn same_item_twice(&self, rows: &mut ItemRows, row: &BalanceRow, line: &Line) -> Option<Issue> {
        let account = self.chart.get(&line.account)?;
        let item = line.subs[position(account, SubcontoKind::Item)?]?;
        let first = rows.earlier(row, line)?;
        let mut issue = line.place.at(
            "ambiguous_name",
            format!(
                "«{}» уже є в рядку {first} з тією самою аналітикою — якщо це різні позиції номенклатури, дайте їм різні назви або вкажіть замість назви артикул; якщо одна, зведіть рядки в один",
                self.name_of(Some(item))
            ),
        );
        issue.account = Some(line.account.clone());
        Some(issue)
    }

    /// Puts an amount without a side on the side where its account has a balance: Dt of an active
    /// account, Ct of a passive one (a negative amount is on the other side). An account that may
    /// have either is an error: the program does not choose between a debt to the enterprise and
    /// its own debt. An account that is not known yet keeps the amount off: the account map reports
    /// it.
    fn put_on_side(&mut self, row: &mut BalanceRow) {
        let Some(amount) = row.unsided.filter(|a| !a.is_zero()) else {
            return;
        };
        match self.side_of(&row.account) {
            Some(AccountKind::Active) => row.dr = amount,
            Some(AccountKind::Passive) => row.cr = amount,
            Some(AccountKind::ActivePassive) => {
                let mut issue = row.place().at(
                    "side_unknown",
                    format!(
                        "рахунок {} може мати сальдо і за дебетом, і за кредитом, а таблиця має одну колонку суми — додайте колонку «Сторона» зі значенням «Дт» або «Кт»",
                        row.account
                    ),
                );
                issue.account = Some(row.account.clone());
                self.report.error(issue);
            }
            None => {}
        }
    }

    /// The kind of the account of the file: of ours that it maps to, otherwise of the group of our
    /// chart it belongs to. `None` if the account is left out or not known.
    fn side_of(&self, account: &str) -> Option<AccountKind> {
        let ours = match self.map_account(account) {
            Mapped::To(ours, _) => ours,
            Mapped::Choose(_) | Mapped::Error(..) => account.to_string(),
            Mapped::Skip => return None,
        };
        self.chart.get(&ours).map(|a| a.kind)
    }

    pub(super) fn balances(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        sheets: &[Sheet],
        date: NaiveDate,
    ) -> Result<()> {
        let mut rows: Vec<BalanceRow> = sheets
            .iter()
            .filter(|s| s.is_balances())
            .flat_map(|s| s.balances.clone())
            .collect();
        for row in &mut rows {
            self.put_on_side(row);
        }
        let mut map = AccountMap::default();
        let mut lines = Vec::new();
        let mut items = ItemRows::default();
        for row in &rows {
            let Some(line) = self.line(ctx, row, date, &mut map)? else {
                continue;
            };
            match self.same_item_twice(&mut items, row, &line) {
                Some(issue) => self.report.error(issue),
                None => lines.push(line),
            }
        }
        self.report.account_map = map.into_lines();
        let groups = aggregate(lines)?;
        self.card_stock_accounts(ctx, &groups, date)?;
        let mut plan = self.plan(ctx, &groups, date)?;
        // The data from 1 January (the turnovers of classes 7–9, the cash flows, the changes of
        // equity) go into one document, «Обороти до початку обліку».
        let turnovers = self.turnover_rows(ctx, sheets, date)?;
        let with_turnovers = !turnovers.is_empty() || self.turnovers_entered(ctx, date)?;
        plan.pre_start = turnovers;
        plan.pre_start
            .extend(self.cash_flow_rows(ctx, sheets, date, with_turnovers)?);
        plan.pre_start.extend(self.equity_rows(sheets, date)?);
        self.write_documents(ctx, plan, date)
    }

    /// Balances or a list of an area that the organization's profile switches off are transferred,
    /// but the section of the area is hidden: the accountant switches the flag on in the card. The
    /// flag is read from the card's profile with the defaults for the kind of person
    /// (`engine::tax_profile::complete_profile`): stock is «так» for a card without the key; the
    /// fixed assets are «ні» for a ФОП (the area is a ФОП's too, by the flag), so a ФОП who
    /// migrates fixed assets from BAS learns why «ОЗ і НМА» stays hidden.
    pub(super) fn area_profile_hint(&mut self, area: HiddenArea, at: AreaHintAt<'_>) {
        let (code, text) = area.warning();
        if self.org_profile.flag(area.flag().code()) || self.report.warned(code, None) {
            return;
        }
        let w = match at {
            AreaHintAt::Place(place) => place.notice_at(code, text),
            AreaHintAt::File(file) => Noticed::of(
                code,
                Issue {
                    file: Some(file.to_string()),
                    message: text.into(),
                    ..Default::default()
                },
            ),
        };
        self.report.notice(w);
    }

    /// The controls that do not block the migration.
    pub(super) fn controls(
        &mut self,
        ctx: &ReadCtx<'_>,
        date: NaiveDate,
        ours: &[Id],
    ) -> Result<()> {
        let (dr, cr) = (self.report.balances.dr, self.report.balances.cr);
        if dr != cr {
            let diff = dr - cr;
            self.report.notice(Noticed::of(N::Unbalanced, Issue {
                message: format!(
                    "Залишки не збалансовані: Дт {}, Кт {}, різниця Дт − Кт {} — на рахунку 00 лишиться сальдо (часткове перенесення — нормальна ситуація)",
                    module_sdk_ledger::kernel::format_amount_ua(dr),
                    module_sdk_ledger::kernel::format_amount_ua(cr),
                    module_sdk_ledger::kernel::format_amount_ua(diff)
                ),
                ..Default::default()
            }));
        }
        let others = ctx.all_documents(&DocFilter {
            org: Some(self.org_id),
            types: Some(super::documents::opening_types(ctx.app())),
            from: Some(date),
            to: Some(date),
            status: Some(DocStatus::Posted),
            ..Default::default()
        })?;
        for d in others.iter().filter(|d| !ours.contains(&d.id)) {
            self.report.notice(Noticed::of(N::OpeningExists, Issue {
                message: format!(
                    "В організації вже є проведений документ «{}» {} від {} — перевірте, чи залишки не задвоюються",
                    if d.doc_type == OpeningBalance::CODE {
                        "Введення залишків"
                    } else {
                        "Введення залишків необоротних активів"
                    },
                    d.number,
                    module_sdk_ledger::kernel::format_date_ua(d.date)
                ),
                ..Default::default()
            }));
        }
        // The counts of filtered lists are capped at «понад 10 000».
        let before = ctx
            .documents_page(&DocFilter {
                org: Some(self.org_id),
                to: Some(date),
                status: Some(DocStatus::Posted),
                limit: Some(1),
                ..Default::default()
            })?
            .total;
        let openings = ctx
            .documents_page(&DocFilter {
                org: Some(self.org_id),
                types: Some(super::documents::opening_types(ctx.app())),
                to: Some(date),
                status: Some(DocStatus::Posted),
                limit: Some(1),
                ..Default::default()
            })?
            .total;
        let more = if before.is_exact() { "" } else { "понад " };
        let n = i64::try_from(before.count().saturating_sub(openings.count()))
            .map_err(|e| Error::internal(e.to_string()))?;
        if n > 0 {
            self.report.notice(Noticed::of(N::DocumentsBefore, Issue {
                message: format!(
                    "В організації є {more}{} до {} включно — залишки на цю дату вже можуть їх враховувати",
                    words::counted(
                        n,
                        [
                            "проведений документ, датований",
                            "проведені документи, датовані",
                            "проведених документів, датованих"
                        ]
                    ),
                    module_sdk_ledger::kernel::format_date_ua(date)
                ),
                ..Default::default()
            }));
        }
        Ok(())
    }

    /// `class_7_9`: a balance of the accounts 70–98 on the end of a year (they are closed on 79).
    pub(super) fn class_7_9(&mut self, rows: &[DocRow], date: NaiveDate) {
        if !(date.month() == 12 && date.day() == 31) {
            return;
        }
        for r in rows {
            if r.table == DocTable::Accounts
                && matches!(r.key.chars().next(), Some('7' | '8' | '9'))
            {
                let mut w = r.place.notice_at(N::Class79,
                    format!(
                        "сальдо рахунку {} на кінець року — рахунки 70–98 наприкінці року закриваються на 79; перевірте закриття року в BAS",
                        r.key
                    ),
                );
                w.account = Some(r.key.clone());
                self.report.notice(w);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn line(account: &str, sub: Option<Id>, cents: i64) -> Line {
        Line {
            place: Place::default(),
            account: account.to_string(),
            subs: [sub, None, None],
            amount: Amount::from_scaled(cents),
            qty: None,
            cur: None,
            extra: false,
            other: Vec::new(),
        }
    }

    proptest! {
        /// Aggregation keeps the Σ (Dt − Cr) of every account (dropping zero keys drops only zeros)
        /// and is idempotent: aggregating the groups again changes nothing.
        #[test]
        fn aggregation_keeps_the_sums(rows in proptest::collection::vec(
            (0usize..3, 0usize..3, -1_000_000i64..1_000_000), 0..60)
        ) {
            let accounts = ["361", "631", "281"];
            let subs = [Id::new(), Id::new(), Id::new()];
            let lines: Vec<Line> = rows
                .iter()
                .map(|(a, s, c)| line(accounts[*a], Some(subs[*s]), *c))
                .collect();
            let groups = aggregate(lines.clone()).expect("hryvnias only");
            for acc in accounts {
                let before: Amount = lines.iter().filter(|l| l.account == acc).map(|l| l.amount).sum();
                let after: Amount = groups.iter().filter(|g| g.account == acc).map(|g| g.amount).sum();
                prop_assert_eq!(before, after);
            }
            let again = aggregate(
                groups
                    .iter()
                    .map(|g| line(&g.account, g.subs[0], g.amount.to_scaled()))
                    .collect(),
            )
            .expect("hryvnias only");
            prop_assert_eq!(again.len(), groups.len());
            for (x, y) in again.iter().zip(&groups) {
                prop_assert_eq!(x.amount, y.amount);
                prop_assert_eq!(&x.account, &y.account);
            }
        }
    }
}

/// An area of the profile a migration may fill while the card switches it off (a closed list: a
/// new area does not compile without its warning).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HiddenArea {
    /// «Склад», flag «Є запаси».
    Stock,
    /// «ОЗ і НМА», flag «Є основні засоби і НМА» (for a ФОП too).
    Assets,
}

impl HiddenArea {
    /// The card flag that opens the area.
    fn flag(self) -> module_sdk_ledger::ProfileFlag {
        match self {
            HiddenArea::Stock => module_sdk_ledger::ProfileFlag::HasInventory,
            HiddenArea::Assets => module_sdk_ledger::ProfileFlag::HasFixedAssets,
        }
    }

    /// The code and the text of the warning.
    fn warning(self) -> (N, &'static str) {
        match self {
            HiddenArea::Stock => (
                N::StockProfile,
                "залишки запасів перенесено, але в профілі організації вимкнено «Є запаси» — розділ «Склад» прихований; увімкніть «Є запаси» в картці організації",
            ),
            HiddenArea::Assets => (
                N::AssetsProfile,
                "основні засоби й НМА перенесено, але в профілі організації вимкнено «Є основні засоби і НМА» — розділ «ОЗ і НМА» прихований, амортизація нараховується з попередженням; увімкніть «Є основні засоби і НМА» в картці організації",
            ),
        }
    }
}

/// Where the warning of a hidden area points: a row of the balances or a file of a list.
pub(super) enum AreaHintAt<'a> {
    Place(&'a Place),
    File(&'a str),
}
