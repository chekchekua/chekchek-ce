//! Periodic information register `fop.opening_income` «Єдиний податок: дохід року до початку
//! обліку»: the income of «Вступні дані єдиного податку», which is a part of the limit of the year
//! (п. 291.4 ПКУ). The document writes it once its posting or withdrawal is done; the calculator
//! `fop.income` takes the income from the document, and the change of the record makes it divide the
//! receipts by the limit again.

use module_sdk_ledger::document::Event;
use module_sdk_ledger::info::InfoSource;
use module_sdk_ledger::info_meta::InfoRegisterDef;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, InfoRecordValue, RegisterRecord};

use crate::queries::opening;

/// The income of the year before the start of accounting: dims `[document]`, value `{income}`.
#[derive(RegisterRecord, Debug, Clone, PartialEq)]
#[register(
    code = "fop.opening_income",
    label = "Єдиний податок: дохід року до початку обліку",
    info, overlap = exclusive, class = closing_input,
    org_scoped
)]
pub struct OpeningIncomeRecord {
    #[dim(label = "Документ")]
    pub doc: AnyDocRef,
    #[value(label = "Дохід")]
    pub income: Amount,
}

pub fn def() -> InfoRegisterDef {
    OpeningIncomeRecord::info_def()
}

/// Writes the income of the posted document `doc`, or takes it away once the document is withdrawn.
pub(crate) fn follow(tx: &mut WriteCtx<'_>, doc: &Document, event: Event) -> Result<()> {
    let posted = match event {
        Event::Created => return Ok(()),
        Event::Posted => true,
        Event::Unposted | Event::Deleted => false,
    };
    let year = Year::of(doc.date);
    let income = match posted {
        true => opening::read(doc)?.income_between(year.first_day(), year.last_day()),
        false => Amount::ZERO,
    };
    let record = OpeningIncomeRecord {
        doc: AnyDocRef(doc.id),
        income,
    };
    let dims: Vec<String> = record.dims().into_iter().flatten().collect();
    let dims: Vec<&str> = dims.iter().map(String::as_str).collect();
    let recorder = posted.then_some(AnyDocRef(doc.id));
    let register = OpeningIncomeRecord::CODE;
    tx.set_info(
        register,
        Some(&doc.org),
        doc.date,
        &dims,
        record.value(),
        recorder,
    )?;
    if !posted {
        // The withdrawal removed the record while the document was still posted: the write above
        // makes the book count again now that it is not, and nothing is left of it.
        tx.delete_info_records(register, Some(&doc.org), doc.date, InfoSource::Manual)?;
    }
    Ok(())
}
