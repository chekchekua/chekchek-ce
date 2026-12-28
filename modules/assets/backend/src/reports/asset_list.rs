//! Report `assets.list` «Відомість необоротних активів»: the assets on a date, by account, with the
//! initial cost, the accumulated depreciation and the carrying amount in accounting and tax
//! accounting. Capital investments not commissioned appear under 15x, assets held for sale under
//! 286 (П(С)БО 27).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::{Division, Employee, Organization};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, FieldSet, Ref, ReportParams, ReportRow, ReportRowValues};
use serde::Serialize;

use super::asset_card::ASSET_CARD;
use super::depreciation_sheet::DEPRECIATION_SHEET;
use super::{DrillPeriod, account_label, add_all, put_amounts, read_params, year_start};
use crate::domain::accrual::Balances;
use crate::model::accounts::HELD_ACCOUNT;
use crate::model::{AssetCard, CATALOG};
use crate::queries::capital_waiting;
use crate::queries::location::{Location, location};
use crate::queries::state::{self, Standing, Usage};
use crate::review::NOT_COMMISSIONED_DAYS;

/// Code of the report.
pub const ASSET_LIST: &str = "assets.list";

/// Відомість необоротних активів на дату: первісна вартість, знос, залишкова вартість у
/// бухгалтерському і податковому обліку.
pub struct AssetList;

/// A group account is allowed (10 means all fixed assets), so there is no `$leaf`; the default is
/// the accounts of non-current assets.
fn asset_accounts(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(
            "$account",
            &[
                acc::FIXED_ASSETS.code(),
                acc::OTHER_TANGIBLE_ASSETS.code(),
                acc::INTANGIBLE_ASSETS.code(),
                acc::CAPITAL_INVESTMENTS.code(),
                acc::ASSETS_HELD_FOR_SALE.code(),
            ],
        )
        .soft()
        .message("Рахунок {value} не є рахунком необоротних активів"),
    )
}

/// The parameters of «Відомість необоротних активів».
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct ListParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: Date,
    #[field(
        label = "Рахунок обліку",
        hint = "Наприклад, 10 — усі основні засоби; порожньо — усі необоротні активи",
        meta = asset_accounts
    )]
    // not-a-cost-address: the account the assets are carried on, a filter of the report
    pub account: Option<Account>,
    #[field(
        label = "Підрозділ",
        hint = "Активи, що перебувають у підрозділі на дату звіту"
    )]
    pub division: Option<Ref<Division>>,
    /// Whoever the assets are recorded for, a dismissed employee too: the report shows what they
    /// still have.
    #[field(
        label = "Матеріально відповідальна особа",
        hint = "Активи, за які особа відповідає на дату звіту"
    )]
    pub responsible: Option<Ref<Employee>>,
    #[field(
        label = "Лише не введені в експлуатацію довше, ніж задано в налаштуваннях",
        hint = "Капітальні інвестиції на 152, 153, 154 довше, ніж «Не введено в експлуатацію: днів на капітальних інвестиціях» у налаштуваннях програми, — ті самі об'єкти, що показник «Не введено в експлуатацію»"
    )]
    pub not_commissioned_only: bool,
}

/// The columns of the list, for an account (group) or an asset (the row builders write the cells:
/// an amount column is blank for zero).
#[derive(ReportRow, Debug, Clone, PartialEq)]
pub struct ListRow {
    #[column(label = "Необоротний актив")]
    pub name: String,
    #[column(label = "Інв. №")]
    pub inventory_number: String,
    #[column(label = "Підрозділ")]
    pub division: String,
    #[column(label = "Відповідальна особа")]
    pub responsible_name: String,
    #[column(label = "Введено в експлуатацію")]
    pub commissioned_on: Date,
    #[column(label = "Метод амортизації")]
    pub method: String,
    #[column(label = "Строк, міс.")]
    pub useful_life: i64,
    #[column(label = "Первісна вартість")]
    pub cost: Amount,
    #[column(label = "Знос")]
    pub depreciation: Amount,
    #[column(label = "Залишкова вартість")]
    pub book_value: Amount,
    #[column(label = "Вартість (податковий облік)")]
    pub tax_cost: Amount,
    #[column(label = "Амортизація (податковий облік)")]
    pub tax_depreciation: Amount,
    #[column(label = "Залишкова вартість (податковий облік)")]
    pub tax_book_value: Amount,
}

/// The parameters of the drill to «Картка необоротного активу» (`AssetCardParams`): the asset
/// on the date of the list.
#[derive(Serialize)]
struct CardDrill {
    org: Id,
    asset: Ref<FixedAsset>,
    date: Date,
}

/// The parameter of the drill to «Відомість нарахування амортизації»: the asset.
#[derive(Serialize)]
struct SheetDrill {
    asset: Ref<FixedAsset>,
}

/// A recognized asset on the date of the list.
struct ListLine {
    /// The account the asset is shown under.
    group: String,
    card: AssetCard,
    usage: Usage,
    balances: Balances,
    shown: Shown,
    /// Where the asset is and who is responsible for it.
    place: Location,
}

/// How the asset is recognized: [`Standing`] without the assets that are gone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shown {
    /// Held for sale (П(С)БО 27): under 286 at its carrying amount.
    Held,
    Commissioned,
    /// Not commissioned yet: under its account of capital investments.
    Capital,
}

/// The amounts of a row by the name of the column.
type Amounts = BTreeMap<&'static str, Amount>;

impl ListLine {
    /// The asset of `card`; `None` if nothing of it is on the balance sheet.
    fn read(
        ctx: &ReadCtx<'_>,
        org: &Id,
        card: AssetCard,
        at: MomentBound,
    ) -> Result<Option<ListLine>> {
        let balances = state::balances(ctx, org, &card, at)?;
        let usage = state::usage(ctx, org, card.id, at)?;
        let shown = match state::standing(&usage, &balances) {
            Standing::Held => Shown::Held,
            Standing::Commissioned => Shown::Commissioned,
            Standing::Capital => Shown::Capital,
            Standing::Gone => return Ok(None),
        };
        let group = match shown {
            Shown::Held => HELD_ACCOUNT.code(),
            Shown::Commissioned => card.account.code(),
            Shown::Capital => card.class.capital_account.code(),
        }
        .to_string();
        let place = location(ctx, org, card.id, at)?;
        Ok(Some(ListLine {
            group,
            card,
            usage,
            balances,
            shown,
            place,
        }))
    }

    fn amounts(&self) -> Amounts {
        let c = ListRow::F;
        let b = &self.balances;
        let cost = match self.shown {
            Shown::Held => b.held_for_sale,
            Shown::Commissioned => b.cost,
            Shown::Capital => b.capital,
        };
        [
            (c.cost.name(), cost),
            (c.depreciation.name(), b.accumulated),
            (c.book_value.name(), cost - b.accumulated),
            (c.tax_cost.name(), b.tax_cost),
            (c.tax_depreciation.name(), b.tax_accumulated),
            (c.tax_book_value.name(), b.tax_book_value()),
        ]
        .into_iter()
        .collect()
    }

    /// The cells of the use of the asset: since when and how it is depreciated.
    fn put_use(&self, mut row: ReportRow) -> ReportRow {
        let c = ListRow::F;
        if self.shown == Shown::Capital {
            return row;
        }
        if let Some(on) = self.usage.commissioned_on {
            row = row.cell(c.commissioned_on.name(), on);
        }
        if self.shown == Shown::Held {
            row.cell(
                c.method.name(),
                "Не амортизується (утримується для продажу)",
            )
        } else if self.card.class.one_off {
            row.cell(c.method.name(), "Одноразово при введенні / вибутті")
        } else {
            row.cell(c.method.name(), self.card.method.label())
                .cell(c.useful_life.name(), self.card.life)
        }
    }

    /// The row of the asset with its drills. The name of an object leads to the object itself (its
    /// «Картка необоротного активу» on the date of the list), never to a document that holds several
    /// objects; the date of commissioning leads to its document.
    fn row(&self, ctx: &ReadCtx<'_>, amounts: &Amounts, period: DrillPeriod) -> Result<ReportRow> {
        let c = ListRow::F;
        let (card, usage) = (&self.card, &self.usage);
        let row = self.put_use(
            ReportRow::new(1)
                .cell(c.name.name(), &card.name)
                .cell(c.inventory_number.name(), card.inventory_number.trim())
                .cell(c.division.name(), self.place.division_name(ctx)?)
                .cell(c.responsible_name.name(), self.place.responsible_name(ctx)?),
        );

        let wear = card.class.depreciation_account.code();
        let row = put_amounts(row, amounts)
            .drill(
                c.cost.name(),
                period.account_card(&self.group, Some(card.id))?,
            )
            .drill(
                c.depreciation.name(),
                period.account_card(wear, Some(card.id))?,
            )
            .drill(
                c.tax_depreciation.name(),
                period.report(DEPRECIATION_SHEET, SheetDrill { asset: card.id })?,
            )
            .drill(
                c.name.name(),
                Drill::report(
                    ASSET_CARD,
                    serde_json::to_value(CardDrill {
                        org: period.org,
                        asset: card.id,
                        date: period.to,
                    })?,
                ),
            );

        Ok(match (usage.commissioned_by, usage.commissioned_on) {
            (Some(doc), Some(_)) => row.drill(c.commissioned_on.name(), Drill::document(doc)),
            (Some(_), None) | (None, _) => row,
        })
    }
}

/// The assets of the list in its order: by the account, the inventory number and the name.
fn lines_of(ctx: &ReadCtx<'_>, p: &ListParams) -> Result<Vec<ListLine>> {
    let (org, at) = (p.org.id(), MomentBound::end_of_day(p.date));
    // «Лише не введені в експлуатацію довше, ніж задано в налаштуваннях» shows the objects of the
    // signal «Не введено в експлуатацію» on the date of the list, chosen by the same rule.
    let waiting: Option<Vec<Ref<FixedAsset>>> = if p.not_commissioned_only {
        let days = NOT_COMMISSIONED_DAYS.get(ctx)?;
        let waiting = capital_waiting::waiting(ctx, &org, p.date, days)?;
        Some(waiting.into_iter().map(|w| w.asset).collect())
    } else {
        None
    };

    let mut lines = Vec::new();
    for item in ctx.catalog_items(CATALOG, Some(&org))? {
        // The error names a card that cannot be read: a list without the asset would give a wrong
        // total.
        let card = AssetCard::parse(&item)?;
        if waiting
            .as_ref()
            .is_some_and(|only| !only.contains(&card.id))
        {
            continue;
        }
        lines.extend(ListLine::read(ctx, &org, card, at)?);
    }
    if let Some(account) = &p.account {
        lines.retain(|l| l.group.starts_with(account.code()));
    }
    lines.retain(|l| {
        (p.division.is_none() || l.place.division == p.division)
            && (p.responsible.is_none() || l.place.responsible == p.responsible)
    });
    lines.sort_by_cached_key(|l| {
        (
            l.group.clone(),
            l.card.inventory_number.clone(),
            module_sdk_ledger::catalog::uk_sort_key(&l.card.name),
        )
    });
    Ok(lines)
}

fn group_label(ctx: &ReadCtx<'_>, account: &str) -> Result<String> {
    let label = account_label(ctx, account)?;
    Ok(if account.starts_with(acc::CAPITAL_INVESTMENTS.code()) {
        format!("{label} (не введені в експлуатацію)")
    } else {
        label
    })
}

impl Report for AssetList {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(ASSET_LIST, "Відомість необоротних активів")
            .params(ListParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: ListParams = read_params(params)?;
        let period = DrillPeriod {
            org: p.org.id(),
            from: year_start(p.date),
            to: p.date,
        };
        let mut result = ReportResult::new(
            "Відомість необоротних активів",
            format!("на {}", module_sdk_ledger::kernel::format_date_ua(p.date)),
            ListRow::columns(),
        );

        let mut grand = Amounts::new();
        for group in lines_of(ctx, &p)?.chunk_by(|a, b| a.group == b.group) {
            let mut totals = Amounts::new();
            let mut children = Vec::with_capacity(group.len());
            for line in group {
                let amounts = line.amounts();
                add_all(&mut totals, &amounts);
                children.push(line.row(ctx, &amounts, period)?);
            }
            add_all(&mut grand, &totals);

            let mut row = put_amounts(
                ReportRow::new(0)
                    .style(RowStyle::Group)
                    .cell(ListRow::F.name.name(), group_label(ctx, &group[0].group)?),
                &totals,
            );
            row.children = children;
            result.rows.push(row);
        }
        for (column, total) in &grand {
            result.totals.put(column, *total);
        }
        Ok(result)
    }
}
