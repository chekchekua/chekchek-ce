//! The incentive order: document `hr.incentive_order` («Наказ про заохочення»), the turnover
//! register `payroll.planned` and the accrual rows it gives the monthly payroll («наказ → планове
//! нарахування»).
//!
//! КЗпП (zakon.rada.gov.ua/laws/show/322-08, ред. від 23.10.2026): ст. 143 allows any incentives of
//! the internal labour regulations; ст. 144: the employer applies them together with or in
//! agreement with the trade union body, announces them by an order and, on the employee's request,
//! enters them in the paper labour book (also ч. 3 ст. 48); ст. 151 ч. 3: no incentives while a
//! disciplinary action is in force. A bonus is a monetary incentive: the order plans the accrual
//! for the month `payPeriod`, and the payroll makes the entries (Dt expense Ct 661, all taxes). A
//! gift in kind is only an HR record: its taxation is not automated.

mod contractor;
pub mod model;
pub mod print {
    pub mod incentive_order_print;
}

pub use model::{
    AccrualKindRef, IncentiveKind, IncentiveLine, IncentiveOrderHeader, IncentiveTables,
    IncentiveTotals,
};

use crate::hr::rules::notices::HrDocNotice as N;
use chrono::NaiveDate;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::trace::DocRef;
use module_sdk_ledger::kernel::trace::Source;
use module_sdk_ledger::meta::derived::Derived;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldValue;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, FieldSet, Ref, RegisterRecord, TypedRow};

use crate::domain::text::fmt_date;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::queries::employment::Timeline;
use crate::hr::registers::DocId;
use crate::hr::registers::payroll_planned::{PLANNED_REGISTER, PlannedMove};
use crate::payroll::{ACCRUAL_KIND, kind_codes};
use crate::payroll::{AccrualRow, CalcEnv};

pub const INCENTIVE_ORDER: &str = "hr.incentive_order";
/// The table part of the employees ([`IncentiveTables::F`]`.rows`).
pub const T_ROWS: &str = IncentiveTables::F.rows.name();

/// The kinds of an incentive ([`IncentiveKind`]).
pub const KINDS: &[(&str, &str)] = IncentiveKind::OPTIONS;

/// The label of the kind of a row (empty for a blank kind; a damaged one is an error of the field).
pub fn row_kind_label(r: &Row) -> Result<&'static str> {
    // saturate: a row of a draft without a kind has no name of it
    Ok(kind_of(r)?.map_or("", IncentiveKind::label))
}

/// The kind of a row (none if blank).
pub fn kind_of(r: &Row) -> Result<Option<IncentiveKind>> {
    r.read(IncentiveLine::F.kind)
}

/// The code of the rule that derives «Вид нарахування» and «Місяць нарахування» of a bonus row
/// ([`derive_bonus`]).
pub(crate) const BONUS_RULE: &str = "payroll.incentiveBonus";

/// The derived «Вид нарахування» and «Місяць нарахування» of a bonus row: «Премія»
/// and the month of the order, until the accountant chooses another kind with a manual amount or
/// another month; a row of another kind of incentive accrues nothing — its kind and month go. A
/// base without the standard kind (marked for deletion) decides nothing: a written row keeps its
/// own.
pub(crate) fn derive_bonus(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Derived> {
    let f = IncentiveLine::F;
    let bonus = match scope.row {
        Some(row) => is_bonus(row)?,
        None => false,
    };
    if !bonus {
        return Ok(Derived::Gone);
    }
    if scope.field == f.accrual_kind.name() {
        let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
        let Some(kind) = reads.catalog_by_code(ACCRUAL_KIND, kind_codes::BONUS)? else {
            return Ok(Derived::Undecided);
        };
        return Ok(Derived::Value(FieldValue::write_value(&AccrualKindRef(
            kind.id,
        ))));
    }
    if scope.field == f.pay_period.name()
        && let Some(date) = scope.date
    {
        return Ok(Derived::Value(FieldValue::write_value(&Period::of(date))));
    }
    Ok(Derived::Undecided)
}

/// A bonus row: the only kind that plans an accrual.
fn is_bonus(r: &Row) -> Result<bool> {
    Ok(kind_of(r)? == Some(IncentiveKind::Bonus))
}

/// The month of a row: `payPeriod`, else the month of the order.
pub fn pay_period(doc: &Document, r: &Row) -> Result<Period> {
    Ok(r.read(IncentiveLine::F.pay_period)?
        .unwrap_or_else(|| Period::of(doc.date)))
}

/// Rows of the monthly payroll of `p` planned for an employee by posted incentive orders.
pub fn payroll_rows(env: &CalcEnv<'_>, emp: &Employee, p: Period) -> Result<Vec<AccrualRow>> {
    Ok(payroll_rows_t(env, emp, p, false)?
        .into_iter()
        .map(|(r, _)| r)
        .collect())
}

/// A bonus that an order planned: the key of the turnover of the month, in the order of the
/// dimensions of the register.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct PlannedBonus {
    kind: Id,
    order: Id,
}

/// [`payroll_rows`] that, when `on`, also records the trace of the amount of each row
/// (`payroll.planned_bonus`: the amount the order planned for the month).
pub fn payroll_rows_t(
    env: &CalcEnv<'_>,
    emp: &Employee,
    p: Period,
    on: bool,
) -> Result<Vec<(AccrualRow, crate::payroll::RowTraces)>> {
    if env.ctx.app().document_meta(INCENTIVE_ORDER).is_none() {
        return Ok(Vec::new());
    }

    // The turnover of the month by (kind, order): the movements for the employee's key (the lead
    // dimension of the register), in the order of the dimensions.
    let mut turnovers: std::collections::BTreeMap<PlannedBonus, Amount> =
        std::collections::BTreeMap::new();
    for m in env.ctx.key_movements(
        PLANNED_REGISTER,
        &env.org,
        &RegKey::of(emp.id),
        Some(MomentBound::start_of_day(p.first_day())),
        Some(MomentBound::end_of_day(p.last_day())),
    )? {
        // The kind and the order are ids the posting wrote: another value is a broken register.
        let id = |n: &str| -> Result<Id> {
            let v = m.row.dim(n).ok_or_else(|| {
                Error::internal(format!("рух регістру {PLANNED_REGISTER} без виміру {n}"))
            })?;
            Id::parse(v).map_err(|_| {
                Error::internal(format!(
                    "рух регістру {PLANNED_REGISTER}: вимір {n} «{v}» — не ідентифікатор"
                ))
            })
        };
        let a = m.row.amount(PlannedMove::F.amount.name())?;
        *turnovers
            .entry(PlannedBonus {
                kind: id(PlannedMove::F.kind.name())?,
                order: id(PlannedMove::F.order.name())?,
            })
            .or_default() += if m.sign < 0 { -a } else { a };
    }
    let mut out = Vec::new();
    for (PlannedBonus { kind, order }, amount) in turnovers {
        if amount.is_zero() {
            continue;
        }
        let kind = env.kinds.require(&kind)?;
        let doc = env.ctx.document(&order)?;
        let mut c = crate::payroll::calc_of(on);
        let bonus = c.amount("bonus", amount, || {
            Source::document(
                DocRef::new(doc.id, doc.doc_type.clone(), doc.number.clone(), doc.date)
                    .version(doc.version),
            )
        });
        let mut row = AccrualRow::new(emp.reference(), kind.reference(), p, bonus.amount());
        row.source = Some(doc.id);
        let f = IncentiveLine::F;
        let mut line = None;
        for r in doc.rows(T_ROWS) {
            if r.read(f.employee)?.map(|e| e.id()) == Some(emp.id)
                && r.read(f.accrual_kind)? == Some(AccrualKindRef(kind.id))
                && pay_period(&doc, r)? == p
            {
                line = Some(r);
                break;
            }
        }
        if let Some(l) = line {
            row.bonus_from = l.read(f.bonus_from)?;
            row.bonus_to = l.read(f.bonus_to)?;
        }
        row.note = format!(
            "{} за наказом про заохочення {} від {}{}",
            kind.name,
            doc.number,
            fmt_date(doc.date),
            match (row.bonus_from, row.bonus_to) {
                (Some(f), Some(t)) => format!(", за період {}–{}", fmt_date(f), fmt_date(t)),
                _ => String::new(),
            }
        );
        let traces = c
            .finish(crate::payroll::PLANNED_BONUS, &bonus)
            .into_iter()
            .map(|trace| ("amount", trace))
            .collect();
        out.push((row, traces));
    }

    Ok(out)
}

module_sdk_ledger::document_kind!(
    /// «Заохочення».
    pub IncentiveOrder = INCENTIVE_ORDER
);

impl DocumentType for IncentiveOrder {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(INCENTIVE_ORDER, "Заохочення", "Заохочення")
            // The words that a BAS accountant searches with («Премія» is a document of «Зарплата»
            // there).
            .keywords(&["премія", "бонус", "винагорода", "наказ про преміювання"])
            .total_labels(&[total_labels::TOTAL])
            .moves(&[PLANNED_REGISTER])
            .number_prefix("ЗАО-")
            .printable()
            .fields(IncentiveOrderHeader::field_metas())
            .tables_of::<IncentiveTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // The accrual kind and the month of a bonus row are derived ([`derive_bonus`]).
        let mut total = Amount::ZERO;
        let f = IncentiveLine::F;
        for r in doc.rows(T_ROWS) {
            if is_bonus(r)? {
                total += r.read_or_default(f.amount)?;
            }
        }
        doc.totals.write(IncentiveTotals::F.total, total);
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let f = IncentiveLine::F;
        for (line, r) in (1_i64..).zip(doc.rows(T_ROWS)) {
            if !is_bonus(r)? {
                continue;
            }
            let (Some(employee), Some(k)) = (r.read(f.employee)?, r.read(f.accrual_kind)?) else {
                continue;
            };
            let amount = r.read_or_default(f.amount)?;
            if !amount.is_positive() {
                continue;
            }
            set.movement(
                PlannedMove {
                    employee,
                    kind: k.0.to_string(),
                    order: DocId(doc.id),
                    amount,
                }
                .receipt()
                .line(line)
                .at(Moment::new(pay_period(doc, r)?.first_day(), doc.seq)),
            );
        }
        Ok(set)
    }

    /// Warns at a bonus of a performer of a civil-law or a gig contract ([`contractor`]): a draft
    /// says it before «Провести» refuses, a posted order says it of a bonus no payroll takes.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Edit {
            return Ok(());
        }
        for (_, e) in contractor::bonus_rows(ctx, doc)? {
            out.notice(Notice::on(N::IncentiveBonusOfContractor, e));
        }
        Ok(())
    }

    /// If the payroll of the month is already posted, it gets the bonus when recalculated. That
    /// payroll is another document, so this is a warning of the posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let posted = crate::payroll::PayrollDocs::load(ctx, &doc.org, None)?;
        for (i, r) in doc.rows(T_ROWS).iter().enumerate() {
            if !is_bonus(r)? {
                continue;
            }
            let p = pay_period(doc, r)?;
            if posted.by_period.contains_key(&p) {
                out.notice(Notice::on(N::IncentivePayrollPosted, FieldError::new(
                    format!("{T_ROWS}[{i}].{}", IncentiveLine::F.pay_period.name()),
                    format!(
                        "Зарплату за {} уже проведено: премія потрапить у відомість після «Заповнити» і повторного проведення",
                        p.label_ua()
                    ),
                )));
            }
        }
        Ok(())
    }
}

/// Incentives of an employee (posted orders) in `from..=to`: `(doc, row)`.
pub fn incentives(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Vec<(Document, Row)>> {
    let docs = ctx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![INCENTIVE_ORDER.into()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for d in docs {
        if d.date < from || d.date > to {
            continue;
        }
        for r in d.rows(T_ROWS) {
            out.push((d.clone(), r.clone()));
        }
    }
    Ok(out)
}

/// The invariants of the incentive order (`module_sdk_ledger::typed::DocInvariants`): every
/// employee is employed on the date and has no disciplinary action in force (ч. 3 ст. 151 КЗпП); a
/// bonus goes to an employee, not to a contractor ([`contractor`]), and has its amount, its accrual kind and a month not before the order; the period of a bonus
/// is ordered. The order is read as a draft; a malformed value is an error of its field and stops
/// the document's own checks.
impl DocInvariants for IncentiveOrder {
    type Reading = DocDraft<IncentiveOrder>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let (org, date) = (doc.doc.org, doc.doc.date);
        let month = Period::of(date);
        let (rows, f) = (IncentiveTables::F.rows, IncentiveLine::F);
        let stands = contractor::posted_before(ctx, &doc.doc)?;
        errors.extend(
            contractor::bonus_rows(ctx, &doc.doc)?
                .into_iter()
                .filter(|(employee, _)| !stands.contains(employee))
                .map(|(_, e)| e),
        );
        for (i, r) in doc.tables.rows.iter().enumerate() {
            let Some(e) = r.employee.map(|e| e.id()) else {
                continue;
            };
            let emp = Employee::load(ctx, &e)?;
            if !Timeline::load(ctx, &org, &emp)?.is_employed_on(date) {
                errors.push(rows.row_error(
                    i,
                    f.employee,
                    format!(
                        "«{}» не працює в організації на {}",
                        emp.name,
                        fmt_date(date)
                    ),
                ));
            }
            // ст. 151 ч. 3 КЗпП
            for a in crate::hr::queries::discipline::active(ctx, &org, Ref::new(e), date, None)? {
                errors.push(rows.row_error(
                    i,
                    f.employee,
                    format!(
                        "до «{}» застосовано стягнення {} від {} ({}), що діє до {}: протягом строку дії дисциплінарного стягнення заходи заохочення не застосовуються (ч. 3 ст. 151 КЗпП)",
                        emp.name,
                        a.number,
                        fmt_date(a.date),
                        crate::hr::queries::discipline::kind_label(&a.kind).to_lowercase(),
                        fmt_date(a.valid_to)
                    ),
                ));
            }
            // saturate: a row without an amount pays nothing; a bonus without one is an error below
            let amount = r.amount.unwrap_or(Amount::ZERO);
            if r.kind == Some(IncentiveKind::Bonus) {
                if !amount.is_positive() {
                    errors.push(rows.row_error(i, f.amount, "для премії вкажіть суму більше нуля"));
                }
                if r.accrual_kind.is_none() {
                    errors.push(rows.row_error(
                        i,
                        f.accrual_kind,
                        "вкажіть вид нарахування премії",
                    ));
                }
                // The month of the row is `payPeriod`, else the month of the order.
                if r.pay_period.is_some_and(|p| p < month) {
                    errors.push(rows.row_error(
                        i,
                        f.pay_period,
                        format!(
                            "місяць нарахування не може бути раніше місяця наказу ({})",
                            month.label_ua()
                        ),
                    ));
                }
            } else if amount.is_positive() {
                errors.push(rows.row_error(
                    i,
                    f.amount,
                    "сума — лише для премії; цінний подарунок оформлюється окремо як дохід у негрошовій формі",
                ));
            }
            if let (Some(from), Some(to)) = (r.bonus_from, r.bonus_to)
                && to < from
            {
                errors.push(rows.row_error(
                    i,
                    f.bonus_to,
                    "кінець періоду премії раніший за початок",
                ));
            }
        }

        Ok(())
    }
}

/// Registers the document type and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    // The accrual kind and the month of a bonus row.
    m.derive_rule(BONUS_RULE, std::sync::Arc::new(derive_bonus));
    m.document(IncentiveOrder)
        .place("hr", 84)
        .print(print::incentive_order_print::IncentiveOrderPrint)
        .typed::<IncentiveOrder>()
        .invariants()
        // Legally posted without records (a source document of the payroll calculation: the accrual
        // writes its records): `engine.posted_has_movements`.
        .legal_path("engine.posted_has_movements");
}
