//! The direct labour costs of a month on 23 without a cost object, by employee
//! ([`module_sdk_ledger::ports::LaborHours::costs`]).
//!
//! The entries of the documents say who a cost is for: the credit of 66 names the employee, the
//! entry of the ЄСВ names the cell it took the amount from (`GlEntry::explains`), and a document
//! for one person names the person in its header. The provision for vacations (Дт 23 Кт 471) is
//! computed for a division as a percent of its wages, so an employee takes the part of it that the
//! wages of the employee are of the wages it is computed of ([`provision_base`]): neither the ЄСВ
//! nor the fee of a performer under a contract takes any of it (НП(С)БО 11 п. 13 абз. 2).
//!
//! What belongs to the direct labour costs is one place, [`belongs`]: every payment for the month
//! that stands on 23, with the bonuses, the vacation pay, the ЄСВ and the provision (a provisional
//! decision).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::gl::CarriedSide;
use module_sdk_ledger::ports::LaborCost;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Ref, TypedRow as _};

use crate::payroll::closing::payroll_vacation_reserve::{
    RESERVE_ACCOUNT, WagePlace, provision_base,
};
use crate::payroll::documents::gph_act::GPH_ACT;
use crate::payroll::documents::payroll_accrual::model::AccrualLine;

/// The debits that hold a cost of 23: the account itself, and the elements of class 8 «Витрати на
/// оплату праці» and «Відрахування на соціальні заходи», whose entries keep 23 as their origin.
const DEBITS: [&str; 3] = [
    module_sdk_ledger::acc::PRODUCTION.code(),
    module_sdk_ledger::acc::LABOR_COSTS.code(),
    module_sdk_ledger::acc::SOCIAL_CONTRIBUTIONS.code(),
];

/// The settlements a labour cost is credited to: with the employees (66) and by insurance (65). The
/// fee of an act under a civil-law or a gig contract is one on 685 too, if the policy settles there
/// ([`People::is_fee`]).
const SETTLEMENTS: [&str; 2] = ["65", "66"];

/// The labour costs of `period` without a cost object, the rows of an employee and a side added up.
pub fn labor_costs(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Vec<LaborCost>> {
    let mut costs = costs_of_month(ctx, org, period, &mut |_| Ok(()))?;
    costs.retain(|c| c.side.carrier.is_none());
    Ok(costs)
}

/// A posting of the pay of an employee (Дт 23 Кт 66).
pub(super) struct PostedPay<'a> {
    pub employee: Id,
    pub side: &'a CarriedSide,
    pub amount: Amount,
    pub document: Option<&'a Document>,
    /// The row of the document the amount comes from.
    pub row: Option<&'a Row>,
}

/// The labour costs of `period` with those of the cost objects; `on_pay` sees every posting of the
/// pay.
pub(super) fn costs_of_month(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    on_pay: &mut dyn FnMut(PostedPay<'_>) -> Result<()>,
) -> Result<Vec<LaborCost>> {
    let mut people = People {
        ctx,
        documents: HashMap::new(),
    };
    let mut costs: BTreeMap<(Id, CarriedSide), Amount> = BTreeMap::new();
    // The wages posted by employee and side, with the item of expenses left out: a provision has its
    // own items.
    let mut wages: BTreeMap<(Id, CarriedSide), Amount> = BTreeMap::new();
    let mut provision: Vec<(String, CarriedSide, Amount)> = Vec::new();
    for e in production_debits(ctx, org, period)? {
        let (function, side) = e.entry.function_debit();
        let mut of = belongs(&e.entry);
        if matches!(of, Belongs::Other) && people.is_fee(&e)? {
            of = Belongs::Employee;
        }
        match of {
            Belongs::Employee => {
                let Some(employee) = people.of(&e)? else {
                    continue;
                };
                if module_sdk_ledger::acc::WAGES.covers(&e.entry.cr) {
                    *wages.entry((employee, place_of(&side))).or_default() += e.entry.amount;
                    let (document, row) = people.source(&e)?;
                    on_pay(PostedPay {
                        employee,
                        side: &side,
                        amount: e.entry.amount,
                        document,
                        row,
                    })?;
                }
                *costs.entry((employee, side)).or_default() += e.entry.amount;
            }
            Belongs::Provision => {
                provision.push((function.code().to_string(), side, e.entry.amount));
            }
            Belongs::Other => {}
        }
    }

    if !provision.is_empty() {
        let base = provision_base(ctx, org, period)?;
        share_provision(&mut costs, provision, &base, &wages)?;
    }
    Ok(costs
        .into_iter()
        .filter(|(_, amount)| !amount.is_zero())
        .map(|((employee, side), amount)| LaborCost {
            employee: Ref::new(employee),
            side,
            amount,
        })
        .collect())
}

/// The entries of `period` that debit 23 with labour costs, those of class 8 that keep 23 as their
/// origin among them.
pub(super) fn production_debits(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<StoredGlEntry>> {
    let chart = ctx.chart()?;
    let mut out = Vec::new();
    for account in DEBITS {
        if chart.get(account).is_none() {
            continue;
        }
        let entries = ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            from: Some(period.first_day()),
            to: Some(period.last_day()),
            dr: Some(account.to_string()),
            ..Default::default()
        })?;
        out.extend(entries.into_iter().filter(|e| {
            let (function, _) = e.entry.function_debit();
            function.starts_with(module_sdk_ledger::acc::PRODUCTION.code())
        }));
    }
    Ok(out)
}

/// The row of `doc` whose cell the entry explains.
pub(super) fn explained_row<'d>(doc: &'d Document, entry: &GlEntry) -> Result<Option<&'d Row>> {
    let Some(subject) = entry.explains.as_deref() else {
        return Ok(None);
    };
    let cell = Subject::parse(subject).map_err(Error::internal)?;
    Ok(cell
        .table_cell()
        .and_then(|(table, row, _)| doc.rows(table).get(row)))
}

/// Whose labour cost an entry of 23 is.
enum Belongs {
    Employee,
    /// The provision for vacations of a division.
    Provision,
    Other,
}

/// The direct labour costs (НП(С)БО 16 п. 13, 14): the credit says it.
fn belongs(e: &GlEntry) -> Belongs {
    if e.cr.starts_with(RESERVE_ACCOUNT) {
        Belongs::Provision
    } else if SETTLEMENTS.iter().any(|a| e.cr.starts_with(a)) {
        Belongs::Employee
    } else {
        Belongs::Other
    }
}

/// The side without the item of expenses: the division, the cost object and the set.
pub(super) fn place_of(side: &CarriedSide) -> CarriedSide {
    side.with_sub([None, side.sub[1].clone(), None])
}

/// The employees of the entries, by their documents.
struct People<'a> {
    ctx: &'a dyn PostingReads,
    documents: HashMap<Id, Option<Document>>,
}

impl People<'_> {
    /// Whether an entry is the fee of a performer that the policy settles on 685: the credit alone
    /// does not tell it from a service of another creditor, the act does.
    fn is_fee(&mut self, e: &StoredGlEntry) -> Result<bool> {
        if !module_sdk_ledger::acc::OTHER_CREDITORS.covers(&e.entry.cr) {
            return Ok(false);
        }
        Ok(self
            .document(&e.recorder_id)?
            .is_some_and(|d| d.doc_type == GPH_ACT))
    }

    fn document(&mut self, id: &Id) -> Result<Option<&Document>> {
        let doc = match self.documents.entry(*id) {
            Entry::Occupied(o) => o.into_mut(),
            Entry::Vacant(v) => v.insert(self.ctx.document_opt(id)?),
        };
        Ok(doc.as_ref())
    }

    /// The document of an entry and the row of the cell the entry explains.
    fn source(&mut self, e: &StoredGlEntry) -> Result<(Option<&Document>, Option<&Row>)> {
        let Some(doc) = self.document(&e.recorder_id)? else {
            return Ok((None, None));
        };
        Ok((Some(doc), explained_row(doc, &e.entry)?))
    }

    /// The employee of an entry: that of the row of the cell it explains, else of the header of its
    /// document, else of the credit of 66. `None` for an entry that names nobody (a manual entry on
    /// 65): its amount stays in the pool.
    fn of(&mut self, e: &StoredGlEntry) -> Result<Option<Id>> {
        let ctx = self.ctx;
        // Every payroll document keeps the person under one name, in the header or in a row.
        let person = AccrualLine::F.employee.any();
        if let (Some(doc), row) = self.source(e)? {
            if let Some(row) = row
                && let Some(employee) = row.read(person)?
            {
                return Ok(Some(employee.id()));
            }
            if let Some(employee) = doc.header.read(person)? {
                return Ok(Some(employee.id()));
            }
        }
        let chart = ctx.chart()?;
        let slot = chart
            .get(e.entry.cr.code())
            .and_then(|a| a.subconto.iter().position(|k| k == "employee"));
        match slot.and_then(|i| e.entry.cr_sub[i].as_deref()) {
            None | Some("") => Ok(None),
            Some(id) => Ok(Some(id.parse().map_err(|e| {
                Error::internal(format!("працівник у проводці «{id}»: {e}"))
            })?)),
        }
    }
}

/// Shares every provision between the employees of its division by the wages it is computed of
/// (`base`: by employee, account and division). The wages of an employee posted to several sides of
/// one division (a transfer to a project within the month) are of each side by the share posted
/// there (`wages`). A provision without such wages has no employee and stays in the pool.
fn share_provision(
    costs: &mut BTreeMap<(Id, CarriedSide), Amount>,
    provision: Vec<(String, CarriedSide, Amount)>,
    base: &BTreeMap<WagePlace, Amount>,
    wages: &BTreeMap<(Id, CarriedSide), Amount>,
) -> Result<()> {
    for (account, side, amount) in provision {
        let place = place_of(&side);
        let mut people: Vec<Id> = Vec::new();
        let mut weights: Vec<_> = Vec::new();
        for (of, fund) in base {
            let employee = &of.employee;
            let division = of.division.map(|d| d.to_string());
            if of.account != account || division != place.sub[1] {
                continue;
            }
            let posted: Amount = wages
                .iter()
                .filter(|((id, at), _)| id == employee && at.sub[1] == place.sub[1])
                .map(|(_, a)| *a)
                .sum();
            let Some(here) = wages.get(&(*employee, place.clone())) else {
                continue;
            };
            if !fund.is_positive() || !posted.is_positive() || !here.is_positive() {
                continue;
            }
            people.push(*employee);
            weights.push(fund.decimal() * here.decimal() / posted.decimal());
        }
        if people.is_empty() {
            continue;
        }
        let shares =
            Amount::allocate(amount, &weights).map_err(|e| Error::internal(e.to_string()))?;
        for (employee, share) in people.into_iter().zip(shares) {
            *costs.entry((employee, side.clone())).or_default() += share;
        }
    }
    Ok(())
}
