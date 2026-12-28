//! Section I of Д1 (J0200526), the liabilities: the tax invoices (table 1.1) and the increasing
//! adjustments (table 1.2) not registered on the filing day, and the adjustments of the export of
//! separate kinds of goods (table 1.3).

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::xml::forms::{Column, Dec2, Int, J0200526};

use super::d1::{AnnexD1, ByRate, sums_of, volumes_of};
use super::j0200126::{put_amount, rounded_cell};
use super::period::over;
use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, adjusted_document};
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{is_reverse_charge, numbering};
use crate::invoices::regforms::{Cards, Purpose, Supply, parties_of};
use crate::model::reasons::ReasonType;
use crate::vat_return::queries::declaration::{
    Ground, table_1_3, unregistered_increases, unregistered_invoices,
};
use crate::vat_return::share_recalc::is_recalc_adjustment;

/// A row of tables 1.1 and 1.2: a tax invoice or an adjustment.
struct DocRow {
    ipn: String,
    date: Date,
    number: String,
    /// Графа 5: «+» for the operations of п. 198.5 and 199.1 ПКУ.
    own_use: bool,
    sums: ByRate,
}

/// The columns 2–9 of one part of table 1.1 or 1.2. A part of the services of a nonresident has «х»
/// in графа 9.
struct Part<'f> {
    ipn: &'f mut Column<Int>,
    date: &'f mut Column<NaiveDate>,
    number: &'f mut Column<String>,
    own_use: &'f mut Column<bool>,
    base: &'f mut Column<Dec2>,
    vat20: &'f mut Column<Dec2>,
    vat7: &'f mut Column<Dec2>,
    vat14: Option<&'f mut Column<Dec2>>,
}

impl Part<'_> {
    /// Writes the rows and returns their total.
    fn put(self, rows: &[DocRow]) -> ByRate {
        let Part {
            ipn,
            date,
            number,
            own_use,
            base,
            vat20,
            vat7,
            mut vat14,
        } = self;
        let mut total = ByRate::default();
        for (n, row) in (1u32..).zip(rows) {
            total += row.sums;
            ipn.set(n, Int::code(row.ipn.as_str()));
            date.set(n, row.date);
            number.set(n, row.number.as_str());
            if row.own_use {
                own_use.set(n, true);
            }
            put_amount(base, n, row.sums.base);
            put_amount(vat20, n, row.sums.vat20);
            put_amount(vat7, n, row.sums.vat7);
            if let Some(vat14) = vat14.as_deref_mut() {
                put_amount(vat14, n, row.sums.vat14);
            }
        }
        total
    }
}

/// The columns of a part of table 1.1 or 1.2 of the form; `vat14` is `None` for a part with «х» in
/// графа 9.
macro_rules! part {
    ($f:expr, $ipn:ident, $date:ident, $number:ident, $own:ident, $base:ident, $vat20:ident, $vat7:ident, $vat14:expr) => {
        Part {
            ipn: &mut $f.$ipn,
            date: &mut $f.$date,
            number: &mut $f.$number,
            own_use: &mut $f.$own,
            base: &mut $f.$base,
            vat20: &mut $f.$vat20,
            vat7: &mut $f.$vat7,
            vat14: $vat14,
        }
    };
}

impl AnnexD1<'_, '_> {
    /// Table 1.1: the issued tax invoices not registered on the filing day, those of the services
    /// of a nonresident (type 14) in a part of their own.
    pub(super) fn put_unregistered_invoices(&mut self, filing: Date) -> Result<()> {
        let (mut domestic, mut foreign) = (Vec::new(), Vec::new());
        for doc in over(&self.months, |p| {
            unregistered_invoices(self.ctx, self.org, p, filing)
        })? {
            let row = self.doc_row(&doc, &doc, sums_of(&doc)?)?;
            if is_reverse_charge(&doc)? {
                foreign.push(row);
            } else {
                domestic.push(row);
            }
        }

        let f: &mut J0200526 = &mut self.form;
        let total = part!(
            f,
            T111RXXXXG2,
            T111RXXXXG3D,
            T111RXXXXG4S,
            T111RXXXXG5,
            T111RXXXXG6,
            T111RXXXXG7,
            T111RXXXXG8,
            Some(&mut f.T111RXXXXG9)
        )
        .put(&domestic);
        f.R0111G6 = rounded_cell(total.base);
        f.R0111G7 = rounded_cell(total.vat20);
        f.R0111G8 = rounded_cell(total.vat7);
        f.R0111G9 = rounded_cell(total.vat14);

        let total = part!(
            f,
            T112RXXXXG2,
            T112RXXXXG3D,
            T112RXXXXG4S,
            T112RXXXXG5,
            T112RXXXXG6,
            T112RXXXXG7,
            T112RXXXXG8,
            None
        )
        .put(&foreign);
        f.R0112G6 = rounded_cell(total.base);
        f.R0112G7 = rounded_cell(total.vat20);
        f.R0112G8 = rounded_cell(total.vat7);
        Ok(())
    }

    /// Table 1.2: the increasing adjustments of the period not registered on the filing day: by
    /// ст. 192, of the services of a nonresident, and of the annual recalculation of the share
    /// (п. 199.4, 199.5 ПКУ). Графа 6 also holds the volume without VAT.
    pub(super) fn put_unregistered_increases(&mut self, filing: Date) -> Result<()> {
        let (mut ordinary, mut foreign, mut recalculated) = (Vec::new(), Vec::new(), Vec::new());
        for doc in over(&self.months, |p| {
            unregistered_increases(self.ctx, self.org, p, filing)
        })? {
            // An adjustment whose invoice is gone is described by its own header.
            let invoice = match adjusted_document(self.ctx, &doc)? {
                Some(invoice) => invoice,
                None => doc.clone(),
            };
            let row = self.doc_row(&doc, &invoice, volumes_of(&doc)?)?;
            if is_recalc_adjustment(self.ctx, &doc)? {
                recalculated.push(row);
            } else if is_reverse_charge(&invoice)? {
                foreign.push(row);
            } else {
                ordinary.push(row);
            }
        }

        let f: &mut J0200526 = &mut self.form;
        let total = part!(
            f,
            T121RXXXXG2,
            T121RXXXXG3D,
            T121RXXXXG4S,
            T121RXXXXG5,
            T121RXXXXG6,
            T121RXXXXG7,
            T121RXXXXG8,
            Some(&mut f.T121RXXXXG9)
        )
        .put(&ordinary);
        f.R0121G6 = rounded_cell(total.base);
        f.R0121G7 = rounded_cell(total.vat20);
        f.R0121G8 = rounded_cell(total.vat7);
        f.R0121G9 = rounded_cell(total.vat14);

        let total = part!(
            f,
            T123RXXXXG2,
            T123RXXXXG3D,
            T123RXXXXG4S,
            T123RXXXXG5,
            T123RXXXXG6,
            T123RXXXXG7,
            T123RXXXXG8,
            None
        )
        .put(&foreign);
        f.R0123G6 = rounded_cell(total.base);
        f.R0123G7 = rounded_cell(total.vat20);
        f.R0123G8 = rounded_cell(total.vat7);

        let total = part!(
            f,
            T124RXXXXG2,
            T124RXXXXG3D,
            T124RXXXXG4S,
            T124RXXXXG5,
            T124RXXXXG6,
            T124RXXXXG7,
            T124RXXXXG8,
            Some(&mut f.T124RXXXXG9)
        )
        .put(&recalculated);
        f.R0124G6 = rounded_cell(total.base);
        f.R0124G7 = rounded_cell(total.vat20);
        f.R0124G8 = rounded_cell(total.vat7);
        f.R0124G9 = rounded_cell(total.vat14);
        Ok(())
    }

    /// Table 1.3: the adjustments of the export of separate kinds of goods by пп. «б», «в»
    /// пп. 97.4 that lines 7.2.2 and 7.2.3 count.
    pub(super) fn put_special_export(&mut self) -> Result<()> {
        let rows = over(&self.months, |p| table_1_3(self.ctx, self.org, p))?;
        let f = &mut self.form;
        let mut total = ByRate::default();
        for (n, row) in (1u32..).zip(&rows) {
            let mark: u32 = match row.ground {
                Ground::ZeroRate => 2,
                Ground::ToDeclaration | Ground::BeforeDeclaration => 1,
            };
            f.T13RXXXXG2D.set(n, row.adjustment.date);
            f.T13RXXXXG3S.set(n, number_of(&row.adjustment));
            f.T13RXXXXG4.set(n, mark);
            f.T13RXXXXG5D.set(n, row.invoice.date);
            f.T13RXXXXG6S.set(n, number_of(&row.invoice));
            // The return shows the export in the period of its tax invoice (lines 2.3.x).
            let shown = Period::of(row.invoice.date);
            f.T13RXXXXG7.set(n, shown.month());
            f.T13RXXXXG8.set(n, shown.year());
            put_amount(&mut f.T13RXXXXG9, n, row.base);
            put_amount(&mut f.T13RXXXXG10, n, row.vat20);
            put_amount(&mut f.T13RXXXXG11, n, row.vat14);
            total.base += row.base;
            total.vat20 += row.vat20;
            total.vat14 += row.vat14;
        }
        f.R013G9 = rounded_cell(total.base);
        f.R013G10 = rounded_cell(total.vat20);
        f.R013G11 = rounded_cell(total.vat14);
        Ok(())
    }

    /// The row of the document `doc` to the buyer of `invoice` (the document itself for a tax
    /// invoice, the adjusted one for an adjustment).
    fn doc_row(&self, doc: &Document, invoice: &Document, sums: ByRate) -> Result<DocRow> {
        let reason = if invoice.doc_type == TAX_INVOICE {
            invoice.header.read(TaxInvoiceHeader::F.reason_type)?
        } else {
            None
        };
        Ok(DocRow {
            ipn: self.buyer_ipn(doc, invoice, reason)?,
            date: doc.date,
            number: number_of(doc),
            own_use: reason.is_some_and(ReasonType::non_business),
            sums,
        })
    }

    /// The ІПН of the buyer in the tax invoice; «0» without one.
    fn buyer_ipn(
        &self,
        doc: &Document,
        invoice: &Document,
        reason: Option<ReasonType>,
    ) -> Result<String> {
        let of_invoice = if invoice.doc_type == TAX_INVOICE {
            invoice.header.read(TaxInvoiceHeader::F.counterparty)?
        } else {
            None
        };
        let counterparty = match of_invoice {
            // An adjustment to a tax invoice of the previous program names the buyer itself.
            None if doc.doc_type == TAX_ADJUSTMENT => {
                doc.header.read(TaxAdjustmentHeader::F.counterparty)?
            }
            of_invoice => of_invoice,
        };
        let supply = Supply {
            counterparty,
            // The tables have the ІПН only, and that is the one of the company.
            branch: None,
            reason,
            date: invoice.date,
        };
        let buyer = parties_of(self.ctx, self.org, supply, Cards::Now, Purpose::Xml)?.buyer;
        Ok(if buyer.ipn.is_empty() {
            "0".to_string()
        } else {
            buyer.ipn
        })
    }
}

/// The number of a tax invoice or an adjustment in ЄРПН.
fn number_of(doc: &Document) -> String {
    match numbering::serial_of(doc) {
        Some(serial) => serial.to_string(),
        None => doc.number.clone(),
    }
}
