//! The columns of section I that the movements of a month go to (наказ Мінфіну № 641, Порядок,
//! розд. III п. 2–12), and the parties of section II. A movement whose column the Порядок does not
//! name waits for the accountant's choice; a movement that cannot be sorted is an obstacle. None is
//! left out without a word.

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::core_docs::opening_contributor::OPENING_BALANCE;
use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::kernel::{Exact, format_date_ua};
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::ports::{GoodsFlow, GoodsFlows};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{Kind, Link, Ref, TypedRow};

use super::movements::{Goods, Moved, Movements};
use crate::documents::turnover_report::model::ChoiceRow;
use crate::domain::columns::{Cells, Column};
use crate::domain::own_shops;
use crate::extensions::counterparty::LicenceOfBuyer;
use crate::extensions::item::Measure;
use crate::model::catalogs::ProductKind;
use crate::model::licences::BuyerLicence;

/// The other side of a movement in section II.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Party {
    /// A counterparty of the document.
    Of(Id),
    /// The organization itself: a shop of its own.
    OwnShop,
    /// The document names none (a surplus).
    Unnamed,
}

/// The name of a surplus among the operations without a column.
pub const SURPLUS: &str = "Лишки за інвентаризацією";

/// The key of a row of section II.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Share {
    /// Received from the party (графи 1, 2), not handed over to it (графи 3, 4).
    pub received: bool,
    pub party: Party,
    pub note: Option<String>,
    pub kind: Ref<ProductKind>,
}

/// The operations of a column that графа 14 explains.
#[derive(Debug, Clone, Default)]
pub struct Noted {
    /// Not rounded.
    pub volume: Exact,
    /// The circumstances of the losses, the notes of the chosen columns.
    pub reasons: Vec<String>,
}

/// The volumes of a month by column and by party, not rounded.
#[derive(Default)]
pub struct Sorted {
    pub cells: BTreeMap<Ref<ProductKind>, Cells>,
    /// By the column of section I with the same volume.
    pub shares: BTreeMap<(Share, Column), Exact>,
    pub notes: BTreeMap<Ref<ProductKind>, BTreeMap<Column, Noted>>,
    /// The part of графа 7 returned to nonresidents.
    pub returned_abroad: BTreeMap<Ref<ProductKind>, Exact>,
    pub choices: Vec<ChoiceRow>,
    pub obstacles: Vec<String>,
}

impl Sorted {
    fn add(&mut self, column: Column, kind: Ref<ProductKind>, volume: Exact) {
        self.cells.entry(kind).or_default().add(column, volume);
    }

    /// Adds to a column and to the section of the parties.
    fn add_of(&mut self, column: Column, to: Share, volume: Exact) {
        self.add(column, to.kind, volume);
        let shown = match &to.party {
            Party::OwnShop => own_shops::NAMED_IN_SECTION_II,
            Party::Of(_) | Party::Unnamed => true,
        };
        if shown {
            let share = self.shares.entry((to, column)).or_insert(Exact::ZERO);
            *share += volume;
        }
    }

    /// Adds goods returned to the supplier of the card `supplier`.
    fn returned_to(
        &mut self,
        supplier: Option<&CatalogItem>,
        to: Share,
        volume: Exact,
    ) -> Result<()> {
        if let Some(card) = supplier
            && is_nonresident(card)?
        {
            let abroad = self.returned_abroad.entry(to.kind).or_insert(Exact::ZERO);
            *abroad += volume;
        }
        self.add_of(Column::SupplierReturn, to, volume);
        Ok(())
    }

    /// Explains a volume of a column in графа 14.
    fn note(&mut self, column: Column, kind: Ref<ProductKind>, volume: Exact, reason: String) {
        let columns = self.notes.entry(kind).or_default();
        let noted = columns.entry(column).or_default();
        noted.volume += volume;
        if !noted.reasons.contains(&reason) {
            noted.reasons.push(reason);
        }
    }

    fn obstacle(&mut self, text: String) {
        if !self.obstacles.contains(&text) {
            self.obstacles.push(text);
        }
    }
}

/// A movement of one kind by one document.
struct Movement<'d> {
    doc: &'d Document,
    kind: Ref<ProductKind>,
    received: bool,
    volume: Exact,
}

/// Sorts the movements of the month by document; `chosen` are the columns the accountant chose
/// before.
pub fn sort(goods: &mut Goods<'_>, movements: &Movements, chosen: &[ChoiceRow]) -> Result<Sorted> {
    let mut out = Sorted::default();
    for (id, items) in movements {
        let doc = goods.ctx.document(id)?;
        let flow = flow_of(goods.ctx, &doc)?;

        // The items of one kind are one operation: a regrading within a kind changes nothing.
        let mut warehouses: BTreeMap<Ref<ProductKind>, Exact> = BTreeMap::new();
        let mut shops: BTreeMap<Ref<ProductKind>, Exact> = BTreeMap::new();
        for (item, moved) in items {
            let Moved {
                in_warehouses,
                in_shops,
            } = *moved;
            let Measure::Of {
                kind,
                unit,
                content,
            } = goods.item(*item)?.1
            else {
                continue;
            };
            for (volumes, qty) in [(&mut warehouses, in_warehouses), (&mut shops, in_shops)] {
                let volume = volumes.entry(kind).or_insert(Exact::ZERO);
                *volume += unit.volume(qty, content);
            }
        }

        for (kind, volume) in warehouses {
            if !volume.is_zero() {
                let m = movement(&doc, kind, volume);
                by_flow(goods.ctx, &m, &flow, chosen, &mut out)?;
            }
        }
        for (kind, volume) in shops {
            if !volume.is_zero() {
                of_shop(goods.ctx, &movement(&doc, kind, volume), &mut out)?;
            }
        }
    }
    Ok(out)
}

fn movement(doc: &Document, kind: Ref<ProductKind>, volume: Exact) -> Movement<'_> {
    Movement {
        doc,
        kind,
        received: !volume.decimal().is_sign_negative(),
        volume: volume.abs(),
    }
}

/// What a document did with the goods: by its capability, else by the module that owns it.
fn flow_of(ctx: &dyn PostingReads, doc: &Document) -> Result<GoodsFlow> {
    let app = ctx.app();
    let has = |cap: Cap| app.document_has(&doc.doc_type, cap);
    if has(Cap::Supply(Side::Supplier)) || has(Cap::SupplyReturn(Side::Supplier)) {
        return Ok(GoodsFlow::Bought);
    }
    if has(Cap::Supply(Side::Customer)) || has(Cap::SupplyReturn(Side::Customer)) {
        return Ok(GoodsFlow::Sold);
    }
    for flows in app.contributions::<dyn GoodsFlows>() {
        if let Some(flow) = flows.item().flow(ctx, doc)? {
            return Ok(flow);
        }
    }
    Ok(GoodsFlow::Other {
        what: match app.document_meta(&doc.doc_type) {
            Some(meta) => meta.label.clone(),
            None => doc.doc_type.clone(),
        },
    })
}

/// `text` as a part of a sentence: «Псування» → «псування».
fn uncapitalized(text: &str) -> String {
    let mut rest = text.chars();
    match rest.next() {
        Some(first) => first.to_lowercase().chain(rest).collect(),
        None => String::new(),
    }
}

/// Puts a movement of the wholesale warehouses in its column.
fn by_flow(
    ctx: &dyn PostingReads,
    m: &Movement<'_>,
    flow: &GoodsFlow,
    chosen: &[ChoiceRow],
    out: &mut Sorted,
) -> Result<()> {
    if m.doc.doc_type == OPENING_BALANCE {
        out.add(Column::Opening, m.kind, m.volume);
        return Ok(());
    }
    match flow {
        GoodsFlow::Bought => bought(ctx, m, out),
        GoodsFlow::Sold => sold(ctx, m, chosen, out),
        GoodsFlow::OwnShop => {
            let column = if m.received {
                Column::Returned
            } else {
                Column::OwnShops
            };
            out.add_of(column, own_shop(m), m.volume);
            Ok(())
        }
        GoodsFlow::Lost { circumstances } if !m.received => {
            out.add(Column::Lost, m.kind, m.volume);
            out.note(Column::Lost, m.kind, m.volume, uncapitalized(circumstances));
            Ok(())
        }
        GoodsFlow::Lost { circumstances } => {
            choose(m, circumstances, chosen, out);
            Ok(())
        }
        GoodsFlow::Surplus => {
            choose(m, SURPLUS, chosen, out);
            Ok(())
        }
        GoodsFlow::Other { what } => {
            choose(m, what, chosen, out);
            Ok(())
        }
    }
}

/// The row of section II of the goods passed to an own shop or taken back.
fn own_shop(m: &Movement<'_>) -> Share {
    Share {
        received: m.received,
        party: Party::OwnShop,
        note: Some(own_shops::OWN_SHOP_NOTE.into()),
        kind: m.kind,
    }
}

/// The row of section II of a deal with the party of the document; a return is a row of its own.
fn deal(m: &Movement<'_>, party: Party, note: Option<&str>) -> Share {
    Share {
        received: m.received,
        party,
        note: note.map(str::to_string),
        kind: m.kind,
    }
}

fn is_nonresident(card: &CatalogItem) -> Result<bool> {
    Ok(card.data.read(CounterpartyData::F.kind)? == Some(CounterpartyKind::Nonresident))
}

/// The card of the party of the document.
fn party_of(ctx: &dyn PostingReads, doc: &Document) -> Result<Option<CatalogItem>> {
    match deal_party_id(ctx.app(), doc)? {
        Some(id) => Ok(Some(ctx.catalog_item_of(Counterparty::CODE, &id)?)),
        None => Ok(None),
    }
}

fn named(party: Option<&CatalogItem>) -> Party {
    match party {
        Some(card) => Party::Of(card.id),
        None => Party::Unnamed,
    }
}

/// Where goods of a supplier are received: графа 5.1 from abroad, 5.2 in Ukraine.
fn received_from(party: Option<&CatalogItem>) -> Result<Column> {
    Ok(match party {
        Some(card) if is_nonresident(card)? => Column::Imported,
        Some(_) | None => Column::Purchased,
    })
}

const TO_SUPPLIER: &str = "повернення постачальникові";
const FROM_BUYER: &str = "повернення від покупця";

/// A purchase, or a return to the supplier.
fn bought(ctx: &dyn PostingReads, m: &Movement<'_>, out: &mut Sorted) -> Result<()> {
    let party = party_of(ctx, m.doc)?;
    let supplier = named(party.as_ref());
    if m.received {
        let column = received_from(party.as_ref())?;
        out.add_of(column, deal(m, supplier, None), m.volume);
        return Ok(());
    }
    let share = deal(m, supplier, Some(TO_SUPPLIER));
    out.returned_to(party.as_ref(), share, m.volume)
}

/// Goods a supplier delivered right to an own shop, or took back from it.
fn of_shop(ctx: &dyn PostingReads, m: &Movement<'_>, out: &mut Sorted) -> Result<()> {
    let party = party_of(ctx, m.doc)?;
    let to_shop = Movement {
        received: !m.received,
        ..*m
    };
    if m.received {
        let [received, passed] = own_shops::delivered_to_shop(received_from(party.as_ref())?);
        out.add_of(received, deal(m, named(party.as_ref()), None), m.volume);
        out.add_of(passed, own_shop(&to_shop), m.volume);
    } else {
        out.add_of(own_shops::GIVEN_BACK, own_shop(&to_shop), m.volume);
        let share = deal(m, named(party.as_ref()), Some(TO_SUPPLIER));
        out.returned_to(party.as_ref(), share, m.volume)?;
    }
    Ok(())
}

/// A sale or a hand-over for sale by the licence of the buyer, or a return from it.
fn sold(
    ctx: &dyn PostingReads,
    m: &Movement<'_>,
    chosen: &[ChoiceRow],
    out: &mut Sorted,
) -> Result<()> {
    let Some(buyer) = party_of(ctx, m.doc)? else {
        choose(m, "Передача без отримувача", chosen, out);
        return Ok(());
    };
    let abroad = is_nonresident(&buyer)?;
    let party = Party::Of(buyer.id);
    if m.received {
        let column = if abroad {
            Column::Reimported
        } else {
            Column::Returned
        };
        out.add_of(column, deal(m, party, Some(FROM_BUYER)), m.volume);
        return Ok(());
    }

    if abroad {
        out.add_of(Column::Exported, deal(m, party, None), m.volume);
        return Ok(());
    }
    if buyer.data.read(CounterpartyData::F.kind)? == Some(CounterpartyKind::Person) {
        choose(m, "Передача фізичній особі", chosen, out);
        return Ok(());
    }
    let licence = buyer
        .data_draft::<LicenceOfBuyer>()
        .strict()?
        .excise_licence;
    let column = match licence {
        Some(BuyerLicence::Wholesale) => Column::ToWholesale,
        Some(BuyerLicence::Retail) => Column::ToRetail,
        Some(BuyerLicence::None) => Column::ToOthers,
        None => {
            out.obstacle(format!(
                "Покупець «{}»: вкажіть у його картці, яку ліцензію він має — оптову чи роздрібну. Від цього залежить графа звіту: 8.1, 8.2 чи 8.3",
                buyer.name
            ));
            return Ok(());
        }
    };
    out.add_of(column, deal(m, party, None), m.volume);
    Ok(())
}

/// An operation without a column of its own: the program proposes one, the accountant chooses it
/// and explains it. TEMPORARY: until the choice the report is not ready.
fn choose(m: &Movement<'_>, what: &str, chosen: &[ChoiceRow], out: &mut Sorted) {
    let before = chosen.iter().find(|c| {
        c.document.id() == m.doc.id && c.product_kind == m.kind && c.is_received == m.received
    });
    let row = ChoiceRow {
        document: Link::new(m.doc.id),
        operation_kind: what.to_string(),
        product_kind: m.kind,
        is_received: m.received,
        volume: m.volume,
        proposed_column: Some(if m.received {
            Column::Purchased
        } else {
            Column::ToOthers
        }),
        chosen_column: before.and_then(|c| c.chosen_column),
        row_note: before.and_then(|c| c.row_note.clone()),
    };

    match row.explained() {
        Some((column, note)) => {
            let has_party = !matches!(column, Column::Lost | Column::OwnShops);
            if has_party {
                let share = deal(m, Party::Unnamed, Some(note));
                out.add_of(column, share, m.volume);
            } else {
                out.add(column, m.kind, m.volume);
            }
            out.note(column, m.kind, m.volume, note.to_string());
        }
        None if row.chosen_column.is_some_and(|c| !c.fits(m.received)) => out.obstacle(format!(
            "Операції без графи, «{what}» від {}: вибрана графа не підходить — {}",
            format_date_ua(m.doc.date),
            if m.received {
                "товар надійшов на склад"
            } else {
                "товар вибув зі складу"
            }
        )),
        None => out.obstacle(format!(
            "Операції без графи, «{what}» від {}: виберіть графу звіту й напишіть примітку",
            format_date_ua(m.doc.date)
        )),
    }
    out.choices.push(row);
}
