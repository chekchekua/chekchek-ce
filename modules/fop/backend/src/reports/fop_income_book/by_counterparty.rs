//! «Книга обліку доходів» by counterparty: the income of the year of each counterparty, inside it
//! by contract and document. It is a view for the screen; the print of the book is chronological
//! (пп. 296.1.1 ПКУ: the income is recorded by month).

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use module_sdk_ledger::Names;
use module_sdk_ledger::catalog::uk_sort_key;
use module_sdk_ledger::kernel::{Year, format_date_ua};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::typed::Ref;

use super::{BookRow, BookSums, to_document, typed_row};
use crate::queries::income;
use crate::queries::opening::Opening;
use crate::reports::year_range;

/// The place of a document in the year: its moment, then the document.
type Place = (Date, i64, String);

/// The rows of the view and the sums of the year.
pub(super) struct View {
    pub rows: Vec<ReportRow>,
    pub year: BookSums,
}

/// The columns of the view: the counterparty comes first, because the rows unfold from it.
pub(super) fn columns(mut book: Vec<Column>) -> Vec<Column> {
    let f = BookRow::F;
    let first = [f.counterparty.name(), f.date.name(), f.documents.name()];
    // The other columns go after them, in the order of the book.
    book.sort_by_key(|column| {
        let place = first.iter().position(|key| *key == column.key);
        (place.is_none(), place)
    });
    for column in &mut book {
        if column.key == f.counterparty.name() {
            column.label = "Контрагент / договір".to_string();
        }
    }
    book
}

/// The income of the year by counterparty, the greatest first. The records without a counterparty
/// (the proceeds of a cash register) and the income before the start of accounting come last.
pub(super) fn view(
    ctx: &ReadCtx<'_>,
    org: Id,
    year: Year,
    movements: &[StoredMovement],
    opening: Option<&Opening>,
) -> Result<View> {
    let contracts = Contracts::load(ctx, org, year)?;
    let names = ctx.names();
    let mut parties: BTreeMap<Option<Ref<Counterparty>>, Party> = BTreeMap::new();
    for m in movements {
        let counterparty = income::record(m)?.counterparty;
        let under = contracts.of(m, counterparty);
        parties.entry(counterparty).or_default().add(under, m)?;
    }

    let mut lines: Vec<Line> = parties
        .into_iter()
        .map(|(counterparty, party)| Line {
            name: names.of_value(counterparty.map(|c| c.id().to_string()).as_deref()),
            named: counterparty.is_some(),
            party,
        })
        .collect();
    lines.sort_by_cached_key(|l| {
        (
            !l.named,
            Reverse(l.party.sums.total()),
            uk_sort_key(&l.name),
        )
    });

    let mut out = View {
        rows: Vec::new(),
        year: BookSums::default(),
    };
    for line in lines {
        out.year.plus(&line.party.sums);
        out.rows.push(line.party.row(ctx, &names, line.name)?);
    }
    out.before_start(opening);

    let total = named(&out.year, "Разом за рік".to_string());
    out.rows.push(typed_row(0, &total).style(RowStyle::Total));
    Ok(out)
}

impl View {
    /// The income of the year before the start of accounting: the opening data name no buyers.
    fn before_start(&mut self, opening: Option<&Opening>) {
        let Some(opening) = opening else {
            return;
        };
        let mut sums = BookSums::default();
        for quarter in &opening.quarters {
            sums.income += quarter.income;
            sums.excess += quarter.excess;
        }
        if sums.total().is_zero() {
            return;
        }

        let line = BookRow {
            documents: Some(format!(
                "Вступні дані єдиного податку {} від {}",
                opening.number,
                format_date_ua(opening.start)
            )),
            ..named(&sums, "Дохід до початку обліку в програмі".to_string())
        };
        self.rows
            .push(to_document(typed_row(0, &line), opening.doc));
        self.year.plus(&sums);
    }
}

/// A counterparty while its row is written.
struct Line {
    name: String,
    named: bool,
    party: Party,
}

/// The row of `name` with its sums.
fn named(sums: &BookSums, name: String) -> BookRow {
    BookRow {
        counterparty: Some(name),
        ..sums.line()
    }
}

/// The contract a record of the book belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Under {
    Contract(Ref<Contract>),
    /// The document settles several contracts, and the book does not divide its income by them.
    Several,
    /// The document moves no settlements with the counterparty (interest of a bank, a record by
    /// hand): its rows stand under the counterparty itself.
    None,
}

/// The contracts of the counterparties that the documents of the year settle.
struct Contracts {
    by_document: HashMap<Id, BTreeSet<Deal>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Deal {
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
}

impl Contracts {
    fn load(ctx: &ReadCtx<'_>, org: Id, year: Year) -> Result<Contracts> {
        let (from, to) = year_range(year);
        let query = MovementQuery::new(SettlementRecord::CODE, org)
            .after(MomentBound::start_of_day(from))
            .through(MomentBound::end_of_day(to));
        let mut by_document: HashMap<Id, BTreeSet<Deal>> = HashMap::new();
        for (m, r) in ctx.movements_of::<SettlementRecord>(query)? {
            if let (Some(counterparty), Some(contract)) = (r.counterparty, r.contract) {
                by_document.entry(m.recorder_id).or_default().insert(Deal {
                    counterparty,
                    contract,
                });
            }
        }
        Ok(Contracts { by_document })
    }

    fn of(&self, m: &StoredMovement, counterparty: Option<Ref<Counterparty>>) -> Under {
        let Some(deals) = self.by_document.get(&m.recorder_id) else {
            return Under::None;
        };
        let mut own = deals
            .iter()
            .filter(|d| Some(d.counterparty) == counterparty);
        match (own.next(), own.next()) {
            (Some(deal), None) => Under::Contract(deal.contract),
            (Some(_), Some(_)) => Under::Several,
            (None, _) => Under::None,
        }
    }
}

/// The income of a counterparty.
#[derive(Default)]
struct Party {
    sums: BookSums,
    branches: BTreeMap<Under, Branch>,
}

impl Party {
    fn add(&mut self, under: Under, m: &StoredMovement) -> Result<()> {
        self.sums.add(m)?;
        self.branches.entry(under).or_default().add(m)
    }

    fn row(self, ctx: &ReadCtx<'_>, names: &Names<'_>, name: String) -> Result<ReportRow> {
        let mut contracts: Vec<ReportRow> = Vec::new();
        let mut own: Vec<ReportRow> = Vec::new();
        for (under, branch) in self.branches {
            match under {
                Under::Contract(contract) => {
                    contracts.push(branch.row(ctx, names.get(&contract.id().to_string()))?);
                }
                Under::Several => {
                    contracts.push(branch.row(ctx, "За кількома договорами".to_string())?);
                }
                Under::None => own = branch.documents(ctx, 1)?,
            }
        }

        let mut row = typed_row(0, &named(&self.sums, name)).style(RowStyle::Group);
        row.children = contracts;
        row.children.extend(own);
        Ok(row)
    }
}

/// The income of a counterparty under one contract.
#[derive(Default)]
struct Branch {
    sums: BookSums,
    documents: BTreeMap<Place, Entry>,
}

/// The income a document makes.
struct Entry {
    doc: Id,
    sums: BookSums,
}

impl Branch {
    fn add(&mut self, m: &StoredMovement) -> Result<()> {
        self.sums.add(m)?;
        let place = (m.moment.date, m.moment.seq, m.recorder_id.to_string());
        self.documents
            .entry(place)
            .or_insert_with(|| Entry {
                doc: m.recorder_id,
                sums: BookSums::default(),
            })
            .sums
            .add(m)
    }

    /// The row of the contract `name` with its documents.
    fn row(self, ctx: &ReadCtx<'_>, name: String) -> Result<ReportRow> {
        let mut row = typed_row(1, &named(&self.sums, name)).style(RowStyle::Group);
        row.children = self.documents(ctx, 2)?;
        Ok(row)
    }

    /// The rows of the documents, in the order of their dates.
    fn documents(self, ctx: &ReadCtx<'_>, level: u32) -> Result<Vec<ReportRow>> {
        let mut rows = Vec::new();
        for ((date, _, _), entry) in self.documents {
            let line = BookRow {
                documents: ctx.document_title(&entry.doc)?,
                ..entry.sums.line().dated(format_date_ua(date))
            };
            rows.push(to_document(typed_row(level, &line), entry.doc));
        }
        Ok(rows)
    }
}
