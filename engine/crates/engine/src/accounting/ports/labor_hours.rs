//! The port of the working time by cost object: what the posted documents «Облік часу за об'єктами
//! витрат» of a month say about the hours of every employee, and the hours they worked by the
//! timesheet П-5.
//!
//! The closing step that takes the direct labour costs off the pool of 23 allocates the costs of an
//! employee by these hours (НП(С)БО 16 п. 11, 13: the labour costs belong to the cost object they
//! can be traced to). The documents, the timesheet and the employees belong to the payroll module,
//! the only provider (`m.contribute::<dyn LaborHours>(…)`); a consumer calls
//! `ctx.port::<dyn LaborHours>()`. Without a provider there are no hours, so nothing is allocated
//! and the labour costs stay in the pool.

use std::collections::BTreeMap;

use kernel::{Amount, Date, Hours, Period};

use crate::accounting::analytics::object::AnalyticObject;
use crate::error::Result;
use crate::gl::CarriedSide;
use crate::kinds::{Employee, Item, Organization};
use crate::platform::analytics::Analytics;
use crate::posting::PostingReads;
use crate::typed::{FieldEnum, Ref};

/// What an hour that is not for a cost object was spent on: a closed list of the core, not a type of
/// analytics. The standard names the account of idle time (91, НП(С)БО 16 п. 15.9) and of research
/// (941, п. 20); those of the others are a dated option of the accounting policy (closing).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum LaborDirection {
    #[value(code = "IDLE", label = "Простій")]
    Idle,
    #[value(code = "SALES", label = "Збут, робота з майбутніми замовниками")]
    Sales,
    #[value(code = "RESEARCH", label = "Дослідження й розробки")]
    Research,
    #[value(code = "ADMIN", label = "Керування командою чи проєктами")]
    Admin,
    #[value(code = "TRAINING", label = "Навчання")]
    Training,
    #[value(code = "BENCH", label = "Очікування нового проєкту чи замовлення")]
    Bench,
}

/// What the hours of a row belong to.
#[derive(Debug, Clone, PartialEq)]
pub enum LaborTarget {
    /// A cost object. Its row has no analytics of its own: an entry takes those derived from the
    /// object.
    CostObject(Ref<AnalyticObject>),
    /// A direction, with the analytics values of the row for the expense account.
    Direction {
        direction: LaborDirection,
        analytics: Analytics,
    },
    /// Neither: the costs of these hours stay in the pool «без об'єкта».
    Unallocated,
}

/// A row of the posted time documents of a month.
#[derive(Debug, Clone, PartialEq)]
pub struct LaborHoursRow {
    pub employee: Ref<Employee>,
    pub target: LaborTarget,
    pub hours: Hours,
    /// The day, when the row names one.
    pub day: Option<Date>,
}

/// A direct labour cost of the month that stands on 23 without a cost object.
#[derive(Debug, Clone, PartialEq)]
pub struct LaborCost {
    pub employee: Ref<Employee>,
    /// The side of 23 as read (the expense item, the division, the set): an allocation credits it
    /// back.
    pub side: CarriedSide,
    pub amount: Amount,
}

/// A part of the month's pay of an employee on 23: that of the piece-work orders for a product, or
/// the rest.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceWorkPay {
    pub employee: Ref<Employee>,
    /// The side of 23 the pay stands on, without the item of expenses.
    pub place: CarriedSide,
    /// The product the order names; `None` for the work without one and for the pay by time.
    pub product: Option<Ref<Item>>,
    pub amount: Amount,
}

/// What the piece-work orders of a month say about the direct labour costs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PieceWork {
    /// The pay of the employees who have orders for products, without the top-up to the minimum
    /// wage: the top-up follows the rest of the pay.
    pub pay: Vec<PieceWorkPay>,
    /// Their costs on 23: the pay with the top-up, the ЄСВ and the provision for vacations. A side
    /// keeps its cost object, if it has one.
    pub costs: Vec<LaborCost>,
}

/// The hours of the employees by cost object, and their work by the piece.
#[engine_macros::scoped]
pub trait LaborHours: Send + Sync {
    /// The rows of the posted «Облік часу за об'єктами витрат» of `org` for `period`, in the order
    /// of the books.
    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<Vec<LaborHoursRow>>;

    /// The hours every employee of `org` worked in `period` by the posted timesheets with marks by
    /// day (codes Р, РС, НУ, РВ, ВД of П-5). An employee without such a timesheet is absent.
    fn worked(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<BTreeMap<Ref<Employee>, Hours>>;

    /// The direct labour costs of `period` on 23 without a cost object, by employee and side: the
    /// accruals of every payroll document, their ЄСВ and the provision for vacations. A row may be
    /// negative (a recalculation). The closing step calls it after the write-off of class 8 and the
    /// provision for vacations, whose entries it reads.
    fn costs(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<Vec<LaborCost>>;

    /// The pay by the piece-work orders of `period` and the costs that go with it (НП(С)БО 16 п. 13,
    /// 14). Empty when no order names a product. It is read when [`LaborHours::costs`] is.
    fn piece_work(
        &self,
        ctx: &dyn PostingReads,
        org: Ref<Organization>,
        period: Period,
    ) -> Result<PieceWork>;
}
