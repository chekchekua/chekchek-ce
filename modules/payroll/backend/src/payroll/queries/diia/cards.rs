//! The cards that the step «Перевірка вимог Дія Сіті» reads besides the books, and whether they
//! still say what the closed month was computed from.
//!
//! The fingerprint of the closing holds the ledger and the registers. The step also reads the cards
//! of the employees and of the gig contracts, and the accrual kinds. So it writes the digest of the
//! cards of the month into its record ([`CARDS_DIGEST`], [`Cards::of_month`]): their codes, versions
//! and deletion marks.
//!
//! The digest only tells that a card was saved. A card is saved for many things the step does not
//! read (a bank account, a phone, the account of the expenses, a name), and none of them changes the
//! surcharges of the month (пп. 170.14¹.5 ПКУ, ч. 14¹ ст. 8 Закону № 2464-VI). So when the digest
//! differs, [`changed_cards`] takes the cards as they were at the closing from the history of the
//! cards and compares only what the step reads of them for this month:
//!
//! * an employee: the natural person, the type of employment, the days employed in the month at the
//!   main place of work; and, in a month with the ordinary ESV, the grounds of its minimum base;
//! * a gig contract: the specialist and the days of its term in the month;
//! * an accrual kind: whether its pay is preferential income and the base of the taxes. A kind added
//!   after the closing is in no document of the month.
//!
//! The history is trusted only if the cards it gives have the digest that the closing wrote; for a
//! record without a digest (a month without income, a closing by an old release), only if it has the
//! earlier version of every card changed since the closing. Otherwise nobody can tell what the step
//! read, and the month counts as changed.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use module_sdk_ledger::audit::{CardHistory, CardThen, PastCard};
use module_sdk_ledger::closing::{ChangedCard, ChangedCards};
use module_sdk_ledger::info::InfoRecord;
use module_sdk_ledger::people::{EMPLOYEE, EmployeeData};
use module_sdk_ledger::prelude::*;

use super::compliance::computed_record;
use crate::hr::{Employee, EmployeeJob, EmployeeTerms, HR_REGISTER, Timeline};
use crate::payroll::model::catalogs::accrual_kind::standard::ADDED_KINDS;
use crate::payroll::model::catalogs::accrual_kind::{
    ACCRUAL_KIND, AccrualKind, AccrualKindData, Kinds,
};
use crate::payroll::model::catalogs::gph_contract::{
    GPH_CONTRACT, GphContractData, GphContractKind,
};

/// In the records of `payroll.diia_city_compliance` and `payroll.diia_city_surcharge`: the key of
/// the digest ([`digest_of`]) of the cards that the step «Перевірка вимог Дія Сіті» read.
pub const CARDS_DIGEST: &str = "cardsDigest";

/// The key of the codes of the cards of the month, beside [`CARDS_DIGEST`].
pub const CARDS_READ: &str = "cardsRead";

/// «Позначка на вилучення» as a changed field: a marked card is not read.
const DELETION_MARK: &str = "Позначка на вилучення";

/// What the step keeps of the cards it read: their digest ([`CARDS_DIGEST`]) and the codes of the
/// employees and the contracts among them ([`CARDS_READ`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardsRead {
    pub digest: String,
    pub codes: Vec<String>,
}

/// The cards the step chooses from: the employees and the contracts of the organization and the
/// accrual kinds, now or as they were at the closing of a month.
#[derive(Debug, Clone)]
pub(super) struct Cards {
    pub employees: Vec<CatalogItem>,
    pub contracts: Vec<CatalogItem>,
    pub kinds: Vec<CatalogItem>,
}

/// The cards that concern a month, by id.
pub(super) struct OfMonth {
    pub read: CardsRead,
    employees: BTreeSet<Id>,
    contracts: BTreeSet<Id>,
}

/// A gig contract (`payroll.gph_contract`, kind GIG) whose term meets a month ([`gig_contracts`]).
pub(super) struct GigTerm {
    item: CatalogItem,
    /// The gig specialist.
    pub employee: Id,
    pub from: NaiveDate,
    pub to: NaiveDate,
}

/// The gig contracts of `org` whose term meets `first..=last` ([`gig_terms`]).
pub(super) fn gig_contracts(
    ctx: &dyn PostingReads,
    org: &Id,
    first: NaiveDate,
    last: NaiveDate,
) -> Result<Vec<GigTerm>> {
    gig_terms(&contract_cards(ctx, org)?, first, last)
}

/// The cards of the civil-law and gig contracts of `org`; none in a build without the catalog.
fn contract_cards(ctx: &dyn PostingReads, org: &Id) -> Result<Vec<CatalogItem>> {
    if ctx.app().catalog_meta(GPH_CONTRACT).is_none() {
        return Ok(Vec::new());
    }
    ctx.catalog_items(GPH_CONTRACT, Some(org))
}

/// The gig contracts of `cards` that have both dates and whose term meets `first..=last`. They give
/// the gig specialists of the headcount (Закон № 1667-IX, ст. 5 ч. 1 п. 3), and both the headcount
/// ([`super::compliance::month_headcount`]) and [`Cards::of_month`] read them here. A contract
/// without the contractor or a date (a card from an earlier version) does not count.
fn gig_terms(cards: &[CatalogItem], first: NaiveDate, last: NaiveDate) -> Result<Vec<GigTerm>> {
    let mut out = Vec::new();
    for item in cards.iter().filter(|c| !c.is_group) {
        let card = item.data_draft::<GphContractData>().strict()?;
        if card.kind != Some(GphContractKind::Gig) {
            continue;
        }
        if let (Some(employee), Some(from), Some(to)) = (card.employee, card.from, card.to)
            && from <= last
            && to >= first
        {
            out.push(GigTerm {
                item: item.clone(),
                employee: employee.id(),
                from,
                to,
            });
        }
    }
    Ok(out)
}

/// The records of the terms of work of an employee among `records`.
fn records_of<'r>(records: &'r [InfoRecord], employee: &Id) -> Vec<&'r InfoRecord> {
    let id = employee.to_string();
    records
        .iter()
        .filter(|r| r.dims[0].as_deref() == Some(id.as_str()))
        .collect()
}

impl Cards {
    /// The cards as they are now.
    pub fn now(ctx: &ReadCtx<'_>, org: &Id) -> Result<Self> {
        Ok(Cards {
            employees: ctx.catalog_items(EMPLOYEE, Some(org))?,
            contracts: contract_cards(ctx, org)?,
            kinds: Kinds::items(ctx)?,
        })
    }

    /// The cards as they were before the changes `past`; a card whose version the history does not
    /// have stays as it is.
    fn before(&self, past: &[PastCard]) -> Self {
        // The lists of the employees and the contracts have no marked cards, that of the kinds has.
        let back = |cards: &[CatalogItem], catalog: &str, marked: bool| -> Vec<CatalogItem> {
            let changed: Vec<&PastCard> = past
                .iter()
                .filter(|c| c.now.catalog_type == catalog)
                .collect();
            let same = cards
                .iter()
                .filter(|c| !changed.iter().any(|p| p.now.id == c.id));
            let were = changed.iter().filter_map(|p| match &p.then {
                CardThen::Was(card) => Some(card.as_ref()),
                CardThen::Unknown => Some(&p.now),
                CardThen::Absent => None,
            });
            same.chain(were.filter(|c| marked || !c.deletion_mark))
                .cloned()
                .collect()
        };
        Cards {
            employees: back(&self.employees, EMPLOYEE, false),
            contracts: back(&self.contracts, GPH_CONTRACT, false),
            kinds: back(&self.kinds, ACCRUAL_KIND, true),
        }
    }

    /// The cards, besides the documents, that concern month `p`. The step «Перевірка вимог Дія
    /// Сіті», which writes their digest, and [`changed_cards`], which computes it again, follow this
    /// one rule. The cards are:
    /// * the employees whom the dates of their card put in the month (hired by the card, that is
    ///   without an order (`card_hire_applies`), on or before its last day, and not dismissed by it
    ///   before its first day) or whom a personnel record (`payroll.hr`) dated up to its end
    ///   concerns;
    /// * the gig contracts whose term meets the month, and the cards of the gig specialists they
    ///   name. These are the gig specialists of the headcount (Закон № 1667-IX, ст. 5 ч. 1 п. 3);
    /// * the accrual kinds (they say which pay is preferential), without the kinds the program added
    ///   later while their cards are as it seeded them ([`ADDED_KINDS`]): the upgrade that seeds
    ///   them changes nothing in the closed months.
    pub fn of_month(&self, ctx: &dyn PostingReads, org: &Id, p: Period) -> Result<OfMonth> {
        let (first, last) = (p.first_day(), p.last_day());
        let records = ctx.info_history(HR_REGISTER, Some(org), &[])?;
        let by_order: BTreeSet<&str> = records
            .iter()
            .filter(|r| r.period <= last)
            .filter_map(|r| r.dims[0].as_deref())
            .collect();
        let gig = gig_terms(&self.contracts, first, last)?;

        let mut employees: Vec<&CatalogItem> = Vec::new();
        for item in &self.employees {
            // A gig specialist named in a contract of the month counts by the data of the card (the
            // type of employment, the person), whatever the card's dates are.
            let named = by_order.contains(item.id.to_string().as_str())
                || gig.iter().any(|g| g.employee == item.id);
            // Without a record of the month, the employment is the one the card stands for: its
            // hire and dismissal dates, taken through the timeline (`card_hire_applies`).
            if named || timeline(item, &records)?.employed_any(first, last) {
                employees.push(item);
            }
        }
        let contracts: Vec<&CatalogItem> = gig.iter().map(|g| &g.item).collect();
        let kinds: Vec<&CatalogItem> = self
            .kinds
            .iter()
            .filter(|k| {
                let as_seeded = k.version == 1 && !k.deletion_mark;
                !(as_seeded && ADDED_KINDS.contains(&k.code.as_str()))
            })
            .collect();

        let codes = employees
            .iter()
            .map(|c| format!("e {}", c.code))
            .chain(contracts.iter().map(|c| format!("c {}", c.code)))
            .collect();
        Ok(OfMonth {
            read: CardsRead {
                digest: digest_of(&[("e", &employees), ("c", &contracts), ("k", &kinds)]),
                codes,
            },
            employees: employees.iter().map(|c| c.id).collect(),
            contracts: contracts.iter().map(|c| c.id).collect(),
        })
    }
}

fn timeline(employee: &CatalogItem, records: &[InfoRecord]) -> Result<Timeline> {
    Timeline::of_records(
        &Employee::from_item(employee)?,
        records_of(records, &employee.id),
        None,
    )
}

/// The digest of the cards read: each card's code, version (it grows with every save) and deletion
/// mark. It uses the code, which belongs to the card's content and is the same in every database
/// made by the same story, and not the id, which differs. It is a 64-bit FNV-1a over the sorted
/// lines. It only detects a change and protects nothing: a collision would just trust a stale
/// record, with a chance of 2⁻⁶⁴ per change of the cards.
fn digest_of(groups: &[(&str, &[&CatalogItem])]) -> String {
    let mut lines: Vec<String> = Vec::new();
    for (tag, items) in groups {
        for c in items.iter() {
            lines.push(format!(
                "{tag} {} {} {}",
                c.code, c.version, c.deletion_mark
            ));
        }
    }
    lines.sort();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in lines.join("\n").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The cards of the closed month `p` that differ now in what the step read of them (the answer of
/// the step to `ClosingStep::changed_cards`; the rule is in the module documentation). Nothing for a
/// month without a computed record: there is no result to outdate.
pub(crate) fn changed_cards(
    history: &CardHistory<'_, '_>,
    org: &Id,
    p: Period,
) -> Result<ChangedCards> {
    let ctx = history.ctx();
    let Some(record) = computed_record(ctx, org, p)? else {
        return Ok(ChangedCards::default());
    };
    let cards = Cards::now(ctx, org)?;
    let now = cards.of_month(ctx, org, p)?;
    if record.digest.as_ref() == Some(&now.read.digest) {
        return Ok(ChangedCards::default());
    }
    let concerns_month = |card: &CatalogItem, month: &OfMonth| {
        card.catalog_type == ACCRUAL_KIND
            || month.employees.contains(&card.id)
            || month.contracts.contains(&card.id)
    };

    let mut past = history.changed(EMPLOYEE, Some(org))?;
    past.extend(history.changed(GPH_CONTRACT, Some(org))?);
    past.extend(history.changed(ACCRUAL_KIND, None)?);
    let then = cards.before(&past).of_month(ctx, org, p)?;
    past.retain(|c| concerns_month(&c.now, &now) || concerns_month(&c.now, &then));
    let known = match &record.digest {
        Some(digest) => *digest == then.read.digest,
        None => !past.iter().any(|c| matches!(c.then, CardThen::Unknown)),
    };

    let month = MonthRead {
        period: p,
        records: ctx.info_history(HR_REGISTER, Some(org), &[])?,
        ordinary_esv: record.ordinary_esv,
    };
    if !known {
        // The cards without their earlier version are the reason; if every card has one, the
        // history as a whole does not give what the closing read.
        let lost = past.iter().any(|c| matches!(c.then, CardThen::Unknown));
        past.retain(|c| !lost || matches!(c.then, CardThen::Unknown));
    }

    let mut cards = Vec::new();
    for card in &past {
        let fields = if known {
            month.changed(card)?
        } else {
            Some(Vec::new())
        };
        if let Some(fields) = fields {
            cards.push(changed_card(ctx, card, &fields));
        }
    }
    Ok(ChangedCards {
        cards,
        unknown: !known,
    })
}

fn changed_card(ctx: &ReadCtx<'_>, card: &PastCard, fields: &[&str]) -> ChangedCard {
    ChangedCard {
        catalog: card.now.catalog_type.clone(),
        id: card.now.id,
        title: card.now.name.clone(),
        fields: fields
            .iter()
            .map(|f| label_of(ctx, &card.now.catalog_type, f))
            .collect(),
        added: matches!(card.then, CardThen::Absent),
        by: card.by.clone(),
        at: card.at.clone(),
    }
}

/// The label of the field `name` of the card; a name that is no field is the label itself
/// ([`DELETION_MARK`]).
fn label_of(ctx: &ReadCtx<'_>, catalog: &str, name: &str) -> String {
    ctx.app()
        .catalog_meta(catalog)
        .and_then(|m| m.fields.iter().find(|f| f.name == name))
        .map_or_else(|| name.to_string(), |f| f.label.clone())
}

/// What the step reads of a card for a month.
struct MonthRead {
    period: Period,
    /// The terms of work of the organization (`payroll.hr`).
    records: Vec<InfoRecord>,
    /// [`ComputedRecord::ordinary_esv`](super::compliance::ComputedRecord::ordinary_esv).
    ordinary_esv: bool,
}

/// The values the step reads of a card, by the name of the field, in the order of the card.
type ValuesRead = Vec<(&'static str, String)>;

impl MonthRead {
    /// The names of the fields of `card` that the step reads and that differ from the closing, none
    /// for an added card; `None` if nothing the step reads has changed.
    fn changed(&self, card: &PastCard) -> Result<Option<Vec<&'static str>>> {
        match &card.then {
            CardThen::Was(was) => {
                let fields = self.differs(was, &card.now)?;
                Ok((!fields.is_empty()).then_some(fields))
            }
            CardThen::Absent => Ok(self.counts_added(&card.now)?.then(Vec::new)),
            CardThen::Unknown => Ok(Some(Vec::new())),
        }
    }

    /// Whether a card added after the closing gives the month a specialist: an employee with days
    /// at the main place of work, or a gig contract. A kind is in no document of the closed month; a
    /// gig specialist comes with the contract.
    fn counts_added(&self, card: &CatalogItem) -> Result<bool> {
        Ok(match card.catalog_type.as_str() {
            EMPLOYEE => !self
                .days_at_main_place(&Employee::from_item(card)?, card)?
                .is_empty(),
            GPH_CONTRACT => true,
            _ => false,
        })
    }

    /// The days of the month employed at the main place of work, the only ones on the staff list
    /// (`month_headcount`): a dismissal in a later month changes nothing here.
    fn days_at_main_place(
        &self,
        e: &Employee,
        card: &CatalogItem,
    ) -> Result<Vec<(NaiveDate, NaiveDate)>> {
        if !e.is_main() {
            return Ok(Vec::new());
        }
        let days =
            timeline(card, &self.records)?.clip(self.period.first_day(), self.period.last_day());
        Ok(days.into_iter().map(|(from, to, _)| (from, to)).collect())
    }

    /// The names of the fields that the step reads and that differ between two versions of a card.
    fn differs(&self, was: &CatalogItem, now: &CatalogItem) -> Result<Vec<&'static str>> {
        // The mark hides a card from the step; a marked kind is still the kind of its documents.
        if was.deletion_mark != now.deletion_mark && now.catalog_type != ACCRUAL_KIND {
            return Ok(vec![DELETION_MARK]);
        }
        let (was, now) = (self.values(was)?, self.values(now)?);
        Ok(now
            .iter()
            .filter(|value| !was.contains(value))
            .map(|(name, _)| *name)
            .collect())
    }

    fn values(&self, card: &CatalogItem) -> Result<ValuesRead> {
        match card.catalog_type.as_str() {
            EMPLOYEE => self.of_employee(card),
            GPH_CONTRACT => self.of_contract(card),
            _ => self.of_kind(card),
        }
    }

    fn of_employee(&self, card: &CatalogItem) -> Result<ValuesRead> {
        let e = Employee::from_item(card)?;
        let (data, job, terms) = (EmployeeData::F, EmployeeJob::F, EmployeeTerms::F);
        let days = self.days_at_main_place(&e, card)?;
        let day = |d: Option<NaiveDate>| d.map_or_else(String::new, |d| d.to_string());
        let mut out = vec![
            (data.person.name(), e.person.id().to_string()),
            (job.employment_type.name(), e.employment.code().to_string()),
            (data.hire_date.name(), day(days.first().map(|s| s.0))),
            (data.dismissal_date.name(), day(days.last().map(|s| s.1))),
        ];
        // The minimum base of the ordinary ESV and its rate (`esv_minimum_refusal`,
        // `Rates::esv_percent_for`).
        if self.ordinary_esv {
            out.push((terms.contract_kind.name(), e.nonfixed_hours().to_string()));
            out.push((terms.disabled.name(), e.disabled.to_string()));
            out.push((terms.esv_min_exempt.name(), e.esv_min_exempt.to_string()));
        }
        Ok(out)
    }

    fn of_contract(&self, card: &CatalogItem) -> Result<ValuesRead> {
        let f = GphContractData::F;
        let terms = gig_terms(
            std::slice::from_ref(card),
            self.period.first_day(),
            self.period.last_day(),
        )?;
        let kind = card.data_draft::<GphContractData>().strict()?.kind;
        let mut out = vec![(
            f.kind.name(),
            kind.map_or_else(String::new, |k| k.code().to_string()),
        )];
        // A term outside the month gives it no days.
        let term = terms.first();
        let day = |d: Option<NaiveDate>| d.map_or_else(String::new, |d| d.to_string());
        out.push((
            f.employee.name(),
            term.map_or_else(String::new, |t| t.employee.to_string()),
        ));
        out.push((
            f.from.name(),
            day(term.map(|t| t.from.max(self.period.first_day()))),
        ));
        out.push((
            f.to.name(),
            day(term.map(|t| t.to.min(self.period.last_day()))),
        ));
        Ok(out)
    }

    #[expect(
        clippy::unused_self,
        reason = "one of the three readers of a card; a kind is read whatever the month is"
    )]
    fn of_kind(&self, card: &CatalogItem) -> Result<ValuesRead> {
        let kind = AccrualKind::from_item(card)?;
        let f = AccrualKindData::F;
        Ok(vec![
            (f.pdfo.name(), kind.pdfo.to_string()),
            (f.esv.name(), kind.esv.to_string()),
            (f.tax_only.name(), kind.tax_only.to_string()),
            (
                f.diia_preferential.name(),
                kind.diia_preferential.to_string(),
            ),
        ])
    }
}
