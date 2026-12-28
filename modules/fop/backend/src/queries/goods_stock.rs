//! The records of «Облік товарних запасів» of an entrepreneur (Порядок ведення обліку товарних
//! запасів для ФОП, наказ Мінфіну від 03.09.2021 № 496, розд. II п. 3–5): the receipts and the
//! disposals of goods by their primary documents, in the order of time, numbered from the
//! description of the goods in stock at the start of the accounting.
//!
//! The documents that moved goods come from the register `stock` and, for the shops at sale prices,
//! from the port [`GoodsPapers`]; the port also gives the requisites and the value of a document of
//! trade. A sale through a cash register is not recorded (розд. II п. 3 пп. 5: «крім даних щодо
//! продажу через реєстратор розрахункових операцій»), and neither is a correction of the cost
//! alone, which moves no goods.

use std::collections::BTreeMap;

use module_sdk_ledger::PostingReads;
use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::closing::MONTH_CLOSING;
use module_sdk_ledger::core_catalogs::{CounterpartyData, ItemKind};
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::ports::{GoodsPaper, GoodsPapers};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::stock::{COVER_OF, COVER_TO, STORNO};
use module_sdk_ledger::typed::{Kind, Ref, RegisterRecord};

/// Графа 3 of the first record (розд. II п. 5).
const OPENING_PAPER: &str = "Опис залишку товарів на початок обліку";
/// Графа 5 of the first record (розд. II п. 5: «цифра "1"»).
const OPENING_NUMBER: &str = "1";

/// A record of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoodsRecord {
    /// Графа 1: the number of the record.
    pub number: usize,
    /// Графа 2: the date of the record.
    pub date: Date,
    /// Графи 3–5: the primary document.
    pub paper_kind: String,
    pub paper_date: Date,
    pub paper_number: String,
    /// Графа 6: the supplier or the recipient; `None` within the business.
    pub party: Option<Id>,
    /// Графа 7: the value of the goods received.
    pub received: Option<Amount>,
    /// Графа 8: the value of the goods issued.
    pub issued: Option<Amount>,
    /// The document in the program.
    pub document: Id,
    /// The description of the goods in stock at the start of the accounting.
    pub opening: bool,
}

impl GoodsRecord {
    /// Whether the form of the days from `from` on has the record. The description of the goods is
    /// the first record of the form (розд. II п. 5), and the opening balances stand on the day
    /// before the books: the form that begins on their first day has it.
    fn in_form_from(&self, from: Date) -> bool {
        let first_day = if self.opening {
            dates::next_day(self.date)
        } else {
            self.date
        };
        first_day >= from
    }
}

/// The goods a document received and issued, at the cost the program keeps.
#[derive(Debug, Clone)]
struct Moved {
    moment: Moment,
    received: Option<Amount>,
    issued: Option<Amount>,
    opening: bool,
}

impl Moved {
    fn receive(&mut self, cost: Amount) {
        *self.received.get_or_insert(Amount::ZERO) += cost;
    }

    fn issue(&mut self, cost: Amount) {
        *self.issued.get_or_insert(Amount::ZERO) += cost;
    }
}

/// The records of the form of `org` for the days `from`–`to`, in the place `place` or in the whole
/// business. Their numbers go on from the start of the accounting.
pub fn records(
    ctx: &dyn PostingReads,
    org: &Id,
    place: Option<Ref<Warehouse>>,
    (from, to): (Date, Date),
) -> Result<Vec<GoodsRecord>> {
    let mut goods = GoodsItems {
        ctx,
        known: BTreeMap::new(),
    };
    let mut moved: BTreeMap<Id, Moved> = BTreeMap::new();
    of_warehouses(ctx, org, place, to, &mut goods, &mut moved)?;
    of_shops(ctx, org, place, to, &mut goods, &mut moved)?;

    let mut documents: Vec<(Id, Moved)> = moved.into_iter().collect();
    documents.sort_by_key(|(id, m)| (m.moment, *id));
    let mut opening: Option<GoodsRecord> = None;
    let mut out = Vec::new();
    for (id, m) in documents {
        let doc = ctx.document(&id)?;
        // The month closing writes the markup of the goods sold off 282 and moves no goods.
        if doc.doc_type == MONTH_CLOSING
            || ctx
                .app()
                .document_has(&doc.doc_type, Cap::RetailDailyReport)
        {
            continue;
        }
        if m.opening || doc.doc_type == OPENING_BALANCE {
            // The openings of several places make one first record of the business.
            let Some(cost) = m.received else {
                continue;
            };
            match &mut opening {
                Some(first) => *first.received.get_or_insert(Amount::ZERO) += cost,
                None => opening = Some(opening_record(&doc, cost)),
            }
            continue;
        }
        out.push(record(ctx, &doc, &m, &mut goods)?);
    }
    let mut out: Vec<GoodsRecord> = opening.into_iter().chain(out).collect();
    for (number, r) in (1..).zip(&mut out) {
        r.number = number;
    }
    out.retain(|r| r.in_form_from(from));
    Ok(out)
}

/// The first record: графи 1–5 and 7, the others stay blank (розд. II п. 5).
fn opening_record(doc: &Document, cost: Amount) -> GoodsRecord {
    GoodsRecord {
        number: 1,
        date: doc.date,
        paper_kind: OPENING_PAPER.into(),
        paper_date: doc.date,
        paper_number: OPENING_NUMBER.into(),
        party: None,
        received: Some(cost),
        issued: None,
        document: doc.id,
        opening: true,
    }
}

/// The record of a document.
///
/// TEMPORARY: графи 7 and 8 take the value of the goods on the primary document with VAT
/// («загальна вартість товару відповідно до первинного документа»); the norm does not say whether a
/// VAT payer leaves the VAT out. A document without a counterparty has only the cost, which the
/// norm names for a destruction, a loss and an own use («за ціною придбання, підтвердженою обліком
/// товарів», розд. I п. 2).
fn record(
    ctx: &dyn PostingReads,
    doc: &Document,
    m: &Moved,
    goods: &mut GoodsItems<'_>,
) -> Result<GoodsRecord> {
    let paper = paper_of(ctx, doc)?;
    let on_paper = match paper.as_ref().and_then(|p| p.lines.as_ref()) {
        Some(lines) => {
            let mut total = Amount::ZERO;
            for line in lines {
                if goods.is_goods(Some(line.item))? {
                    total += line.total;
                }
            }
            Some(total)
        }
        None => None,
    };

    let kind = match (&paper, ctx.app().document_meta(&doc.doc_type)) {
        (Some(p), _) => p.kind.to_string(),
        (None, Some(meta)) => meta.label.clone(),
        (None, None) => doc.doc_type.clone(),
    };
    // The program's document stands for a paper whose own date and number are not entered.
    let (mut paper_date, mut paper_number) = (doc.date, doc.number.clone());
    if let Some(paper) = paper {
        if let Some(date) = paper.date {
            paper_date = date;
        }
        if let Some(number) = paper.number.filter(|n| !n.trim().is_empty()) {
            paper_number = number;
        }
    }

    let value = |cost: Amount| match on_paper {
        Some(total) => total,
        None => cost,
    };
    Ok(GoodsRecord {
        number: 0,
        date: doc.date,
        paper_kind: kind,
        paper_date,
        paper_number,
        party: deal_party_id(ctx.app(), doc)?,
        received: m.received.map(value),
        issued: m.issued.map(value),
        document: doc.id,
        opening: false,
    })
}

fn paper_of(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<GoodsPaper>> {
    for papers in ctx.app().contributions::<dyn GoodsPapers>() {
        if let Some(paper) = papers.item().paper(ctx, doc)? {
            return Ok(Some(paper));
        }
    }
    Ok(None)
}

/// The goods of the warehouses, from the register `stock`.
fn of_warehouses(
    ctx: &dyn PostingReads,
    org: &Id,
    place: Option<Ref<Warehouse>>,
    to: Date,
    goods: &mut GoodsItems<'_>,
    moved: &mut BTreeMap<Id, Moved>,
) -> Result<()> {
    let filter = DimFilter::new().dim_opt(StockRecord::F.warehouse, place.as_ref());
    for m in ctx.movements(
        &MovementQuery::new(StockRecord::CODE, *org)
            .filter(filter)
            .through(MomentBound::end_of_day(to)),
    )? {
        let marked = |mark: &str| m.attrs.as_ref().is_some_and(|a| a.get(mark).is_some());
        let r = StockRecord::from_movement(&m)?;
        // Units already issued that a later receipt covers, and corrections of the cost alone, move
        // no goods.
        if r.qty.is_zero() || marked(COVER_OF) || marked(COVER_TO) || !goods.is_goods(r.item)? {
            continue;
        }
        let of = of_document(moved, m.recorder_id, m.moment);
        match (m.sign > 0, marked(STORNO)) {
            (true, false) => of.receive(r.amount),
            (false, false) => of.issue(r.amount),
            (true, true) => of.issue(-r.amount),
            (false, true) => of.receive(-r.amount),
        }
    }
    Ok(())
}

/// The goods of the shops at sale prices, from the module that keeps them.
fn of_shops(
    ctx: &dyn PostingReads,
    org: &Id,
    place: Option<Ref<Warehouse>>,
    to: Date,
    goods: &mut GoodsItems<'_>,
    moved: &mut BTreeMap<Id, Moved>,
) -> Result<()> {
    for papers in ctx.app().contributions::<dyn GoodsPapers>() {
        for m in papers.item().shop_moves(ctx, org, to)? {
            if (place.is_some() && m.warehouse != place) || !goods.is_goods(m.item)? {
                continue;
            }
            let of = of_document(moved, m.recorder, m.moment);
            of.opening |= m.opening;
            if m.opening || m.cost.is_positive() {
                of.receive(m.cost);
            } else {
                of.issue(-m.cost);
            }
        }
    }
    Ok(())
}

fn of_document(moved: &mut BTreeMap<Id, Moved>, id: Id, moment: Moment) -> &mut Moved {
    moved.entry(id).or_insert_with(|| Moved {
        moment,
        received: None,
        issued: None,
        opening: false,
    })
}

/// What is a «товарний запас» (розд. I п. 2: «сукупність товарів, що утримуються ФОП для подальшого
/// продажу»): goods and products, not the materials and the low-value items of the business.
struct GoodsItems<'c> {
    ctx: &'c dyn PostingReads,
    known: BTreeMap<Id, bool>,
}

impl GoodsItems<'_> {
    /// `None`: a shop without item accounting keeps only goods.
    fn is_goods(&mut self, item: Option<Ref<Item>>) -> Result<bool> {
        let Some(item) = item else {
            return Ok(true);
        };
        if let Some(known) = self.known.get(&item.id()) {
            return Ok(*known);
        }
        let card = self.ctx.catalog_item_of(Item::CODE, &item.id())?;
        let goods = matches!(ItemKind::of(&card)?, ItemKind::Goods | ItemKind::Product);
        self.known.insert(item.id(), goods);
        Ok(goods)
    }
}

/// Графа 6: the name and the code of the counterparty (ЄДРПОУ or РНОКПП).
pub fn party_text(ctx: &dyn PostingReads, id: &Id) -> Result<String> {
    let card = ctx.catalog_item(id)?;
    let data = card.data_draft::<CounterpartyData>().strict()?;
    let name = match data.full_name.filter(|n| !n.trim().is_empty()) {
        Some(full) => full,
        None => card.name,
    };
    Ok(match data.edrpou.filter(|c| !c.trim().is_empty()) {
        Some(code) => format!("{name}, {code}"),
        None => name,
    })
}
