//! Helpers shared by several of the module's print forms: the templates' common blocks
//! (`templates/cash.typ`, imported as `/cash.typ`), dates and amounts in the cash forms' notation,
//! and the employee, cashier and bank account as printed.

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::kernel::{PrescribedBlank, SignatoryName};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format};

/// Shared blocks of the module's templates (`#import "/cash.typ": *`).
pub(crate) const CASH_TYP: &str = include_str!("../../templates/cash.typ");

/// The date as written in official cash forms: `«15» березня 2026 року`.
pub(crate) fn date_quoted(d: NaiveDate) -> String {
    format!(
        "«{:02}» {} {} року",
        d.day(),
        format::month_genitive(d.month()),
        d.year()
    )
}

/// The signatures of the payer on a bank form, `[caption, name]`: «Керівник» and «Головний
/// бухгалтер» of a legal entity; an entrepreneur signs as «Фізична особа — підприємець», with an
/// accountant only if the card of the organization names one (ЦКУ ст. 50 ч. 1: a natural person has
/// no head).
pub(crate) fn account_signatures(org: &Party) -> Vec<[String; 2]> {
    let head = if data::is_entrepreneur(org) {
        data::head_position(org)
    } else {
        "Керівник"
    };
    let mut out = vec![[head.to_string(), org.director_name.to_string()]];
    if let Some(a) = data::Signature::accountant("", org) {
        out.push([a.position, a.name.to_string()]);
    }
    out
}

/// An amount split into the whole units and the hundredths: `1 200,50` → (`1 200`, `50`).
pub(crate) fn amount_parts(a: Amount) -> (String, String) {
    let s = format::amount(a);
    match s.split_once(',') {
        Some((units, cents)) => (units.to_string(), cents.to_string()),
        None => (s, "00".to_string()),
    }
}

/// The document a form prints, or an internal error for a report target.
pub(crate) fn expect_document<'a>(input: PrintInput<'a>, title: &str) -> Result<&'a Document> {
    match input {
        PrintInput::Document(doc) => Ok(doc),
        PrintInput::Report { .. } | PrintInput::CatalogItem(_) => {
            Err(Error::internal(format!("«{title}» друкується з документа")))
        }
    }
}

/// An employee as printed: full name, РНОКПП and position.
#[derive(Debug, Clone, Default)]
pub(crate) struct Person {
    pub name: String,
    pub rnokpp: String,
    pub position: String,
}

/// The employee referenced by `field` of the header (empty when the field is empty).
pub(crate) fn employee(
    ctx: &PrintCtx<'_>,
    employee: Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Employee>>,
) -> Result<Person> {
    let Some(employee) = employee else {
        return Ok(Person::default());
    };
    let item = ctx.catalog_item(&employee.id())?;
    // saturate: a person without a position prints blank
    let position = module_sdk_ledger::people::position_of(ctx, &item)?.unwrap_or_default();
    let card = item
        .data_draft::<module_sdk_ledger::people::EmployeeData>()
        .strict()?;
    // saturate: an employee without РНОКПП prints blank
    let rnokpp = card.rnokpp.unwrap_or_default();
    Ok(Person {
        name: item.name.clone(),
        rnokpp,
        position,
    })
}

/// The cashier of a cash desk (the catalog's `cashier` field, an employee record) under the
/// signatures of the cash orders and the cash book on `on`. The name comes from the person card in
/// the format of the forms of Положення № 148, «Прізвище І. П.» ([`PrescribedBlank::NbuCash`]);
/// blank if there is no cashier.
pub(crate) fn cashier(ctx: &PrintCtx<'_>, desk: &Id, on: NaiveDate) -> Result<SignatoryName> {
    let item = ctx.catalog_item(desk)?;
    Ok(
        match module_sdk_ledger::cash::desk_cashier(ctx, &item, on)? {
            Some(s) => SignatoryName::on_blank(&s.full(), PrescribedBlank::NbuCash),
            None => SignatoryName::BLANK,
        },
    )
}

/// Details of an organization's bank account: (IBAN, bank name, МФО).
pub(crate) fn bank_account(ctx: &PrintCtx<'_>, id: &Id) -> Result<(String, String, String)> {
    let item = ctx.catalog_item(id)?;
    let card = item
        .data_draft::<module_sdk_ledger::cash::BankAccountData>()
        .strict()?;
    // saturate: an account without an IBAN prints blank
    let iban = card.iban.unwrap_or_default();
    // A detail missing from the card comes from the IBAN (its МФО) and the directory of banks; for
    // an unknown bank it prints blank, to be filled in by hand.
    let mfo = match card.bank_code.filter(|m| !m.is_empty()) {
        Some(m) => m,
        // saturate: if the IBAN has no МФО, the print leaves it blank to fill in by hand (above)
        None => module_sdk_ledger::print::iban_mfo(&iban).unwrap_or_default(),
    };
    let bank = match card.bank_name.filter(|b| !b.is_empty()) {
        Some(b) => b,
        None => module_sdk_ledger::print::bank_by_mfo(ctx, &mfo)?
            // saturate: a bank unknown by its MFO prints blank, to fill in by hand
            .unwrap_or_default(),
    };
    Ok((iban, bank, mfo))
}

/// The first non-empty string.
pub(crate) fn first_of<const N: usize>(values: [String; N]) -> String {
    values
        .into_iter()
        .find(|s| !s.trim().is_empty())
        // saturate: a value kind that the list does not have prints blank
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_dates_and_amount_parts() {
        let d = NaiveDate::from_ymd_opt(2026, 3, 5).unwrap();
        assert_eq!(date_quoted(d), "«05» березня 2026 року");
        let a = |s: &str| s.parse::<Amount>().unwrap();
        assert_eq!(
            amount_parts(a("1200.5")),
            ("1 200".to_string(), "50".to_string())
        );
        assert_eq!(amount_parts(a("0")), ("0".to_string(), "00".to_string()));
        assert_eq!(first_of(["".into(), " ".into(), "Б".into()]), "Б");
    }
}
