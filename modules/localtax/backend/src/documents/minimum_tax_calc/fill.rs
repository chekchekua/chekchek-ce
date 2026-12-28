//! The computed parts of the calculation: the counted taxes and the difference on every
//! recalculation of the form, and the whole document by «Заповнити за даними обліку».

use module_sdk_ledger::ports::PaidTax;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use super::{
    MinimumTaxHeader, MinimumTaxPaidLine, MinimumTaxPlotLine, MinimumTaxTables, MinimumTaxTotals,
    year_of,
};
use crate::domain::land::{MpzRow, NgoSource};
use crate::domain::units::{Hectares, Valuation};
use crate::model::norms;
use crate::queries::minimum_tax;

/// Fills the plots from their cards and the paid taxes from the payments of the year.
pub fn fill_document(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let year = year_of(doc)?;
    let Some((plots, problems)) = minimum_tax::plots(ctx, &doc.org, year)? else {
        return Err(Error::field("date", norms::MPZ_BEFORE_2022));
    };
    if let Some(problem) = problems.first() {
        return Err(Error::business(problem.message().to_string()));
    }
    let paid = minimum_tax::paid_from_books(ctx, &doc.org, year, &plots)?;

    let tables = MinimumTaxTables::F;
    doc.tables.insert(
        tables.plots.name().to_string(),
        plots.iter().map(|p| row_of(&plot_line(p))).collect(),
    );
    doc.tables.insert(
        tables.paid_taxes.name().to_string(),
        paid.into_iter()
            .map(|p| {
                row_of(&MinimumTaxPaidLine {
                    tax: p.tax,
                    paid: p.paid,
                    paid_in_second_group: p.in_full,
                    counted: None,
                })
            })
            .collect(),
    );
    Ok(())
}

fn row_of<T: FieldSet>(line: &T) -> Row {
    let mut row = Row::new();
    line.write(&mut row);
    row
}

fn plot_line(row: &MpzRow) -> MinimumTaxPlotLine {
    let plot = &row.plot;
    let valued = row.unit.source != NgoSource::Arable;
    let floor = |arable: bool| row.floor.filter(|(a, _)| *a == arable).map(|(_, sum)| sum);
    MinimumTaxPlotLine {
        plot: plot.id,
        cadastral_number: Some(plot.cadastral.clone()).filter(|c| !c.is_empty()),
        plot_tenure: minimum_tax::tenure(plot.right),
        area_ha: Hectares::new(plot.area_hectares()),
        arable_ha: Hectares::new(plot.arable_hectares()),
        ngo: valued.then_some(row.ngo),
        arable_ngo_per_ha: (!valued).then(|| Valuation::new(row.unit.per_unit)),
        mpz_coefficient: row.k,
        months: i64::from(row.months),
        by_formula: row.by_formula,
        floor_arable: floor(true),
        floor_other: floor(false),
        mpz: row.mpz,
    }
}

/// The counted part of every tax by the rule of the payer, the total liability and the difference.
/// Without the share that the rule needs, the taxes it applies to and the difference stay blank.
pub fn recalculate(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &mut Document) -> Result<()> {
    let year = year_of(doc)?;
    let header = MinimumTaxHeader::F;
    let share = doc.header.read(header.agricultural_share)?;
    let payer = minimum_tax::payer(ctx, &doc.org, year)?;
    let threshold = norms::MPZ_FULL_SHARE.on(ctx, year.last_day())?;

    let mut liability = Amount::ZERO;
    let plots = MinimumTaxTables::F.plots.name();
    for row in doc.tables.get(plots).into_iter().flatten() {
        if let Some(sum) = row.read(MinimumTaxPlotLine::F.mpz)? {
            liability += sum;
        }
    }

    let line = MinimumTaxPaidLine::F;
    let mut counted = Some(Amount::ZERO);
    let paid = MinimumTaxTables::F.paid_taxes.name();
    for row in doc.tables.get_mut(paid).into_iter().flatten() {
        let (Some(tax), Some(sum), Some(threshold)) =
            (row.read(line.tax)?, row.read(line.paid)?, threshold)
        else {
            row.unset(line.counted);
            continue;
        };
        // Blank: nothing was paid in group 2.
        let in_full = match row.read(line.paid_in_second_group)? {
            Some(part) if tax == PaidTax::SingleTax => part.max_of(Amount::ZERO).min_of(sum),
            Some(_) | None => Amount::ZERO,
        };
        let part = payer.counted(tax, (sum, in_full), share, threshold);
        row.write_opt(line.counted, part);
        counted = counted.zip(part).map(|(all, part)| all + part);
    }

    let difference = counted.map(|counted| liability - counted);
    doc.header.write(header.mpz_total, liability);
    doc.header.write_opt(header.counted_taxes, counted);
    doc.header.write_opt(header.mpz_difference, difference);
    doc.totals.write(
        MinimumTaxTotals::F.tax_increase,
        match difference {
            Some(d) => d.max_of(Amount::ZERO),
            // Without the share the difference is not known yet: the journal shows no increase, and
            // posting asks for the share.
            None => Amount::ZERO,
        },
    );
    Ok(())
}
