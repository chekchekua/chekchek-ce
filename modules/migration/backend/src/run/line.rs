//! One balance row of the file → a line on our account: the account map, the subconto placed by its
//! kind, the checks of the row, the currency, and the values found or created in the catalogs.

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::EquityMovement;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::CashFlowItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::vat::balance_kind;

use super::Run;
use super::balances::{InCurrency, Line, Route, Subs, position};
use super::chart::Mapped;
use super::refs::{Res, RowCtx};
use super::simplified::MappedRow;
use crate::dict::{dict, normalize_name};
use crate::model::{Level, SubcontoKind};
use crate::report::{AccountLine, Issue, MigrationNotice as N, Noticed, Place};
use crate::sheet::BalanceRow;

/// The chart's subconto kinds that are not transferred (their amounts are summed into the rest of
/// the row): the cash flow items, the equity movements and «Документи розрахунків» (a kind of the
/// core without a catalog marker).
const NOT_TRANSFERRED: &[&str] = &[
    CashFlowItem::CODE,
    EquityMovement::CODE,
    "settlement_document",
];

/// How the accounts of the file map to ours, in the order of the file, with their turnovers.
#[derive(Default)]
pub(super) struct AccountMap(Vec<AccountLine>);

impl AccountMap {
    /// Adds the row to the line of its account and analytics; `false` if there is none yet.
    fn add(&mut self, row: &BalanceRow, value: Option<&str>) -> bool {
        let line = self
            .0
            .iter_mut()
            .find(|l| l.from == row.account && l.value.as_deref() == value);
        let Some(line) = line else {
            return false;
        };
        line.dr += row.dr;
        line.cr += row.cr;
        true
    }

    pub(super) fn into_lines(self) -> Vec<AccountLine> {
        self.0
    }
}

/// A row of the file on its account in our chart.
struct OnAccount<'a> {
    row: &'a BalanceRow,
    place: &'a Place,
    account: &'a Account,
    /// The accountant named the account in the mapping: the mapping is kept as given.
    by_user: bool,
    route: Route,
    /// Dr − Cr, in hryvnias.
    amount: Amount,
}

impl OnAccount<'_> {
    /// Our account.
    fn to(&self) -> &str {
        &self.account.code
    }

    /// An error of the row on our account.
    fn issue(&self, code: &str, text: impl AsRef<str>) -> Issue {
        let mut issue = self.place.at(code, text);
        issue.account = Some(self.to().to_string());
        issue
    }

    /// The error of a balance whose tax is not known.
    fn tax_unknown(&self, run: &Run<'_>) -> Issue {
        run.tax_unknown(
            self.place,
            &self.row.account,
            self.to(),
            self.row.account_name.as_deref(),
        )
    }
}

/// The analytics of a row by the positions of our account, as the texts of the file.
#[derive(Default)]
struct Placed {
    values: [Option<String>; 3],
    currency: Option<String>,
    /// The file has values beyond the subconto of our account.
    extra: bool,
    /// Some of them are not batches, so the accountant is told that their amounts are summed.
    dropped: bool,
    /// The values our account does not keep, normalized: they tell apart the rows of one object.
    other: Vec<String>,
}

/// The analytics of a row as items of the catalogs.
#[derive(Default)]
struct Resolved {
    subs: Subs,
    /// The settlement account of the row's tax, if it is not the mapped one. The analytics of the two
    /// are the same, so the values placed for the mapped account still apply.
    settled_on: Option<String>,
}

impl Run<'_> {
    /// One balance row: the account map, the checks, the subconto values (also one side of a
    /// row of the turnovers, `run/turnovers.rs`).
    pub(super) fn line(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        row: &BalanceRow,
        date: NaiveDate,
        map: &mut AccountMap,
    ) -> Result<Option<Line>> {
        let place = row.place();
        let mapped = self.map_row(&ctx.read(), row)?;
        self.register_account(&ctx.read(), row, &mapped, map)?;

        let MappedRow { value, mapped } = mapped;
        let (to, by_user) = match mapped {
            Mapped::To(to, rule) => (to, rule == "user"),
            Mapped::Skip => return Ok(None),
            Mapped::Choose(_) => {
                self.report.error(not_chosen(&place, &row.account, value));
                return Ok(None);
            }
            Mapped::Error(code, text) => {
                let mut issue = place.at(code, text);
                issue.account = Some(row.account.clone());
                self.report.error(issue);
                return Ok(None);
            }
        };
        let amount = row.dr - row.cr;
        if amount.is_zero() {
            return Ok(None);
        }
        let Some(account) = self.chart.get(&to).cloned() else {
            return Ok(None);
        };

        let at = OnAccount {
            row,
            place: &place,
            by_user,
            route: self.route(&account),
            account: &account,
            amount,
        };
        let found = self.objects(ctx, &at, date)?;
        match found {
            Ok(line) => Ok(Some(line)),
            Err(issue) => {
                self.report.error(issue);
                Ok(None)
            }
        }
    }

    /// Adds the row to the account map shown to the accountant. A tax that the accountant did not map
    /// is shown on its settlement account.
    fn register_account(
        &mut self,
        ctx: &ReadCtx<'_>,
        row: &BalanceRow,
        MappedRow { value, mapped }: &MappedRow,
        map: &mut AccountMap,
    ) -> Result<()> {
        if map.add(row, value.as_deref()) {
            return Ok(());
        }

        let (mut to, mut rule) = match mapped {
            Mapped::To(account, rule) => (Some(account.clone()), *rule),
            Mapped::Skip => (None, "skip"),
            Mapped::Choose(_) => (None, "choose"),
            Mapped::Error(..) => (None, "error"),
        };
        let tax = to
            .as_ref()
            .and_then(|account| self.chart.get(account))
            .filter(|account| position(account, SubcontoKind::Tax).is_some())
            .and_then(|_| match value {
                Some(value) => self.tax_of(&row.account, Some(value), None).map(|t| t.code),
                None => self.account_tax(&row.account, row.account_name.as_deref()),
            });
        if let (Some(tax), Some(account)) = (&tax, &to)
            && rule != "user"
            && let Some(id) = self.ref_tax(ctx, tax)?
            && let Some(settlement) = self.tax_settlement(&id, account)?
        {
            to = Some(settlement.account);
            rule = "tax";
        }

        map.0.push(AccountLine {
            from: row.account.clone(),
            value: value.clone(),
            from_name: row.account_name.clone(),
            to,
            rule: rule.to_string(),
            choices: match mapped {
                Mapped::Choose(choices) => choices.clone(),
                Mapped::To(..) | Mapped::Skip | Mapped::Error(..) => Vec::new(),
            },
            sub: tax.map(|t| {
                let mut sub = Row::new();
                sub.insert(SubcontoKind::Tax.code().to_string(), json!(t));
                Value::Object(sub)
            }),
            dr: row.dr,
            cr: row.cr,
        });
        Ok(())
    }

    /// The row with its analytics and currency as items of the catalogs.
    fn objects(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: &OnAccount<'_>,
        date: NaiveDate,
    ) -> Result<Res<Line>> {
        let placed = placed(at);
        self.warn_dropped(at, &placed);
        if at.route == Route::Stock && at.row.qty.is_none() {
            return Ok(Err(at.issue(
                "missing_qty",
                format!(
                    "рахунок {} веде кількісний облік — вкажіть кількість (колонка «Кількість»)",
                    at.to()
                ),
            )));
        }

        let cur = match self.row_currency(&ctx.read(), at, placed.currency.as_deref())? {
            Ok(cur) => cur,
            Err(issue) => return Ok(Err(issue)),
        };
        if at.row.cur_amount.is_some()
            && let Some(cur) = &cur
        {
            self.check_rate(&ctx.read(), at, cur.amount, date)?;
        }

        let resolved = match self.subcontos(ctx, at, &placed, cur.map(|c| c.card))? {
            Ok(resolved) => resolved,
            Err(issue) => return Ok(Err(issue)),
        };
        Ok(Ok(Line {
            place: at.place.clone(),
            account: resolved
                .settled_on
                .unwrap_or_else(|| at.account.code.clone()),
            subs: resolved.subs,
            amount: at.amount,
            qty: at.row.qty,
            cur,
            extra: placed.extra,
            other: placed.other,
        }))
    }

    /// Warns once per account that the file has analytics our account does not keep.
    fn warn_dropped(&mut self, at: &OnAccount<'_>, placed: &Placed) {
        let to = at.to();
        if !placed.dropped
            || at.route == Route::Stock
            || self.report.warned(N::LevelDropped, Some(to))
        {
            return;
        }
        let text = format!(
            "рахунок {to} нашого плану не має такої аналітики (наприклад, «Документи розрахунків») — суми за ним додано"
        );
        self.report
            .notice(Noticed::of(N::LevelDropped, at.issue("", text)));
    }

    /// The currency of the row and the amount in it, on an account that keeps currencies; the
    /// hryvnias stay those of the file.
    fn row_currency(
        &mut self,
        ctx: &ReadCtx<'_>,
        at: &OnAccount<'_>,
        text: Option<&str>,
    ) -> Result<Res<Option<InCurrency>>> {
        let card = match text.map(str::trim).filter(|c| !c.is_empty()) {
            Some(text) => match self.currency(ctx, text)? {
                Ok(card) => card,
                Err(()) => {
                    return Ok(Err(
                        at.issue("currency_unknown", format!("невідома валюта «{text}»"))
                    ));
                }
            },
            None => None,
        };
        let foreign_only = dict()
            .foreign_currency_accounts
            .iter()
            .any(|a| a == at.to());
        if foreign_only && (card.is_none() || at.row.cur_amount.is_none()) {
            return Ok(Err(at.issue(
                "missing_currency",
                format!(
                    "рахунок {} веде валютний облік — вкажіть валюту і суму у валюті",
                    at.to()
                ),
            )));
        }

        let kept = card.filter(|_| at.account.currency || foreign_only);
        Ok(Ok(kept.map(|card| {
            let currency = self.currency_of(Some(&card));
            InCurrency {
                card,
                amount: at
                    .row
                    .cur_amount
                    // saturate: a row without a currency amount has none in its currency
                    .map_or(CurAmount::zero(currency), |c| c.in_currency(currency)),
            }
        })))
    }

    /// Warns that the hryvnias of the file are not the currency amount at the НБУ rate of the date. A
    /// one-kopeck rounding difference does not count.
    fn check_rate(
        &mut self,
        ctx: &ReadCtx<'_>,
        at: &OnAccount<'_>,
        foreign: CurAmount,
        date: NaiveDate,
    ) -> Result<()> {
        let currency = foreign.currency();
        let Some(rate) = ctx.rates().opt(currency, date)? else {
            return Ok(());
        };
        let expected = rate.convert(foreign.abs())?;
        if (expected - at.amount.abs()).abs() <= Amount::from_scaled(1) {
            return Ok(());
        }
        let text = format!(
            "{} {currency} за курсом НБУ {} на {} — {}, у файлі {} (НП(С)БО 21 п. 5–7); сума в гривні взята з файлу",
            module_sdk_ledger::kernel::format_amount_ua(foreign.abs().amount()),
            rate.rate(),
            module_sdk_ledger::kernel::format_date_ua(date),
            module_sdk_ledger::kernel::format_amount_ua(expected),
            module_sdk_ledger::kernel::format_amount_ua(at.amount.abs())
        );
        self.report
            .notice(Noticed::of(N::RateMismatch, at.issue("", text)));
        Ok(())
    }

    /// The analytics of the row as items of the catalogs, in the order of the account's subconto: a
    /// contract is looked for among those of the counterparty before it.
    fn subcontos(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: &OnAccount<'_>,
        placed: &Placed,
        currency: Option<Id>,
    ) -> Result<Res<Resolved>> {
        let rc = RowCtx {
            place: at.place,
            account: at.to(),
            currency,
        };
        let mut resolved = Resolved::default();
        for (i, (kind, value)) in at.account.subconto.iter().zip(&placed.values).enumerate() {
            match self.subconto(ctx, at, &rc, &mut resolved, kind, value.as_deref())? {
                Ok(id) => resolved.subs[i] = id,
                Err(issue) => return Ok(Err(issue)),
            }
        }
        Ok(Ok(resolved))
    }

    /// The item of one kind of subconto (`None` if the row has none and the account can do without).
    fn subconto(
        &mut self,
        ctx: &mut WriteCtx<'_>,
        at: &OnAccount<'_>,
        rc: &RowCtx<'_>,
        resolved: &mut Resolved,
        kind: &str,
        value: Option<&str>,
    ) -> Result<Res<Option<Id>>> {
        Ok(match (SubcontoKind::parse(kind), value) {
            (Some(SubcontoKind::Counterparty), Some(v)) => {
                self.ref_counterparty(ctx, rc, v)?.map(Some)
            }
            (Some(SubcontoKind::Contract), value) => {
                let counterparty = position(at.account, SubcontoKind::Counterparty)
                    .and_then(|i| resolved.subs.get(i).copied().flatten());
                match counterparty {
                    Some(cp) => self.ref_contract(ctx, rc, &cp, value)?.map(Some),
                    None => Ok(None),
                }
            }
            (Some(SubcontoKind::Item), Some(v)) => self.ref_item(ctx, rc, v)?.map(Some),
            (Some(SubcontoKind::Warehouse), Some(v)) => self.ref_warehouse(ctx, rc, v)?.map(Some),
            (Some(SubcontoKind::Warehouse), None) if at.route == Route::Stock => {
                match self.only_warehouse(&ctx.read(), rc)? {
                    Some(id) => Ok(Some(id)),
                    None => Err(at.issue("not_found", "не вказано склад")),
                }
            }
            (Some(SubcontoKind::FixedAsset), Some(v)) => {
                self.ref_asset(&ctx.read(), rc, v)?.map(Some)
            }
            (Some(SubcontoKind::Employee), Some(v)) => {
                self.ref_employee(&ctx.read(), rc, v)?.map(Some)
            }
            (Some(SubcontoKind::BankAccount), value)
                if value.is_some() || at.route == Route::Bank =>
            {
                self.ref_bank_account(ctx, rc, value)?.map(Some)
            }
            (Some(SubcontoKind::CashDesk), value) if value.is_some() || at.route == Route::Cash => {
                self.ref_cash_desk(ctx, rc, value)?.map(Some)
            }
            (Some(SubcontoKind::Tax), value) => {
                self.tax(&ctx.read(), at, resolved, value)?.map(Some)
            }
            (Some(kind), None) => match missing(at, kind) {
                Some(issue) => Err(issue),
                None => Ok(None),
            },
            // «Вид залишку ПДВ» by the sub-account of BAS the balance came from (6431 / 6432 / …),
            // before it collapsed into 643.
            (None, value) if kind == balance_kind::VAT_BALANCE_KIND => {
                Ok(self.vat643_kind(&ctx.read(), at, value, resolved.subs[1])?)
            }
            (None, _) if NOT_TRANSFERRED.contains(&kind) => Ok(None),
            // The items of a catalog by name or code: expense and income items, divisions, the kinds
            // of the modules.
            (_, Some(v)) => Ok(self.ref_plain(&ctx.read(), kind, v)?),
            (None, None) => Ok(None),
        })
    }

    /// The tax of the row. A balance that BAS keeps on another account than the settlement account of
    /// the tax moves there, unless the accountant chose the account: then it is an error.
    fn tax(
        &mut self,
        ctx: &ReadCtx<'_>,
        at: &OnAccount<'_>,
        resolved: &mut Resolved,
        value: Option<&str>,
    ) -> Result<Res<Id>> {
        let from = &at.row.account;
        let Some(found) = self.tax_of(from, value, at.row.account_name.as_deref()) else {
            return Ok(Err(at.tax_unknown(self)));
        };
        let Some(tax) = self.ref_tax(ctx, &found.code)? else {
            return Ok(Err(at.tax_unknown(self)));
        };
        if found.by_default {
            self.fop_tax_default(at.place, from, value, tax);
        }

        if let Some(settlement) = self.tax_settlement(&tax, at.to())? {
            if at.by_user {
                return Ok(Err(self.tax_account_refused(
                    at.place,
                    from,
                    at.to(),
                    &settlement,
                )));
            }
            self.tax_account_moved(at.place, from, &settlement);
            resolved.settled_on = Some(settlement.account);
        }
        Ok(Ok(tax))
    }

    /// The kind of a 643 balance. If the file value names a kind (a file prepared for the program),
    /// that kind. Otherwise it follows the BAS sub-account: 6432 on the debit is «зменшення, що
    /// чекає реєстрації РК» (in BAS, a tax invoice without an event document or a return without
    /// «Додаток 2»; the accountant confirms it); 6433–6435 are normally zero, so they get «не
    /// визначено» with a warning; 6431 and 643 itself get the typical kind of opening balances
    /// («ПДВ авансу», or «товари в комісіонера» for a contract with a commission agent,
    /// `balance_kind::default_kind`). The names of the BAS sub-accounts come from secondary sources
    /// **(unverified)**; the credit of 6432 is an open question, not a kind.
    fn vat643_kind(
        &mut self,
        ctx: &ReadCtx<'_>,
        at: &OnAccount<'_>,
        value: Option<&str>,
        contract: Option<Id>,
    ) -> Result<Option<Id>> {
        use module_sdk_ledger::vat::balance_kind::{
            Kind643, VAT_BALANCE_KIND, default_kind, kind_ref,
        };
        if let Some(v) = value
            && let Some(id) = self.ref_plain(ctx, VAT_BALANCE_KIND, v)?
        {
            return Ok(Some(id));
        }

        let from = &at.row.account;
        let bas_kind = dict().vat_643_kind(&from.replace('.', ""));
        let (kind, text) = if bas_kind == Some(Kind643::PendingAdjustment)
            && at.amount.is_positive()
        {
            (
                Kind643::PendingAdjustment,
                format!(
                    "дебетове сальдо {from} перенесено на 643 з видом «Зменшення, що чекає реєстрації РК»: у BAS це ПДВ повернення або зменшення ціни без зареєстрованого розрахунку коригування — підтвердіть це після реєстрації РК"
                ),
            )
        } else if bas_kind == Some(Kind643::Undefined) {
            (
                Kind643::Undefined,
                format!(
                    "сальдо {from} перенесено на 643 з видом «Не визначено»: у BAS цей субрахунок зазвичай нульовий — визначте, що це за залишок, і перенесіть його ручною операцією Дт 643 <вид> Кт 643 «Не визначено»"
                ),
            )
        } else {
            let kind = default_kind(
                ctx,
                !at.amount.is_negative(),
                module_sdk_ledger::core_docs::OPENING_ACCOUNT,
                contract.as_ref(),
            )?;
            return Ok(Some(kind_ref(ctx, kind)?.id()));
        };
        let mut w = at.place.notice_at(N::Vat643Kind, text);
        w.account = Some(from.to_string());
        self.report.notice(w);
        Ok(Some(kind_ref(ctx, kind)?.id()))
    }
}

/// The error of a row whose account the accountant has not chosen yet.
fn not_chosen(place: &Place, from: &str, value: Option<String>) -> Issue {
    let of = value.map_or_else(
        || ", рядок без аналітики".to_string(),
        |v| format!(", «{v}»"),
    );
    let mut issue = place.at(
        "account_choice",
        format!(
            "рахунок {from} спрощеного плану{of}: з даних файлу не видно, на який рахунок Плану № 291 перенести залишок — виберіть рахунок на кроці «Рахунки»"
        ),
    );
    issue.account = Some(from.to_string());
    issue
}

/// The values of the row by the positions of our account: by the kinds that the header of the file
/// names, otherwise in the order of the file.
fn placed(at: &OnAccount<'_>) -> Placed {
    let mut placed = Placed {
        currency: at.row.currency.clone(),
        ..Placed::default()
    };
    let values = at.row.subs.iter().enumerate();
    for (i, value) in values.filter_map(|(i, v)| v.as_ref().map(|v| (i, v))) {
        let position = match &at.row.kinds {
            Some(kinds) => match kinds.get(i).copied().flatten() {
                Some(Level::Kind(kind)) => position(at.account, kind),
                Some(Level::Currency) => {
                    placed.currency.get_or_insert_with(|| value.clone());
                    continue;
                }
                Some(Level::Drop) | None => {
                    placed.other.push(normalize_name(value));
                    continue;
                }
                Some(Level::Batch) => {
                    placed.extra = true;
                    placed.other.push(normalize_name(value));
                    continue;
                }
                // «Документи розрахунків»: summed, with a warning.
                Some(Level::DropWarn) => None,
            },
            None => Some(i).filter(|i| *i < at.account.subconto.len()),
        };
        match position.and_then(|p| placed.values.get_mut(p)) {
            Some(slot) => *slot = Some(value.clone()),
            None => {
                placed.extra = true;
                placed.dropped = true;
                placed.other.push(normalize_name(value));
            }
        }
    }
    placed
}

/// The error of a row without the analytics that the document of its account needs.
fn missing(at: &OnAccount<'_>, kind: SubcontoKind) -> Option<Issue> {
    match (kind, at.route) {
        (SubcontoKind::Counterparty, Route::Customer | Route::Supplier) => Some(at.issue(
            "not_found",
            format!(
                "рахунок {}: не вказано контрагента (аналітика «Контрагенти»)",
                at.to()
            ),
        )),
        (SubcontoKind::Item, Route::Stock) => {
            Some(at.issue("not_found", "не вказано номенклатуру"))
        }
        (SubcontoKind::FixedAsset, Route::AssetCost | Route::AssetDepreciation) => Some(at.issue(
            "asset_card_missing",
            "не вказано необоротний актив (аналітика «Основні засоби»)",
        )),
        _ => None,
    }
}
