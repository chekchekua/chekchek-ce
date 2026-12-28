//! `closing.services_cost` (42): the cost of the services provided, Дт 903 Кт 23 for the costs of
//! 23 whose revenue is recognized (НП(С)БО 16 «Витрати» п. 7: the costs are recognized with the
//! revenue they were incurred for; п. 11: the cost of the services sold in the period; НП(С)БО 9
//! «Запаси» п. 6: the work in progress of services is the costs of the unfinished services whose
//! revenue is not recognized yet).
//!
//! Runs after the allocation of the overhead (40) and before the closing of 90 to 79 (70) and the
//! profit tax (80). It does not handle the costs of an organization whose production module keeps
//! 23 itself (the port `module_sdk_ledger::ports::OverheadDistributor`, as in step 40). It works by
//! the object of costs ([`module_sdk_ledger::ports::cost_object_key`]: the service or the project
//! of the subconto «Номенклатура», else the pool «без об'єкта»), in one order
//! ([`crate::domain::services_cost`]):
//! 1. what a posted count («Інвентаризація незавершених послуг», or a count of the production
//!    module through the port `module_sdk_ledger::ports::WipCount`) keeps on 23 stays there, in a
//!    month without revenue too; the share of the later months goes from the last count;
//! 2. an object: its revenue is that from services (703), never that of products or goods (701,
//!    702). An object that is a product (an output from 23 to 25, 26 or an item «Готова продукція»)
//!    is kept with a warning (a provisional decision). Without its revenue in the month, the costs
//!    stay on 23; with it, the step writes off cumulatively the share that the revenue from the
//!    start makes of the price of the contract. For a contract without a price, it writes off the
//!    whole remainder with a warning. The costs of a project in general go by the revenue of the
//!    project and its stages; a stage without a price goes by the price of its project. A return or
//!    reduced costs give a storno. The capitalized objects are left to their own step;
//! 3. a credit balance of 23 is brought to zero by a storno of 903, with a warning;
//! 4. the pool «без об'єкта» follows the policy option `closing.unassignedServiceCosts`. By default
//!    the whole remainder is written off in a month with revenue from services, with a warning
//!    naming the amount. The exception is an organization that outputs products from 23 (Кт 23 Дт
//!    25, 26 from the start): there the pool may be the work in progress of the products, so the
//!    default keeps it, with a warning naming the amount (the mixed case is an open reading). The
//!    labour costs left there while several objects have costs give a warning of their own.
//!
//! The step credits 23 by the balance rows of the key it read ([`close_from`], rule П1): the amount
//! of the key first, then its split between the rows by side
//! (`module_sdk_ledger::gl::split_by_rows`). The credit is each row as read (the slots, the cost
//! object, the set); the debit of 903 takes the same cost object and set, with the item of the
//! object (П2/П3). An object with a cost object has its own price (`cost_object_prices`); an item
//! takes the price of the contract of its revenue
//! ([`crate::queries::services_cost::object_terms`]). The step warns about costs that came after
//! the revenue of their object. Work in progress without a movement is the signal «Незавершене
//! виробництво без руху» of «Потребує уваги» ([`crate::review::service_wip`]: its months are a
//! setting, which the closing does not read).
//!
//! For a ФОП (who keeps no accounting, Закон № 996-XIV ч. 1 ст. 2), the step only gives the
//! management result by the chart; the single tax and the PDFO of a ФОП do not depend on 23.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;

use crate::model::changed_rules::by_cost_objects;
use crate::rules::notices::ClosingNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::object::{
    AnalyticObject, AnalyticObjectData, ClosingMode, ObjectState,
};
use module_sdk_ledger::catalog::Names;
use module_sdk_ledger::closing::RunningTotal;
use module_sdk_ledger::core_catalogs::{ItemData, ItemKind};
use module_sdk_ledger::gl::{CarriedSide, SideBalanceRow, split_by_rows};
use module_sdk_ledger::kinds::{Contract, Division, ExpenseItem, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{
    CostObjectKey, KeyRef, LaborHours, WipWriteOff, cost_object_key, counted_object_key,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, Ref};

use super::accrued_revenue::method_on;
use super::links::account_card;
use super::overhead_allocation::overhead_distributed_elsewhere;
use crate::domain::format::{money, period_title};
use crate::domain::services_cost::{
    ContractTerms, Counted, Decision, MonthActivity, ObjectFacts, ObjectWhy, PoolWhy, RevenueBasis,
    Since, object_decision, pool_decision,
};
use crate::domain::services_cost_former;
use crate::model::policy::{ClosingPolicy, UnassignedServiceCosts};
use crate::queries::services_cost::{
    Movements23, ObjectMovements, ObjectRevenue, balances, counts, last_counts, movements, net_of,
    object_terms, other_income, revenue, up_to,
};
use module_sdk_ledger::analytics::revenue_methods::RevenueMethod;
use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::closing::gl::end_of;

pub struct ServicesCost;

module_sdk_ledger::closing_step_kind!(
    /// The step `closing.services_cost` (42).
    pub ServicesCostStep = "closing.services_cost"
);

/// The warning for a contract whose revenue is recognized in part.
pub const PARTIAL_REVENUE: &str = "Дохід за договором визнано частково. Собівартість визначена пропорційно частці визнаного доходу. Для точного розподілу витрат рекомендується вести облік за етапами або оформити інвентаризацію незавершених послуг.";

/// The accounts the step posts to.
const POSTS_TO: &[&str] = &[acc::COST_OF_SERVICES.code(), acc::PRODUCTION.code()];

/// Reads the stored value of a subconto back as a reference (an empty one gives none); a value that
/// is not an id means damaged books and is an error.
pub(super) fn ref_of<K: Kind>(value: Option<&str>) -> Result<Option<Ref<K>>> {
    match value {
        None | Some("") => Ok(None),
        Some(v) => match v.parse::<Id>() {
            Ok(id) => Ok(Some(Ref::new(id))),
            Err(e) => Err(Error::internal(format!(
                "аналітика рахунку 23 «{v}» не є посиланням на довідник: {e}"
            ))),
        },
    }
}

/// The entries Дт 903 Кт 23 that write off `amount` of an object from its balance rows by side. П1:
/// the amount of the key comes first, then [`split_by_rows`] splits it in proportion to the debit
/// balances of the rows, giving out the kopecks by the largest remainder. П2: the credit is each
/// row as read (the item of expenses, the division, the item, the cost object, the set). П3: the
/// debit of 903 takes the same cost object and set, and the item of the object: the item of the
/// key, or of the row for a cost object (the typed sides of the chart).
fn close_from(
    sides: &[(CarriedSide, Amount)],
    key: &CostObjectKey,
    amount: Amount,
    content: &str,
) -> Result<Vec<GlEntry>> {
    let mut out = Vec::new();
    for (side, share) in split_by_rows(amount, sides)? {
        let item = match key.of() {
            KeyRef::Item(item) => Some(item),
            KeyRef::CostObject(_) | KeyRef::Pool => side.sub[2].as_deref(),
        };
        let credit = acc::PRODUCTION.with((
            ref_of::<ExpenseItem>(side.sub[0].as_deref())?,
            ref_of::<Division>(side.sub[1].as_deref())?,
            ref_of::<Item>(side.sub[2].as_deref())?,
        ));
        let e = acc::entry(
            acc::COST_OF_SERVICES.with(ref_of::<Item>(item)?),
            credit,
            share,
        );
        let debit = side.with_sub(e.dr_sub.clone());
        out.push(e.dr_carried(&debit).cr_carried(&side).content(content));
    }
    Ok(out)
}

/// The name of the object of a key (a cost object, an item) for the texts of the step.
fn key_name(names: &Names<'_>, key: &CostObjectKey) -> String {
    match key.of() {
        KeyRef::CostObject(id) => names.opt(Some(&id.to_string())),
        KeyRef::Item(item) => names.opt(Some(item)),
        KeyRef::Pool => names.opt(None),
    }
}

impl ClosingStep for ServicesCost {
    // 2: the key «cost object → item → pool», the price of a cost object from its card, the credit
    // of 23 by the rows of the key as read. The rules of the cost objects did not raise it: a month
    // closed before them keeps the former rule (`changed_rules::COST_OBJECTS`)
    fn version(&self) -> u32 {
        2
    }
    fn code(&self) -> &str {
        ServicesCostStep::CODE
    }

    fn label(&self) -> &str {
        "Собівартість наданих послуг (23 → 903)"
    }

    fn order(&self) -> u32 {
        42
    }

    fn posts_to(&self) -> &[&str] {
        POSTS_TO
    }

    fn running_total(&self, _period: Period) -> RunningTotal {
        // The cost on 23 less the work in progress.
        RunningTotal::OfBooks
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if overhead_distributed_elsewhere(&read, org, period.last_day())? {
            let mut out = StepOutcome::skipped();
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::ServicesCostByProduction,
                "Собівартість і незавершене виробництво веде модуль Виробництво",
            )));
            return Ok(out);
        }
        let by_key = balances(&read, org, end_of(period))?;
        let moves = movements(&read, org, period.last_day())?;
        if by_key.is_empty() && moves.by_key.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let month = Month::load(&read, org, period, moves)?;

        // An object with nothing on 23 is here for a storno of what was written off earlier.
        let keys: BTreeSet<&CostObjectKey> =
            by_key.keys().chain(month.moves.by_key.keys()).collect();
        let mut out = StepOutcome::default();
        let mut total = Amount::ZERO;
        let mut left = Vec::new();
        for key in keys {
            let rows = match by_key.get(key) {
                Some(rows) => rows.as_slice(),
                None => &[],
            };
            let costs = Costs {
                key,
                rows,
                balance: net_of(rows),
            };
            if month.leaves(&costs)? {
                continue;
            }
            let written = if key.is_assigned() {
                month.write_off_object(&costs, &mut out)?
            } else {
                month.write_off_pool(&costs, &mut out)?
            };
            total += written;
            left.push((key, costs.balance - written));
        }

        month.remind_of_labor(&mut out)?;
        month.remind_of_other_income(left, &mut out)?;
        if total.is_positive() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::ServicesCostWrittenOff,
                format!(
                    "{}: на собівартість наданих послуг списано {} (Дт 903 Кт 23)",
                    period_title(period),
                    money(total)
                ),
            )));
        }
        if out.movements.is_empty() && out.diagnostics.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        out.skipped = out.movements.is_empty();
        Ok(out)
    }
}

/// The costs of a key on 23 at the end of the month.
struct Costs<'k> {
    key: &'k CostObjectKey,
    rows: &'k [SideBalanceRow],
    /// The net of the rows.
    balance: Amount,
}

impl Costs<'_> {
    /// Дт 903 Кт 23 for `amount`; a negative one is a storno. A storno of an object that has
    /// nothing left on 23 goes by what each row gave to 90 (`written`).
    fn write_off(
        &self,
        amount: Amount,
        written: Option<&BTreeMap<CarriedSide, Amount>>,
        content: &str,
        out: &mut StepOutcome,
    ) -> Result<()> {
        if amount.is_zero() {
            return Ok(());
        }
        let on_balance: Vec<(CarriedSide, Amount)> =
            self.rows.iter().map(|r| (r.side.clone(), r.net)).collect();
        let sides = match written {
            Some(written) if on_balance.is_empty() => {
                written.iter().map(|(s, a)| (s.clone(), *a)).collect()
            }
            _ => on_balance,
        };
        for entry in close_from(&sides, self.key, amount, content)? {
            out.movements.entry(entry);
        }
        Ok(())
    }
}

/// What the write-off of the month goes by.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    moves: Movements23,
    revenues: BTreeMap<CostObjectKey, ObjectRevenue>,
    /// The revenue from services of the month, of every object.
    services_revenue: Amount,
    counted: BTreeMap<CostObjectKey, Counted>,
    /// The last day of the month of the last earlier count: the reference point of an object.
    last_counts: BTreeMap<CostObjectKey, NaiveDate>,
    objects: Objects,
    mode: UnassignedServiceCosts,
    /// The policy allocates the labour costs between the objects (step 31).
    allocates_labor: bool,
    /// The month was closed before the rules of the cost objects: it goes by the former one
    /// ([`crate::domain::services_cost_former`]).
    former: bool,
    names: Names<'a>,
}

/// An object whose costs are written off, for the texts of the warnings.
struct WrittenOff<'m> {
    name: String,
    key: &'m CostObjectKey,
    revenue: &'m ObjectRevenue,
    terms: ContractTerms,
    amount: Amount,
    left: Amount,
}

impl<'a, 'c> Month<'a, 'c> {
    fn load(
        read: &'a ReadCtx<'c>,
        org: &'a Id,
        period: Period,
        moves: Movements23,
    ) -> Result<Self> {
        let to = period.last_day();
        let policy = ClosingPolicy::for_org(read, org, to)?;
        let (own, services_revenue) = revenue(read, org, period)?;
        let objects = Objects::read(read, moves.by_key.keys().chain(own.keys()), to)?;
        let former = !by_cost_objects(read, org, period)?;
        let revenues = if former {
            own
        } else {
            objects.with_stages(own)
        };
        Ok(Month {
            read,
            org,
            period,
            moves,
            revenues,
            services_revenue,
            counted: counts(read, org, period)?,
            last_counts: last_counts(read, org, period)?,
            objects,
            former,
            mode: policy.unassigned_service_costs,
            allocates_labor: policy.labor_by_cost_objects.is_on(),
            names: read.names(),
        })
    }

    /// Warns of the labour costs of the month without an object while several objects have costs: the
    /// policy does not allocate them, so the cost of every object is short of them (НП(С)БО 16 п. 11,
    /// 13).
    fn remind_of_labor(&self, out: &mut StepOutcome) -> Result<()> {
        if self.former || self.allocates_labor {
            return Ok(());
        }
        let month = self.period.first_day();
        let has_costs = |m: &ObjectMovements| m.costs.get(&month).is_some_and(|a| a.is_positive());
        let objects = self
            .moves
            .by_key
            .iter()
            .filter(|(key, m)| key.cost_object().is_some() && has_costs(m))
            .count();
        if objects < 2 {
            return Ok(());
        }
        let Some(port) = self.read.app().port::<dyn LaborHours>() else {
            return Ok(());
        };
        let labor: Amount = port
            .costs(self.read, Ref::new(*self.org), self.period)?
            .iter()
            .filter(|c| !cost_object_key(&c.side.read()).is_assigned())
            .map(|c| c.amount)
            .sum();
        if labor.is_positive() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::LaborNotAllocated,
                format!(
                    "{}: оплата праці {} стоїть на рахунку 23 без об'єкта витрат, а об'єктів з витратами місяця — {objects}. Їхня собівартість визначена без неї. Увімкніть розподіл за годинами в обліковій політиці або віднесіть цю оплату на рахунок 91",
                    period_title(self.period),
                    money(labor)
                ),
            )));
        }
        Ok(())
    }

    /// Warns of the costs that stay on 23 while the income from services is on 713 or 719: the step
    /// writes costs off only by the revenue of 703, so such costs leave the profit of the month
    /// overstated (НП(С)БО 16 п. 7). `left` is what the step left of each key.
    fn remind_of_other_income(
        &self,
        left: Vec<(&CostObjectKey, Amount)>,
        out: &mut StepOutcome,
    ) -> Result<()> {
        let mut kept = Vec::new();
        for (key, amount) in left {
            let explained = self.counted.contains_key(key)
                || (key.is_assigned() && self.revenues.contains_key(key))
                || self.is_product(key)?;
            if amount.is_positive() && !explained {
                kept.push((key, amount));
            }
        }
        if kept.is_empty() {
            return Ok(());
        }

        let income = other_income(self.read, self.org, self.period)?;
        if !income.is_positive() {
            return Ok(());
        }

        let total: Amount = kept.iter().map(|(_, amount)| *amount).sum();
        let costs: Vec<String> = kept
            .iter()
            .map(|(key, amount)| match key.of() {
                KeyRef::Pool => format!("без об'єкта витрат {}", money(*amount)),
                KeyRef::Item(_) | KeyRef::CostObject(_) => {
                    format!("«{}» {}", key_name(&self.names, key), money(*amount))
                }
            })
            .collect();
        out.diagnostics.push(
            Diagnostic::from(Notice::new(
                ClosingNotice::ServicesCostOfOtherIncome,
                format!(
                    "{}: дохід послуг на рахунках 713 і 719 — {}, а на рахунку 23 лишилися витрати {}: {}",
                    period_title(self.period),
                    money(income),
                    money(total),
                    costs.join("; ")
                ),
            ))
            .cause("Закриття списує витрати послуг з рахунку 23 лише за доходом на 703. Якщо це витрати на послугу з доходом на 713 або 719, прибуток місяця завищено (НП(С)БО 16 п. 7)")
            .link(self.card()),
        );
        Ok(())
    }

    /// Whether the costs of a key are those of a product: it has an output from 23, or its item is
    /// one.
    fn is_product(&self, key: &CostObjectKey) -> Result<bool> {
        let output = match key.of() {
            KeyRef::Pool => self.moves.product_output,
            KeyRef::Item(_) | KeyRef::CostObject(_) => match self.moves.by_key.get(key) {
                Some(moves) => moves.product_output,
                None => Amount::ZERO,
            },
        };
        if output.is_positive() {
            return Ok(true);
        }
        match key.item() {
            Some(item) => is_product(self.read, item),
            None => Ok(false),
        }
    }

    /// Whether the step has nothing to do with the costs of a key.
    fn leaves(&self, costs: &Costs<'_>) -> Result<bool> {
        if self.former {
            return Ok(!costs.balance.is_positive());
        }
        if self.objects.is_capitalized(costs.key) {
            return Ok(true);
        }
        Ok(costs.balance.is_zero() && !self.reduced(costs.key)?)
    }

    /// Whether the revenue or the costs of an object fell in the month (a return, a corrected cost):
    /// what was written off earlier may need a storno. A stage without its own price goes by the
    /// revenue of its project, so a return of the project reduces the stage too.
    fn reduced(&self, key: &CostObjectKey) -> Result<bool> {
        if self.costs_fell(key) || self.revenue_fell(key) {
            return Ok(true);
        }
        if self.objects.above(key).is_empty() || self.own_terms(key)? != ContractTerms::WithoutPrice
        {
            return Ok(false);
        }
        Ok(self
            .priced_project(key)?
            .is_some_and(|(project, _)| self.revenue_fell(&project)))
    }

    fn revenue_fell(&self, key: &CostObjectKey) -> bool {
        self.revenues
            .get(key)
            .is_some_and(|r| r.month.is_negative())
    }

    /// The price of an object itself, without that of its project.
    fn own_terms(&self, key: &CostObjectKey) -> Result<ContractTerms> {
        object_terms(
            self.read,
            self.org,
            key,
            &ObjectRevenue::default(),
            self.period.last_day(),
        )
    }

    fn costs_fell(&self, key: &CostObjectKey) -> bool {
        self.moves
            .by_key
            .get(key)
            .and_then(|m| m.costs.get(&self.period.first_day()))
            .is_some_and(|a| a.is_negative())
    }

    /// The link to the card of 23 for the month.
    fn card(&self) -> Link {
        account_card(
            self.org,
            self.period.first_day(),
            self.period.last_day(),
            acc::PRODUCTION.code(),
        )
    }

    /// Writes off the costs without an object by the policy. Returns the amount.
    fn write_off_pool(&self, costs: &Costs<'_>, out: &mut StepOutcome) -> Result<Amount> {
        let decide = if self.former {
            services_cost_former::pool_decision
        } else {
            pool_decision
        };
        let Decision { write_off, why } = decide(
            costs.balance,
            MonthActivity {
                service_revenue: self.services_revenue.is_positive(),
                product_output: self.moves.product_output.is_positive(),
            },
            self.counted.get(costs.key).copied(),
            self.mode,
        );

        costs.write_off(
            write_off,
            None,
            "Собівартість наданих послуг: витрати без об'єкта витрат",
            out,
        )?;
        let left = costs.balance - write_off;
        out.diagnostics
            .extend(pool_diagnostic(why, write_off, left, self.card()));
        Ok(write_off)
    }

    /// Writes off the costs of an object by its revenue. Returns the amount.
    fn write_off_object(&self, costs: &Costs<'_>, out: &mut StepOutcome) -> Result<Amount> {
        let name = key_name(&self.names, costs.key);
        let no_revenue = ObjectRevenue::default();
        // An object without revenue from the start has zeros.
        let revenue = match self.revenues.get(costs.key) {
            Some(revenue) => revenue,
            None => &no_revenue,
        };
        // The costs of a stage without its own price are costs of its project.
        let own_price = object_terms(
            self.read,
            self.org,
            costs.key,
            revenue,
            self.period.last_day(),
        )?;
        let project = match own_price {
            ContractTerms::WithoutPrice if !self.former => self.priced_project(costs.key)?,
            ContractTerms::WithoutPrice | ContractTerms::Priced(_) | ContractTerms::Several => None,
        };
        let (revenue, terms) = match &project {
            // A project includes the revenue of its stages, so one without any has none either.
            Some((key, price)) => match self.revenues.get(key) {
                Some(whole) => (whole, ContractTerms::Priced(*price)),
                None => (revenue, ContractTerms::Priced(*price)),
            },
            None => (revenue, own_price),
        };
        let facts = self.facts(costs, revenue, terms, project.as_ref().map(|(key, _)| key))?;
        let moves = self.moves.by_key.get(costs.key);
        let Decision { write_off, why } = if self.former {
            let turnovers = moves.map_or_else(Default::default, |m| m.former);
            services_cost_former::object_decision(&facts, turnovers)
        } else {
            object_decision(&facts)
        };

        let written = moves.map(|m| &m.written_rows);
        costs.write_off(
            write_off,
            written,
            &format!("Собівартість наданих послуг «{name}»"),
            out,
        )?;
        if let Some((key, _)) = &project
            && !write_off.is_zero()
        {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ClosingNotice::ServicesStageWithoutPrice,
                format!(
                    "«{name}»: етап без власної ціни — собівартість визначено за часткою доходу об'єкта «{}»",
                    key_name(&self.names, key)
                ),
            )));
        }
        let object = WrittenOff {
            name,
            key: costs.key,
            revenue,
            terms: facts.terms,
            amount: write_off,
            left: costs.balance - write_off,
        };
        out.diagnostics
            .extend(object_diagnostic(&object, why, self.card()));
        Ok(write_off)
    }

    /// The nearest project above a stage that has a price, with the price.
    fn priced_project(&self, key: &CostObjectKey) -> Result<Option<(CostObjectKey, Amount)>> {
        for above in self.objects.above(key) {
            if let ContractTerms::Priced(price) = self.own_terms(&above)? {
                return Ok(Some((above, price)));
            }
        }
        Ok(None)
    }

    /// `priced_by`: the project whose price and revenue a stage without a price takes.
    fn facts(
        &self,
        costs: &Costs<'_>,
        revenue: &ObjectRevenue,
        terms: ContractTerms,
        priced_by: Option<&CostObjectKey>,
    ) -> Result<ObjectFacts> {
        // An object without movements from the start has zeros.
        let none = ObjectMovements::default();
        let moves = match self.moves.by_key.get(costs.key) {
            Some(moves) => moves,
            None => &none,
        };
        let since = match self.last_counts.get(costs.key) {
            Some(counted) => Since {
                revenue: up_to(&revenue.by_month, *counted),
                written: up_to(&moves.written, *counted),
            },
            None => Since::default(),
        };
        let product = self.is_product(costs.key)?;

        Ok(ObjectFacts {
            balance: costs.balance,
            revenue_month: revenue.month,
            revenue_to_date: revenue.to_date,
            written_to_date: moves.written.values().copied().sum(),
            costs_fell: self.costs_fell(costs.key),
            since,
            terms,
            count: self.counted.get(costs.key).copied(),
            completed: self.objects.is_completed(costs.key)
                || priced_by.is_some_and(|p| self.objects.is_completed(p)),
            revenue_by: match costs.key.cost_object() {
                Some(id)
                    if method_on(
                        self.read,
                        Ref::new(*self.org),
                        Ref::new(*id),
                        self.period.last_day(),
                    )? != RevenueMethod::ByActs =>
                {
                    RevenueBasis::Earned
                }
                Some(_) | None => RevenueBasis::Acts,
            },
            product,
        })
    }
}

/// What the cards of the cost objects say to the step.
#[derive(Debug, Default)]
struct Objects(BTreeMap<Id, ObjectCard>);

#[derive(Debug)]
struct ObjectCard {
    key: CostObjectKey,
    capitalized: bool,
    completed: bool,
    /// The project of a stage.
    project: Option<Id>,
}

impl Objects {
    /// The cards of the cost objects of `keys` and of the projects above them, at `date`.
    fn read<'k>(
        read: &ReadCtx<'_>,
        keys: impl Iterator<Item = &'k CostObjectKey>,
        date: NaiveDate,
    ) -> Result<Self> {
        let mut out = BTreeMap::new();
        let mut next: Vec<Id> = keys.filter_map(|k| k.cost_object().copied()).collect();
        while let Some(id) = next.pop() {
            if out.contains_key(&id) {
                continue;
            }
            let Some(item) = read.catalog_item_opt(&id)? else {
                continue;
            };
            let data = item.data::<AnalyticObjectData>()?;
            let project = data.stage_of.map(|p| p.id());
            next.extend(project);
            out.insert(
                id,
                ObjectCard {
                    key: counted_object_key(Some(Ref::new(id)), None),
                    capitalized: data.closing_mode == Some(ClosingMode::Capitalized),
                    completed: data.state == ObjectState::Finished
                        && data.completed_on.is_none_or(|d| d <= date),
                    project,
                },
            );
        }
        Ok(Objects(out))
    }

    fn card(&self, key: &CostObjectKey) -> Option<&ObjectCard> {
        self.0.get(key.cost_object()?)
    }

    fn is_capitalized(&self, key: &CostObjectKey) -> bool {
        self.card(key).is_some_and(|c| c.capitalized)
    }

    fn is_completed(&self, key: &CostObjectKey) -> bool {
        self.card(key).is_some_and(|c| c.completed)
    }

    /// The projects above a stage, the nearest first.
    fn above(&self, key: &CostObjectKey) -> Vec<CostObjectKey> {
        let mut out = Vec::new();
        let mut at = self.card(key).and_then(|c| c.project);
        // The card check allows no cycles; the length guards a damaged one.
        while let Some(card) = at.and_then(|id| self.0.get(&id))
            && out.len() < self.0.len()
        {
            out.push(card.key.clone());
            at = card.project;
        }
        out
    }

    /// The revenue of every object with that of its stages: the costs of a project in general go
    /// by the share of the whole revenue of the project.
    fn with_stages(
        &self,
        own: BTreeMap<CostObjectKey, ObjectRevenue>,
    ) -> BTreeMap<CostObjectKey, ObjectRevenue> {
        let mut out = own.clone();
        for (key, revenue) in &own {
            for project in self.above(key) {
                out.entry(project).or_default().add(revenue);
            }
        }
        out
    }
}

/// The diagnostic of an object with its costs: why they are written off or kept.
fn object_diagnostic(object: &WrittenOff<'_>, why: ObjectWhy, card: Link) -> Option<Diagnostic> {
    let (name, written, left) = (&object.name, object.amount, object.left);
    if written.is_negative() && why != ObjectWhy::Negative {
        return Some(
            Diagnostic::from(Notice::new(
                ClosingNotice::ServicesCostReduced,
                format!(
                    "«{name}»: дохід або витрати місяця зменшено — собівартість зменшено на {} (сторно Дт 903 Кт 23)",
                    money(-written)
                ),
            ))
            .link(card),
        );
    }
    let diagnostic = match why {
        ObjectWhy::Share(_) => partial_revenue(object).link(card),
        ObjectWhy::WithoutPrice => without_price(object),
        ObjectWhy::SeveralContracts => {
                Diagnostic::from(Notice::new(ClosingNotice::ServicesSeveralContracts,
                    format!(
                        "«{name}»: дохід визнано за кількома договорами — на собівартість списано весь залишок {}",
                        money(written)
                    )))
                .cause("Витрати на рахунку 23 ведуться за послугою, а не за договором: витрати різних договорів однієї послуги не розрізнити")
                .link(card)
        }
        ObjectWhy::AfterEarlierRevenue => {
                Diagnostic::from(Notice::new(ClosingNotice::ServicesCostsAfterRevenue,
                    format!(
                        "Витрати за об'єктом «{name}», дохід за яким визнано раніше: {} лишаються на рахунку 23",
                        money(left)
                    )))
                .cause("У місяці доходу за об'єктом немає, а його витрати зазвичай прийшли після акта замовнику (акт субпідрядника наступного місяця)")
                .link(card)
        }
        ObjectWhy::CountWritesOff(reason) => {
            let because = match reason {
                WipWriteOff::Completed => "договір завершено",
                WipWriteOff::Unrecoverable => "відшкодування не очікується",
            };
            Diagnostic::from(Notice::new(ClosingNotice::ServicesWrittenOffByCount,
                format!(
                    "«{name}»: за інвентаризацією ({because}) на собівартість списано весь залишок {}",
                    money(written)
                )))
        }
        ObjectWhy::Product if !left.is_negative() => {
                Diagnostic::from(Notice::new(ClosingNotice::ServicesObjectProduct,
                    format!(
                        "На рахунку 23 за «{name}» лишається {} — це продукція (випуск з 23 на 25, 26 або вид «Готова продукція»): на собівартість послуг не списано",
                        money(left)
                    )))
                .cause("Незавершене виробництво продукції — запас (НП(С)БО 9 п. 6), а не собівартість наданих послуг: закриття списує на 903 лише витрати послуг")
                .link(card)
        }
        ObjectWhy::Completed => Diagnostic::from(Notice::new(
            ClosingNotice::ServicesObjectCompleted,
            format!(
                "«{name}» завершено: на собівартість списано весь залишок {}",
                money(written)
            ),
        ))
        .link(card),
        ObjectWhy::Negative => negative_balance(&format!("«{name}»"), written, card),
        // More output than costs is named by `engine.cost_object_balance_not_negative`.
        ObjectWhy::Product
        | ObjectWhy::NoRevenue
        | ObjectWhy::CountKeeps
        | ObjectWhy::WholeShare
        | ObjectWhy::Earned => return None,
    };
    Some(diagnostic)
}

/// The warning about a credit balance of 23 that the step brought to zero.
fn negative_balance(whose: &str, amount: Amount, card: Link) -> Diagnostic {
    Diagnostic::from(Notice::new(
        ClosingNotice::ServicesNegativeBalance,
        format!(
            "{whose}: з рахунку 23 списано більше, ніж було витрат, — собівартість зменшено на {} (сторно Дт 903 Кт 23)",
            money(-amount)
        ),
    ))
    .link(card)
}

/// The warning about an object written off by the share of its revenue in the price.
fn partial_revenue(object: &WrittenOff<'_>) -> Diagnostic {
    let price = match object.terms {
        ContractTerms::Priced(price) => price,
        ContractTerms::WithoutPrice | ContractTerms::Several => Amount::ZERO,
    };
    let whose = match object.key.cost_object() {
        Some(_) => "ціни об'єкта витрат",
        None => "ціни договору",
    };
    Diagnostic::from(Notice::new(ClosingNotice::ServicesPartialRevenue, PARTIAL_REVENUE)).cause(
        format!(
            "«{}»: дохід з початку {} з {whose} {}; на собівартість списано {}, незавершене виробництво {}",
            object.name,
            money(object.revenue.to_date),
            money(price),
            money(object.amount),
            money(object.left)
        ),
    )
}

/// The warning about an object written off in full because it has no price. The price comes from
/// the kind of the key: the cost object, or the contract of the revenue of an item.
fn without_price(object: &WrittenOff<'_>) -> Diagnostic {
    let (notice, whose, cause, link) = match object.key.cost_object() {
        Some(id) => (
            ClosingNotice::ServicesCostObjectWithoutPrice,
            "ціну об'єкта витрат",
            "Без ціни об'єкта витрат частку визнаного доходу визначити неможливо, а лишити витрати на рахунку 23 означало б завищити запаси й прибуток (НП(С)БО 16 п. 7)",
            Some(Link::Catalog {
                catalog_type: AnalyticObject::CODE.to_string(),
                id: *id,
            }),
        ),
        None => (
            ClosingNotice::ServicesContractWithoutPrice,
            "ціну договору",
            "Без ціни договору частку визнаного доходу визначити неможливо, а лишити витрати на рахунку 23 означало б завищити запаси й прибуток (НП(С)БО 16 п. 7)",
            single_contract(object.revenue).map(|id| Link::Catalog {
                catalog_type: Contract::CODE.to_string(),
                id,
            }),
        ),
    };

    let warning = Diagnostic::from(Notice::new(
        notice,
        format!(
            "«{}»: {whose} не вказано — на собівартість списано весь залишок {}",
            object.name,
            money(object.amount)
        ),
    ))
    .cause(cause);
    match link {
        Some(link) => warning.link(link),
        None => warning,
    }
}

/// Whether the item of an object is a product (the kind «Готова продукція» or «Напівфабрикат»).
fn is_product(ctx: &dyn PostingReads, item: &str) -> Result<bool> {
    // The item of an object is a subconto of 23: a text that is not an id means a damaged database,
    // reported with its analytics, never read as «not a product» (the share of the output, П(С)БО
    // 16 п. 11).
    let Some(id) = module_sdk_ledger::stored_subconto(
        ctx.app(),
        "item",
        Some(acc::PRODUCTION.code()),
        Some(item),
    )?
    else {
        return Ok(false);
    };
    let Some(card) = ctx.catalog_item_opt(&id)? else {
        return Ok(false);
    };
    if card.catalog_type != <Item as Kind>::CODE {
        return Ok(false);
    }
    Ok(matches!(
        card.data_draft::<ItemData>().strict()?.kind,
        Some(ItemKind::Product | ItemKind::Semi)
    ))
}

/// The contract of the revenue of an object, if there is exactly one.
fn single_contract(r: &ObjectRevenue) -> Option<Id> {
    let ids: Vec<&String> = r.contracts.iter().flatten().collect();
    match ids.as_slice() {
        // saturate: a subconto that is not an id names no card to link to (the link only)
        [one] => one.parse().ok(),
        _ => None,
    }
}

/// The diagnostic of the pool «без об'єкта».
fn pool_diagnostic(why: PoolWhy, written: Amount, left: Amount, card: Link) -> Option<Diagnostic> {
    let diagnostic = match why {
        PoolWhy::WithRevenue if written.is_positive() => {
            Diagnostic::from(Notice::new(ClosingNotice::ServicesUnassignedWrittenOff,
                format!(
                    "Витрати рахунку 23 без об'єкта витрат {} списано на собівартість наданих послуг (Дт 903 Кт 23): щоб лишити незавершене виробництво, вкажіть об'єкт витрат або внесіть інвентаризацію незавершених послуг",
                    money(written)
                )))
            .cause("У місяці є дохід від послуг, а витрати на рахунку 23 не прив'язано до послуги чи проєкту — облікова політика списує їх на собівартість у місяці з доходом (НП(С)БО 16 п. 7)")
            .link(card)
        }
        PoolWhy::ProductOutput if left.is_positive() => {
            Diagnostic::from(Notice::new(ClosingNotice::ServicesUnassignedProductOutput,
                format!(
                    "На рахунку 23 лишається {} без послуги в аналітиці: є випуск продукції — списання на собівартість послуг не виконано; оберіть режим в обліковій політиці",
                    money(left)
                )))
            .cause("Організація випускає продукцію з рахунку 23 (на 25, 26): витрати без послуги в аналітиці можуть бути незавершеним виробництвом продукції, тож закриття їх на собівартість послуг типово не списує")
            .link(card)
        }
        PoolWhy::NoRevenue if left.is_positive() => kept_pool(
            left,
            "У місяці немає доходу від послуг: витрати без об'єкта лишаються незавершеним виробництвом і будуть списані на собівартість у першому місяці з доходом",
        )
        .link(card),
        PoolWhy::KeptByPolicy if left.is_positive() => kept_pool(
            left,
            "Облікова політика лишає витрати без об'єкта незавершеним виробництвом, доки не вказано послугу чи проєкт (НП(С)БО 9 п. 6)",
        )
        .link(card),
        PoolWhy::Negative => negative_balance("Витрати без об'єкта витрат", written, card),
        PoolWhy::WithRevenue
        | PoolWhy::CountKeeps
        | PoolWhy::NoRevenue
        | PoolWhy::KeptByPolicy
        | PoolWhy::ProductOutput
        | PoolWhy::CountWritesOff(_) => return None,
    };
    Some(diagnostic)
}

/// The warning about the pool that stays on 23.
fn kept_pool(left: Amount, cause: &str) -> Diagnostic {
    Diagnostic::from(Notice::new(ClosingNotice::ServicesUnassignedKept,
        format!(
            "На рахунку 23 «Виробництво» залишаються витрати без об'єкта витрат {} на кінець місяця",
            money(left)
        )))
    .cause(cause)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_partial_revenue_warning_text() {
        assert!(PARTIAL_REVENUE.starts_with("Дохід за договором визнано частково."));
    }
}
