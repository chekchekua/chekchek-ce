//! Д1 (J0200526): the liabilities (section I, `d1_liabilities`), the credit by supplier and month
//! (table 2.1) and its adjustments (table 2.2).

use std::collections::BTreeMap;
use std::ops::{AddAssign, Sub};

use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::VatReturnPeriod;
use module_sdk_ledger::xml::forms::{Dec0, Int, J0200526, J0200526Code};
use module_sdk_ledger::xml::{FillRequest, FormData};

use super::d1_nomenclature::{self, rest_after_line15};
use super::j0200126::{ipn_of, put_amount, uah_cell};
use super::period::over;
use crate::domain::rows::sums_by_rate;
use crate::invoices::documents::incoming_tax_adjustment::row_sign;
use crate::invoices::documents::incoming_tax_invoice::{acquires_assets, asset_mark, drawn_on};
use crate::invoices::documents::rows::ROWS;
use crate::invoices::documents::{INCOMING, INCOMING_ADJUSTMENT};
use crate::registers::vat_invoices::{REGISTER, VatInvoiceRecord};
use crate::vat_return::domain::lines::*;
use crate::vat_return::queries::declaration::document_credit::document_credits;
use crate::vat_return::queries::declaration::line15::{
    ReturnCredit, corrected_invoices, return_credit,
};
use crate::vat_return::queries::declaration::{
    self, DeclLine, line_amounts, reverse_charge_adjustments, round, write_off,
};

/// The base and the VAT by its rate: the columns of the tables of Д1.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct ByRate {
    pub(super) base: Amount,
    pub(super) vat20: Amount,
    pub(super) vat7: Amount,
    pub(super) vat14: Amount,
}

impl ByRate {
    pub(super) fn vat(&self) -> Amount {
        self.vat20 + self.vat7 + self.vat14
    }

    /// The VAT column of a rate code; none for a rate without VAT.
    fn vat_mut(&mut self, rate: &str) -> Option<&mut Amount> {
        match rate {
            "20" => Some(&mut self.vat20),
            "7" => Some(&mut self.vat7),
            "14" => Some(&mut self.vat14),
            _ => None,
        }
    }

    /// Adds an amount at `rate`; an amount without VAT is not of these tables.
    fn add_at(&mut self, rate: &str, base: Amount, vat: Amount) {
        if let Some(column) = self.vat_mut(rate) {
            *column += vat;
            self.base += base;
        }
    }

    fn is_zero(&self) -> bool {
        self.base.is_zero() && self.vat20.is_zero() && self.vat7.is_zero() && self.vat14.is_zero()
    }

    fn map(self, f: impl Fn(Amount) -> Amount) -> ByRate {
        ByRate {
            base: f(self.base),
            vat20: f(self.vat20),
            vat7: f(self.vat7),
            vat14: f(self.vat14),
        }
    }

    /// Takes the part `(base, vat)` of a decrease of line 15 off its row of table 2.2, the VAT in
    /// the column of the rate of the whole decrease: its VAT to its base in whole percent (half
    /// away from zero; only compared with 7 and 14 — a ratio on a half, 6,5 %, is no rate under
    /// either rule of the half, now it is taken as 7 %).
    fn subtract_line15(&mut self, whole: (Amount, Amount), (base, vat): (Amount, Amount)) {
        let (whole_base, whole_vat) = whole;
        let percent = whole_vat
            .mul_dec(Amount::from_int(100).decimal())
            .div_dec(whole_base.decimal())
            .map(|p| {
                p.decimal()
                    .round_dp_with_strategy(0, module_sdk_ledger::kernel::ROUNDING)
            });
        let is = |rate: i64| percent == Some(Amount::from_int(rate).decimal());

        self.base -= base;
        if is(7) {
            self.vat7 -= vat;
        } else if is(14) {
            self.vat14 -= vat;
        } else {
            self.vat20 -= vat;
        }
    }
}

impl AddAssign for ByRate {
    fn add_assign(&mut self, other: ByRate) {
        self.base += other.base;
        self.vat20 += other.vat20;
        self.vat7 += other.vat7;
        self.vat14 += other.vat14;
    }
}

impl Sub for ByRate {
    type Output = ByRate;

    fn sub(self, other: ByRate) -> ByRate {
        ByRate {
            base: self.base - other.base,
            vat20: self.vat20 - other.vat20,
            vat7: self.vat7 - other.vat7,
            vat14: self.vat14 - other.vat14,
        }
    }
}

/// The key of a row of table 2.1; the rows go in its order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct InvoiceRow {
    /// The ІПН of the supplier.
    ipn: String,
    /// The month the tax invoice was drawn up in (графа 3).
    drawn: Period,
    /// The mark of non-current assets (графа 5).
    assets: bool,
}

/// The key of a row of table 2.2; the rows go in its order.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct AdjustmentRow {
    /// The ІПН of the supplier.
    pub(super) ipn: String,
    /// The month the corrected tax invoices were drawn up in (графа 3.1).
    pub(super) invoice: Option<Period>,
    /// The mark of non-current assets (графа 3.2).
    pub(super) assets: bool,
    /// The month of the document of the correction: графа 3.3 for an adjustment (line 14), графа
    /// 3.4 for another document (line 15).
    pub(super) corrected: Period,
}

/// The rows of table 2.2 that go to one line of the return.
pub(super) type AdjustmentRows = BTreeMap<AdjustmentRow, ByRate>;

/// Builds Д1 of a period. `filing` is the filing day (`HFILL`), on which the registration status of
/// table 1.1 is taken.
pub(super) fn annex_d1(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    lines: &[DeclLine],
    span: &VatReturnPeriod,
    code: J0200526Code,
    filing: Date,
) -> Result<FormData> {
    let mut d1 = AnnexD1 {
        ctx,
        org: &req.org,
        lines,
        span,
        months: declaration::months_of(span),
        form: J0200526::new(),
    };

    d1.put_unregistered_invoices(filing)?;
    d1.put_unregistered_increases(filing)?;
    d1.put_special_export()?;
    d1.put_credit()?;
    d1.put_adjustments()?;
    d1.put_reverse_charge()?;
    Ok(d1.form.into_data(code))
}

/// Д1 being filled: the credit here, the liabilities in `d1_liabilities`.
pub(super) struct AnnexD1<'a, 'c> {
    pub(super) ctx: &'a ReadCtx<'c>,
    pub(super) org: &'a Id,
    /// The lines of the return, whose sums are the totals of the tables.
    lines: &'a [DeclLine],
    span: &'a VatReturnPeriod,
    pub(super) months: Vec<Period>,
    pub(super) form: J0200526,
}

impl AnnexD1<'_, '_> {
    /// Table 2.1 lists registered incoming tax invoices by supplier and month of drawing up, in the
    /// period of their tax credit, that is, by the date of the first event (п. 198.2 ПКУ). An
    /// invoice registered before the first event of purchases gives its credit, and its row, in the
    /// month of that event (`crate::invoices::queries::input_credit`).
    fn put_credit(&mut self) -> Result<()> {
        let mut rows: BTreeMap<InvoiceRow, ByRate> = BTreeMap::new();
        self.add_invoices(&mut rows)?;
        self.add_documents(&mut rows)?;

        let f = &mut self.form;
        for (n, (row, sums)) in (1u32..).zip(&rows) {
            f.T21RXXXXG2.set(n, Int::code(row.ipn.as_str()));
            f.T21RXXXXG31.set(n, row.drawn.month());
            f.T21RXXXXG32.set(n, row.drawn.year());
            if row.assets {
                f.T21RXXXXG5.set(n, true);
            }
            put_amount(&mut f.T21RXXXXG6, n, sums.base);
            put_amount(&mut f.T21RXXXXG7, n, sums.vat20);
            put_amount(&mut f.T21RXXXXG8, n, sums.vat7);
            put_amount(&mut f.T21RXXXXG9, n, sums.vat14);
            put_amount(&mut f.T21RXXXXG10, n, sums.vat());
        }
        if !rows.is_empty() {
            self.put_credit_totals(&rows);
        }
        Ok(())
    }

    /// The rows of the incoming tax invoices. In графа 5, «ознака здійснення операцій з придбання
    /// необоротних активів», the tax invoice of a purchase of non-current assets gets «+» (the
    /// footnote ** of the form).
    fn add_invoices(&self, rows: &mut BTreeMap<InvoiceRow, ByRate>) -> Result<()> {
        for (doc, sums) in credited_in(self.ctx, self.org, self.span)? {
            let ipn = ipn_of(self.ctx, doc.header.get_id("counterparty")?)?;
            let drawn = Period::of(drawn_on(&doc)?);
            if sums.is_zero() {
                continue;
            }

            // An invoice with both non-current asset rows and other rows gives two rows of the
            // table, split by the share of the marked rows in its gross (Rounding::Kopeck, with the
            // rest going to the other row) (unverified: the form names no rule for a mixed
            // invoice).
            let mark = asset_mark(self.ctx, &doc)?;
            let parts = match mark.mixed_share()? {
                None => vec![(mark.any(), sums)],
                Some(share) => {
                    let assets = sums.map(|a| a.part(share, Rounding::Kopeck));
                    vec![(true, assets), (false, sums - assets)]
                }
            };
            for (assets, part) in parts {
                let row = InvoiceRow {
                    ipn: ipn.clone(),
                    drawn,
                    assets,
                };
                *rows.entry(row).or_default() += part;
            }
        }
        Ok(())
    }

    /// The credit without a tax invoice (п. 201.11 ПКУ): by the seller's tax number and the month
    /// of the ticket, the bill or the receipt (unverified: the form names the tax invoices).
    fn add_documents(&self, rows: &mut BTreeMap<InvoiceRow, ByRate>) -> Result<()> {
        for credit in over(&self.months, |p| document_credits(self.ctx, self.org, p))? {
            let row = InvoiceRow {
                ipn: ipn_of(self.ctx, credit.counterparty)?,
                drawn: Period::of(credit.drawn_on),
                assets: false,
            };
            let sums = rows.entry(row).or_default();
            sums.base += credit.base;
            if let Some(vat) = sums.vat_mut(credit.rate.code()) {
                *vat += credit.vat;
            }
        }
        Ok(())
    }

    /// The totals of table 2.1 are the lines of the return (whole hryvnias): 10.1 + 10.2 + 10.3.
    fn put_credit_totals(&mut self, rows: &BTreeMap<InvoiceRow, ByRate>) {
        let (base20, vat20) = line_amounts(self.lines, &L10_1);
        let (base7, vat7) = line_amounts(self.lines, &L10_2);
        let (base14, vat14) = line_amounts(self.lines, &L10_3);
        let f = &mut self.form;
        f.R021G6 = uah_cell(base20 + base7 + base14);
        f.R021G7 = uah_cell(vat20);
        f.R021G8 = uah_cell(vat7);
        f.R021G9 = uah_cell(vat14);
        f.R021G10 = uah_cell(vat20 + vat7 + vat14);

        // The line «у тому числі: придбання (будівництво, спорудження, створення) необоротних
        // активів» sums the rows with «+» in графа 5; графа 9 (14 %) holds «х».
        let assets = total(rows.iter().filter(|(row, _)| row.assets).map(|(_, s)| s));
        f.R0211G6 = uah_cell(round(assets.base));
        f.R0211G7 = uah_cell(round(assets.vat20));
        f.R0211G8 = uah_cell(round(assets.vat7));
        f.R0211G10 = uah_cell(round(assets.vat()));
    }

    /// Table 2.2 lists registered incoming adjustments of the tax credit by supplier, except those
    /// whose decrease line 15 of an earlier period already made, and the decreases of line 15.
    ///
    /// Adjustments of tax invoices of type 14 (services of a nonresident) get no rows by supplier
    /// here: the form gives them only the totals ([`AnnexD1::put_reverse_charge`]).
    fn put_adjustments(&mut self) -> Result<()> {
        // Line 15 of each month comes with the last day of the month, which is the day its decrease
        // is declared on.
        let returns: Vec<(Date, ReturnCredit)> = over(&self.months, |p| {
            Ok(return_credit(self.ctx, self.org, p)?
                .into_iter()
                .map(|r| (p.last_day(), r))
                .collect())
        })?;
        let line14 = self.line14_rows(&returns)?;
        let line15 = self.line15_rows(&returns)?;

        let mut n = 0;
        for (row, sums) in &line14 {
            n += 1;
            self.put_adjustment(n, row, sums);
            self.form.T22RXXXXG331.set(n, row.corrected.month());
            self.form.T22RXXXXG332.set(n, row.corrected.year());
        }
        for (row, sums) in &line15 {
            n += 1;
            self.put_adjustment(n, row, sums);
            self.form.T22RXXXXG341.set(n, row.corrected.month());
            self.form.T22RXXXXG342.set(n, row.corrected.year());
        }
        self.put_adjustment_totals(&line14, &line15);
        Ok(())
    }

    /// Rows of line 14, by supplier: графа 3.1 is the month the corrected tax invoice was drawn up,
    /// графа 3.3 the month the adjustment was drawn up (the form of Д1, наказ № 400: «Податкові
    /// накладні, які коригуються: період складання» / «Документ, на підставі якого проведено
    /// коригування: період складання — розрахунок коригування (рядок 14 декларації)»).
    fn line14_rows(&self, returns: &[(Date, ReturnCredit)]) -> Result<AdjustmentRows> {
        let excluded: BTreeMap<Id, (Amount, Amount)> = returns
            .iter()
            .flat_map(|(_, r)| r.excluded.iter().map(|(id, b, v)| (*id, (*b, *v))))
            .collect();
        let mut rows = AdjustmentRows::new();

        for doc in self.incoming_adjustments()? {
            let mut sums = sums_of(&doc)?;
            if let Some(taken) = excluded.get(&doc.id) {
                let Some(rest) = rest_after_line15(sums, *taken) else {
                    continue;
                };
                sums = rest;
            }
            self.add_adjustment(&mut rows, &doc, sums)?;
        }

        // The adjustments of the period registered after it, but by the filing of the return: line
        // 14 of this return, графа 3.3 (Порядок № 21 розд. V п. 4 пп. 3).
        for (id, base, vat) in returns.iter().flat_map(|(_, r)| &r.registered) {
            let doc = self.ctx.document(id)?;
            let sums = sums_of(&doc)?;
            let part = match rest_after_line15(sums, (*base, *vat)) {
                None => sums,
                Some(rest) => sums - rest,
            };
            self.add_adjustment(&mut rows, &doc, part)?;
        }
        Ok(rows)
    }

    /// The posted incoming adjustments dated in the period.
    fn incoming_adjustments(&self) -> Result<Vec<Document>> {
        self.ctx.all_documents(&DocFilter {
            org: Some(*self.org),
            types: Some(vec![INCOMING_ADJUSTMENT.into()]),
            from: Some(self.span.from()),
            to: Some(self.span.to()),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })
    }

    fn add_adjustment(
        &self,
        rows: &mut AdjustmentRows,
        doc: &Document,
        sums: ByRate,
    ) -> Result<()> {
        let ipn = ipn_of(self.ctx, doc.header.get_id("counterparty")?)?;
        let corrected = Period::of(drawn_on(doc)?);
        // Takes графи 3.1 and 3.2 from the tax invoice that the adjustment corrects.
        let invoice = match doc.header.get_id("taxInvoice")? {
            Some(id) => self.ctx.document_opt(&id)?,
            None => None,
        };
        let (invoice, assets) = match invoice {
            Some(invoice) => (
                Some(Period::of(drawn_on(&invoice)?)),
                acquires_assets(self.ctx, &invoice)?,
            ),
            None => (None, false),
        };

        // A decrease goes in with «−»; a change of the nomenclature (код 104) already stores its
        // rows signed.
        let signed = if row_sign(doc)? > 0 {
            sums
        } else {
            sums.map(|a| -a)
        };
        let row = AdjustmentRow {
            ipn,
            invoice,
            assets,
            corrected,
        };
        *rows.entry(row).or_default() += signed;
        Ok(())
    }

    /// Rows of line 15, with «−»: by supplier, by the tax invoices the decrease corrects (графа 3.1
    /// is the period they were drawn up in, графа 3.2 non-current assets; the form makes no
    /// exception for line 15, ЗІР 101.24 № 43270; [`corrected_invoices`]) and by the month of the
    /// return (графа 3.4, «інший документ (рядок 15 декларації)»).
    fn line15_rows(&self, returns: &[(Date, ReturnCredit)]) -> Result<AdjustmentRows> {
        let mut rows = AdjustmentRows::new();
        for (last_day, r) in returns {
            let (base, vat) = r.line15();
            if !vat.is_positive() {
                continue;
            }
            let ipn = ipn_of(self.ctx, r.key.counterparty)?;
            // saturate: a row without a date is of the last day of the period
            let returned = Period::of(r.date.unwrap_or(*last_day));
            for part in corrected_invoices(self.ctx, self.org, r, *last_day)? {
                let row = AdjustmentRow {
                    ipn: ipn.clone(),
                    invoice: part.invoice,
                    assets: part.assets,
                    corrected: returned,
                };
                rows.entry(row)
                    .or_default()
                    .subtract_line15((base, vat), (part.base, part.vat));
            }
        }

        d1_nomenclature::add(self.ctx, returns, &mut rows)?;

        // The payables written off under the option of line 15: графа 3.4 — the month of the
        // write-off.
        for w in over(&self.months, |p| {
            write_off::line15_rows(self.ctx, self.org, p)
        })? {
            let row = AdjustmentRow {
                ipn: ipn_of(self.ctx, w.key.counterparty)?,
                invoice: Some(w.invoice),
                assets: w.assets,
                corrected: Period::of(w.on),
            };
            rows.entry(row)
                .or_default()
                .subtract_line15((w.base, w.vat), (w.base, w.vat));
        }
        Ok(rows)
    }

    /// Writes the columns of table 2.2 that the rows of both lines have.
    fn put_adjustment(&mut self, n: u32, row: &AdjustmentRow, sums: &ByRate) {
        let f = &mut self.form;
        f.T22RXXXXG2.set(n, Int::code(row.ipn.as_str()));
        put_amount(&mut f.T22RXXXXG4, n, sums.base);
        put_amount(&mut f.T22RXXXXG5, n, sums.vat20);
        put_amount(&mut f.T22RXXXXG6, n, sums.vat7);
        put_amount(&mut f.T22RXXXXG7, n, sums.vat14);
        put_amount(&mut f.T22RXXXXG8, n, sums.vat());
        if let Some(invoice) = row.invoice {
            f.T22RXXXXG311.set(n, invoice.month());
            f.T22RXXXXG312.set(n, invoice.year());
        }
        if row.assets {
            f.T22RXXXXG32.set(n, true);
        }
    }

    /// The totals «Усього за звітний (податковий) період, у тому числі: переноситься до рядка 14
    /// декларації» (`R022…`) and «… до рядка 15 декларації» (`R0220…`) are two separate rows of the
    /// form, with no total of both.
    fn put_adjustment_totals(&mut self, line14: &AdjustmentRows, line15: &AdjustmentRows) {
        let f = &mut self.form;
        if !line14.is_empty() {
            let cells = total_cells(line_amounts(self.lines, &L14), line14);
            [f.R022G4, f.R022G5, f.R022G6, f.R022G7, f.R022G8] = cells;
        }
        if !line15.is_empty() {
            let cells = total_cells(line_amounts(self.lines, &L15), line15);
            [f.R0220G4, f.R0220G5, f.R0220G6, f.R0220G7, f.R0220G8] = cells;
        }

        // The line «у тому числі: придбання (будівництво, спорудження, створення) необоротних
        // активів» sums the rows of lines 14 and 15 with «+» in графа 3.2; графа 7 (14 %) holds
        // «х».
        let assets = total(
            line14
                .iter()
                .chain(line15)
                .filter(|(row, _)| row.assets)
                .map(|(_, s)| s),
        );
        f.R0221G4 = uah_cell(round(assets.base));
        f.R0221G5 = uah_cell(round(assets.vat20));
        f.R0221G6 = uah_cell(round(assets.vat7));
        f.R0221G8 = uah_cell(round(assets.vat()));
    }

    /// The totals «Усього за послугами, отриманими від нерезидента на митній території України:
    /// переноситься до рядка 13.1 декларації» (`R0223…`: графи 4, 5, 8; 6, 7 are «х») and «… до
    /// рядка 13.2» (`R0224…`: графи 4, 6, 8) hold only the adjustments of the tax credit on the tax
    /// invoices of type 14 of the period, not the whole line (lines 13.1 and 13.2 of the return
    /// bear the code of Д1).
    fn put_reverse_charge(&mut self) -> Result<()> {
        let mut totals = [(Amount::ZERO, Amount::ZERO); 2];
        for month in &self.months {
            let of_month = reverse_charge_adjustments(self.ctx, self.org, *month)?;
            for ((base, vat), (month_base, month_vat)) in totals.iter_mut().zip(of_month) {
                *base += month_base;
                *vat += month_vat;
            }
        }

        let [(base20, vat20), (base7, vat7)] = totals;
        let f = &mut self.form;
        f.R0223G4 = uah_cell(round(base20));
        f.R0223G5 = uah_cell(round(vat20));
        f.R0223G8 = uah_cell(round(vat20));
        f.R0224G4 = uah_cell(round(base7));
        f.R0224G6 = uah_cell(round(vat7));
        f.R0224G8 = uah_cell(round(vat7));
        Ok(())
    }
}

/// Columns 4–8 of a total of table 2.2: 4 and 8 are the line of the return (whole hryvnias), 5–7
/// the sums of the rows by rate.
fn total_cells((base, vat): (Amount, Amount), rows: &AdjustmentRows) -> [Option<Dec0>; 5] {
    let sums = total(rows.values());
    [
        base,
        round(sums.vat20),
        round(sums.vat7),
        round(sums.vat14),
        vat,
    ]
    .map(uah_cell)
}

fn total<'a>(rows: impl Iterator<Item = &'a ByRate>) -> ByRate {
    let mut out = ByRate::default();
    for sums in rows {
        out += *sums;
    }
    out
}

/// The incoming tax invoices that give a credit in `span`, each with its sums, in document order.
/// They come from the `vat.invoices` movements `IN` / `INVOICE` / `OTHER` of the period, from every
/// source: the document and the calculator `vat.input_credit`.
fn credited_in(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
) -> Result<Vec<(Document, ByRate)>> {
    let query = MovementQuery::new(REGISTER, *org)
        .filter(
            DimFilter::new()
                .eq("direction", "IN")
                .eq("kind", "INVOICE")
                .eq("basis", "OTHER"),
        )
        .after(MomentBound::start_of_day(span.from()))
        .through(MomentBound::end_of_day(span.to()));

    let f = VatInvoiceRecord::F;
    let mut by_doc: BTreeMap<Id, ByRate> = BTreeMap::new();
    for m in ctx.movements(&query)? {
        let sign = |a: Amount| if m.sign < 0 { -a } else { a };
        let base = sign(m.row.amount(f.base.name())?);
        let vat = sign(m.row.amount(f.vat.name())?);
        let sums = by_doc.entry(m.recorder_id).or_default();
        if let Some(rate) = m.row.dim("rate") {
            sums.add_at(rate, base, vat);
        }
    }

    let mut out = Vec::new();
    for (id, sums) in by_doc {
        if let Some(d) = ctx.document_opt(&id)?
            && d.doc_type == INCOMING
        {
            out.push((d, sums));
        }
    }
    out.sort_by_key(|(d, _)| d.moment());
    Ok(out)
}

/// The sums of the rows of a document with their whole volume, that without VAT too (графа 6 of
/// table 1.2).
pub(super) fn volumes_of(doc: &Document) -> Result<ByRate> {
    let mut out = sums_of(doc)?;
    out.base = sums_by_rate(doc.rows(ROWS))?.values().map(|s| s.base).sum();
    Ok(out)
}

/// The sums of the rows of a document at the rates with VAT.
pub(super) fn sums_of(doc: &Document) -> Result<ByRate> {
    let mut out = ByRate::default();
    for (rate, s) in sums_by_rate(doc.rows(ROWS))? {
        out.add_at(rate.as_str(), s.base, s.vat);
    }
    Ok(out)
}
