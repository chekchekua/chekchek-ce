//! Helpers shared by the money documents of the module: the check that enough money is available
//! before posting, the fields of a bank statement line, balance previews and the subconto of a
//! payment's accounts.
//!
//! The shared concepts are services of the core: a money holder and the movement of `cash` are in
//! [`module_sdk_ledger::cash`] (`Holder`, `HolderKind`, `CashMove`); an amount in two currencies is
//! [`engine::fx::Money`]; the side of settlements, the split of a payment into the debt and the
//! advance and the `settlements` movement are in [`module_sdk_ledger::settlements`]; the movement
//! of
//! `accountable` is in [`module_sdk_ledger::accountable`].

use module_sdk_ledger::cash::{CashRecord, Holder, HolderKind};
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::RegKey;
use module_sdk_ledger::typed::{AnyDocRef, Kind, Ref};

/// A text in a sentence: «Аванс від покупця» → «аванс від покупця».
pub(crate) fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(c) => c.to_lowercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Adds the card's name to an error in a card field that a document reads strictly (a value outside
/// its list or a malformed one): «У картці контрагента «…» поле «Вид»: недопустиме значення «…»».
/// The accountant posting the document then sees which card to fix. `card` is the catalog name in
/// the genitive («контрагента», «договору»). Any other error is returned unchanged.
pub(crate) fn in_card(card: &str, name: &str, e: Error) -> Error {
    let Error::Validation { messages } = e else {
        return e;
    };
    Error::Validation {
        messages: messages
            .into_iter()
            .map(|mut m| {
                m.message = format!("У картці {card} «{name}» {}", lower_first(&m.message));
                m
            })
            .collect(),
    }
}

/// The item of the catalog `K` seeded with `code` (`module_sdk_ledger::seeding::seeded`), typed.
pub fn seeded_ref<K: Kind>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    code: &str,
) -> Result<Option<Ref<K>>> {
    Ok(seeded(ctx, K::CODE, code)?.map(Ref::new))
}

/// The subconto of the money account of `holder`: the holder and the cash-flow item. An item that
/// is not seeded and not chosen stays blank in the entry.
pub(crate) fn holder_subs(holder: &Holder, item: Option<impl ToString>) -> [String; 2] {
    let item = match item {
        Some(item) => item.to_string(),
        None => String::new(),
    };
    [holder.id.to_string(), item]
}

/// Checks before posting that an outflow does not overdraw the holder. The engine runs the same
/// check after posting (and names the account too); checking here adds the balance and the amount
/// being written off to the message.
pub fn check_available(ctx: &PostingCtx<'_>, holder: &Holder, outflow: Amount) -> Result<()> {
    if !outflow.is_positive() {
        return Ok(());
    }
    let before = ctx
        .balance_total(module_sdk_ledger::cash::REGISTER, &holder.cash_filter())?
        .amount(CashRecord::F.cur_amount.name())?;
    let after = before - outflow;
    let dims = holder.control_dims();
    // A bank account with «Овердрафт» may go as low as minus its limit (the same floor as the
    // engine's check after posting, `module_sdk_ledger::cash::overdraft_floor`).
    let floor = Amount::from_scaled(module_sdk_ledger::cash::overdraft_floor(
        ctx,
        &ctx.org(),
        &dims,
    )?);
    if after >= floor {
        return Ok(());
    }
    let overdraft = if floor.is_negative() {
        format!(
            "; допустимий від'ємний залишок (овердрафт) — до −{}",
            kernel::format_amount_ua(-floor)
        )
    } else {
        String::new()
    };
    Err(Error::InsufficientStock {
        register: "cash".into(),
        register_label: "Грошові кошти".into(),
        shortages: vec![module_sdk_ledger::Shortage {
            key: format!(
                "{} «{}» (залишок {} {}, списується {}){overdraft}",
                holder.kind.label(),
                holder.name,
                kernel::format_amount_ua(before),
                holder.currency,
                kernel::format_amount_ua(outflow)
            ),
            resource: "Сума у валюті рахунку".into(),
            balance: after.to_string(),
            balance_text: kernel::format_amount_ua(after),
            dims,
            document: None,
        }],
    })
}

/// Header fields that identify one bank statement line or one bank payment order. A copy of
/// a document (`doc.copy`) is a new payment, so they are not copied.
pub const STATEMENT_LINE_FIELDS: &[&str] = &["importKey", "extNumber"];

/// `DocumentType::on_copy` of the money documents: drops [`STATEMENT_LINE_FIELDS`].
pub fn clear_statement_line_fields(doc: &mut Document) {
    for f in STATEMENT_LINE_FIELDS {
        doc.header.remove(*f);
    }
}

/// A register balance for a filter at a bound, excluding the movements of `exclude` that fall
/// within the bound. `recalc` uses it to preview posting results (posting itself reads through
/// `PostingCtx`, which already excludes the document).
pub fn balance_excluding(
    ctx: &dyn module_sdk_ledger::PostingReads,
    register: &str,
    org: &Id,
    at: MomentBound,
    filter: &DimFilter,
    exclude: AnyDocRef,
) -> Result<RegRow> {
    ctx.balance_total_excluding(register, org, at, filter, &Exclude::recorder(exclude.id()))
}

/// [`balance_excluding`] for the key of the filter, with its first dimension fixed (the
/// counterparty of the settlements): the form preview reads one key, not the whole register. A
/// filter without the first dimension is an internal error.
pub fn key_balance_excluding(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    register: &str,
    org: &Id,
    at: MomentBound,
    filter: &DimFilter,
    exclude: AnyDocRef,
) -> Result<RegRow> {
    let def = ctx.app().register_def(register)?;
    let key = RegKey::from_filter(def, filter).ok_or_else(|| {
        Error::internal(format!(
            "залишок регістру «{register}» у формі читається лише за ключем (перший вимір)"
        ))
    })?;
    ctx.key_balance_total_excluding(register, org, at, &key, &Exclude::recorder(exclude.id()))
}

/// The bound a draft would be posted at: before its own moment when it already has a place on
/// the timeline, otherwise the end of its date (a new document gets the next sequence number).
pub fn preview_bound(doc: &Document) -> MomentBound {
    if doc.seq == 0 {
        MomentBound::end_of_day(doc.date)
    } else {
        MomentBound::Before(doc.moment())
    }
}

/// Id of a seeded catalog item by code, when it exists (the core's lookup).
pub use module_sdk_ledger::seeding::seeded;

/// Shows the currency of the foreign account or cash desk chosen in `field` under the field: the
/// name of an account does not tell it, and the amount of the document is in this currency.
pub fn show_currency(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    field: &str,
    kind: HolderKind,
    holder: Option<Id>,
    out: &mut DocView,
) -> Result<()> {
    let Some(card) = holder
        .map(|h| ctx.catalog_item_opt(&h))
        .transpose()?
        .flatten()
    else {
        return Ok(());
    };
    let currency = module_sdk_ledger::fx::currency_of(ctx, &card)?;
    if !module_sdk_ledger::fx::is_foreign(&currency) {
        return Ok(());
    }
    let what = match kind {
        HolderKind::Bank => "рахунку",
        HolderKind::Cash => "каси",
    };
    out.state(
        field,
        FieldState::default().with_hint(format!("Валюта {what} — {currency}")),
    );
    Ok(())
}
