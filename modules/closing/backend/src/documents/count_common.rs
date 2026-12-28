//! What the counts of the money and of the settlements share with the protocol of the commission:
//! the order that starts a count (Положення про інвентаризацію активів та зобов'язань, наказ Мінфіну
//! від 02.09.2014 № 879, розд. II п. 1, https://zakon.rada.gov.ua/laws/show/z1365-14), the opening
//! of the act and the signatures under it.

use module_sdk_ledger::fx;
use module_sdk_ledger::kernel::{CurAmount, format_date_ua};
use module_sdk_ledger::people::CommissionMember;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::commission;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::DocFields;

/// The order of the head to count.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CountOrder {
    #[field(
        label = "Номер наказу про інвентаризацію",
        hint = "Розпорядчий документ керівника про інвентаризацію (Положення № 879, розд. II п. 1)",
        facet = "Підстава"
    )]
    pub order_number: Option<String>,
    #[field(label = "Дата наказу", facet = "Підстава")]
    pub order_date: Option<Date>,
}

impl CountOrderDraft {
    /// «наказом № 15-І від 20.12.2026»; empty without a number (the form leaves a place for it).
    fn in_words(&self) -> String {
        let Some(number) = self
            .order_number
            .as_deref()
            .filter(|n| !n.trim().is_empty())
        else {
            return String::new();
        };
        match self.order_date {
            Some(date) => format!("наказом № {number} від {}", format_date_ua(date)),
            None => format!("наказом № {number}"),
        }
    }
}

/// Opens an act that nobody answers for materially: «Комісія у складі: …, призначена наказом …,
/// {what}», and signs it by the commission.
pub(crate) fn opened(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    sheet: &mut Sheet,
    order: &CountOrderDraft,
    rows: &[CommissionMember],
    what: &str,
) -> Result<()> {
    let members = commission::members_of(ctx, rows, doc.date)?;
    let order = order.in_words();
    sheet
        .text(format!(
            "{}, {what}",
            commission::convened(&members, &order)
        ))
        .commission(&members);
    Ok(())
}

/// The order as the opening of an act with a materially responsible person takes it.
pub(crate) fn order_text(order: &CountOrderDraft) -> String {
    order.in_words()
}

/// `sum` in hryvnias at the NBU rate in force on `date` (Положення № 879, розд. III п. 6.1: the
/// rate at the start of the day of the count); `None` when the rate is not loaded.
pub(crate) fn in_hryvnias(
    ctx: &dyn BoundedReads,
    sum: CurAmount,
    date: Date,
) -> Result<Option<Amount>> {
    if fx::fx_rate_on(ctx, sum.currency(), date)?.is_none() {
        return Ok(None);
    }
    ctx.to_uah(sum.currency().as_str(), sum.amount(), date)
        .map(Some)
}

/// What a comparison found, both not negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Difference {
    pub surplus: Amount,
    pub shortage: Amount,
}

impl Difference {
    /// The actual balance against the balance on the books.
    pub(crate) fn of(actual: Amount, book: Amount) -> Self {
        Difference {
            surplus: (actual - book).max_of(Amount::ZERO),
            shortage: (book - actual).max_of(Amount::ZERO),
        }
    }
}

/// The posted counts of a type dated `from..=to`, the earliest first.
pub(crate) fn posted_within(
    ctx: &dyn PostingReads,
    org: &Id,
    doc_type: &str,
    from: Date,
    to: Date,
) -> Result<Vec<Document>> {
    let mut docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_type.to_string()]),
        from: Some(from),
        to: Some(to),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    docs.sort_by_key(Document::moment);
    Ok(docs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().expect("amount")
    }

    #[test]
    fn a_difference_is_a_surplus_or_a_shortage_never_negative() {
        let got = Difference::of(a("12150"), a("12000"));
        assert_eq!((got.surplus, got.shortage), (a("150"), Amount::ZERO));
        let got = Difference::of(a("4700"), a("5000"));
        assert_eq!((got.surplus, got.shortage), (Amount::ZERO, a("300")));
        let got = Difference::of(a("10"), a("10"));
        assert_eq!((got.surplus, got.shortage), (Amount::ZERO, Amount::ZERO));
    }
}
