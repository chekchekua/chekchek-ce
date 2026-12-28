//! The adjustments of the export of separate kinds of goods (п. 97 підрозд. 2 розд. XX ПКУ, tax
//! invoices of type 22) in the return: lines 7.2.1–7.2.3 (Порядок № 21, розд. V п. 3 пп. 8), table
//! 1.3 of Д1 and the negative value of table 1 of Д2; and the start of the lines 7.1.1, 7.2.x and
//! 11.4 in a database of an earlier release.

use std::collections::HashMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::figures::issued_adjustments;
use crate::invoices::documents::TAX_ADJUSTMENT;
use crate::invoices::documents::tax_adjustment::{TaxAdjustmentHeader, special_export};
use crate::model::changed_rules::EXPORT_ADJUSTMENT_LINES;
use crate::model::codes::AdjustmentReason;
use crate::registers::vat_invoices::VatInvoiceRecord;
use crate::vat_return::domain::layers::{CreditItem, IPN_SPECIAL_EXPORT};
use crate::vat_return::domain::lines::{
    L7_1, L7_1_1, L7_2_2, L7_2_3, Line, adjustment_out_line, special_export_line,
};

/// Whether the lines 7.1.1, 7.2.1–7.2.3 and 11.4 act in the return of `period`
/// ([`EXPORT_ADJUSTMENT_LINES`]).
pub fn lines_act(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<bool> {
    module_sdk_ledger::rule_start::acts_on(ctx, org, &EXPORT_ADJUSTMENT_LINES, period.last_day())
}

/// The ground of пп. 97.4 that an adjustment of the export is made on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ground {
    /// Пп. «а»: before the customs declaration. Not in table 1.3.
    BeforeDeclaration,
    /// Пп. «б»: the tax invoice is brought to the customs declaration (ознака 1 of table 1.3).
    ToDeclaration,
    /// Пп. «в»: the rate becomes 0 % once the settlements are complete (ознака 2). «Сума коригування
    /// податку вказується у колонці Б рядків 7.2.2 та 7.2.3 … колонка А таких рядків не
    /// заповнюється».
    ZeroRate,
}

/// The ground of the issued adjustment `doc`; `None` for an adjustment of another tax invoice.
fn ground_of(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Option<Ground>> {
    let h = TaxAdjustmentHeader::F;
    if doc.doc_type != TAX_ADJUSTMENT {
        return Ok(None);
    }
    let Some(invoice) = doc.header.read(h.tax_invoice)? else {
        return Ok(None);
    };
    if !special_export(ctx, &invoice.id())? {
        return Ok(None);
    }
    Ok(Some(match doc.header.read(h.reason)? {
        Some(AdjustmentReason::ExportToDeclaration) => Ground::ToDeclaration,
        Some(AdjustmentReason::ExportZeroRate) => Ground::ZeroRate,
        // Any other reason names no document that table 1.3 asks for.
        Some(_) | None => Ground::BeforeDeclaration,
    }))
}

/// The lines of the issued adjustments of a period: by the basis and the rate of their tax invoice,
/// those of the export of separate kinds of goods apart.
pub(super) struct AdjustmentLines<'a> {
    ctx: &'a dyn PostingReads,
    /// [`lines_act`] of the period.
    acts: bool,
    grounds: HashMap<Id, Option<Ground>>,
}

impl<'a> AdjustmentLines<'a> {
    pub(super) fn of_period(ctx: &'a dyn PostingReads, org: &Id, period: Period) -> Result<Self> {
        Ok(Self {
            ctx,
            acts: lines_act(ctx, org, period)?,
            grounds: HashMap::new(),
        })
    }

    /// The line of a movement of the adjustment `id` and its volume in it; `None` for a movement
    /// that goes to no line (the new row at 0 % of пп. «в»).
    pub(super) fn line_of(
        &mut self,
        id: &Id,
        rec: &VatInvoiceRecord,
    ) -> Result<Option<(Line, Amount)>> {
        let line = adjustment_out_line(rec.basis, rec.rate);
        if !self.acts {
            // The return of a period before the rule has one line 7.1.
            let line = if line == L7_1_1 { L7_1 } else { line };
            return Ok(Some((line, rec.base)));
        }
        let ground = match self.grounds.get(id) {
            Some(g) => *g,
            None => {
                let g = match self.ctx.document_opt(id)? {
                    Some(doc) => ground_of(self.ctx, &doc)?,
                    None => None,
                };
                self.grounds.insert(*id, g);
                g
            }
        };
        Ok(match (ground, special_export_line(rec.rate)) {
            (None, _) | (Some(_), None) => Some((line, rec.base)),
            (Some(Ground::BeforeDeclaration | Ground::ToDeclaration), Some(own)) => {
                Some((own, rec.base))
            }
            (Some(Ground::ZeroRate), Some(own)) => {
                rec.rate.is_taxed().then_some((own, Amount::ZERO))
            }
        })
    }
}

/// A row of table 1.3 of Д1: an adjustment by пп. «б», «в» пп. 97.4 that lines 7.2.2, 7.2.3 of the
/// period count.
pub struct SpecialAdjustment {
    pub adjustment: Document,
    pub invoice: Document,
    pub ground: Ground,
    /// Signed; zero for пп. «в».
    pub base: Amount,
    pub vat20: Amount,
    pub vat14: Amount,
}

/// The rows of table 1.3 of Д1 for a period, in the order of the books.
pub fn table_1_3(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<SpecialAdjustment>> {
    let mut out: Vec<SpecialAdjustment> = Vec::new();
    for (id, line, base, vat) in issued_adjustments(ctx, org, period)?.0 {
        let main = line == L7_2_2;
        if !main && line != L7_2_3 {
            continue;
        }
        let known = out.iter().position(|r| r.adjustment.id == id);
        let i = match known {
            Some(i) => i,
            None => {
                let Some(row) = row_of(ctx, &id)? else {
                    continue;
                };
                out.push(row);
                out.len() - 1
            }
        };
        let row = &mut out[i];
        row.base += base;
        if main {
            row.vat20 += vat;
        } else {
            row.vat14 += vat;
        }
    }
    Ok(out)
}

/// The row of the adjustment `id` without its sums; `None` for пп. «а».
fn row_of(ctx: &dyn PostingReads, id: &Id) -> Result<Option<SpecialAdjustment>> {
    let Some(adjustment) = ctx.document_opt(id)? else {
        return Ok(None);
    };
    let ground = match ground_of(ctx, &adjustment)? {
        Some(g @ (Ground::ToDeclaration | Ground::ZeroRate)) => g,
        Some(Ground::BeforeDeclaration) | None => return Ok(None),
    };
    let Some(link) = adjustment.header.read(TaxAdjustmentHeader::F.tax_invoice)? else {
        return Ok(None);
    };
    let Some(invoice) = ctx.document_opt(&link.id())? else {
        return Ok(None);
    };
    Ok(Some(SpecialAdjustment {
        adjustment,
        invoice,
        ground,
        base: Amount::ZERO,
        vat20: Amount::ZERO,
        vat14: Amount::ZERO,
    }))
}

/// The negative value that the adjustments by пп. «в» пп. 97.4 give in a period: rows of table 1 of
/// Д2 with the conditional ІПН «300000000000» (the footnote ** of the form).
pub(super) fn negative_items(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<CreditItem>> {
    Ok(table_1_3(ctx, org, period)?
        .into_iter()
        .filter(|r| r.ground == Ground::ZeroRate)
        .map(|r| CreditItem {
            moment: r.adjustment.moment(),
            ipn: IPN_SPECIAL_EXPORT.to_string(),
            drawn: Period::of(r.adjustment.date),
            vat: -(r.vat20 + r.vat14),
        })
        .filter(|i| i.vat.is_positive())
        .collect())
}
