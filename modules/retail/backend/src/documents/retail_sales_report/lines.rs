//! The computed lines of a Z-report: the line kinds, the VAT by rate allocated to the lines and the
//! accounting sale values written off or taken back. The money of the lines by the forms of payment
//! is shared when the report is posted (`super::posting::shares`).

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::kernel::{Exact, GrossAmount, NetAmount, Percent, Rounding, VatSplit};
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, RegisterRecord};
use module_sdk_ledger::vat::daily_invoice::day_vat;
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::excise;
use super::meta::{Pay, ZLineBaseDraft, ZReportHeader, ZReportTables};
use crate::documents::common::item_info;
use crate::domain::balance::Balance;
use crate::model::catalogs::Store;
use crate::model::excise::{ExciseGroup, RetailExcise};
use crate::queries::prices::fallback_price;
use crate::queries::stock::{doc_moment, stock_balances};
use crate::registers::RetailSalesRecord;

/// Kind of a line of a Z-report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Sale,
    /// A return of goods sold the same day: storno of the sale.
    SameDayReturn,
    /// A return of goods sold on an earlier day: 704 and an adjustment to the tax invoice.
    EarlierReturn,
}

/// A computed line.
#[derive(Debug, Clone, PartialEq)]
pub struct ZLine {
    pub kind: LineKind,
    /// Index of the row in its table.
    pub row: usize,
    pub item: Option<Ref<Item>>,
    pub name: String,
    pub uktzed: String,
    pub service: bool,
    /// An own product: 701 / 901 instead of 702 / 902 (`documents::common::is_own_product`).
    pub own_product: bool,
    pub rate: VatRate,
    pub qty: Qty,
    /// Revenue with VAT (after discounts).
    pub amount: GrossAmount,
    pub vat: Amount,
    /// The retail excise in [`ZLine::amount`]; `None` for goods without it and for a report kept
    /// without the rule (`super::excise::applied`).
    pub excise: Option<LineExcise>,
    /// Accounting sale value written off (sales) or taken back (returns). A return of goods sold on
    /// an earlier day takes back the value at which the goods left 282 on the sale day.
    pub sale: Amount,
    /// For a return of goods sold on an earlier day: the current accounting value of the goods put
    /// back on the shelf minus [`ZLine::sale`], that is, the revaluation of the returned goods (285
    /// / 946).
    pub revaluation: Amount,
    /// Payment form of a return.
    pub pay: Pay,
    pub sale_date: Option<Date>,
    /// The calendar day of the line's checks (its `checkDate`, or the date of the Z-report if
    /// blank): the day on which its revenue, VAT and disposal are booked.
    pub day: Date,
}

/// The retail excise of a line (ПКУ пп. 213.1.9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineExcise {
    pub group: ExciseGroup,
    /// The rate on top of the base (пп. 215.3.10).
    pub rate: Percent,
    pub amount: Amount,
}

impl ZLine {
    /// The amount with VAT and without the retail excise: the base of the excise (ПКУ
    /// пп. 214.1.4), and the value the VAT is in (п. 188.1 leaves this excise out of its base).
    pub fn taxable(&self) -> GrossAmount {
        match &self.excise {
            Some(excise) => self.amount - GrossAmount::from_amount(excise.amount),
            None => self.amount,
        }
    }

    /// Revenue without VAT and without the retail excise.
    pub fn net(&self) -> NetAmount {
        VatSplit::of_gross(self.taxable(), self.vat).net()
    }

    /// The price of a unit with VAT and without the retail excise.
    pub fn taxable_price(&self) -> Price {
        // From the price of the check, not from the rounded sums of the rows: the same price of two
        // rows stays the same.
        let taxed = match &self.excise {
            Some(excise) => Exact::from(self.qty) + Exact::from(self.qty) * excise.rate,
            None => Exact::from(self.qty),
        };
        let price = Exact::from(self.amount.amount())
            .checked_div(taxed)
            .filter(|_| self.qty.is_positive());
        let Some(price) = price else {
            return Price::ZERO;
        };
        price.to_price()
    }
}

/// Σ «Сума з ПДВ» over the rows of a Z-report table (sales or returns), with a blank amount as
/// zero. The first check of a Z-report compares this sum with the payment totals, and the answer of
/// `retail.zReport.import` shows it (`goodsTotal`).
pub fn lines_total(amounts: impl IntoIterator<Item = Option<GrossAmount>>) -> GrossAmount {
    amounts.into_iter().map(Option::unwrap_or_default).sum()
}

/// Header totals of a Z-report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Payments {
    pub sales_cash: Amount,
    pub sales_card: Amount,
    pub sales_other: Amount,
    pub returns_cash: Amount,
    pub returns_card: Amount,
    pub returns_other: Amount,
    /// The rounding of the cash of the checks of the sales, signed: received less due.
    pub sales_rounding: Amount,
    /// The rounding of the cash of the checks of the returns, signed: paid out less due.
    pub returns_rounding: Amount,
}

/// The part of the rounding that was not received (paid out): of a negative one, else zero.
fn rounded_off(rounding: Amount) -> Amount {
    if rounding.is_negative() {
        -rounding
    } else {
        Amount::ZERO
    }
}

/// The part of the rounding received (paid out) over the sum of the checks, else zero.
fn rounded_up(rounding: Amount) -> Amount {
    if rounding.is_positive() {
        rounding
    } else {
        Amount::ZERO
    }
}

/// A sum of the Z-report: a blank one is zero, as the Z-report prints it.
pub(super) fn printed<T: Default>(sum: Option<T>) -> T {
    // saturate: nothing was sold, paid, returned or rounded that way
    sum.unwrap_or_default()
}

impl Payments {
    pub fn of(doc: &Document) -> Result<Payments> {
        let h = ZReportHeader::read_draft(&doc.header).strict()?;
        Ok(Payments {
            sales_cash: printed(h.sales_cash),
            sales_card: printed(h.sales_card),
            sales_other: printed(h.sales_other),
            returns_cash: printed(h.returns_cash),
            returns_card: printed(h.returns_card),
            returns_other: printed(h.returns_other),
            sales_rounding: printed(h.sales_rounding),
            returns_rounding: printed(h.returns_rounding),
        })
    }

    pub fn sales(&self) -> Amount {
        self.sales_cash + self.sales_card + self.sales_other
    }

    pub fn returns(&self) -> Amount {
        self.returns_cash + self.returns_card + self.returns_other
    }

    /// The sales before the rounding of the cash: the revenue and the base of VAT — the rounding
    /// «не є знижкою або надбавкою» (Постанова НБУ № 25 п. 4, 4-1), so the contract value of ПКУ
    /// п. 188.1 is the sum before it.
    pub fn sales_due(&self) -> Amount {
        self.sales() - self.sales_rounding
    }

    /// The returns of a form before the rounding of the cash (only cash is rounded, п. 6).
    pub fn returns_due(&self, pay: Pay) -> Amount {
        match pay {
            Pay::Cash => self.returns_cash - self.returns_rounding,
            Pay::Card | Pay::Other => self.returns_of(pay),
        }
    }

    /// The cash received (paid out for the returns) over the sums of the checks.
    pub fn rounded_up(&self) -> (Amount, Amount) {
        (
            rounded_up(self.sales_rounding),
            rounded_up(self.returns_rounding),
        )
    }

    /// The cash not received (not paid out for the returns) of the sums of the checks.
    pub fn rounded_off(&self) -> (Amount, Amount) {
        (
            rounded_off(self.sales_rounding),
            rounded_off(self.returns_rounding),
        )
    }

    pub fn returns_of(&self, pay: Pay) -> Amount {
        match pay {
            Pay::Cash => self.returns_cash,
            Pay::Card => self.returns_card,
            Pay::Other => self.returns_other,
        }
    }

    pub fn net_cash(&self) -> Amount {
        self.sales_cash - self.returns_cash
    }
}

/// The payment totals by the calendar day of the checks: the rows of the table «Розбивка за днями
/// чеків», or, without it, the header totals on the date of the Z-report.
pub fn day_payments(doc: &Document) -> Result<BTreeMap<Date, Payments>> {
    let rows = doc.table_draft(ZReportTables::F.check_days).strict()?;
    if rows.is_empty() {
        return Ok(BTreeMap::from([(doc.date, Payments::of(doc)?)]));
    }
    let mut out: BTreeMap<Date, Payments> = BTreeMap::new();
    for r in rows {
        let Some(day) = r.date else { continue };
        let p = out.entry(day).or_default();
        p.sales_cash += printed(r.sales_cash);
        p.sales_card += printed(r.sales_card);
        p.sales_other += printed(r.sales_other);
        p.returns_cash += printed(r.returns_cash);
        p.returns_card += printed(r.returns_card);
        p.returns_other += printed(r.returns_other);
        p.sales_rounding += printed(r.sales_rounding);
        p.returns_rounding += printed(r.returns_rounding);
    }
    Ok(out)
}

/// Whether the Z-report is split by the days of its checks (the table «Розбивка за днями
/// чеків» has rows).
pub fn is_split(doc: &Document) -> bool {
    !doc.rows(ZReportTables::F.check_days.name()).is_empty()
}

/// Fiscal totals of a tax group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TaxGroup {
    pub sales_gross: GrossAmount,
    pub sales_vat: Amount,
    pub returns_gross: GrossAmount,
    pub returns_vat: Amount,
}

/// Fiscal totals by rate (from the `taxes` table).
pub fn tax_groups(doc: &Document) -> Result<BTreeMap<VatRate, TaxGroup>> {
    let mut out: BTreeMap<VatRate, TaxGroup> = BTreeMap::new();
    for row in doc.table_draft(ZReportTables::F.taxes).strict()? {
        let Some(rate) = row.rate else {
            continue;
        };
        let g = out.entry(rate).or_default();
        g.sales_gross += printed(row.sales_gross);
        g.sales_vat += printed(row.sales_vat);
        g.returns_gross += printed(row.returns_gross);
        g.returns_vat += printed(row.returns_vat);
    }
    Ok(out)
}

/// VAT included in a gross amount at a rate (0 for zero rates and `exempt`): «у т. ч. ПДВ», to the
/// kopeck, at the percentage in the list of rates on the date
/// ([`VatRates::in_gross`]).
pub fn vat_of(rates: &VatRates, gross: GrossAmount, rate: VatRate) -> Amount {
    rates.in_gross(rate, gross).vat()
}

/// Allocates `total` in proportion to the amounts of `lines` (positions where the weight is zero
/// get zero); if the set is empty or all weights are zero, nothing is allocated.
fn allocate(total: Amount, weights: &[GrossAmount]) -> Result<Vec<Amount>> {
    let w: Vec<_> = weights.iter().map(|a| a.amount().decimal()).collect();
    if w.iter().all(|x| x.is_zero()) {
        return Ok(vec![Amount::ZERO; weights.len()]);
    }
    Ok(Amount::allocate(total, &w)?)
}

/// Computes the lines of a Z-report: VAT by rate, sale values.
pub fn compute(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    vat_payer: bool,
) -> Result<Vec<ZLine>> {
    compute_at(ctx, doc, store, vat_payer, None)
}

/// [`compute`] with the store's `retail.stock` balances just before the Z-report already read
/// (`stock`: `crate::queries::stock::MonthStock`, for a check of many Z-reports of one month). With
/// `None` they are read here ([`stock_balances`]). The same balances give the same lines.
pub fn compute_at(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    vat_payer: bool,
    stock: Option<HashMap<Option<Ref<Item>>, Balance>>,
) -> Result<Vec<ZLine>> {
    let rates = VatRates::on(ctx, doc.date)?;
    let mut lines = read_lines(ctx, doc, &rates)?;
    if let Some(excise) = excise::applied(ctx, doc)? {
        share_excise(ctx, doc, store, &excise, &mut lines)?;
    }
    if vat_payer {
        share_vat(doc, &rates, &mut lines)?;
    }
    value_goods(ctx, doc, store, stock, &mut lines)?;
    Ok(lines)
}

/// A row of a table of the Z-report.
struct Row {
    /// Its index in the table.
    index: usize,
    base: ZLineBaseDraft,
    /// What a return adds; `None` for a sale.
    returned: Option<Returned>,
}

struct Returned {
    sale_date: Option<Date>,
    pay: Pay,
}

/// The rows of the sales, then of the returns, with the rates and the kinds of the lines; the VAT
/// and the values of the goods are shared out by the next steps.
pub(super) fn read_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    rates: &VatRates,
) -> Result<Vec<ZLine>> {
    let t = ZReportTables::F;
    let sales = doc.table_draft(t.sales).strict()?;
    let returns = doc.table_draft(t.returns).strict()?;
    let sales = sales.into_iter().enumerate().map(|(index, sale)| Row {
        index,
        base: sale.base,
        returned: None,
    });
    let returns = returns
        .into_iter()
        .enumerate()
        .map(|(index, returned)| Row {
            index,
            base: returned.base,
            returned: Some(Returned {
                sale_date: returned.sale_date,
                pay: Pay::of(returned.payment_form),
            }),
        });
    let split = is_split(doc);
    sales
        .chain(returns)
        .map(|row| {
            // The day of the row's checks: its own day only when the report is split.
            let day = match row.base.check_date {
                Some(day) if split => day,
                Some(_) | None => doc.date,
            };
            read_line(ctx, row, day, rates)
        })
        .collect()
}

fn read_line(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    row: Row,
    day: Date,
    rates: &VatRates,
) -> Result<ZLine> {
    let Row {
        index,
        base,
        returned,
    } = row;
    let info = match base.item {
        Some(id) => ctx
            .catalog_item_opt(&id.id())?
            .filter(|it| it.catalog_type == Item::CODE)
            .map(|_| item_info(ctx, id))
            .transpose()?,
        None => None,
    };
    // Takes the rate of the row, otherwise that of its item by the shared rule
    // (`module_sdk_ledger::vat::item_rate`), otherwise (a row without an item) the basic rate on
    // the report date (пп. «а» п. 193.1 ПКУ).
    let rate = match (base.vat_rate, base.item) {
        (Some(rate), _) => rate,
        (None, Some(id)) => module_sdk_ledger::vat::item_rate_of(ctx, id, rates)?,
        (None, None) => rates.standard()?,
    };
    let kind = match &returned {
        None => LineKind::Sale,
        Some(r) if r.sale_date.is_some_and(|sold| sold < day) => LineKind::EarlierReturn,
        Some(_) => LineKind::SameDayReturn,
    };
    let name = match &info {
        Some(card) => card.name.clone(),
        // saturate: a row without an item or a name is blank here; the row check rejects it
        // (validate)
        None => base.name.unwrap_or_default(),
    };

    Ok(ZLine {
        kind,
        row: index,
        item: base.item,
        name,
        // saturate: a row without a card has no УКТ ЗЕД
        uktzed: info.as_ref().map(|i| i.uktzed.clone()).unwrap_or_default(),
        service: info.as_ref().is_some_and(|i| i.kind == ItemKind::Service),
        own_product: info.as_ref().is_some_and(|i| i.own_product()),
        rate,
        // saturate: a blank quantity is zero here; the row check rejects a quantity that is not
        // positive (validate)
        qty: base.qty.unwrap_or_default(),
        // saturate: a blank amount is zero here; the row check rejects it (validate)
        amount: base.amount.unwrap_or_default(),
        vat: Amount::ZERO,
        excise: None,
        sale: Amount::ZERO,
        revaluation: Amount::ZERO,
        // saturate: a sale has no form of its own (its money is shared by the forms of the report);
        // the form is read only of a return
        pay: returned.as_ref().map_or(Pay::Cash, |r| r.pay),
        sale_date: returned.and_then(|r| r.sale_date),
        day,
    })
}

/// The indices of the lines that `wanted` takes.
fn indices(lines: &[ZLine], wanted: impl Fn(&ZLine) -> bool) -> Vec<usize> {
    (0..lines.len()).filter(|&i| wanted(&lines[i])).collect()
}

/// Shares `total` among the lines `among` by their amounts and gives each its part.
fn share(
    lines: &mut [ZLine],
    among: &[usize],
    total: Amount,
    give: impl Fn(&mut ZLine, Amount),
) -> Result<()> {
    share_by(lines, among, |line| line.amount, total, give)
}

/// [`share`] by another weight of the lines.
fn share_by(
    lines: &mut [ZLine],
    among: &[usize],
    weight: impl Fn(&ZLine) -> GrossAmount,
    total: Amount,
    give: impl Fn(&mut ZLine, Amount),
) -> Result<()> {
    let amounts: Vec<GrossAmount> = among.iter().map(|&i| weight(&lines[i])).collect();
    for (&i, part) in among.iter().zip(allocate(total, &amounts)?) {
        give(&mut lines[i], part);
    }
    Ok(())
}

/// The retail excise of the lines with its goods: the fiscal sum of the Z-report, or 5 % of the base
/// in the total of a day (as the VAT, rounded on the total), allocated by amount. The sales and the
/// returns of the same day form one net total: the excise of the returns is what they take off it.
fn share_excise(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    excise: &RetailExcise,
    lines: &mut [ZLine],
) -> Result<()> {
    for line in lines.iter_mut().filter(|line| !line.service) {
        let Some(group) = excise.group_of(&line.uktzed) else {
            continue;
        };
        if excise::sold_without(ctx, doc, store, line)? {
            continue;
        }
        line.excise = Some(LineExcise {
            group,
            rate: excise.rate(),
            amount: Amount::ZERO,
        });
    }

    let fiscal = excise::fiscal(doc)?;
    let whole_shift = !fiscal.is_blank();
    let mut days: Vec<Option<Date>> = lines
        .iter()
        .map(|line| (!whole_shift).then_some(line.day))
        .collect();
    days.sort();
    days.dedup();
    for day in days {
        let of = |kind: LineKind| {
            indices(lines, |line| {
                line.excise.is_some() && line.kind == kind && day.is_none_or(|d| line.day == d)
            })
        };
        let total =
            |among: &[usize]| -> GrossAmount { among.iter().map(|&i| lines[i].amount).sum() };
        let (sales, same_day) = (of(LineKind::Sale), of(LineKind::SameDayReturn));
        let earlier = of(LineKind::EarlierReturn);
        let of_sales = excise.in_gross(total(&sales));
        let parts = if whole_shift {
            vec![
                (sales, printed(fiscal.sales)),
                ([same_day, earlier].concat(), printed(fiscal.returns)),
            ]
        } else {
            let of_net = excise.in_gross(total(&sales) - total(&same_day));
            let of_earlier = excise.in_gross(total(&earlier));
            vec![
                (sales, of_sales),
                (same_day, of_sales - of_net),
                (earlier, of_earlier),
            ]
        };
        for (among, sum) in parts {
            share(lines, &among, sum, |line, part| {
                if let Some(excise) = &mut line.excise {
                    excise.amount = part;
                }
            })?;
        }
    }
    Ok(())
}

/// The VAT of the lines: the fiscal VAT of the tax group, or computed from the rate total (rounded
/// on the total of the rate, not per line), allocated by amount.
fn share_vat(doc: &Document, rates: &VatRates, lines: &mut [ZLine]) -> Result<()> {
    let groups = tax_groups(doc)?;
    // The fiscal VAT of a tax group covers the whole shift, so it is allocated over the lines of
    // that rate across every day. Without the groups, the VAT is computed on each rate's total for
    // each day of the checks (the base of that day's tax invoice).
    let by_day = groups.is_empty();
    let mut keys: Vec<(VatRate, Option<Date>)> = lines
        .iter()
        .map(|line| (line.rate, by_day.then_some(line.day)))
        .collect();
    keys.sort();
    keys.dedup();
    for (rate, day) in keys {
        for (among, vat) in vat_parts(rates, lines, rate, day, groups.get(&rate)) {
            share_by(lines, &among, ZLine::taxable, vat, |line, part| {
                line.vat = part;
            })?;
        }
    }
    Ok(())
}

/// The VAT of a rate (on one day, or of the whole shift) with the lines it is shared among: the
/// sales, the returns of the same day and the earlier ones.
fn vat_parts(
    rates: &VatRates,
    lines: &[ZLine],
    rate: VatRate,
    day: Option<Date>,
    fiscal: Option<&TaxGroup>,
) -> Vec<(Vec<usize>, Amount)> {
    let of = |kind: LineKind| {
        indices(lines, |line| {
            line.rate == rate && line.kind == kind && day.is_none_or(|d| line.day == d)
        })
    };
    // п. 188.1 ПКУ: the retail excise is not in the base of VAT.
    let total =
        |among: &[usize]| -> GrossAmount { among.iter().map(|&i| lines[i].taxable()).sum() };
    let sales = of(LineKind::Sale);
    let same_day = of(LineKind::SameDayReturn);
    let earlier = of(LineKind::EarlierReturn);

    // A rate's sales and same-day returns form one net total for the day, and the day's VAT is the
    // VAT of that total (`module_sdk_ledger::vat::daily_invoice::day_vat`). The tax invoice of type
    // 11 takes the same figure (so it is not 1 895,17 in the tax invoice and 1 938,33 − 43,17 = 1
    // 895,16 in the entries).
    let vat = day_vat(
        rates,
        rate,
        total(&sales).amount(),
        total(&same_day).amount(),
        fiscal.map(|group| (group.sales_vat, group.returns_vat)),
    );
    if fiscal.is_some() {
        // The shift's fiscal VAT on returns covers the returns of every day.
        return vec![
            (sales, vat.sales),
            ([same_day, earlier].concat(), vat.returns),
        ];
    }
    let earlier_vat = if rate.is_taxed() {
        vat_of(rates, total(&earlier), rate)
    } else {
        Amount::ZERO
    };
    vec![
        (sales, vat.sales),
        (same_day, vat.returns),
        (earlier, earlier_vat),
    ]
}

/// The accounting sale values of the goods: from the stock of a store with item accounting, the
/// revenue itself of a store by the sum; a store at cost has none.
fn value_goods(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: Option<&Store>,
    stock: Option<HashMap<Option<Ref<Item>>, Balance>>,
    lines: &mut [ZLine],
) -> Result<()> {
    match store {
        Some(store) if store.at_sale_prices && store.item_accounting => {
            let balances = match stock {
                Some(balances) => balances,
                None => {
                    let before = MomentBound::Before(doc_moment(doc));
                    stock_balances(ctx, &doc.org, store.warehouse, before)?
                }
            };
            value_by_item(ctx, doc, store.warehouse, balances, lines)
        }
        Some(store) if !store.at_sale_prices => Ok(()),
        Some(_) | None => {
            for line in lines.iter_mut().filter(|line| !line.service) {
                line.sale = line.amount.amount();
            }
            Ok(())
        }
    }
}

/// Sales are issued at the accounting price one after another, and returns come back at the current
/// price (after the report's sales).
///
/// A return of goods sold on an earlier day reverses the disposal at the value at which the goods
/// left 282 on the sale day; the difference from the current price is a revaluation of the goods put
/// back on the shelf (Dt 282 Ct 285, or a markdown charged to 285 / 946). Under П(С)БО 9 п. 22,
/// Т_real is the sale value of the goods sold, and a later price change of goods on hand is not a
/// sale.
fn value_by_item(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    warehouse: Ref<Warehouse>,
    mut balances: HashMap<Option<Ref<Item>>, Balance>,
    lines: &mut [ZLine],
) -> Result<()> {
    for sales in [true, false] {
        for line in lines.iter_mut() {
            if line.service || (line.kind == LineKind::Sale) != sales {
                continue;
            }
            let Some(item) = line.item else { continue };
            let price = fallback_price(ctx, &doc.org, warehouse, item, doc.date)?;
            let balance = balances.entry(Some(item)).or_default();
            line.sale = if sales {
                balance.issue(line.qty, price).0
            } else {
                balance.receive(line.qty, price)
            };

            if line.kind == LineKind::EarlierReturn
                && let Some(day) = line.sale_date
                && let Some(sold) = sold_value(ctx, &doc.org, warehouse, item, day, line.qty)?
            {
                line.revaluation = line.sale - sold;
                line.sale = sold;
            }
        }
    }
    Ok(())
}

/// The accounting sale value with which `qty` of an item left the store on `day`, from the sales of
/// the day's Z-reports (`retail.sales`, sale / qty); `None` if the item was not sold that day (the
/// goods then come back at the current price).
pub(super) fn sold_value(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    warehouse: Ref<Warehouse>,
    item: Ref<Item>,
    day: Date,
    qty: Qty,
) -> Result<Option<Amount>> {
    let f = RetailSalesRecord::F;
    // The warehouse is the first dimension of `retail.sales`: a bounded read of one key.
    let movements = ctx.key_movements(
        RetailSalesRecord::CODE,
        org,
        &RegKey::of(warehouse.id()).eq(f.item.name(), item.id()),
        Some(MomentBound::start_of_day(day)),
        Some(MomentBound::end_of_day(day)),
    )?;
    let (mut sold_qty, mut sold_sale) = (Exact::ZERO, Exact::ZERO);
    for m in movements.iter().filter(|m| m.sign > 0) {
        let r = RetailSalesRecord::from_reg_row(&m.row)?;
        sold_qty += Exact::from(r.qty);
        sold_sale += r.sale.exact();
    }
    if sold_qty <= Exact::ZERO {
        return Ok(None);
    }
    // Computes the value of the returned quantity at the unit value of the day's sales, to the
    // kopeck. It takes the product first, then the quotient, because the order decides the last
    // kopeck.
    Ok((Exact::from(qty) * sold_sale)
        .checked_div(sold_qty)
        .map(|v| v.round(Rounding::Kopeck)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    fn g(s: &str) -> GrossAmount {
        GrossAmount::from_amount(a(s))
    }

    #[test]
    fn vat_of_the_rate_total() {
        let r =
            module_sdk_ledger::testing::vat_rates_on(module_sdk_ledger::kernel::date!(2026, 1, 1));
        // The worked example 11.2: 8 500.00 / 6 = 1 416.67; 212.50 / 6 = 35.42.
        assert_eq!(vat_of(&r, g("8500"), VatRate::Twenty), a("1416.67"));
        assert_eq!(vat_of(&r, g("212.50"), VatRate::Twenty), a("35.42"));
        // 7 %: 214.00 × 7 / 107 = 14.00
        assert_eq!(vat_of(&r, g("214"), VatRate::Seven), a("14.00"));
        assert_eq!(vat_of(&r, g("100"), VatRate::Exempt), Amount::ZERO);
        assert_eq!(vat_of(&r, g("100"), VatRate::ZeroDomestic), Amount::ZERO);
    }

    #[test]
    fn vat_allocation() {
        // The worked example 11.1: VAT 2 000 by the weights 7 000 / 5 000.
        assert_eq!(
            allocate(a("2000"), &[g("7000"), g("5000")]).unwrap(),
            vec![a("1166.67"), a("833.33")]
        );
        assert_eq!(
            allocate(a("10"), &[GrossAmount::ZERO]).unwrap(),
            vec![Amount::ZERO]
        );
        // Lines that cancel out give no proportion: an error, not a report without its VAT.
        assert!(allocate(a("2000"), &[g("100"), g("-100")]).is_err());
    }
}
