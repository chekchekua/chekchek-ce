//! Helpers shared by the documents of the module: the posted documents of a type (the error of
//! a table row is `TableId::row_error` of the invariants) and the balance of a debt.

use module_sdk_ledger::gl::SubcontoKey;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Currencies, FieldSet, Kind, Ref, TableId};

/// The rows of a table part of a form: `fill`, a notice or a command reads it as it is being typed.
/// A malformed value is blank here, because the generic check of the save names its field. A stored
/// document is read with [`Drafted::strict`](module_sdk_ledger::typed::Drafted::strict).
pub(crate) fn form_rows<T: FieldSet>(
    doc: &Document,
    table: TableId<T, impl Sized>,
) -> Vec<T::Draft> {
    // saturate(input): the rows of the form being typed; the save names a malformed field
    doc.table_draft(table).value
}

/// [`form_rows`] with the currencies of the amounts.
pub(crate) fn form_rows_in<T: FieldSet>(
    doc: &Document,
    table: TableId<T, impl Sized>,
    currencies: &Currencies<'_>,
) -> Vec<T::Draft> {
    // saturate(input): the rows of the form with their currencies; the save names a malformed field
    doc.table_draft_in(table, currencies).value
}

/// The header of a form, read as [`form_rows`] does.
pub(crate) fn form_header<T: FieldSet>(doc: &Document) -> T::Draft {
    // saturate(input): the header of the form being typed; the save names a malformed field
    T::read_draft(&doc.header).value
}

/// [`form_header`] with the currencies of the amounts.
pub(crate) fn form_header_in<T: FieldSet>(doc: &Document, currencies: &Currencies<'_>) -> T::Draft {
    // saturate(input): the header of the form with its currencies; the save names a malformed field
    T::read_draft_in(&doc.header, currencies).value
}

/// Posted documents of a type of the organization dated `..=to`, newest first.
pub(crate) fn posted(
    ctx: &ReadCtx<'_>,
    org: &Id,
    doc_type: &str,
    to: Date,
) -> Result<Vec<Document>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![doc_type.to_string()]),
        to: Some(to),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let mut docs = docs;
    docs.sort_by_key(|d| std::cmp::Reverse(d.moment()));
    Ok(docs)
}

/// The debit less the credit of the account of a row by its counterparty (and contract) on `at`.
///
/// The counterparty is the first subconto of the debt accounts (36, 37, 63, 68, per the chart), so
/// the balance is a read of one object of the account ([`SubcontoKey`]). An account whose first
/// subconto is not the counterparty has no such debt, so the balance is zero.
pub(crate) fn debt_balance(
    ctx: &dyn BoundedReads,
    org: &Id,
    account: Option<&Account>,
    counterparty: Option<Ref<Counterparty>>,
    contract: Option<Ref<Contract>>,
    at: MomentBound,
) -> Result<Amount> {
    let (Some(account), Some(cp)) = (account, counterparty) else {
        return Ok(Amount::ZERO);
    };
    let Some(a) = ctx.account(account.code())? else {
        return Ok(Amount::ZERO);
    };
    if a.subconto_index(Counterparty::CODE) != Some(0) {
        return Ok(Amount::ZERO);
    }
    let mut key = SubcontoKey::new(account.code(), cp.id());
    match (contract, a.subconto_index(Contract::CODE)) {
        (Some(c), Some(1)) => key = key.sub2(c.id()),
        (Some(c), Some(2)) => key = key.sub3(c.id()),
        _ => {}
    }
    ctx.account_net_of(org, &key, at)
}
