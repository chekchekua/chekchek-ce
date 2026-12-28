//! Print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`) of the payroll orders that the demo year has no
//! documents of: work on a day off, a payment at the average earnings, a suspension and the early
//! resumption of another one, a military call-up, a compensation of the vacation of a called-up
//! employee, a premium of the medical insurance, a change of the account of the wages, a base month of indexation, a deduction order, a maternity leave, an act under a
//! civil-law contract, a regular allowance, the hours of a month by cost object and the income of Дія Сіті specialists before the start of accounting, all in
//! December of the demo year on top of the demo organization. Each document has its own builder, so
//! a failing one does not stop the others. Every call goes through the RPC methods the clients use
//! (`catalog.list`, `catalog.save`, `doc.save`), with request bodies serialized from their structs.
//! The server runs the builders inside a savepoint that it rolls back, so the database never
//! changes. Catalog items the samples create get the suffix «зразок».

use module_sdk_ledger::analytics::Analytics;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::print::samples;
use module_sdk_ledger::typed::Link;
use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, Weekday};
use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{Hours, Percent, Price, Qty, format_date_ua};
use module_sdk_ledger::kinds::{Counterparty, Employee, ExpenseItem};
use module_sdk_ledger::people::employee::EmployeeData;
use module_sdk_ledger::ports::LaborDirection;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, Kind, Ref};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::hr::documents::allowance_order::{
    AllowanceLine, AllowanceOperation, AllowanceOrder, AllowanceOrderHeader, AllowanceTables,
};
use crate::hr::documents::common::TermsFields;
use crate::hr::documents::hr_transfer::{HrTransfer, HrTransferHeader, TransferKind};
use crate::hr::documents::incentive_order::AccrualKindRef;
use crate::hr::documents::military_call_up::{CallUpEvent, MilitaryCallUp, MilitaryCallUpHeader};
use crate::hr::documents::suspension::{Suspension, SuspensionHeader, SuspensionInitiative};
use crate::hr::documents::suspension_renewal::{SuspensionRenewal, SuspensionRenewalHeader};
use crate::hr::documents::time_allocation::{
    TimeAllocation, TimeAllocationHeader, TimeAllocationRow, TimeAllocationTables,
};
use crate::hr::documents::vacation_compensation::{
    CompensationBasis, VacationCompensation, VacationCompensationHeader,
};
use crate::hr::model::catalogs::employee::{EmployeeJob, EmployeeTerms, EmploymentType};
use crate::payroll::documents::average_payment::{
    AveragePayment, AveragePaymentHeader, AverageReason,
};
use crate::payroll::documents::burial_aid::{BurialAid, BurialAidHeader};
use crate::payroll::documents::deduction_order::{
    DeductionKind, DeductionMethod, DeductionOrder, DeductionOrderHeader,
};
use crate::payroll::documents::diia_limit_opening::{
    DiiaLimitOpening, DiiaLimitOpeningLine, DiiaLimitOpeningTables,
};
use crate::payroll::documents::extra_work::{
    Compensation, ExtraKind, ExtraWork, ExtraWorkHeader, ExtraWorkLine, ExtraWorkTables,
};
use crate::payroll::documents::gph_act::{GphAct, GphActHeader, GphActTables, WorkLine};
use crate::payroll::documents::indexation_base::{
    IndexationBase, IndexationBaseHeader, IndexationBaseLine, IndexationBaseTables,
    IndexationReason,
};
use crate::payroll::documents::maternity_leave::{
    MaternityDuration, MaternityLeave, MaternityLeaveHeader,
};
use crate::payroll::documents::piece_work::{
    PieceWorkHeader, PieceWorkOrder, PieceWorkTables, WorkLine as PieceLine, WorkerLine,
};
use crate::payroll::documents::staff_insurance::{
    InsuredLine, StaffInsurance, StaffInsuranceHeader, StaffInsuranceTables,
};
use crate::payroll::model::catalogs::accrual_kind::{AccrualKindItem, kind_codes};
use crate::payroll::model::catalogs::gph_contract::{GphContract, GphContractData};

/// A builder of one sample document.
type Builder = fn(&mut WriteCtx<'_>, Id, i32) -> Result<Id>;

/// The builders by document type, in the order they are registered.
const BUILDERS: [(&str, Builder); 17] = [
    (ExtraWork::CODE, extra_work),
    (PieceWorkOrder::CODE, piece_work_order),
    (BurialAid::CODE, burial_aid),
    (StaffInsurance::CODE, staff_insurance),
    (HrTransfer::CODE, expense_account_change),
    (AveragePayment::CODE, average_payment),
    (Suspension::CODE, suspension),
    (SuspensionRenewal::CODE, suspension_renewal),
    (MilitaryCallUp::CODE, military_call_up),
    (VacationCompensation::CODE, vacation_compensation),
    (IndexationBase::CODE, indexation_base),
    (DeductionOrder::CODE, deduction_order),
    (MaternityLeave::CODE, maternity_leave),
    (GphAct::CODE, gph_act),
    (AllowanceOrder::CODE, allowance_order),
    (TimeAllocation::CODE, time_allocation),
    (DiiaLimitOpening::CODE, diia_limit_opening),
];

/// Registers the builders, one per document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    for (doc_type, build) in BUILDERS {
        m.contribute::<samples::Samples>(samples::sample(&[doc_type], move |ctx, org, year| {
            Ok(BTreeMap::from([(doc_type, build(ctx, org, year)?)]))
        }));
    }
}

/// The params of `catalog.list`.
#[derive(Serialize)]
struct CatalogList<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    limit: u32,
}

/// The params of `catalog.save`: a new card.
#[derive(Serialize)]
struct CatalogSave<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    item: NewItem<'a>,
}

/// The card of [`CatalogSave`]: its name and data.
#[derive(Serialize)]
struct NewItem<'a> {
    name: &'a str,
    data: Value,
}

/// The params of `doc.save`: the document, posted.
#[derive(Serialize)]
struct DocSave<'a> {
    doc: NewDoc<'a>,
    post: bool,
}

/// The document of [`DocSave`] (an order without table parts has no `tables`).
#[derive(Serialize)]
struct NewDoc<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: Date,
    header: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    tables: Option<Value>,
}

/// A day of December of `year`.
fn december(year: i32, day: u32) -> Result<Date> {
    Date::from_ymd_opt(year, 12, day).ok_or_else(|| Error::internal("зразок: некоректна дата"))
}

fn id_of(v: &Value) -> Result<Id> {
    let id = v["id"]
        .as_str()
        .ok_or_else(|| Error::internal("зразок: метод не повернув id"))?;
    Id::parse(id).map_err(|_| Error::internal("зразок: метод не повернув id"))
}

/// The text of a JSON value (empty for `null`).
fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other @ (Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_)) => {
            other.to_string()
        }
    }
}

/// The items of a catalog (`catalog.list`, up to 1000).
fn catalog_items(ctx: &mut WriteCtx<'_>, catalog_type: &str) -> Result<Vec<Value>> {
    let params = CatalogList {
        catalog_type,
        limit: 1000,
    };
    let mut list = ctx.call_method("catalog.list", serde_json::to_value(params)?)?;
    Ok(match list["items"].take() {
        Value::Array(items) => items,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Object(_) => {
            Vec::new()
        }
    })
}

/// Finds an employee of the demo organization by name or part of it.
fn employee(ctx: &mut WriteCtx<'_>, name: &str) -> Result<Ref<Employee>> {
    let needle = name.to_lowercase();
    let found = catalog_items(ctx, Employee::CODE)?
        .into_iter()
        .find(|i| text_of(&i["name"]).to_lowercase().contains(&needle))
        .ok_or_else(|| Error::business(format!("у демо-даних немає працівника «{name}»")))?;
    Ok(Ref::new(id_of(&found)?))
}

/// The first counterparty that is not a group (a counterparty belongs to no organization).
fn first_counterparty(ctx: &mut WriteCtx<'_>, org: Id) -> Result<Ref<Counterparty>> {
    let org = org.to_string();
    let found = catalog_items(ctx, Counterparty::CODE)?
        .into_iter()
        .filter(|i| i["isGroup"] != true)
        .find(|i| i["data"]["org"].is_null() || text_of(&i["data"]["org"]) == org)
        .ok_or_else(|| Error::business("у демо-даних немає контрагента"))?;
    Ok(Ref::new(id_of(&found)?))
}

/// Creates a card of the catalog `K` (`catalog.save`); returns its id.
fn card<K: Kind>(ctx: &mut WriteCtx<'_>, name: &str, data: Body) -> Result<Id> {
    let params = CatalogSave {
        catalog_type: K::CODE,
        item: NewItem {
            name,
            data: data.into(),
        },
    };
    id_of(&ctx.call_method("catalog.save", serde_json::to_value(params)?)?)
}

/// Posts a new document (`doc.save {post: true}`); returns its id.
fn post(
    ctx: &mut WriteCtx<'_>,
    doc_type: &str,
    (org, date): (Id, Date),
    header: Body,
    tables: Option<Body>,
) -> Result<Id> {
    let doc = NewDoc {
        doc_type,
        org,
        date,
        header: header.into(),
        tables: tables.map(Value::from),
    };
    let params = serde_json::to_value(DocSave { doc, post: true })?;
    id_of(&ctx.call_method("doc.save", params)?)
}

/// Work on a Saturday paid in money (ст. 72 КЗпП).
fn extra_work(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Кравчук Денис")?;
    let saturday = (1..=7)
        .filter_map(|day| NaiveDate::from_ymd_opt(year, 12, day))
        .find(|d| d.weekday() == Weekday::Sat)
        .ok_or_else(|| Error::internal("немає суботи"))?;
    let header = Body::new().set(ExtraWorkHeader::F.basis, "Наказ № 90-к".to_string());
    let l = ExtraWorkLine::F;
    let row = Body::new()
        .set(l.employee, emp)
        .set(l.date, saturday)
        .set(l.kind, ExtraKind::Weekend)
        .set(l.hours, Hours::from_int(8))
        .set(l.compensation, Compensation::Money);
    let tables = Body::new().table(ExtraWorkTables::F.rows, [row]);
    post(
        ctx,
        ExtraWork::CODE,
        (org, december(year, 5)?),
        header,
        Some(tables),
    )
}

/// A piece-rate order of a brigade of two.
fn piece_work_order(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let header = Body::new().set(
        PieceWorkHeader::F.basis,
        "Колективний договір, додаток 3 «Розцінки»".to_string(),
    );
    let w = PieceLine::F;
    let work = Body::new()
        .set(w.work, "Пошиття робочого костюма".to_string())
        .set(w.qty, Qty::from_int(120))
        .set(w.piece_rate, Price::from_int(55));
    let l = WorkerLine::F;
    let mut worker = |name: &str, hours: i64| -> Result<Body> {
        Ok(Body::new()
            .set(l.employee, employee(ctx, name)?)
            .set(l.hours, Hours::from_int(hours)))
    };
    let workers = [worker("Кравчук Денис", 40)?, worker("Ткаченко Андрій", 32)?];
    let tables = Body::new()
        .table(PieceWorkTables::F.piece_works, [work])
        .table(PieceWorkTables::F.workers, workers);
    post(
        ctx,
        PieceWorkOrder::CODE,
        (org, december(year, 18)?),
        header,
        Some(tables),
    )
}

/// A business trip paid at the average earnings (ст. 121 КЗпП).
fn average_payment(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Ткаченко Андрій")?;
    let h = AveragePaymentHeader::F;
    let header = Body::new()
        .set(h.employee, emp)
        .set(h.reason, AverageReason::BusinessTrip)
        .set(h.start_date, december(year, 8)?)
        .set(h.end_date, december(year, 9)?)
        .set(h.basis, "Наказ № 91".to_string());
    post(
        ctx,
        AveragePayment::CODE,
        (org, december(year, 8)?),
        header,
        None,
    )
}

/// A suspension of the employment contract (ст. 13 Закону № 2136-IX) with the mandatory details of
/// ч. 2 ст. 13.
fn suspension(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Кравчук Денис")?;
    let h = SuspensionHeader::F;
    let header = Body::new()
        .set(h.employee, emp)
        .set(h.start_date, december(year, 28)?)
        .set(h.end_date, december(year, 31)?)
        .set(h.initiative, SuspensionInitiative::Employer)
        .set(
            h.reasons,
            "Зупинення роботи дільниці через пошкодження обладнання: роботодавець не може надати роботу, працівник — її виконувати".to_string(),
        )
        .set(h.communication, "Телефон і електронна пошта працівника".to_string())
        .set(
            h.resume_conditions,
            "Відновлення роботи дільниці; повідомлення працівника телефоном".to_string(),
        )
        .set(h.basis, "Наказ № 95-к".to_string());
    post(
        ctx,
        Suspension::CODE,
        (org, december(year, 28)?),
        header,
        None,
    )
}

/// The early resumption of a suspension (абз. 5 ч. 1 ст. 13 Закону № 2136-IX) of a separate
/// employee: suspended from 1 December, notified on the 3rd and back at work from the 17th (14
/// days).
fn suspension_renewal(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let hired = NaiveDate::from_ymd_opt(year, 1, 1)
        .ok_or_else(|| Error::internal("зразок: некоректна дата"))?;
    let emp = card::<Employee>(
        ctx,
        "Литвин Леонід Петрович (зразок)",
        Body::new()
            .org(org)
            .set(EmployeeData::F.rnokpp, "3000009022".to_string())
            .set(EmployeeData::F.hire_date, hired)
            .set(EmployeeTerms::F.salary, Amount::from_int(15_000))
            .set(
                EmployeeTerms::F.expense,
                CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::new()),
            ),
    )?;
    let s = SuspensionHeader::F;
    let order = post(
        ctx,
        Suspension::CODE,
        (org, december(year, 1)?),
        Body::new()
            .set(s.employee, Ref::<Employee>::new(emp))
            .set(s.start_date, december(year, 1)?)
            .set(s.end_date, december(year, 29)?)
            .set(s.initiative, SuspensionInitiative::Employer)
            .set(
                s.reasons,
                "Зупинення роботи цеху через пошкодження обладнання: роботодавець не може надати роботу, працівник — її виконувати".to_string(),
            )
            .set(s.communication, "Телефон працівника".to_string())
            .set(s.resume_conditions, "Відновлення роботи цеху".to_string()),
        None,
    )?;
    let r = SuspensionRenewalHeader::F;
    let header = Body::new()
        .set(r.employee, Ref::<Employee>::new(emp))
        .set(r.suspension, Link::new(order))
        .set(r.resume_date, december(year, 17)?)
        .set(r.notice_date, december(year, 3)?)
        .set(r.notice_way, "Телефон працівника".to_string())
        .set(r.basis, "Рішення директора".to_string());
    post(
        ctx,
        SuspensionRenewal::CODE,
        (org, december(year, 3)?),
        header,
        None,
    )
}

/// A call-up for the military service without an end date (ч. 3 ст. 119 КЗпП).
fn military_call_up(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Бондаренко Олег")?;
    let h = MilitaryCallUpHeader::F;
    let header = Body::new()
        .set(h.employee, emp)
        .set(h.event, CallUpEvent::CallUp)
        .set(h.start_date, december(year, 15)?)
        .set(h.basis, "Повістка ТЦК та СП № 1520".to_string())
        .set(h.tck, "Київський міський ТЦК та СП".to_string());
    post(
        ctx,
        MilitaryCallUp::CODE,
        (org, december(year, 15)?),
        header,
        None,
    )
}

/// The compensation of all the unused vacation days of an employee called up for military service
/// (ч. 2 ст. 24 Закону «Про відпустки»), with a separate call-up from the 22nd and the application
/// on the 23rd; the number of days follows the balance.
fn vacation_compensation(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Ткаченко Андрій")?;
    let h = MilitaryCallUpHeader::F;
    let call = Body::new()
        .set(h.employee, emp)
        .set(h.event, CallUpEvent::CallUp)
        .set(h.start_date, december(year, 22)?)
        .set(h.basis, "Повістка ТЦК та СП № 1544".to_string())
        .set(h.tck, "Київський міський ТЦК та СП".to_string());
    let call_up = post(
        ctx,
        MilitaryCallUp::CODE,
        (org, december(year, 19)?),
        call,
        None,
    )?;
    let c = VacationCompensationHeader::F;
    let header = Body::new()
        .set(c.employee, emp)
        .set(c.basis, CompensationBasis::Conscription)
        .set(c.base_document, Link::new(call_up))
        .set(c.request_date, december(year, 23)?);
    post(
        ctx,
        VacationCompensation::CODE,
        (org, december(year, 23)?),
        header,
        None,
    )
}

/// The indexation base month reset by a raise (Порядок № 1078, п. 5).
fn indexation_base(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Бондаренко Олег")?;
    let header = Body::new().set(IndexationBaseHeader::F.reason, IndexationReason::Raise);
    let l = IndexationBaseLine::F;
    let row = Body::new()
        .set(l.employee, emp)
        .set(l.base_month, Period::of(december(year, 1)?));
    let tables = Body::new().table(IndexationBaseTables::F.rows, [row]);
    post(
        ctx,
        IndexationBase::CODE,
        (org, december(year, 1)?),
        header,
        Some(tables),
    )
}

/// A specialist's income taxed at 5 % before the start of accounting, for the limit of 240 000 €
/// (ПКУ пп. 170.14¹.3). It serves only the print form: the demo organization is not a resident.
fn diia_limit_opening(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Бондаренко Олег")?;
    let l = DiiaLimitOpeningLine::F;
    let row = Body::new()
        .set(l.employee, emp)
        .set(l.amount, Amount::from_int(500_000));
    let tables = Body::new().table(DiiaLimitOpeningTables::F.rows, [row]);
    post(
        ctx,
        DiiaLimitOpening::CODE,
        (org, december(year, 1)?),
        Body::new(),
        Some(tables),
    )
}

/// Trade union dues of 1 % from January (ст. 42 Закону № 1045-XIV).
fn deduction_order(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Ткаченко Андрій")?;
    let recipient = first_counterparty(ctx, org)?;
    let start = Date::from_ymd_opt(year + 1, 1, 1)
        .ok_or_else(|| Error::internal("зразок: некоректна дата"))?;
    let h = DeductionOrderHeader::F;
    let header = Body::new()
        .set(h.employee, emp)
        .set(h.kind, DeductionKind::UnionDues)
        .set(h.method, DeductionMethod::Percent)
        .set(h.percent, Exact::new(dec!(1)))
        .set(h.recipient, recipient)
        .set(h.start_date, start)
        .set(h.basis, "Заява працівника".to_string());
    post(
        ctx,
        DeductionOrder::CODE,
        (org, december(year, 20)?),
        header,
        None,
    )
}

/// An order on regular allowances (ст. 97 КЗпП): a percent of the salary until another order and a
/// sum for a month with a last day, paid in full for an incomplete month.
fn allowance_order(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let kind = ctx
        .catalog_by_code(AccrualKindItem::CODE, kind_codes::ALLOWANCE)?
        .ok_or_else(|| Error::business("немає виду нарахування «Доплата (надбавка) за наказом»"))?;
    let l = AllowanceLine::F;
    let row = |emp: Ref<Employee>, from: Date| {
        Body::new()
            .set(l.employee, emp)
            .set(l.operation, AllowanceOperation::Assign)
            .set(l.accrual_kind, AccrualKindRef(kind.id))
            .set(l.date_from, from)
    };
    let by_percent = row(employee(ctx, "Кравчук Денис")?, december(year, 1)?)
        .set(l.percent, Percent::from_int(10));
    let by_sum = row(employee(ctx, "Ткаченко Андрій")?, december(year, 8)?)
        .set(l.amount, Amount::from_int(1_500))
        .set(l.date_to, december(year, 31)?)
        .set(l.full_month, true);
    post(
        ctx,
        AllowanceOrder::CODE,
        (org, december(year, 1)?),
        Body::new().set(
            AllowanceOrderHeader::F.basis,
            "Положення про оплату праці, п. 4.2".to_string(),
        ),
        Some(Body::new().table(AllowanceTables::F.rows, [by_percent, by_sum])),
    )
}

/// The hours of December by direction of a contractor: the demo year keeps no timesheet, which
/// limits the hours of the employees.
fn time_allocation(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let person = card::<Employee>(
        ctx,
        "Мельничук Олег Іванович (ЦПХ, зразок)",
        Body::new()
            .org(org)
            .set(EmployeeData::F.rnokpp, "3000000402".to_string())
            .set(EmployeeJob::F.employment_type, EmploymentType::Gph)
            .set(
                EmployeeTerms::F.expense,
                CostAddress::new(acc::PRODUCTION.account(), Analytics::new()),
            ),
    )?;
    let r = TimeAllocationRow::F;
    let row = |direction: LaborDirection, hours: i64, note: &str| {
        Body::new()
            .set(r.employee, Ref::<Employee>::new(person))
            .set(r.direction, direction)
            .set(r.hours, Hours::from_int(hours))
            .set(r.work_content, note.to_string())
    };
    let date = december(year, 31)?;
    post(
        ctx,
        TimeAllocation::CODE,
        (org, date),
        Body::new().set(TimeAllocationHeader::F.period, Period::of(date)),
        Some(Body::new().table(
            TimeAllocationTables::F.rows,
            [
                row(LaborDirection::Research, 40, "Дослідження нового матеріалу"),
                row(LaborDirection::Training, 16, "Курс з охорони праці"),
            ],
        )),
    )
}

/// A maternity leave from 21 December (ст. 179 КЗпП).
fn maternity_leave(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let emp = employee(ctx, "Шевченко Марія")?;
    let h = MaternityLeaveHeader::F;
    let header = Body::new()
        .set(h.employee, emp)
        .set(h.duration, MaternityDuration::Normal)
        .set(h.start_date, december(year, 21)?);
    post(
        ctx,
        MaternityLeave::CODE,
        (org, december(year, 21)?),
        header,
        None,
    )
}

/// The aid to the relative who buried an employee, above the tax-free limit.
fn burial_aid(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let deceased = employee(ctx, "Шевченко Марія")?;
    let c = CounterpartyData::F;
    let recipient = card::<Counterparty>(
        ctx,
        "Гончар Олег Петрович (отримувач допомоги, зразок)",
        Body::new()
            .set(c.kind, CounterpartyKind::Person)
            .set(c.edrpou, "3000000102".to_string()),
    )?;
    let h = BurialAidHeader::F;
    let header = Body::new()
        .set(h.employee, deceased)
        .set(h.counterparty, Ref::new(recipient))
        .text(h.amount, Amount::from_int(10_000))
        .set(
            h.basis,
            "Заява отримувача, копія свідоцтва про смерть".to_string(),
        );
    post(
        ctx,
        BurialAid::CODE,
        (org, december(year, 22)?),
        header,
        None,
    )
}

/// A monthly premium of the medical insurance of two employees.
fn staff_insurance(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let c = CounterpartyData::F;
    let insurer = card::<Counterparty>(
        ctx,
        "ТДВ «Страхова компанія Опора» (зразок)",
        Body::new()
            .set(c.kind, CounterpartyKind::Legal)
            .set(c.edrpou, "30000020".to_string()),
    )?;

    let insured = ["Бондаренко Олег", "Ткаченко Андрій"]
        .into_iter()
        .map(|name| Ok(Body::new().set(InsuredLine::F.employee, employee(ctx, name)?)))
        .collect::<Result<Vec<_>>>()?;
    let item = ctx
        .read()
        .require_catalog_by_code(ExpenseItem::CODE, "other")?
        .id;

    let (first, last) = (december(year, 1)?, december(year, 31)?);
    let h = StaffInsuranceHeader::F;
    let header = Body::new()
        .set(h.counterparty, Ref::new(insurer))
        .set(h.policy, format!("ДМС-15 від {}", format_date_ua(first)))
        .set(h.period_from, first)
        .set(h.period_to, last)
        .text(h.amount, Amount::from_int(3_000))
        .set(
            h.expense,
            CostAddress::by_kind(
                acc::ADMINISTRATIVE_EXPENSES.account(),
                [(ExpenseItem::CODE, item)],
            )?,
        );
    let tables = Body::new().table(StaffInsuranceTables::F.insured, insured);
    post(
        ctx,
        StaffInsurance::CODE,
        (org, first),
        header,
        Some(tables),
    )
}

/// A change of the account of the wages of a separate employee, printed as an accounting note: the
/// transfers of the demo year are personnel orders.
fn expense_account_change(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let hired = NaiveDate::from_ymd_opt(year, 1, 1)
        .ok_or_else(|| Error::internal("зразок: некоректна дата"))?;
    let salary = Amount::from_int(20_000);
    let emp = card::<Employee>(
        ctx,
        "Гончар Галина Павлівна (зразок)",
        Body::new()
            .org(org)
            .set(EmployeeData::F.rnokpp, "3000009045".to_string())
            .set(EmployeeData::F.hire_date, hired)
            .set(EmployeeTerms::F.salary, salary)
            .set(
                EmployeeTerms::F.expense,
                CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::new()),
            ),
    )?;
    let first = december(year, 1)?;
    let h = HrTransferHeader::F;
    let header = Body::new()
        .set(h.employee, Ref::<Employee>::new(emp))
        .set(h.effective_date, first)
        .set(h.kind, TransferKind::ExpenseAccount)
        .set(TermsFields::F.salary, salary)
        .set(
            h.expense,
            CostAddress::new(acc::SELLING_EXPENSES.account(), Analytics::new()),
        )
        .set(
            h.basis,
            "Працівниця з 1 грудня супроводжує замовлення покупців".to_string(),
        );
    post(ctx, HrTransfer::CODE, (org, first), header, None)
}

/// An act of services under a civil-law contract with an individual (ЦПХ).
fn gph_act(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let person = card::<Employee>(
        ctx,
        "Сидоренко Сергій Олегович (ЦПХ, зразок)",
        Body::new()
            .org(org)
            .set(EmployeeData::F.rnokpp, "3000000381".to_string())
            .set(EmployeeJob::F.employment_type, EmploymentType::Gph)
            .set(
                EmployeeTerms::F.expense,
                CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::new()),
            ),
    )?;

    let (first, last) = (december(year, 1)?, december(year, 31)?);
    let c = GphContractData::F;
    let contract = card::<GphContract>(
        ctx,
        "Договір ЦПХ № 1 (зразок)",
        Body::new()
            .org(org)
            .set(c.employee, Ref::new(person))
            .set(c.number, "1".to_string())
            .set(c.date, first)
            .set(c.subject, "Консультаційні послуги".to_string())
            .set(c.from, first)
            .set(c.to, last)
            .set(
                c.expense,
                CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::new()),
            ),
    )?;

    let h = GphActHeader::F;
    let header = Body::new()
        .set(h.contract, Ref::new(contract))
        .set(h.period_from, first)
        .set(h.period_to, last);
    let w = WorkLine::F;
    let work = Body::new()
        .set(w.name, "Консультаційні послуги".to_string())
        .text(w.amount, Amount::from_int(5_000));
    let tables = Body::new().table(GphActTables::F.works, [work]);
    post(ctx, GphAct::CODE, (org, last), header, Some(tables))
}
