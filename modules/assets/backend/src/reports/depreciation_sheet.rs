//! Report `assets.depreciation_sheet` «Відомість нарахування амортизації» for a period: the accounting
//! and tax depreciation by the expense accounts, the assets and the documents that accrued it,
//! the carrying amounts at the start and at the end. The account is that of the entry itself, not
//! the current one of the card, so a group agrees with the turnover of 13x against its account
//! (Закон № 996-XIV ст. 9 ч. 3) also after the account in the card has changed.

use std::collections::BTreeMap;

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::period_subtitle;
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, ReportRow, ReportRowValues};

use super::{DrillPeriod, PeriodParams, account_label, add_all, put_amounts, read_params};
use crate::domain::method::Method;
use crate::model::{AssetCard, CATALOG};
use crate::queries::accruals::{depreciation_entries, tax_accruals};
use crate::queries::state;
use crate::registers::TaxRecord;

/// Code of the report.
pub const DEPRECIATION_SHEET: &str = "assets.depreciation_sheet";

/// Відомість нарахування амортизації за період: бухгалтерська і податкова амортизація за
/// рахунками витрат, об'єктами і документами.
pub struct DepreciationSheet;

/// The parameters of «Відомість нарахування амортизації»: the period and one asset (blank for all).
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct SheetParams {
    #[field(flatten)]
    pub period: PeriodParams,
    #[field(label = "Необоротний актив")]
    pub asset: Option<Ref<FixedAsset>>,
}

/// The columns of the sheet, for an expense account, an asset under it or a document of an asset
/// (the row builders write the cells: an amount column is blank for zero).
#[derive(ReportRow, Debug, Clone, PartialEq)]
pub struct SheetLine {
    #[column(label = "Рахунок витрат / актив / документ")]
    pub name: String,
    #[column(label = "Інв. №")]
    pub inventory_number: String,
    #[column(label = "Метод амортизації")]
    pub method: String,
    /// The output of the period, for the production method.
    #[column(label = "Виробіток")]
    pub output: Qty,
    /// The production rate, for the production method: with the output it gives the amount
    /// («добуток фактичного місячного обсягу продукції … та виробничої ставки амортизації»,
    /// НП(С)БО 7 п. 26 пп. 5).
    #[column(label = "Виробнича ставка, грн")]
    pub rate: Price,
    #[column(label = "Залишкова вартість на початок")]
    pub open_book: Amount,
    #[column(label = "Амортизація (бухгалтерський облік)")]
    pub accounting: Amount,
    #[column(label = "Амортизація (податковий облік)")]
    pub tax: Amount,
    #[column(label = "Різниця")]
    pub difference: Amount,
    #[column(label = "Залишкова вартість на кінець")]
    pub close_book: Amount,
}

/// The depreciation of one asset for the period charged to one account.
#[derive(Default)]
struct SheetAsset {
    accounting: Amount,
    tax: Amount,
    /// Whether the first depreciation of the period is here: the row shows the carrying amount at
    /// the start. An asset charged to several accounts shows it once, so the totals count it once.
    opens: bool,
    /// Whether the last depreciation of the period is here: the row shows the carrying amount at
    /// the end.
    closes: bool,
    /// The documents that accrued it, by recorder.
    docs: BTreeMap<Id, DocAccrual>,
}

struct DocAccrual {
    moment: Moment,
    accounting: Amount,
    tax: Amount,
}

impl SheetAsset {
    fn add(&mut self, recorder: Id, moment: Moment, accounting: Amount, tax: Amount) {
        self.accounting += accounting;
        self.tax += tax;
        let doc = self.docs.entry(recorder).or_insert(DocAccrual {
            moment,
            accounting: Amount::ZERO,
            tax: Amount::ZERO,
        });
        doc.accounting += accounting;
        doc.tax += tax;
    }

    /// The rows of the documents, in the order they accrued.
    fn document_rows(self, ctx: &ReadCtx<'_>) -> Result<Vec<ReportRow>> {
        let c = SheetLine::F;
        let mut docs: Vec<(Id, DocAccrual)> = self.docs.into_iter().collect();
        docs.sort_by_key(|(_, d)| d.moment);
        docs.into_iter()
            .map(|(id, d)| {
                let title = ctx.document_title(&id)?.unwrap_or_else(|| id.to_string());
                Ok(ReportRow::new(2)
                    .cell(c.name.name(), title)
                    .amount(c.accounting.name(), d.accounting)
                    .amount(c.tax.name(), d.tax)
                    .amount(c.difference.name(), d.accounting - d.tax)
                    .drill_cells(
                        &[c.name.name(), c.accounting.name(), c.tax.name()],
                        &Drill::document(id),
                    ))
            })
            .collect()
    }
}

/// The depreciation of the period by asset and by the account it was charged to.
type Accrued = BTreeMap<Id, BTreeMap<String, SheetAsset>>;

fn accrued(ctx: &ReadCtx<'_>, period: DrillPeriod) -> Result<Accrued> {
    let DrillPeriod { org, from, to } = period;
    let mut assets = Accrued::new();
    // The account a document charged the depreciation of an asset to: its tax depreciation goes to
    // the same group.
    let mut charged: BTreeMap<(Ref<FixedAsset>, Id), String> = BTreeMap::new();
    for e in depreciation_entries(ctx, &org, from, to)? {
        let what = "аналітика «Основний засіб» проводки";
        let Some(asset) = module_sdk_ledger::stored_id(e.entry.cr_sub[0].as_deref(), what)? else {
            continue;
        };
        let account = e.entry.dr.to_string();
        charged
            .entry((Ref::new(asset), e.recorder_id))
            .or_insert_with(|| account.clone());
        assets
            .entry(asset)
            .or_default()
            .entry(account)
            .or_default()
            .add(e.recorder_id, e.moment, e.entry.amount, Amount::ZERO);
    }

    for m in tax_accruals(ctx, &org, from, to)? {
        let record = TaxRecord::of(&m)?;
        let tax = if m.sign < 0 {
            -record.amount
        } else {
            record.amount
        };
        let asset = record.asset.id();
        let account = match charged.get(&(record.asset, m.recorder_id)) {
            Some(account) => account.clone(),
            // Only the tax side was depreciated: the account of the card in that month.
            None => AssetCard::parse(&ctx.catalog_item_of(CATALOG, &asset)?)?
                .for_period(Period::of(m.moment.date))
                .expense
                .account
                .code()
                .to_string(),
        };
        assets
            .entry(asset)
            .or_default()
            .entry(account)
            .or_default()
            .add(m.recorder_id, m.moment, Amount::ZERO, tax);
    }

    for accounts in assets.values_mut() {
        mark_ends(accounts);
    }
    Ok(assets)
}

/// Marks the accounts of the first and the last depreciation of an asset in the period.
fn mark_ends(accounts: &mut BTreeMap<String, SheetAsset>) {
    let first = accounts
        .values_mut()
        .min_by_key(|a| a.docs.values().map(|d| d.moment).min());
    if let Some(a) = first {
        a.opens = true;
    }
    let last = accounts
        .values_mut()
        .max_by_key(|a| a.docs.values().map(|d| d.moment).max());
    if let Some(a) = last {
        a.closes = true;
    }
}

/// The assets by expense account, each group by the inventory number and the name.
fn by_expense_account(
    ctx: &ReadCtx<'_>,
    assets: Accrued,
) -> Result<BTreeMap<String, Vec<(AssetCard, SheetAsset)>>> {
    let mut groups: BTreeMap<String, Vec<(AssetCard, SheetAsset)>> = BTreeMap::new();
    for (id, accounts) in assets {
        // The error names a card that cannot be read; otherwise its depreciation would drop out of
        // the totals.
        let card = AssetCard::parse(&ctx.catalog_item_of(CATALOG, &id)?)?;
        for (account, asset) in accounts {
            groups
                .entry(account)
                .or_default()
                .push((card.clone(), asset));
        }
    }
    for list in groups.values_mut() {
        list.sort_by_cached_key(|(card, _)| {
            (
                card.inventory_number.clone(),
                module_sdk_ledger::catalog::uk_sort_key(&card.name),
            )
        });
    }
    Ok(groups)
}

/// Whether the accounting depreciation of the asset goes by output on the date `on`.
fn by_output(card: &AssetCard, on: Date) -> bool {
    card.for_period(Period::of(on)).method == Method::Production
}

/// The output of the asset in the period.
fn output_of(ctx: &ReadCtx<'_>, period: DrillPeriod, card: &AssetCard) -> Result<Qty> {
    let through = |at| state::cumulative_output(ctx, &period.org, card.id, at);
    Ok(through(MomentBound::end_of_day(period.to))?
        - through(MomentBound::start_of_day(period.from))?)
}

/// The columns of the sheet: those of the output only when an asset is depreciated by it.
fn columns(ctx: &ReadCtx<'_>, assets: &Accrued, on: Date) -> Result<Vec<Column>> {
    let c = SheetLine::F;
    let mut any = false;
    for id in assets.keys() {
        any |= by_output(&AssetCard::parse(&ctx.catalog_item_of(CATALOG, id)?)?, on);
    }
    let of_output = [c.output.name(), c.rate.name()];
    Ok(SheetLine::columns()
        .into_iter()
        .filter(|column| any || !of_output.contains(&column.key.as_str()))
        .collect())
}

/// The row of an asset with the rows of its documents, and its amounts by the name of the column.
fn asset_row(
    ctx: &ReadCtx<'_>,
    period: DrillPeriod,
    card: &AssetCard,
    asset: SheetAsset,
) -> Result<(ReportRow, BTreeMap<&'static str, Amount>)> {
    let c = SheetLine::F;
    let book_value = |shown: bool, at| -> Result<Amount> {
        if !shown {
            return Ok(Amount::ZERO);
        }
        Ok(state::balances(ctx, &period.org, card, at)?.book_value())
    };
    let amounts: BTreeMap<&'static str, Amount> = [
        (
            c.open_book.name(),
            book_value(asset.opens, MomentBound::start_of_day(period.from))?,
        ),
        (c.accounting.name(), asset.accounting),
        (c.tax.name(), asset.tax),
        (c.difference.name(), asset.accounting - asset.tax),
        (
            c.close_book.name(),
            book_value(asset.closes, MomentBound::end_of_day(period.to))?,
        ),
    ]
    .into_iter()
    .collect();

    let method = if card.class.one_off {
        "Одноразово при введенні / вибутті"
    } else {
        card.method.label()
    };
    let wear = card.class.depreciation_account.code();
    let mut cells = ReportRow::new(1)
        .cell(c.name.name(), &card.name)
        .cell(c.inventory_number.name(), card.inventory_number.trim())
        .cell(c.method.name(), method);
    // The output belongs to the asset, so it is shown where the whole depreciation is on one row.
    if asset.opens && asset.closes && by_output(card, period.to) {
        let output = output_of(ctx, period, card)?;
        cells = cells.qty(c.output.name(), output);
        if let Some(rate) = asset.accounting.unit_price(output) {
            cells = cells.cell(c.rate.name(), rate);
        }
    }
    let mut row = put_amounts(cells, &amounts).drill(
        c.accounting.name(),
        period.account_card(wear, Some(card.id))?,
    );
    for document in asset.document_rows(ctx)? {
        row = row.child(document);
    }
    Ok((row, amounts))
}

impl Report for DepreciationSheet {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(DEPRECIATION_SHEET, "Відомість нарахування амортизації")
            .params(SheetParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: SheetParams = read_params(params)?;
        let (from, to) = p.period.range()?;
        let period = DrillPeriod {
            org: p.period.org.id(),
            from,
            to,
        };
        let mut assets = accrued(ctx, period)?;
        if let Some(only) = p.asset {
            assets.retain(|id, _| *id == only.id());
        }

        let c = SheetLine::F;
        let mut result = ReportResult::new(
            "Відомість нарахування амортизації",
            period_subtitle(from, to),
            columns(ctx, &assets, to)?,
        );
        let mut grand: BTreeMap<&'static str, Amount> = BTreeMap::new();
        for (account, group) in by_expense_account(ctx, assets)? {
            let mut totals: BTreeMap<&'static str, Amount> = BTreeMap::new();
            let mut children = Vec::with_capacity(group.len());
            for (card, asset) in group {
                let (row, amounts) = asset_row(ctx, period, &card, asset)?;
                add_all(&mut totals, &amounts);
                children.push(row);
            }
            add_all(&mut grand, &totals);

            let mut row = put_amounts(
                ReportRow::new(0)
                    .style(RowStyle::Group)
                    .cell(c.name.name(), account_label(ctx, &account)?),
                &totals,
            )
            .drill(c.accounting.name(), period.account_card(&account, None)?);
            row.children = children;
            result.rows.push(row);
        }
        for (column, total) in &grand {
            result.totals.put(column, *total);
        }
        Ok(result)
    }
}
