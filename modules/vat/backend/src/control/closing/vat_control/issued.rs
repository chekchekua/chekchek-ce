//! The remarks of the closing step on the issued tax invoices and adjustments of the month: a
//! draft, the state of the registration in ЄРПН.

use chrono::NaiveDate;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::invoices::documents::TAX_INVOICE;
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::registers::erpn::penalty::penalty_forecast;
use crate::invoices::registers::erpn::simulator::final_registration_day;
use crate::invoices::registers::erpn::status_lines::{StatusLine, status_line};
use crate::invoices::registers::erpn::{self, ErpnStatus, Submission, Submitted};
use crate::model::rates::ua_date;
use crate::rules::notices::VatNotice;

/// The remarks on the issued documents `docs` of the month as of `today`, document by document.
pub(super) fn remarks(
    ctx: &ReadCtx<'_>,
    docs: &[Document],
    today: NaiveDate,
) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    for doc in docs {
        let issued = Issued {
            ctx,
            doc,
            submission: erpn::submission(ctx, &doc.id)?,
            today,
        };

        if doc.is_posted() {
            out.extend(issued.registration()?);
        } else {
            out.extend(issued.not_posted());
        }
    }
    Ok(out)
}

/// An issued tax invoice or adjustment with its state in ЄРПН.
struct Issued<'a> {
    ctx: &'a ReadCtx<'a>,
    doc: &'a Document,
    submission: Option<Submission>,
    today: NaiveDate,
}

impl Issued<'_> {
    fn is_invoice(&self) -> bool {
        self.doc.doc_type == TAX_INVOICE
    }

    /// «Податкова накладна ПН-000001 від 10.03.2026».
    fn name(&self) -> String {
        let what = if self.is_invoice() {
            "Податкова накладна"
        } else {
            "Розрахунок коригування"
        };
        format!("{what} {} від {}", self.doc.number, ua_date(self.doc.date))
    }

    fn link(&self) -> Link {
        Link::Document { id: self.doc.id }
    }

    /// The rule `vat.registered_is_posted` checks a document that ЄРПН holds and that is unposted.
    fn not_posted(&self) -> Option<Diagnostic> {
        if self
            .submission
            .as_ref()
            .is_some_and(|s| s.status.freezes_document())
        {
            return None;
        }

        Some(Diagnostic::from(
            Notice::new(
                VatNotice::InvoiceNotPosted,
                format!("{}: документ не проведено", self.name()),
            )
            .cause("Документ збережено як чернетку")
            .link(self.link()),
        ))
    }

    /// The tax invoice that an adjustment corrects.
    fn adjusted_invoice(&self) -> Result<Option<Id>> {
        Ok(self
            .doc
            .header
            .read(TaxAdjustmentHeader::F.tax_invoice)?
            .map(|invoice| invoice.id()))
    }

    /// The remark on the state of the registration in ЄРПН.
    fn registration(&self) -> Result<Option<Diagnostic>> {
        let line = status_line(self.ctx, self.doc, self.today)?;
        Ok(match line.status {
            ErpnStatus::Registered | ErpnStatus::AwaitingBuyer => None,
            ErpnStatus::Suspended => Some(self.suspended(line.reason.as_deref())),
            ErpnStatus::Rejected => Some(self.refused(&line)?),
            // The rule `vat.registration_in_term` checks a passed deadline.
            ErpnStatus::NotSubmitted if line.days_late > 0 => None,
            ErpnStatus::NotSubmitted => Some(self.pending(line.deadline)),
        })
    }

    fn suspended(&self, reason: Option<&str>) -> Diagnostic {
        let text = format!(
            "Реєстрацію документа {} від {} зупинено",
            self.doc.number,
            ua_date(self.doc.date)
        );
        Diagnostic::from(Notice::new(VatNotice::RegistrationSuspended, text))
            // saturate: a line without a reason gives no cause
            .cause(reason.unwrap_or_default())
            .link(self.link())
    }

    fn pending(&self, deadline: NaiveDate) -> Diagnostic {
        Diagnostic::from(
            Notice::new(
                VatNotice::RegistrationPending,
                format!(
                    "{} очікує реєстрації в ЄРПН до {}",
                    self.name(),
                    ua_date(deadline)
                ),
            )
            .link(self.link()),
        )
    }

    /// Квитанція про неприйняття: the document is not registered, the reason is in the receipt; it
    /// is corrected and submitted again within the deadline (ПКУ п. 201.10; Порядок ведення ЄРПН,
    /// ПКМУ від 29.12.2010 № 1246) (unverified: the item).
    fn refused(&self, line: &StatusLine) -> Result<Diagnostic> {
        let (last_day, max_days) = final_registration_day(self.ctx, self.doc)?;
        let cured = self.cured()?;

        let fix = match max_days {
            _ if cured.is_some() && self.today <= last_day => {
                "Подайте розрахунок коригування на реєстрацію повторно (Реєстр ПН, F7)".to_string()
            }
            Some(max_days) if self.today > last_day => format!(
                "Граничний строк реєстрації ({max_days} днів з дати складання) минув: повторно документ не подати"
            ),
            Some(_) | None if line.days_late > 0 => "Виправте документ і подайте його на реєстрацію повторно якнайшвидше: штраф зростає зі строком прострочення".to_string(),
            Some(_) | None => format!(
                "Виправте документ і подайте його на реєстрацію повторно до {}",
                ua_date(line.deadline)
            ),
        };
        let cause = self.cause_of_refusal(line, cured);

        let refused = if self.is_invoice() {
            "не прийнята"
        } else {
            "не прийнятий"
        };
        Ok(Diagnostic::from(
            Notice::new(
                VatNotice::RegistrationRefused,
                format!("{} {refused} до реєстрації в ЄРПН", self.name()),
            )
            .cause(format!("{cause}. {fix}"))
            .link(self.link()),
        ))
    }

    fn cause_of_refusal(&self, line: &StatusLine, cured: Option<String>) -> String {
        let Some(reason) = &line.reason else {
            return "Реєстр не прийняв документ: причину наведено в квитанції".to_string();
        };
        match (cured, &self.submission) {
            (Some(cured), Some(receipt)) => format!(
                "Квитанція від {}: {}. {cured}",
                ua_date(receipt.submitted_at),
                reason.trim_end_matches('.')
            ),
            (Some(cured), None) => format!("{reason}. {cured}"),
            (None, _) if line.days_late > 0 => format!(
                "{reason}. Строк реєстрації минув {} (прострочення {} дн.), {}",
                ua_date(line.deadline),
                line.days_late,
                penalty_forecast(line)
            ),
            (None, _) => reason.clone(),
        }
    }

    /// A receipt records a fact of its date: if an adjustment was rejected because its tax invoice
    /// was not registered, that stays in the receipt after the invoice is registered. The text says
    /// so instead of repeating it as the present state; `None` when the refusal still stands.
    fn cured(&self) -> Result<Option<String>> {
        if self.is_invoice() {
            return Ok(None);
        }
        let Some(invoice_id) = self.adjusted_invoice()? else {
            return Ok(None);
        };
        let (Some(invoice), Some(refusal)) =
            (erpn::submission(self.ctx, &invoice_id)?, &self.submission)
        else {
            return Ok(None);
        };
        let Some(registered) = invoice
            .registered_at
            .filter(|on| invoice.status == Submitted::Registered && *on >= refusal.submitted_at)
        else {
            return Ok(None);
        };

        let invoice = self.ctx.document(&invoice_id)?;
        Ok(Some(format!(
            "Податкову накладну {} від {} відтоді зареєстровано ({}): ця причина вже усунена",
            invoice.number,
            ua_date(invoice.date),
            ua_date(registered)
        )))
    }
}
