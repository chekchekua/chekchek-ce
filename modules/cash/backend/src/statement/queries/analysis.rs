//! The analysis of a statement. The file is decoded and parsed ([`crate::statement::parser`]), and
//! the lines of the chosen account get their direction, booking date and import key. Lines that look
//! alike are told apart ([`super::repeated`]), lines imported before are found (by the key, or as
//! an own transfer recorded on the other account), each line is
//! recognized ([`super::matcher`]) and lines already entered by hand are matched with their
//! documents ([`super::entered`]). The totals and balances of the file are checked for internal
//! consistency and against the ledger.

use module_sdk_ledger::cash::HolderRef;
use module_sdk_ledger::kernel;
use std::collections::HashSet;

use base64::Engine as _;
use module_sdk_ledger::cash::{Holder, HolderKind, normalize_iban};
use module_sdk_ledger::format;
use module_sdk_ledger::prelude::*;
use serde::Deserialize;

use super::matcher::{LineMatch, Lookup};
use super::repeated::{Repeated, settle_keys};
use crate::documents::bank_payment::model::BankPaymentHeader;
use crate::documents::currency_purchase::model::CurrencyPurchase;
use crate::documents::money_common::model::BankRequisites;
use crate::documents::money_common::shared::{BankAmount, MoneyShared};
use crate::documents::{BANK_PAYMENT, BANK_RECEIPT};
use crate::model::ops::{Direction, Op};
use crate::rules::notices::CashNotice;
use crate::statement::output::{ParsedStatement, StatementCheck, line, summary};
use crate::statement::parser::{self, AccountSection, FileRemark, Statement, StatementDoc};
use module_sdk_ledger::cash::CashRecord;
use module_sdk_ledger::kinds::BankAccount;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::typed::{Currencies, FieldSet, Kind, Ref};

/// Params of `cash.bankStatement.preview` and `cash.bankStatement.import`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementParams {
    pub org: Id,
    pub bank_account: Id,
    /// File content, base64.
    pub content: String,
    #[serde(default = "default_format")]
    pub format: String,
    /// Import only: create draft documents (default `true`).
    #[serde(default = "yes")]
    pub create_drafts: bool,
    /// Import only: post the created documents (default `false`).
    #[serde(default)]
    pub post: bool,
    /// Import only: create counterparties for unknown ЄДРПОУ codes (default `false`).
    #[serde(default)]
    pub create_counterparties: bool,
}

fn default_format() -> String {
    "1c".into()
}

fn yes() -> bool {
    true
}

/// A statement line after analysis.
#[derive(Debug, Clone)]
pub struct AnalyzedLine {
    pub doc: StatementDoc,
    pub direction: Option<Direction>,
    /// Booking date (`ДатаПоступило` / `ДатаСписано`, otherwise `Дата`).
    pub date: Date,
    /// What tells the line from the others; the document it becomes keeps it
    /// (`BankRequisites::import_key`, [`super::repeated`]).
    pub key: String,
    pub duplicate_of: Option<Id>,
    pub skip_reason: Option<String>,
    pub matched: Option<LineMatch>,
}

impl AnalyzedLine {
    pub(in crate::statement) fn other(&self) -> &parser::Party {
        match self.direction {
            Some(Direction::Out) => &self.doc.payee,
            _ => &self.doc.payer,
        }
    }

    pub(in crate::statement) fn is_new(&self) -> bool {
        self.duplicate_of.is_none() && self.skip_reason.is_none() && self.matched.is_some()
    }
}

/// Result of the analysis of a statement.
pub struct Analysis {
    pub statement: Statement,
    pub holder: Holder,
    pub lines: Vec<AnalyzedLine>,
    pub checks: Vec<StatementCheck>,
    pub lookup: Lookup,
}

fn decode_content(content: &str) -> Result<Vec<u8>> {
    let cleaned: String = content.chars().filter(|c| !c.is_whitespace()).collect();
    if cleaned.is_empty() {
        return Err(Error::field("content", "Файл виписки порожній"));
    }
    base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .map_err(|_| Error::field("content", "Вміст файлу має бути закодований у base64"))
}

/// Existing document with the import key.
pub(super) fn find_imported(ctx: &ReadCtx<'_>, org: &Id, key: &str) -> Result<Option<Document>> {
    let mut filter = DocFilter {
        org: Some(*org),
        types: Some(vec![
            BANK_RECEIPT.code.into(),
            BANK_PAYMENT.code.into(),
            CurrencyPurchase::CODE.into(),
        ]),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    };
    filter
        .where_
        .push(BankRequisites::K.import_key.eq(&key.to_string()));
    ctx.first_document(&filter)
}

/// Finds an existing own transfer of an amount from `source` to `target` on a date that no line of
/// the statement has `taken`: of two equal transfers of a day each has its document.
fn find_transfer(
    ctx: &ReadCtx<'_>,
    org: &Id,
    source: Ref<BankAccount>,
    target: Ref<BankAccount>,
    date: Date,
    amount: Amount,
    taken: &HashSet<Id>,
) -> Result<Option<Id>> {
    let mut filter = DocFilter {
        org: Some(*org),
        types: Some(vec![BANK_PAYMENT.code.into()]),
        from: Some(date),
        to: Some(date),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    };
    filter
        .where_
        .push(BankPaymentHeader::K.bank_account.is(source.id()));
    filter
        .where_
        .push(MoneyShared::K.target_bank_account.is(target.id()));
    for d in ctx.all_documents(&filter)? {
        if taken.contains(&d.id) {
            continue;
        }
        if matches!(
            BANK_PAYMENT.op_of(&d)?,
            Some(Op::OwnTransfer | Op::VatAccountTopup)
        ) && BankAmount::read_draft_in(&d.header, &Currencies::of(ctx))
            .strict()?
            .amount
            .map(|a| a.amount())
            == Some(amount)
        {
            return Ok(Some(d.id));
        }
    }
    Ok(None)
}

fn direction(doc: &StatementDoc, iban: &str) -> Option<Direction> {
    let payer = normalize_iban(&doc.payer.iban);
    let payee = normalize_iban(&doc.payee.iban);
    match (payee == iban, payer == iban) {
        (true, false) => Some(Direction::In),
        (false, true) => Some(Direction::Out),
        _ => match (doc.credited.is_some(), doc.debited.is_some()) {
            (true, false) if payer != iban && payee.is_empty() => Some(Direction::In),
            (false, true) if payee != iban && payer.is_empty() => Some(Direction::Out),
            _ => None,
        },
    }
}

/// Parses and recognizes a statement without writing anything.
pub fn analyze(ctx: &ReadCtx<'_>, p: &StatementParams) -> Result<Analysis> {
    if !matches!(
        p.format.to_lowercase().as_str(),
        "1c" | "1cclientbankexchange"
    ) {
        return Err(Error::field(
            "format",
            format!(
                "Формат виписки «{}» не підтримується; підтримується «1c» (1CClientBankExchange)",
                p.format
            ),
        ));
    }
    let holder = Holder::load(
        ctx,
        HolderKind::Bank,
        &p.org,
        HolderRef::new(p.bank_account),
    )
    .map_err(|e| {
        if matches!(e, Error::NotFound { .. }) {
            Error::field("bankAccount", "Банківський рахунок не знайдено")
        } else {
            e
        }
    })?;
    let bytes = decode_content(&p.content)?;
    let statement = parser::parse(&bytes)?;
    let iban = normalize_iban(&holder.iban);
    check_account(&statement, &holder, &iban)?;

    let lookup = Lookup::load(ctx, p.org, holder.clone())?;
    let mut lines: Vec<AnalyzedLine> = statement
        .documents
        .iter()
        .map(|doc| AnalyzedLine::of(doc, &iban))
        .collect();
    let repeated = Repeated::find(statement.account(&iban).as_ref(), &mut lines);
    settle_keys(ctx, &p.org, &mut lines)?;

    let mut taken: HashSet<Id> = lines.iter().filter_map(|l| l.duplicate_of).collect();
    for line in lines.iter_mut().filter(|l| l.skip_reason.is_none()) {
        recognize(ctx, &lookup, &holder, &p.org, line, &taken)?;
        taken.extend(line.duplicate_of);
    }
    super::entered::match_entered(ctx, &p.org, &holder, &mut lines)?;

    let mut checks = balance_checks(ctx, &statement, &holder, &lines)?;
    let repeated = repeated.iter().filter_map(|r| r.notice(&lines));
    checks.extend(repeated.map(StatementCheck::from));
    Ok(Analysis {
        statement,
        holder,
        lines,
        checks,
        lookup,
    })
}

/// The statement is of the account chosen, if the file names its accounts.
fn check_account(statement: &Statement, holder: &Holder, iban: &str) -> Result<()> {
    let mut listed: Vec<String> = statement.accounts.clone();
    listed.extend(statement.sections.iter().map(|s| s.iban.clone()));
    listed.retain(|s| !s.is_empty());
    if listed.is_empty() || listed.iter().any(|s| s == iban) {
        return Ok(());
    }
    Err(Error::field(
        "bankAccount",
        format!(
            "Виписку сформовано для рахунку {}, а вибрано рахунок «{}» ({iban})",
            listed.join(", "),
            holder.name
        ),
    ))
}

impl AnalyzedLine {
    /// The line of the account `iban` with its direction, booking date and import key; a document
    /// that names the account on neither side is skipped.
    fn of(doc: &StatementDoc, iban: &str) -> AnalyzedLine {
        let direction = direction(doc, iban);
        let booked = match direction {
            Some(Direction::In) => doc.credited,
            Some(Direction::Out) => doc.debited,
            None => None,
        };
        let mut line = AnalyzedLine {
            doc: doc.clone(),
            direction,
            // A line without the date of the booking is dated by the document.
            date: match booked {
                Some(date) => date,
                None => doc.date,
            },
            key: String::new(),
            duplicate_of: None,
            skip_reason: None,
            matched: None,
        };
        match direction {
            Some(direction) => {
                line.key = format!(
                    "{iban}|{}|{}|{}|{}|{}",
                    direction.code(),
                    line.date,
                    doc.number,
                    doc.amount,
                    normalize_iban(&line.other().iban)
                );
            }
            None => {
                line.skip_reason = Some(format!(
                    "Документ не стосується рахунку {iban}: його немає ні серед платників, ні серед отримувачів"
                ));
            }
        }
        line
    }
}

/// Recognizes the line. An own transfer may be in the books from the statement of the other account,
/// in a document that no other line has `taken`.
fn recognize(
    ctx: &ReadCtx<'_>,
    lookup: &Lookup,
    holder: &Holder,
    org: &Id,
    line: &mut AnalyzedLine,
    taken: &HashSet<Id>,
) -> Result<()> {
    let Some(direction) = line.direction else {
        return Ok(());
    };
    let matched = lookup.recognize(ctx, &line.doc, direction)?;
    if line.duplicate_of.is_none() && matches!(matched.kind, "ownAccount" | "vatTopup") {
        // The own account on the other side of the line, if it is known.
        let transfer = match direction {
            Direction::Out => matched.target.map(|target| (holder.id, target)),
            Direction::In => matched.holder.map(|source| (source, holder.id)),
        };
        if let Some((source, target)) = transfer {
            line.duplicate_of = find_transfer(
                ctx,
                org,
                Ref::new(source),
                Ref::new(target),
                line.date,
                line.doc.amount,
                taken,
            )?;
        }
    }
    line.matched = Some(matched);
    Ok(())
}

/// The remarks on the file, then the totals and the balances of the file against its lines and the
/// books.
fn balance_checks(
    ctx: &ReadCtx<'_>,
    st: &Statement,
    holder: &Holder,
    lines: &[AnalyzedLine],
) -> Result<Vec<StatementCheck>> {
    let mut found: Vec<Notice> = st
        .warnings
        .iter()
        .map(|w| {
            let code = match w {
                FileRemark::Unfinished => CashNotice::StatementFileUnfinished,
                FileRemark::AfterEnd { .. } => CashNotice::StatementDataAfterEnd,
            };
            Notice::new(code, w.message())
        })
        .collect();
    let iban = normalize_iban(&holder.iban);
    if let Some(section) = st.account(&iban) {
        found.extend(own_balance(&section));
        found.extend(totals_of_lines(&section, lines));
        let start = section
            .from
            .or(st.from)
            .or_else(|| lines.iter().map(|l| l.date).min());
        if let (Some(start), Some(opening)) = (start, section.opening) {
            found.push(opening_against_ledger(ctx, holder, start, opening)?);
        }
    }
    Ok(found.into_iter().map(StatementCheck::from).collect())
}

/// Whether the balances of the file agree: opening + received − paid = closing.
fn own_balance(section: &AccountSection) -> Option<Notice> {
    let (opening, total_in, total_out, closing) = (
        section.opening?,
        section.total_in?,
        section.total_out?,
        section.closing?,
    );
    let sum = format!(
        "{} + {} − {}",
        format::amount(opening),
        format::amount(total_in),
        format::amount(total_out)
    );
    let closing_text = format::amount(closing);
    Some(if opening + total_in - total_out == closing {
        Notice::new(
            CashNotice::StatementBalanceOk,
            format!("Залишки у виписці сходяться: {sum} = {closing_text}"),
        )
    } else {
        Notice::new(
            CashNotice::StatementBalanceMismatch,
            format!("У виписці залишки не сходяться: {sum} ≠ {closing_text}"),
        )
    })
}

/// The totals of the file that differ from the sums of its lines.
fn totals_of_lines(section: &AccountSection, lines: &[AnalyzedLine]) -> Vec<Notice> {
    let sum = |direction: Direction| -> Amount {
        lines
            .iter()
            .filter(|l| l.direction == Some(direction) && l.skip_reason.is_none())
            .map(|l| l.doc.amount)
            .sum()
    };
    let mut found = Vec::new();
    let (received, paid) = (sum(Direction::In), sum(Direction::Out));
    if let Some(total) = section.total_in
        && total != received
    {
        found.push(Notice::new(
            CashNotice::StatementTotalInMismatch,
            format!(
                "Сума надходжень у документах виписки {} не дорівнює підсумку «ВсегоПоступило» {}",
                format::amount(received),
                format::amount(total)
            ),
        ));
    }
    if let Some(total) = section.total_out
        && total != paid
    {
        found.push(Notice::new(
            CashNotice::StatementTotalOutMismatch,
            format!(
                "Сума списань у документах виписки {} не дорівнює підсумку «ВсегоСписано» {}",
                format::amount(paid),
                format::amount(total)
            ),
        ));
    }
    found
}

/// The opening balance of the file against the books at the start of the day `start`.
fn opening_against_ledger(
    ctx: &ReadCtx<'_>,
    holder: &Holder,
    start: Date,
    opening: Amount,
) -> Result<Notice> {
    let ledger = ctx
        .balance_total(
            module_sdk_ledger::cash::REGISTER,
            &holder_org(ctx, holder)?,
            MomentBound::start_of_day(start),
            &holder.cash_filter(),
        )?
        .amount(CashRecord::F.cur_amount.name())?;
    let day = kernel::format_date_ua(start);
    Ok(if ledger == opening {
        Notice::new(
            CashNotice::StatementOpeningMatchesLedger,
            format!(
                "Залишок на початок {day} за обліком ({}) збігається з випискою",
                format::amount(ledger)
            ),
        )
    } else {
        Notice::new(
            CashNotice::StatementOpeningDiffersFromLedger,
            format!(
                "Залишок на початок {day} за обліком {}, а за випискою {} (різниця {}); перевірте, чи всі попередні виписки завантажено",
                format::amount(ledger),
                format::amount(opening),
                format::amount(opening - ledger)
            ),
        )
    })
}

fn holder_org(ctx: &ReadCtx<'_>, holder: &Holder) -> Result<Id> {
    ctx.catalog_item(&holder.id)?
        .org
        .ok_or_else(|| Error::internal("банківський рахунок без організації"))
}

/// `cash.bankStatement.preview`: recognition report without writing anything.
pub fn parse_statement(ctx: &ReadCtx<'_>, p: &StatementParams) -> Result<ParsedStatement> {
    let a = analyze(ctx, p)?;
    let lines = a
        .lines
        .iter()
        .map(|l| line(ctx, l))
        .collect::<Result<Vec<_>>>()?;
    Ok(ParsedStatement {
        summary: summary(&a),
        checks: a.checks,
        lines,
    })
}
