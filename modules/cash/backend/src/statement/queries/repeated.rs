//! Lines of a statement that look alike: two fees of 10,00 in a day without a number, two payments
//! of one payer that differ only in their purpose. The import key of a line does not tell them
//! apart, yet each is an operation of its own and gets its document (Закон № 996-XIV, ст. 9).
//!
//! * [`Repeated::find`]: a line that repeats an earlier one in everything, the purpose too, is an
//!   operation of its own or the same document exported twice. The turnovers of the file tell
//!   which, when they count the line once or twice. When they do not, the number of the payment
//!   document tells: two documents with one number are one. The accountant sees either choice.
//! * [`settle_keys`]: the first of the lines with one key keeps it, as the documents of the books
//!   have it, and the next ones get their ordinal number. A line is matched first with the
//!   document of its purpose, so the order of the lines in another file of the same days does not
//!   matter.

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::format;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::analysis::{AnalyzedLine, find_imported};
use crate::documents::money_common::shared::MoneyShared;
use crate::model::ops::Direction;
use crate::rules::notices::CashNotice;
use crate::statement::parser::{AccountSection, StatementDoc};

/// A line that repeats an earlier line of the file in everything.
pub(super) struct Repeated {
    /// The position of the line in the analysis.
    at: usize,
    /// The number of the earlier line in the file.
    of: usize,
    /// Whether the turnovers of the file say how many operations there are.
    told: bool,
}

impl Repeated {
    /// Finds the repeated lines and skips those that are the same document of the bank, with the
    /// reason. `section` holds the turnovers of the account in the file.
    pub(super) fn find(
        section: Option<&AccountSection>,
        lines: &mut [AnalyzedLine],
    ) -> Vec<Repeated> {
        let mut found = Vec::new();
        let mut seen: HashMap<String, Vec<usize>> = HashMap::new();
        for (at, line) in lines.iter().enumerate() {
            if line.skip_reason.is_some() {
                continue;
            }
            let alike = seen.entry(line.key.clone()).or_default();
            let first = alike.iter().find(|i| same(&lines[**i].doc, &line.doc));
            match first {
                Some(first) => found.push(Repeated {
                    at,
                    of: lines[*first].doc.index,
                    told: false,
                }),
                None => alike.push(at),
            }
        }

        for (direction, total, label) in [
            (
                Direction::In,
                section.and_then(|s| s.total_in),
                "ВсегоПоступило",
            ),
            (
                Direction::Out,
                section.and_then(|s| s.total_out),
                "ВсегоСписано",
            ),
        ] {
            settle(direction, total, label, lines, &mut found);
        }
        found
    }

    /// The notice of a repeated line the file says nothing of: skipped, or imported as a second
    /// operation. A line whose document is in the books already needs none.
    pub(super) fn notice(&self, lines: &[AnalyzedLine]) -> Option<Notice> {
        let line = lines.get(self.at)?;
        if self.told || line.duplicate_of.is_some() {
            return None;
        }
        let what = format!(
            "Рядок {} повторює рядок {} від {} на {}",
            line.doc.index,
            self.of,
            module_sdk_ledger::kernel::format_date_ua(line.date),
            format::amount(line.doc.amount)
        );
        let outcome = if line.skip_reason.is_some() {
            format!(
                "номер документа {} той самий, тож це один платіж і другий документ не створюється. Якщо платежів було два, введіть другий вручну",
                line.doc.number
            )
        } else {
            "без номера документа це дві однакові операції, тож кожна отримує свій документ. Якщо банк вивантажив одну операцію двічі, вилучіть зайвий документ".to_string()
        };
        Some(Notice::new(
            CashNotice::StatementLineRepeated,
            format!("{what}: {outcome}"),
        ))
    }
}

/// Decides on the repeated lines of `direction` by the turnover `total` of the file (the field
/// `label`), else by the number of the document.
fn settle(
    direction: Direction,
    total: Option<Amount>,
    label: &str,
    lines: &mut [AnalyzedLine],
    found: &mut [Repeated],
) {
    let of_direction = |line: &AnalyzedLine| line.direction == Some(direction);
    let all: Amount = lines
        .iter()
        .filter(|l| of_direction(l) && l.skip_reason.is_none())
        .map(|l| l.doc.amount)
        .sum();
    let again: Amount = found
        .iter()
        .map(|r| &lines[r.at])
        .filter(|l| of_direction(l))
        .map(|l| l.doc.amount)
        .sum();

    for repeated in found.iter_mut() {
        let line = &mut lines[repeated.at];
        if line.direction != Some(direction) {
            continue;
        }
        let reason = match total {
            Some(total) if total == all => {
                repeated.told = true;
                continue;
            }
            Some(total) if total == all - again => {
                repeated.told = true;
                format!(
                    "Рядок повторюється у файлі виписки: підсумок «{label}» {} враховує його один раз",
                    format::amount(total)
                )
            }
            _ if has_number(&line.doc) => format!(
                "Рядок повторюється у файлі виписки: документ № {} уже є в рядку {}",
                line.doc.number, repeated.of
            ),
            _ => continue,
        };
        line.skip_reason = Some(reason);
    }
}

/// Whether two documents of the file differ only in their place in it.
fn same(a: &StatementDoc, b: &StatementDoc) -> bool {
    let placeless = |doc: &StatementDoc| StatementDoc {
        index: 0,
        line: 0,
        ..doc.clone()
    };
    placeless(a) == placeless(b)
}

/// Whether the bank gave the document a number («0» and «б/н» are none).
fn has_number(doc: &StatementDoc) -> bool {
    doc.number.chars().any(|c| ('1'..='9').contains(&c))
}

/// Gives the lines of one key their own keys and finds the documents imported by them.
pub(super) fn settle_keys(ctx: &ReadCtx<'_>, org: &Id, lines: &mut [AnalyzedLine]) -> Result<()> {
    let mut alike: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (at, line) in lines.iter().enumerate() {
        if line.skip_reason.is_none() {
            alike.entry(line.key.clone()).or_default().push(at);
        }
    }

    for (key, mut waiting) in alike {
        let mut free = Vec::new();
        for ordinal in 1..=waiting.len() {
            let key = key_of(&key, ordinal);
            let stored = find_imported(ctx, org, &key)?;
            // The document of a line is the one with its purpose.
            let own = match &stored {
                Some(doc) => {
                    let purpose = doc.header.read(MoneyShared::F.purpose)?;
                    waiting
                        .iter()
                        .position(|at| purpose.as_deref() == Some(lines[*at].doc.purpose.as_str()))
                }
                None => None,
            };
            let stored = stored.map(|doc| doc.id);
            match own {
                Some(position) => {
                    let line = &mut lines[waiting.remove(position)];
                    (line.key, line.duplicate_of) = (key, stored);
                }
                None => free.push((key, stored)),
            }
        }
        // The others in the order of the file, the documents of the books first.
        free.sort_by_key(|(_, stored)| stored.is_none());
        for (at, (key, stored)) in waiting.into_iter().zip(free) {
            (lines[at].key, lines[at].duplicate_of) = (key, stored);
        }
    }
    Ok(())
}

/// The key of the line number `ordinal` among the lines of one `key`.
fn key_of(key: &str, ordinal: usize) -> String {
    match ordinal {
        1 => key.to_string(),
        _ => format!("{key}|{ordinal}"),
    }
}
