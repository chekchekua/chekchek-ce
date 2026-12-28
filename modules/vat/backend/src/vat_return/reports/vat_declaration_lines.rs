//! Report `vat.declaration_lines` «Розшифровка декларації з ПДВ».

use std::collections::BTreeMap;

use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::ImportVat;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::{
    ColumnKey, Params, month_label, params_object, period_params, period_subtitle,
};
use module_sdk_ledger::tax_profile::{
    ReturnOfMonth, VatPeriodKind, VatReturnPeriod, vat_return_of_month,
};
use module_sdk_ledger::typed::RegisterRecord;
use module_sdk_ledger::vat::VatRate;

use crate::model::policy::PayableWriteOff;
use crate::queries::customs::{manual_entries, untaxed_imports};
use crate::registers::vat_invoices::{
    InvoiceBasis, InvoiceDirection, InvoiceKind, REGISTER, VatInvoiceRecord,
};
use crate::rules::VatReturnNotice;
use crate::vat_return::domain::lines::{
    L2_1, L2_2, L2_3_1, L3, L5, L5_1, L10_4, L11_1, L11_4, L14, L15, Line, adjustment_lines,
};
use crate::vat_return::queries::declaration::document_credit::document_credits;
use crate::vat_return::queries::declaration::{
    self, DeclLine, customs_line, export_line, export_of, in_line, line15, out_line, write_off,
};

/// «Розшифровка декларації з ПДВ»: every line of the return of a month (наказ № 21 у ред. наказу
/// № 400) with the documents its sums come from, both rounded and exact. Drills down from a
/// document row to the document, and from a line to the register report.
pub struct DeclarationLines;

const LINE: ColumnKey<String> = ColumnKey::flow("line");
const LABEL: ColumnKey<String> = ColumnKey::flow("label");
const COUNTERPARTY: ColumnKey<String> = ColumnKey::flow("counterparty");
const BASE: ColumnKey<Amount> = ColumnKey::flow("base");
const VAT: ColumnKey<Amount> = ColumnKey::flow("vat");
const EXACT_BASE: ColumnKey<Amount> = ColumnKey::flow("exactBase");
const EXACT_VAT: ColumnKey<Amount> = ColumnKey::flow("exactVat");

/// A document behind a line with the sums it gives to it.
struct Source {
    document: Id,
    base: Amount,
    vat: Amount,
}

/// The documents behind the leaf lines of a month.
#[derive(Default)]
struct Sources(BTreeMap<Line, Vec<Source>>);

impl Sources {
    fn add(&mut self, line: Line, document: Id, base: Amount, vat: Amount) {
        let list = self.0.entry(line).or_default();
        match list.iter_mut().find(|s| s.document == document) {
            Some(s) => {
                s.base += base;
                s.vat += vat;
            }
            None => list.push(Source {
                document,
                base,
                vat,
            }),
        }
    }

    fn of_month(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Self> {
        let mut out = Sources::default();
        out.add_invoices(ctx, org, period)?;
        out.add_supplies_without_invoice(ctx, org, period)?;
        out.add_adjustments(ctx, org, period)?;
        out.add_customs(ctx, org, period)?;
        // An adjustment an earlier return showed whole leaves nothing.
        for docs in out.0.values_mut() {
            docs.retain(|s| !(s.base.is_zero() && s.vat.is_zero()));
        }
        Ok(out)
    }

    fn add_invoices(&mut self, ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<()> {
        let f = VatInvoiceRecord::F;
        for direction in [InvoiceDirection::Out, InvoiceDirection::In] {
            let invoices = DimFilter::new()
                .dim(f.direction, &direction)
                .dim(f.kind, &InvoiceKind::Invoice);
            let query = MovementQuery::new(REGISTER, *org)
                .filter(invoices)
                .after(MomentBound::start_of_day(period.first_day()))
                .through(MomentBound::end_of_day(period.last_day()));
            for m in ctx.movements(&query)? {
                let rec = VatInvoiceRecord::from_movement(&m)?;
                let (base, vat) = if m.sign < 0 {
                    (-rec.base, -rec.vat)
                } else {
                    (rec.base, rec.vat)
                };
                let line = match direction {
                    // The export lines 2.2 / 2.3.x by the reason type, as the return.
                    InvoiceDirection::Out => {
                        let export = export_of(ctx, &m.recorder_id)?;
                        match export.and_then(|e| export_line(e, rec.rate)) {
                            Some(line) => Some(line),
                            None => out_line(rec.basis, rec.rate),
                        }
                    }
                    InvoiceDirection::In => in_line(rec.basis, rec.rate),
                };
                // The purchases without VAT are added by their receipts.
                let Some(line) = line.filter(|l| *l != L10_4) else {
                    continue;
                };
                let volume_only = [L2_1, L2_2, L2_3_1, L3, L5].contains(&line);
                let vat = if volume_only { Amount::ZERO } else { vat };
                // The exempt supplies of line 5 are also line 5.1 (ст. 197 ПКУ).
                let exempt = line == L5;
                self.add(line, m.recorder_id, base, vat);
                if exempt {
                    self.add(L5_1, m.recorder_id, base, Amount::ZERO);
                }
            }
        }
        Ok(())
    }

    fn add_supplies_without_invoice(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        period: Period,
    ) -> Result<()> {
        // Adds the tax credit without a tax invoice (п. 201.11 ПКУ: a ticket, a hotel bill, a
        // receipt of an advance report) to lines 10.1–10.3 by rate, as the return does (`figures`);
        // without it the report would differ from line 10.1.
        for c in document_credits(ctx, org, period)? {
            if let Some(line) = in_line(InvoiceBasis::Other, c.rate)
                && line != L10_4
            {
                self.add(line, c.recorder, c.base, c.vat);
            }
        }
        // Purchases without VAT (Порядок № 21, розд. V п. 4 пп. 1): line 10.4.
        for (id, volume) in declaration::untaxed_volumes(ctx, org, period)? {
            self.add(L10_4, id, volume, Amount::ZERO);
        }
        // Not an object of VAT (ст. 196, п. 186.2–186.3 ПКУ): line 5 from the sales documents.
        for (id, base) in declaration::not_object_supplies(ctx, org, period)? {
            self.add(L5, id, base, Amount::ZERO);
        }
        Ok(())
    }

    fn add_adjustments(&mut self, ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<()> {
        let (counted, _) = declaration::issued_adjustments(ctx, org, period)?;
        for (id, line, base, vat) in counted {
            for l in adjustment_lines(&line) {
                self.add(l, id, base, vat);
            }
        }
        for (id, line, base, vat) in declaration::incoming_adjustments(ctx, org, period)? {
            self.add(line, id, base, vat);
        }
        // The decreases of the credit without the supplier's adjustment registered by the filing:
        // line 15 — the document of the decrease; the adjustments of the period registered by the
        // filing — line 14; the ones that repeat an earlier return are no part of this one.
        for r in line15::return_credit(ctx, org, period)? {
            for (id, base, vat) in &r.excluded {
                self.add(L14, *id, *base, *vat);
            }
            for (id, base, vat) in &r.registered {
                self.add(L14, *id, -*base, -*vat);
            }
            let (base, vat) = r.line15();
            if let Some(document) = r.document()
                && !(base.is_zero() && vat.is_zero())
            {
                self.add(L15, document, -base, -vat);
            }
            for d in &r.nomenclature {
                self.add(L15, d.receipt, Amount::ZERO, -d.vat);
            }
        }
        // Line 15 of the payables written off, under the option that corrects the credit.
        for (_, p) in write_off::parts_under(ctx, org, period, PayableWriteOff::Line15)? {
            self.add(L15, p.recorder, -p.base, -p.vat);
        }
        Ok(())
    }

    fn add_customs(&mut self, ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<()> {
        let (from, to) = (Some(period.first_day()), period.last_day());
        // Adds the customs VAT of every module that provides it (`Many`; with no provider, no line
        // comes from customs).
        for customs in ctx.app().contributions::<dyn ImportVat>() {
            for m in customs.item().movements(ctx, org, from, to)? {
                // The port gives the rate as a rate code; any other code has no line.
                if let Some(line) = VatRate::parse(&m.rate).and_then(customs_line)
                    && line != L11_4
                {
                    self.add(line, m.recorder, m.base, m.vat);
                }
            }
        }
        // Goods imported without VAT: line 11.4, from the period its rule acts in.
        if declaration::lines_act(ctx, org, period)? {
            for (id, base) in untaxed_imports(ctx, org, period)? {
                self.add(L11_4, id, base, Amount::ZERO);
            }
        }
        for (id, vat) in manual_entries(ctx, org, from, to)? {
            self.add(L11_1, id, Amount::ZERO, vat);
        }
        Ok(())
    }
}

/// The returns of a range of dates. Each reporting period has its own return: a month, or a quarter
/// for a ФОП (п. 202.1, 202.3 ПКУ). A range of several periods shows each of them under its own
/// heading, not silently just the first one, and a month inside a quarter shows its quarter.
fn returns_of_range(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<VatReturnPeriod>> {
    let mut spans: Vec<VatReturnPeriod> = Vec::new();
    let mut m = Period::of(from);
    while m.first_day() <= to {
        let span = match vat_return_of_month(ctx, org, m)? {
            ReturnOfMonth::Return(span)
            | ReturnOfMonth::InsideOf(span)
            | ReturnOfMonth::TakenIn { by: span, .. } => span,
        };
        if !spans.contains(&span) {
            spans.push(span);
        }
        m = m.next();
    }
    Ok(spans)
}

/// The rows of a return: its lines at `level`, the documents of each under it.
fn rows_of_return(
    ctx: &ReadCtx<'_>,
    org: &Id,
    span: &VatReturnPeriod,
    lines: &[DeclLine],
    level: u32,
) -> Result<Vec<ReportRow>> {
    let mut sources: BTreeMap<Line, Vec<Source>> = BTreeMap::new();
    for m in declaration::months_of(span) {
        for (line, docs) in Sources::of_month(ctx, org, m)?.0 {
            sources.entry(line).or_default().extend(docs);
        }
    }

    let mut rows = Vec::new();
    for l in lines {
        // saturate: a code that is not a line of the return has no sources
        let docs: &[Source] = match Line::parse(&l.code).ok().and_then(|c| sources.get(&c)) {
            Some(docs) => docs,
            None => &[],
        };
        if l.base.is_zero() && l.vat.is_zero() && docs.is_empty() {
            continue;
        }
        rows.push(
            ReportRow::new(level)
                .put(&LINE, &l.code)
                .put(&LABEL, &l.label)
                .put(&BASE, &l.base)
                .put(&VAT, &l.vat)
                .put_opt(&EXACT_BASE, l.exact_base.as_ref())
                .put_opt(&EXACT_VAT, l.exact_vat.as_ref()),
        );
        for source in docs {
            rows.push(source_row(ctx, source, level + 1)?);
        }
    }
    Ok(rows)
}

fn source_row(ctx: &ReadCtx<'_>, source: &Source, level: u32) -> Result<ReportRow> {
    // Takes the deal party of the document by its role (`settles`), as the journal does, not from a
    // field named `counterparty`.
    let party = match ctx.document_opt(&source.document)? {
        Some(doc) => deal_party_id(ctx.app(), &doc)?,
        None => None,
    };
    let counterparty = match party {
        Some(c) => ctx.repr(&c.to_string())?,
        None => String::new(),
    };
    let drill = Drill::document(source.document);
    Ok(ReportRow::new(level)
        .put(&LABEL, &ctx.repr(&source.document.to_string())?)
        .put(&COUNTERPARTY, &counterparty)
        .put(&EXACT_BASE, &source.base)
        .put(&EXACT_VAT, &source.vat)
        .drill_row(LABEL.key(), &[EXACT_BASE.key(), EXACT_VAT.key()], &drill))
}

impl Report for DeclarationLines {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("vat.declaration_lines", "Розшифровка декларації з ПДВ")
            .params(period_params())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = params_object(params)?;
        let p = Params(&p);
        let org = p.org()?;
        let (from, to) = p.range()?;
        let spans = returns_of_range(ctx, &org, from, to)?;
        let several = spans.len() > 1;
        let subtitle = match spans.as_slice() {
            [only] => format!("за {} (наказ № 21 у ред. наказу № 400)", only.label()),
            _ => format!(
                "за {} за звітними періодами (наказ № 21 у ред. наказу № 400)",
                period_subtitle(from, to)
            ),
        };
        let mut r = ReportResult::new(
            "Розшифровка декларації з ПДВ",
            subtitle,
            vec![
                LINE.column("Рядок"),
                LABEL.column("Зміст"),
                COUNTERPARTY.column("Контрагент"),
                BASE.column("Обсяг (колонка А), грн"),
                VAT.column("ПДВ (колонка Б), грн"),
                EXACT_BASE.column("Обсяг з копійками"),
                EXACT_VAT.column("ПДВ з копійками"),
            ],
        );
        if several {
            r.notice(Notice::new(
                VatReturnNotice::SeveralReturnPeriods,
                format!(
                    "Декларація з ПДВ подається за звітний період — календарний місяць, а ФОП, що обрав квартал, — за квартал (п. 202.1, 202.3 ПКУ): рядки показано окремо за кожен з {} звітних періодів. «До сплати» — сума рядків 18 усіх періодів, «До перенесення» — рядок 21 останнього",
                    spans.len()
                ),
            ));
        }
        let mut payable = Amount::ZERO;
        let mut refundable = Amount::ZERO;
        for span in spans {
            let decl = declaration::build(ctx, &org, span.key_month(), None)?;
            let rows = rows_of_return(ctx, &org, &span, &decl.lines, u32::from(several))?;
            // A period without lines gets no heading.
            if several && !rows.is_empty() {
                let heading = match span.kind() {
                    VatPeriodKind::Month if span.is_whole() => {
                        month_label(span.key_month().first_day())
                    }
                    VatPeriodKind::Month | VatPeriodKind::Quarter => span.label(),
                };
                r.rows.push(
                    ReportRow::new(0)
                        .style(RowStyle::Group)
                        .put(&LABEL, &heading),
                );
            }
            r.rows.extend(rows);
            payable += decl.payable;
            refundable = decl.refundable;
        }
        r.totals.put("payable", payable);
        r.totals.put("refundable", refundable);
        Ok(r)
    }
}
