//! Checks of the step `vat.control` for the special events and the corrections of the return that
//! are not rules of the registry: the terms of incoming decreases, a filed month whose books
//! changed.

use crate::invoices::documents::incoming_tax_adjustment::IncomingTaxAdjustmentHeader;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::{ReturnOfMonth, vat_return_of_month};
use module_sdk_ledger::typed::TypedRow;

use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{INCOMING_ADJUSTMENT, TAX_INVOICE, open_amount};
use crate::invoices::queries::first_event::{self, Direction, Step};
use crate::invoices::queries::named_goods;
use crate::model::rates::{money, ua_date};
use crate::model::reasons::ReasonType;
use crate::rules::notices::VatNotice;
use crate::vat_return::queries::declaration;
use crate::vat_return::queries::filed::Filed;
use module_sdk_ledger::notice::Notice;

/// The books of a filed month differ from its filed revision:
/// a clarifying calculation is needed (п. 50.1 ПКУ).
pub(super) fn filed_differs(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    let filed = Filed::load(ctx, org, None)?;
    let Some(rev) = filed.latest(period) else {
        return Ok(Vec::new());
    };
    // A month inside another return has none of its own to compare: the return of the first period
    // says what to do about a file of the month of the registration.
    if !matches!(
        vat_return_of_month(ctx, org, period)?,
        ReturnOfMonth::Return(_)
    ) {
        return Ok(Vec::new());
    }
    let m = declaration::month(
        ctx,
        org,
        period,
        &filed,
        &declaration::MonthInput::default(),
    )?;
    let lines = declaration::lines_of(&m.figures, &m.totals);
    let diff = declaration::diff_of(rev, &lines)?;
    if diff.is_empty() {
        return Ok(Vec::new());
    }
    // Shows the first [`SHOWN`] changed lines with the filed and the computed value, not only one,
    // so the accountant sees the scale of the difference.
    const SHOWN: usize = 6;
    let plain = crate::vat_return::documents::vat_correction::whole;
    let mut lines: Vec<String> = diff
        .iter()
        .take(SHOWN)
        .map(|d| {
            if d.vat_before == d.vat_after {
                format!(
                    "{} (обсяг): подано {}, за даними {}",
                    d.code,
                    plain(d.base_before),
                    plain(d.base_after)
                )
            } else {
                format!(
                    "{}: подано {}, за даними {}",
                    d.code,
                    plain(d.vat_before),
                    plain(d.vat_after)
                )
            }
        })
        .collect();
    if diff.len() > SHOWN {
        lines.push(format!("ще {} рядк.", diff.len().saturating_sub(SHOWN)));
    }
    Ok(vec![Diagnostic::from(
        Notice::new(
            VatNotice::FiledDiffers,
            format!(
                "Дані обліку за {} відрізняються від поданої декларації ({})",
                period.label_ua(),
                lines.join("; ")
            ),
        )
        .cause(format!(
            "Після подання {} змінено документи періоду або облікову політику, що діє в ньому",
            crate::model::rates::ua_date(rev.submission.d_fill)
        )),
    )])
}

/// The tax invoices on advances and on the shipments that used them up in the month name other
/// quantities than were supplied ([`named_goods`]).
pub(super) fn goods_not_supplied(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    let end = MomentBound::end_of_day(period.last_day());
    let of_month = |run: &[&Step]| {
        let last = run.last();
        last.is_some_and(|s| period.contains(s.group.moment.date))
    };
    let mut out = Vec::new();
    for (key, events) in first_event::load(ctx, org, Direction::Out, end, None)? {
        let steps = first_event::walk(events);
        for found in named_goods::differences(ctx, org, key, &steps, None, of_month)? {
            let notice = Notice::new(VatNotice::InvoicedGoodsDiffer, found.message(ctx)?);
            let link = found.invoices.first().map(|d| Link::Document { id: d.id });
            out.push(match link {
                Some(link) => Diagnostic::from(notice.link(link)),
                None => Diagnostic::from(notice),
            });
        }
    }
    Ok(out)
}

/// The posted tax invoices «на себе» among `docs` that hold more than the credit of the payables
/// written off in the month: drawn up by a rule changed since, or by hand.
pub(super) fn self_invoices_over_write_off(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    docs: &[Document],
) -> Result<Vec<Diagnostic>> {
    use declaration::{line15::self_invoice_parts, write_off};
    let written_off = write_off::of_period(ctx, org, period)?;
    if written_off.is_empty() {
        return Ok(Vec::new());
    }
    let parts = self_invoice_parts(ctx, org, period)?;
    let h = TaxInvoiceHeader::F;
    let mut out = Vec::new();
    for doc in docs {
        if !doc.is_posted() || doc.doc_type != TAX_INVOICE {
            continue;
        }
        let sources = doc.header.read_or_default(h.source_documents)?;
        let of = |recorder: Id| sources.iter().any(|s| s.id() == recorder);
        if doc.header.read(h.reason_type)? != Some(ReasonType::NonBusinessUse)
            || !written_off.iter().any(|w| of(w.recorder))
        {
            continue;
        }
        let due = parts
            .iter()
            .filter(|(_, p)| of(p.recorder))
            .fold(Amount::ZERO, |sum, (_, p)| sum + p.base + p.vat);
        out.extend(surplus_of(ctx, doc, due)?);
    }
    Ok(out)
}

/// The remark on the tax invoice «на себе» `doc` that holds more than `due`.
fn surplus_of(ctx: &ReadCtx<'_>, doc: &Document, due: Amount) -> Result<Option<Diagnostic>> {
    let stated = open_amount(ctx, doc, None)?;
    // The rounding of the rows, some kopecks, is no surplus.
    if stated - due <= Amount::from_scaled(100) {
        return Ok(None);
    }
    let text = format!(
        "ПН «на себе» {} від {} за списаним боргом складено на {} з ПДВ, а належить {}",
        doc.number,
        ua_date(doc.date),
        money(stated),
        money(due)
    );
    Ok(Some(
        Diagnostic::from(Notice::new(VatNotice::SelfInvoiceExceedsWriteOff, text))
            .link(module_sdk_ledger::Link::Document { id: doc.id }),
    ))
}

/// Posted documents of a type of a period (not deleted).
fn posted_of(ctx: &ReadCtx<'_>, org: &Id, period: Period, doc_type: &str) -> Result<Vec<Document>> {
    if ctx.app().document_meta(doc_type).is_none() {
        return Ok(Vec::new());
    }
    ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_type.into()]),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })
}

/// Formats the buyer's term and the norm of the version it is read from, for example « протягом 18
/// календарних днів з дня отримання (ПКУ п. 89 підрозд. 2 розд. XX абз. 4)» (under martial law
/// п. 89 абз. 4, 18 days, not п. 201.10). Returns nothing without a term.
fn buyer_term(days: Option<i64>, basis: Option<&str>) -> String {
    match (days, basis) {
        (Some(n), Some(b)) => format!(" протягом {n} календарних днів з дня отримання ({b})"),
        (Some(n), None) => format!(" протягом {n} календарних днів з дня отримання"),
        (None, _) => String::new(),
    }
}

/// Controls that are not rules: the terms of incoming decreases. The Z-reports, the special events,
/// the services of nonresidents and the payment of VAT from the СЕА account are rules of the
/// registry (`crate::control::rules`).
pub(super) fn control_diagnostics(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    // incoming decreases registered late
    for d in posted_of(ctx, org, period, INCOMING_ADJUSTMENT)? {
        if let Some(t) = crate::invoices::documents::incoming_deadline(ctx, &d)?
            && t.days_late > 0
        {
            out.push(
                Diagnostic::from(Notice::new(VatNotice::IncomingAdjustmentLate, format!(
                        "Вхідний РК № {} отримано {}, зареєстровано {}: строк реєстрації {} порушено на {} дн.",
                        d.header
                            .read_or_default(IncomingTaxAdjustmentHeader::F.supplier_number)?,
                        ua_date(t.received),
                        ua_date(t.registered),
                        ua_date(t.deadline),
                        t.days_late
                    ),
                )
                .cause(format!(
                    "РК на зменшення реєструє отримувач (п. 192.1 абз. 5 ПКУ){}; {}: {}",
                    buyer_term(t.days, t.deadline_basis.as_deref()),
                    match t.penalty_basis.as_deref() {
                        Some(b) => format!("штраф за {b}"),
                        None => "штраф".to_string(),
                    },
                    money(t.penalty)
                ))
                .link(Link::Document { id: d.id })),
            );
        }
    }
    Ok(out)
}
