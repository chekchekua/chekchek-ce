//! `cash.bankStatement.import`: creates a draft document for every new recognized line of the
//! statement (posted if `post` is set) and, with `createCounterparties`, a counterparty for an
//! unknown ЄДРПОУ / РНОКПП code. Lines imported before are skipped with a link to their document.

use module_sdk_ledger::cash::Holder;
use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Messages;

use module_sdk_ledger::core_catalogs::{
    CounterpartyData, CounterpartyKind, PartyOfFile, counterparty_of_file,
};
use module_sdk_ledger::typed::{Kind, Link, Ref, TypedRow};

use crate::documents::currency_purchase::model::{CurrencyPurchase, CurrencyPurchaseHeader};
use crate::documents::money_common::MoneyDocSpec;
use crate::documents::money_common::model::BankRequisites;
use crate::documents::money_common::shared::{BankAmount, MoneyShared, PaymentRate};
use crate::documents::{BANK_PAYMENT, BANK_RECEIPT, money_spec};
use crate::model::ops::Direction;
use crate::statement::analysis::{AnalyzedLine, StatementParams, analyze};
use crate::statement::matcher::{KnownParty, LineMatch, Lookup};
use crate::statement::output::{StatementImported, line_notice};
use crate::statement::parser;

/// The counterparty of a statement line that no card matches (`createCounterparties`): its card is
/// created ([`counterparty_of_file`]). `Ok(Err(why))` if there is none: the line is then imported
/// without it (to be chosen by hand) and the reason goes to the errors of the import. A database
/// failure is the error of the call.
fn create_counterparty(
    ctx: &mut WriteCtx<'_>,
    party: &parser::Party,
) -> Result<std::result::Result<PartyCard, String>> {
    let code = party.code.trim();
    let name = party.name.trim().to_string();
    let digits = code.chars().all(|c| c.is_ascii_digit());
    let kind = match code.len() {
        8 if digits => CounterpartyKind::Legal,
        10 if digits => CounterpartyKind::Fop,
        _ => {
            return Ok(Err(format!(
                "Контрагента не створено: у рядку немає коду ЄДРПОУ (8 цифр) чи РНОКПП (10 цифр){} — оберіть контрагента вручну",
                if code.is_empty() {
                    String::new()
                } else {
                    format!(", а є «{code}»")
                }
            )));
        }
    };
    if name.is_empty() {
        return Ok(Err(format!(
            "Контрагента з кодом {code} не створено: у рядку немає найменування — оберіть контрагента вручну"
        )));
    }
    let f = CounterpartyData::F;
    let mut data = Row::new();
    data.write(f.kind, kind);
    data.write(f.edrpou, code.to_string());
    data.write(f.full_name, name.clone());
    // A wrong IBAN of the statement is not written into the card (`Party::account`).
    if let Some(account) = party.account() {
        data.write(f.iban, account.iban().as_str().to_string());
    }
    Ok(match counterparty_of_file(ctx, &name, data)? {
        PartyOfFile::Created(card) => Ok(PartyCard {
            id: card.id,
            name: card.name,
            created: true,
        }),
        PartyOfFile::Found(card) => Ok(PartyCard {
            id: card.id,
            name: card.name,
            created: false,
        }),
        // The checks of the card reject it: the line stays without a counterparty.
        PartyOfFile::Refused(e) => Err(format!(
            "Контрагента «{name}» (код {code}) не створено: {e} — оберіть контрагента вручну"
        )),
    })
}

/// The card of the other party of a line, created now or found by its code.
struct PartyCard {
    id: Id,
    name: String,
    created: bool,
}

/// The counterparties the import created and the lines it could not do it for.
#[derive(Default)]
struct NewParties {
    created: Vec<Id>,
    errors: Vec<FieldError>,
}

/// Recognizes again the line `line` of an unknown party (`createCounterparties`): an earlier line
/// may have created the card of the same party. If there is still none, the card is created and the
/// line is matched with it. `None` leaves the line without a counterparty.
fn recognize_new_party(
    ctx: &mut WriteCtx<'_>,
    lookup: &mut Lookup,
    line: &AnalyzedLine,
    dir: Direction,
    parties: &mut NewParties,
) -> Result<Option<LineMatch>> {
    let again = lookup.recognize(&ctx.read(), &line.doc, dir)?;
    if again.kind != "unknown" {
        return Ok(Some(again));
    }

    let party = line.other();
    let card = match create_counterparty(ctx, party)? {
        Ok(card) => card,
        Err(why) => {
            parties.errors.push(line_notice(line.doc.index, None, why)?);
            return Ok(None);
        }
    };
    lookup.remember_counterparty(card.id, &card.name, party);
    let known = KnownParty {
        id: card.id,
        name: &card.name,
        how: "за кодом ЄДРПОУ/РНОКПП",
    };
    let purpose = line.doc.purpose.to_lowercase();
    let mut found = lookup.counterparty_match(&ctx.read(), &line.doc, dir, known, &purpose)?;
    found.vat_rate = again.vat_rate;
    if card.created {
        parties.created.push(card.id);
        found.created_counterparty = true;
        found.confidence = found.confidence.min(50);
        found.reason = format!(
            "Створено нового контрагента «{}»; {}",
            card.name, found.reason
        );
    }
    Ok(Some(found))
}

fn fill_draft(
    doc: &mut Document,
    line: &AnalyzedLine,
    m: &LineMatch,
    holder: &Holder,
    spec: Option<&MoneyDocSpec>,
) {
    let h = &mut doc.header;
    let other = line.other();
    let f = MoneyShared::F;
    let req = BankRequisites::F;
    if m.doc_type == CurrencyPurchase::CODE {
        let c = CurrencyPurchaseHeader::F;
        h.write(c.bank_account, Ref::new(holder.id));
        h.write(c.uah_amount, line.doc.amount);
    } else {
        // A bank receipt or payment: the account of the line (the amount in its currency).
        let b = BankAmount::F;
        // saturate: a line without its own account belongs to the account of the statement
        h.write(b.bank_account, Ref::new(m.holder.unwrap_or(holder.id)));
        if let (Some(op), Some(spec)) = (m.operation, spec) {
            spec.set_op(doc, op);
        }
        let h = &mut doc.header;
        // The line's amount in the account's currency
        // saturate: an account without a currency is a hryvnia account.
        let currency = holder.currency_code().unwrap_or(kernel::Currency::UAH);
        h.write_cur(b.amount, kernel::CurAmount::new(line.doc.amount, currency));
        if let Some(id) = m.counterparty {
            h.write(f.counterparty, Ref::new(id));
        }
        if let Some(id) = m.contract {
            h.write(f.contract, Ref::new(id));
        }
        if let Some(id) = m.tax {
            h.write(f.tax, Ref::new(id));
        }
        if let Some(id) = m.employee {
            h.write(f.employee, Ref::new(id));
        }
        if let Some(id) = m.target {
            h.write(f.target_bank_account, Ref::new(id));
        }
        if let Some(inv) = m.invoice {
            if m.doc_type == BANK_RECEIPT.code {
                h.write(f.invoice, Link::new(inv));
            } else if m.doc_type == BANK_PAYMENT.code {
                h.write(f.supplier_invoice, Link::new(inv));
            }
        }
        if let Some(rate) = m.vat_rate.and_then(PaymentRate::of_code) {
            h.write(f.vat_rate, rate);
        }
        h.write(req.ext_number, line.doc.number.clone());
        if !other.iban.is_empty() {
            // The account as the bank wrote it (a wrong IBAN is shown for the accountant).
            h.write(req.counterparty_iban, other.iban.clone());
        }
    }
    let h = &mut doc.header;
    h.write(f.purpose, line.doc.purpose.clone());
    h.write(req.import_key, line.key.clone());
    doc.date = line.date;
    doc.comment = format!("Імпорт виписки: {}", m.reason);
}

/// Posts the document of a line; `Ok(Err(why))` if it stays a draft: its checks refuse it, or the line
/// does not tell its operation or contract ([`LineMatch::check`]).
fn post_line(
    ctx: &mut WriteCtx<'_>,
    saved: &Document,
    m: &LineMatch,
) -> Result<std::result::Result<(), String>> {
    if m.check {
        return Ok(Err(m.reason.clone()));
    }
    let posted = ctx.try_savepoint(|c| c.post_document(&saved.id))?;
    Ok(posted.map(|_| ()).map_err(|e| e.to_string()))
}

/// `cash.bankStatement.import`: creates draft documents for new lines (optionally posts them).
pub fn import_statement(ctx: &mut WriteCtx<'_>, p: &StatementParams) -> Result<StatementImported> {
    let read = ctx.read();
    let mut a = analyze(&read, p)?;
    let mut created = Vec::new();
    let mut posted = Vec::new();
    let mut skipped = Vec::new();
    let mut parties = NewParties::default();
    for i in 0..a.lines.len() {
        let line = &a.lines[i];
        if let Some(reason) = &line.skip_reason {
            skipped.push(line_notice(line.doc.index, None, reason.clone())?);
            continue;
        }
        if let Some(dup) = line.duplicate_of {
            skipped.push(line_notice(
                line.doc.index,
                Some(dup),
                format!(
                    "Уже відображено документом «{}»",
                    read.repr(&dup.to_string())?
                ),
            )?);
            continue;
        }
        let Some(mut m) = line.matched.clone() else {
            continue;
        };
        if p.create_counterparties
            && m.kind == "unknown"
            && let Some(dir) = line.direction
        {
            let line = line.clone();
            if let Some(found) = recognize_new_party(ctx, &mut a.lookup, &line, dir, &mut parties)?
            {
                m = found;
            }
        }
        a.lines[i].matched = Some(m.clone());
        if !p.create_drafts {
            continue;
        }
        let line = a.lines[i].clone();
        let mut doc = ctx.new_document(m.doc_type, &p.org, None)?;
        fill_draft(&mut doc, &line, &m, &a.holder, money_spec(m.doc_type));
        let saved = match ctx.try_savepoint(|c| c.save_document(doc, false))? {
            Ok(d) => d,
            Err(e) => {
                parties
                    .errors
                    .push(line_notice(line.doc.index, None, e.to_string())?);
                continue;
            }
        };
        created.push(saved.id);
        if p.post {
            match post_line(ctx, &saved, &m)? {
                Ok(()) => posted.push(saved.id),
                Err(why) => parties.errors.push(line_notice(
                    line.doc.index,
                    Some(saved.id),
                    format!(
                        "Чернетку {} збережено, але не проведено: {why}",
                        saved.number
                    ),
                )?),
            }
        }
    }
    ctx.notify(crate::CashEntity::BankStatement, a.holder.id, "IMPORTED");
    Ok(StatementImported {
        created,
        posted,
        counterparties: parties.created,
        skipped: Messages::new(skipped),
        errors: Messages::new(parties.errors),
    })
}
