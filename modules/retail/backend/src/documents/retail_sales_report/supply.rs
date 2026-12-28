//! The supply lines of a Z-report for the type 11 tax invoices.

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, TypedRow};
use module_sdk_ledger::vat::daily_invoice::{DayCheck, day_invoice_lines};
use module_sdk_ledger::vat::supply::{LineChange, SupplyLine, SupplyLines};
use module_sdk_ledger::vat::{VatRate, VatRates};

use super::lines::{self, LineKind, ZLine};
use super::{RetailSalesReport, ZReportHeader};
use crate::documents::common::store_of;

/// For every day of the checks of a Z-report and every rate: the goods at the check price, the
/// sales less the same-day returns of the same goods, with the quantity and the price of supply
/// without VAT, and the VAT that posting books for the day
/// (`module_sdk_ledger::vat::daily_invoice::day_invoice_lines` over the lines of
/// [`lines::compute`], the lines that posting books). The returns of goods sold on an earlier day
/// are quantity change lines dated with the sale day they adjust.
impl SupplyLines for RetailSalesReport {
    fn supply_lines(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<Vec<SupplyLine>> {
        let header = ZReportHeader::read(&doc.header)?;
        let store = store_of(ctx, doc, header.store.store)?;
        let payer = ctx.is_vat_payer(&doc.org, doc.date)?;
        let lines = lines::compute(ctx, doc, Some(&store), payer)?;
        let rates = VatRates::on(ctx, doc.date)?;

        let (earlier_returns, of_checks): (Vec<&ZLine>, Vec<&ZLine>) = lines
            .iter()
            .partition(|line| line.kind == LineKind::EarlierReturn);
        let mut groups: Vec<(Date, VatRate)> =
            of_checks.iter().map(|line| (line.day, line.rate)).collect();
        groups.sort_by_key(|(day, rate)| (*day, rate.code()));
        groups.dedup();

        let mut supply = Vec::new();
        for (day, rate) in groups {
            let of_day: Vec<&ZLine> = of_checks
                .iter()
                .copied()
                .filter(|line| line.day == day && line.rate == rate)
                .collect();
            let date = (day != doc.date).then_some(day);
            supply.extend(lines_of_day(ctx, &rates, rate, &of_day, date)?);
        }
        for line in earlier_returns {
            supply.push(earlier_return(ctx, line)?);
        }
        Ok(supply)
    }
}

/// The goods of a line: the lines of the same goods make one line of the tax invoice.
#[derive(Clone, PartialEq)]
struct Goods {
    item: Option<Id>,
    name: String,
    /// The code of the goods (УКТ ЗЕД) or of the service.
    code: String,
    service: bool,
}

impl Goods {
    fn of(line: &ZLine) -> Goods {
        Goods {
            item: line.item.map(|item| item.id()),
            name: line.name.clone(),
            code: line.uktzed.clone(),
            service: line.service,
        }
    }

    /// The supply of these goods; the amounts and the marks of the line are the caller's.
    fn supply(
        self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        rate: VatRate,
    ) -> Result<SupplyLine> {
        Ok(SupplyLine {
            table: String::new(),
            row: 0,
            unit: unit_of(ctx, self.item)?,
            item: self.item,
            description: self.name,
            code: self.code,
            service: self.service,
            qty: Qty::ZERO,
            net_price: None,
            weight: Exact::ZERO,
            rate: rate.code().to_string(),
            change: LineChange::Supply,
            free: false,
            date: None,
            vat: None,
        })
    }
}

/// The unit of an item.
fn unit_of(ctx: &dyn module_sdk_ledger::BoundedReads, item: Option<Id>) -> Result<Option<Id>> {
    let Some(item) = item else { return Ok(None) };
    let Some(card) = ctx.catalog_item_opt(&item)? else {
        return Ok(None);
    };
    Ok(card.data.read(ItemData::F.unit)?.map(|unit| unit.id()))
}

/// The lines of a day and a rate; `date` is the day when it is not the day of the report.
fn lines_of_day(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    rates: &VatRates,
    rate: VatRate,
    of_day: &[&ZLine],
    date: Option<Date>,
) -> Result<Vec<SupplyLine>> {
    let mut vat = Amount::ZERO;
    let mut checks = Vec::new();
    for line in of_day {
        // Without the retail excise (п. 188.1 ПКУ).
        let gross = line.taxable().amount();
        let sold = line.kind == LineKind::Sale;
        vat += if sold { line.vat } else { -line.vat };
        checks.push(DayCheck {
            key: Goods::of(line),
            price: line.taxable_price(),
            qty: if sold { line.qty } else { -line.qty },
            gross: if sold { gross } else { -gross },
        });
    }

    let mut supply = Vec::new();
    for invoiced in day_invoice_lines(rates, rate, &checks, vat) {
        supply.push(SupplyLine {
            qty: invoiced.qty,
            net_price: Some(invoiced.net_price),
            weight: Exact::from(invoiced.gross),
            date,
            vat: Some(invoiced.vat),
            ..invoiced.key.clone().supply(ctx, rate)?
        });
    }
    Ok(supply)
}

/// The return of goods sold on an earlier day.
fn earlier_return(ctx: &dyn module_sdk_ledger::BoundedReads, line: &ZLine) -> Result<SupplyLine> {
    Ok(SupplyLine {
        qty: line.qty,
        weight: Exact::from(line.taxable().amount()),
        change: LineChange::Quantity,
        date: line.sale_date,
        vat: Some(line.vat),
        ..Goods::of(line).supply(ctx, line.rate)?
    })
}
