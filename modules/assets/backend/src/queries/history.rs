//! History of one asset (the «Рух об'єкта» of an inventory card): every document that changed
//! its initial cost (10x/11x/12x), accumulated depreciation (13x) or carrying amount held for
//! sale (286), and its tax depreciation, in timeline order. Used by the report `assets.card` and
//! the print form «Інвентарна картка обліку основних засобів» (ОЗ-6).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{FieldSet, Operation};

use crate::documents::asset_disposal::{DisposalHeader, DisposalOp, DisposalOpKind};
use crate::documents::asset_improvement::ImprovementHeader;
use crate::documents::{
    COMMISSIONING, DISPOSAL, HELD_FOR_SALE, IMPROVEMENT, OPENING, improvement_kind_label,
};
use crate::model::AssetCard;
use crate::model::accounts::HELD_ACCOUNT;
use crate::registers::{TaxOp, TaxRecord};

/// One line of the history: a document, or the depreciation part of a document that also
/// accrues depreciation (commissioning of a low-value asset, the month of disposal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryLine {
    pub date: Date,
    pub moment: Moment,
    pub recorder: Id,
    /// Number of the document («ВЕ-000001»).
    pub number: String,
    /// Title of the document («Введення в експлуатацію необоротних активів ВЕ-000001 від …»).
    pub title: String,
    /// What happened («Введення в експлуатацію», «Нарахування амортизації за січень 2026 р.»).
    pub operation: String,
    /// Change of the initial cost on the asset account.
    pub cost: Amount,
    /// Change of the accumulated depreciation (accrued +, written off −).
    pub depreciation: Amount,
    /// Change of the carrying amount held for sale (286).
    pub held: Amount,
    /// Change of the accumulated tax depreciation.
    pub tax: Amount,
    /// Carrying amount after the line: cost − depreciation + held for sale.
    pub book_value: Amount,
    /// Whether the line is an accrual of depreciation.
    pub accrual: bool,
}

/// Running state of the history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryTotals {
    pub cost: Amount,
    pub depreciation: Amount,
    pub held: Amount,
    pub tax: Amount,
}

impl HistoryTotals {
    fn add(&mut self, line: &HistoryLine) {
        self.cost += line.cost;
        self.depreciation += line.depreciation;
        self.held += line.held;
        self.tax += line.tax;
    }

    pub fn book_value(&self) -> Amount {
        self.cost - self.depreciation + self.held
    }
}

fn sub_is(sub: &[Option<String>; 3], asset: &str) -> bool {
    sub[0].as_deref() == Some(asset)
}

/// The label of a document's operation in the history.
fn operation_label(ctx: &ReadCtx<'_>, recorder: &Id, accrual: bool, date: Date) -> Result<String> {
    let doc = ctx.document_opt(recorder)?;
    // saturate: a movement without a recorder document has no type
    let ty = doc.as_ref().map(|d| d.doc_type.as_str()).unwrap_or("");
    let month = format::period(Period::of(date));
    Ok(match (ty, accrual) {
        (COMMISSIONING, true) => "Амортизація при введенні в експлуатацію".to_string(),
        (IMPROVEMENT, true) => "Амортизація суми поліпшення".to_string(),
        (IMPROVEMENT, false) => {
            let kind = match &doc {
                Some(d) => ImprovementHeader::read_draft(&d.header).strict()?.kind,
                None => None,
            };
            format!(
                "Поліпшення ({}): збільшення первісної вартості",
                improvement_kind_label(kind).to_lowercase()
            )
        }
        (DISPOSAL, true) => format!("Амортизація за місяць вибуття ({month})"),
        (_, true) => format!("Амортизація за {month}"),
        (COMMISSIONING, false) => "Введення в експлуатацію".to_string(),
        (OPENING, false) => "Введення залишків (об'єкт в експлуатації)".to_string(),
        (HELD_FOR_SALE, false) => "Переведення до утримуваних для продажу".to_string(),
        (DISPOSAL, false) => {
            let kind = match &doc {
                Some(d) => DisposalHeader::read_draft(&d.header)
                    .strict()?
                    .kind
                    .as_ref()
                    .map(DisposalOp::draft_kind),
                None => None,
            };
            match kind {
                Some(DisposalOpKind::Sale) => "Вибуття: продаж".to_string(),
                Some(DisposalOpKind::Liquidation) | None => "Вибуття: ліквідація".to_string(),
            }
        }
        _ => match doc {
            Some(d) => ctx
                .app()
                .document_meta(&d.doc_type)
                .map(|m| m.label.clone())
                // saturate: an unknown code shows as itself
                .unwrap_or(d.doc_type),
            None => String::new(),
        },
    })
}

/// History of an asset through the end of `through`.
pub fn history(
    ctx: &ReadCtx<'_>,
    org: &Id,
    card: &AssetCard,
    through: Date,
) -> Result<Vec<HistoryLine>> {
    let mut history = Lines {
        ctx,
        list: Vec::new(),
        index: BTreeMap::new(),
    };
    for e in entries_of(ctx, org, card, through)? {
        history.add_entry(card, &e)?;
    }
    let moves = ctx.movements(
        &MovementQuery::new(TaxRecord::CODE, *org)
            .filter(TaxRecord::filter(Some(card.id), None))
            .through(MomentBound::end_of_day(through)),
    )?;
    for m in moves {
        history.add_tax(&m)?;
    }

    // Timeline order; within a document, the line created first goes first (a stable sort).
    let mut lines = history.list;
    lines.sort_by_key(|l| l.moment);
    let mut running = HistoryTotals::default();
    for l in &mut lines {
        running.add(l);
        l.book_value = running.book_value();
    }
    Ok(lines)
}

/// The entries of the asset on its accounts and on 286, each once, in the order of the ledger.
fn entries_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    card: &AssetCard,
    through: Date,
) -> Result<Vec<StoredGlEntry>> {
    let mut entries: BTreeMap<i64, StoredGlEntry> = BTreeMap::new();
    for account in [
        card.account.code(),
        card.class.depreciation_account.code(),
        HELD_ACCOUNT.code(),
    ] {
        let q = EntryQuery {
            org: Some(*org),
            to: Some(through),
            account: Some(account.to_string()),
            sub_filter: [Some(card.id.to_string()), None, None],
            ..Default::default()
        };
        for e in ctx.gl_entries(&q)? {
            entries.insert(e.id, e);
        }
    }
    let mut list: Vec<StoredGlEntry> = entries.into_values().collect();
    list.sort_by_key(|e| (e.moment, e.line_no));
    Ok(list)
}

/// The lines of a history: one for the accruals of a document and one for its other changes.
struct Lines<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    list: Vec<HistoryLine>,
    /// The line of `(recorder, accrual)`.
    index: BTreeMap<(Id, bool), usize>,
}

impl Lines<'_, '_> {
    fn add_entry(&mut self, card: &AssetCard, e: &StoredGlEntry) -> Result<()> {
        let g = &e.entry;
        let asset = card.id.to_string();
        let change = |account: &str| {
            let mut change = Amount::ZERO;
            if g.dr.starts_with(account) && sub_is(&g.dr_sub, &asset) {
                change += g.amount;
            }
            if g.cr.starts_with(account) && sub_is(&g.cr_sub, &asset) {
                change -= g.amount;
            }
            change
        };
        let wear = card.class.depreciation_account.code();
        // An accrual: expense account (class 2 or 9) against accumulated depreciation; opening
        // balances (Dt 00) are not.
        let accrual = g.cr.starts_with(wear)
            && sub_is(&g.cr_sub, &asset)
            && !g.dr.starts_with('0')
            && !g.dr.starts_with('1');

        let line = self.line(e.recorder_id, e.moment, accrual)?;
        line.cost += change(card.account.code());
        line.depreciation -= change(wear);
        line.held += change(HELD_ACCOUNT.code());
        Ok(())
    }

    /// Adds a movement of the tax register to the line of its document: of the same kind if there
    /// is one, else of the other kind.
    fn add_tax(&mut self, m: &StoredMovement) -> Result<()> {
        let amount = m.row.amount(TaxRecord::F.amount.name())?;
        if amount.is_zero() {
            return Ok(());
        }
        let accrual = TaxRecord::of(m)?.operation == TaxOp::Accrual;
        let other_kind_only = !self.index.contains_key(&(m.recorder_id, accrual))
            && self.index.contains_key(&(m.recorder_id, !accrual));
        let line = self.line(m.recorder_id, m.moment, accrual != other_kind_only)?;
        line.tax += if m.sign < 0 { -amount } else { amount };
        Ok(())
    }

    /// The line of the document, a new one if it has none yet.
    fn line(&mut self, recorder: Id, moment: Moment, accrual: bool) -> Result<&mut HistoryLine> {
        let i = match self.index.entry((recorder, accrual)) {
            Entry::Occupied(known) => *known.get(),
            Entry::Vacant(new) => {
                self.list
                    .push(empty_line(self.ctx, recorder, moment, accrual)?);
                *new.insert(self.list.len() - 1)
            }
        };
        Ok(&mut self.list[i])
    }
}

/// The line of a document before its figures.
fn empty_line(
    ctx: &ReadCtx<'_>,
    recorder: Id,
    moment: Moment,
    accrual: bool,
) -> Result<HistoryLine> {
    let number = ctx.document_opt(&recorder)?.map(|d| d.number);
    Ok(HistoryLine {
        date: moment.date,
        moment,
        recorder,
        // saturate: a movement whose document is gone shows a blank number
        number: number.unwrap_or_default(),
        // saturate: a movement whose document is gone shows a blank title
        title: ctx.document_title(&recorder)?.unwrap_or_default(),
        operation: operation_label(ctx, &recorder, accrual, moment.date)?,
        cost: Amount::ZERO,
        depreciation: Amount::ZERO,
        held: Amount::ZERO,
        tax: Amount::ZERO,
        book_value: Amount::ZERO,
        accrual,
    })
}

/// Totals of a history.
pub fn totals(lines: &[HistoryLine]) -> HistoryTotals {
    let mut t = HistoryTotals::default();
    for l in lines {
        t.add(l);
    }
    t
}
