//! J0303604 «Податкова декларація з транспортного податку» (наказ Мінфіну від 10.04.2015 № 415 у
//! ред. наказу від 30.11.2022 № 401, зі змінами наказу № 527): filed where the cars are registered,
//! separately for every territorial community (примітка 8).
//!
//! A new version of the form came with наказ Мінфіну від 12.06.2026 № 313 (ОВУ від 21.07.2026):
//! from the return for 2027 (п. 46.6 ПКУ) it is due on the new form, but the ДПС has not published
//! its XSD, so the file is still J0303604, with a warning.

use crate::model::norms::PROPERTY_TRANSPORT_DECLARATION_DEADLINE;
use chrono::Datelike;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::PreStart;
use module_sdk_ledger::xml::Term;
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{Check, DocState, FillRequest, Filled, FormPackage, TaxPeriodKind};

use module_sdk_ledger::xml::PreviousForm;
use module_sdk_ledger::xml::forms::{Dec2, J0303604, J0303604Required};

use super::cells;
use super::common::{
    self, ClarifyYears, CommunityRequest, NEW_BLANK_XSD_CHECKED, ObjectPart, SelfCorrectionFine,
    clarify, clarify_column, month_of, nonzero, put, put_amount, to_office_of,
};
use crate::domain::transport::CarYear;
use crate::model::objects::Car;
use crate::queries::calendar::quarter_advance_dues;
use crate::queries::transport::transport_rows;
use crate::reports::localtax_transport_calc::TRANSPORT;
use crate::rules::notices::LocaltaxNotice;

pub const FORM: &str = "J0303604";

pub fn package() -> FormPackage {
    let package = FormPackage::new(FORM).own_calendar()
        .for_payer(PayerKind::of_code(FORM))
        .norm("наказ Мінфіну від 10.04.2015 № 415 у ред. наказу від 30.11.2022 № 401, зі змінами наказу № 527; ПКУ ст. 267")
        .from_year_start(&[TaxPeriodKind::Year], PreStart::Include /* the tax is of the objects (land, cars, real estate) for the whole year, not of the turnovers of the books */)
        .valid_from(module_sdk_ledger::kernel::period!(2024, 12))
        // The form of наказ № 313 (from the year 2027) has no XSD.
        .pending_edition(module_sdk_ledger::xml::PendingEdition {
            act: "наказ Мінфіну від 12.06.2026 № 313 (Офіційний вісник України від 21.07.2026)".into(),
            published: module_sdk_ledger::kernel::date!(2026, 7, 21),
            first_period: Period::of(module_sdk_ledger::kernel::date!(2027, 12, 1)),
            changes: "У новому бланку розділ I має графи податкової пільги (11–16: код і розмір пільги, сума пільги, дати початку й закінчення користування, сума пільги, використана за цільовим призначенням), а суми до сплати перенесено в графи 17–21 (річна сума = графа 10 − графа 13); у J0303604 граф пільги немає, суми стоять у графах 10–14.".into(),
            checked: NEW_BLANK_XSD_CHECKED.into(),
        })
        // Due «щороку до 20 лютого» (пп. 267.6.4 ПКУ): the norm
        // `localtax.property_transport_declaration_deadline`.
        .deadline(
            &[TaxPeriodKind::Year],
            Term::DayOfYearInForce(PROPERTY_TRANSPORT_DECLARATION_DEADLINE),
            "",
        )
        .keyed_by(&["community"])
        .param(common::community_param())
        .param(common::date_params()[0].clone())
        .param(common::date_params()[1].clone())
        .source(TRANSPORT, json!({}))
        .check(Check::new(
            "R002G10 = sum(T1RXXXXG10)",
            "Рядок 2: графа 10 = сума рядків",
        ))
        .check(Check::new(
            "R002G10 = R002G11 + R002G12 + R002G13 + R002G14",
            "Рядок 2: графа 10 = сума граф 11–14",
        ));
    cells::j0303604::describe(package)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(
        // Filed by legal entities: the transport tax of a natural person is computed by the tax authority (пп. 267.6.1, 267.6.4 ПКУ).
        package().for_payer(PayerKind::Legal),
        fill,
    ));
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let asked = CommunityRequest::read(ctx, req)?;
    let year = req.period.year_of();
    let (cars, notices) = transport_rows(ctx, &req.org, year, Some(asked.community.id))?;
    // A year before 2015: no transport tax, no declaration.
    if let Some(notice) = notices.into_iter().next() {
        return Err(Error::business(notice.message()));
    }
    if cars.is_empty() {
        return Err(Error::business(format!(
            "У громаді «{}» немає легкових автомобілів організації з переліку Мінекономіки, що оподатковуються у {} році: декларацію не подають",
            asked.community.name,
            year.get()
        )));
    }

    let mut form = J0303604::new(J0303604Required {
        HNY: req.sequence.into(),
    });
    // Resident (примітка до форми: HJ is a resident legal entity, HNR a non-resident).
    form.HJ = true;
    form.HNUM_U = req.corrected_number();
    form.HKATOTTG = Some(asked.community.katottg.as_str().to_string());
    fill_cars(&mut form, &cars, year.get());
    fill_months(&mut form, req, &asked, &cars);
    let cautious = fill_clarification(&mut form, ctx, req, &cars)?;

    let mut filled = to_office_of(ctx, &asked.community, Filled::new(form));
    for notice in cautious.into_iter().chain(common::no_number_notice(req)) {
        filled = filled.notice(notice);
    }
    Ok(filled)
}

/// Розділ I: a row for every car, and рядок 2 with the totals of the year and its quarters.
fn fill_cars(form: &mut J0303604, cars: &[CarYear], year: i32) {
    let mut annual = Amount::ZERO;
    let mut quarters = [Amount::ZERO; 4];
    // The table rows are numbered from 1.
    for (row, car_year) in (1u32..).zip(cars) {
        fill_car(form, row, &car_year.car, year);
        form.T1RXXXXG9
            .set(row, car_year.quarter_months.iter().sum::<u32>());

        put_amount(&mut form.T1RXXXXG10, row, car_year.annual);
        annual += car_year.annual;
        let cells = [
            &mut form.T1RXXXXG11,
            &mut form.T1RXXXXG12,
            &mut form.T1RXXXXG13,
            &mut form.T1RXXXXG14,
        ];
        for ((cell, total), sum) in cells.into_iter().zip(&mut quarters).zip(car_year.quarters) {
            put_amount(cell, row, sum);
            *total += sum;
        }
    }

    form.R002G2 = Some(year.into());
    form.R002G10 = nonzero(annual);
    [form.R002G11, form.R002G12, form.R002G13, form.R002G14] = quarters.map(nonzero);
}

/// Графи 2–8: the car itself.
fn fill_car(form: &mut J0303604, row: u32, car: &Car, year: i32) {
    form.T1RXXXXG2S.set(row, car.vin.as_str());
    form.T1RXXXXG3S.set(row, car.brand.as_str());
    form.T1RXXXXG4S.set(row, car.model.as_str());
    form.T1RXXXXG5D.set(
        row,
        format!("{:02}{}", car.manufactured.month(), car.manufactured.year()),
    );
    put(&mut form.T1RXXXXG6, row, car.fuel_code());
    put(&mut form.T1RXXXXG7, row, car.engine_cc);

    // In графа 8: the date of registration (or re-registration); after deregistration in the year,
    // the date of deregistration.
    let registration = match car.deregistered_on {
        Some(end) if end.year() == year => end,
        Some(_) | None => car.registered_on,
    };
    form.T1RXXXXG8D.set(row, registration);
}

/// The months «придбано протягом року — починаючи з» and «з урахуванням уточнень з».
fn fill_months(form: &mut J0303604, req: &FillRequest, asked: &CommunityRequest, cars: &[CarYear]) {
    let registered = || cars.iter().map(|y| y.car.registered_on);
    let from = asked
        .from
        .or_else(|| common::all_new_since(registered(), req.period.year_of().get()));
    form.HMONTH2 = month_of(from);

    // The «з урахуванням уточнень з» of a clarifying return, if left empty, takes the month in
    // which a car was registered after the filed return (ЗІР 110.05 № 40617). A sale is not taken:
    // for it ЗІР 110.01 № 41437 names the month before the month of the sale, and the accountant
    // enters it.
    let changes = asked
        .changes
        .or_else(|| common::changes_after_filed(req, registered()));
    form.HMONTH1 = month_of(changes);
}

/// Рядки 3–6 of a clarifying return: рядок 2 against the return filed before. Without a filed
/// J0303604 there is nothing to compare with.
///
/// The form has no line «у зв'язку зі зміною об'єкта», and п. 50.4 ПКУ does not name the transport
/// tax. So the п. 50.1 fine is «від такої суми» of the underpayment of a quarter whose advance
/// (пп. 267.8.1 «б» ПКУ) was due before the clarification, and nothing for a quarter not due yet.
/// The part of a car bought during the year ([`bought_after`]) is never fined, however late the car
/// is declared: the annual return is made «станом на 1 січня» (пп. 267.6.4 ПКУ), so without that car
/// it understated nothing. Returns the notice of the cautious reading, which fines that
/// part too (ЗІР 110.01 № 41437), when it gives a sum.
fn fill_clarification(
    form: &mut J0303604,
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    cars: &[CarYear],
) -> Result<Option<Notice>> {
    if req.state != DocState::Clarifying {
        return Ok(None);
    }
    let Some(previous) = req.previous.as_ref().and_then(|filing| filing.form(FORM)) else {
        return Ok(None);
    };
    let year = req.period.year_of();
    let cal = NormCalendar::load(ctx)?;
    let dues = quarter_advance_dues(ctx, &cal, year)?;
    let bought = bought_after(previous, cars, year.get());
    let total = |cell: &Option<Dec2>| match cell {
        Some(v) => Amount::new(v.decimal()),
        // The form does not write a zero.
        None => Amount::ZERO,
    };
    // The tax of each quarter without the cars bought during the year.
    let own = [
        total(&form.R002G11) - bought[0],
        total(&form.R002G12) - bought[1],
        total(&form.R002G13) - bought[2],
        total(&form.R002G14) - bought[3],
    ];

    // The columns 10–14 of рядок 2 (графа 10 has no fine).
    #[rustfmt::skip]
    let columns = vec![
        clarify_column!(form: J0303604, R002G10, R003G10, R004G10, [], R005G10, [],        ObjectPart::SumOfColumns, None),
        clarify_column!(form: J0303604, R002G11, R003G11, R004G11, [], R005G11, [R006G11], ObjectPart::AsFiled(own[0]), dues[0]),
        clarify_column!(form: J0303604, R002G12, R003G12, R004G12, [], R005G12, [R006G12], ObjectPart::AsFiled(own[1]), dues[1]),
        clarify_column!(form: J0303604, R002G13, R003G13, R004G13, [], R005G13, [R006G13], ObjectPart::AsFiled(own[2]), dues[2]),
        clarify_column!(form: J0303604, R002G14, R003G14, R004G14, [], R005G14, [R006G14], ObjectPart::AsFiled(own[3]), dues[3]),
    ];
    let years = ClarifyYears {
        previous: Some(&mut form.R003G2),
        increase: Some(&mut form.R004G2),
        increase_other: None,
        decrease: Some(&mut form.R005G2),
    };
    let fine = SelfCorrectionFine::of(ctx, req.state, req.today)?;
    clarify(columns, years, previous, &fine, year.get())?;

    let overdue: Amount = bought
        .into_iter()
        .zip(dues)
        .filter(|(_, due)| fine.falls_on(*due))
        .map(|(sum, _)| sum)
        .sum();
    Ok(cautious_notice(fine.amount_of(overdue)))
}

/// The tax by quarters of the cars bought during `year` and absent from the return being clarified
/// (by the VIN of графа 2): the change of the objects, not an error of that return.
fn bought_after(previous: &PreviousForm, cars: &[CarYear], year: i32) -> [Amount; 4] {
    let declared = previous.column(J0303604::T1RXXXXG2S.name());
    let mut out = [Amount::ZERO; 4];
    for car_year in cars.iter().filter(|c| {
        c.car.registered_on.year() == year && !declared.iter().any(|(_, vin)| *vin == c.car.vin)
    }) {
        for (sum, quarter) in out.iter_mut().zip(car_year.quarters) {
            *sum += quarter;
        }
    }
    out
}

/// What the cautious reading would fine for the cars bought during the year (`fine`, 3 %).
fn cautious_notice(fine: Amount) -> Option<Notice> {
    fine.is_positive().then(|| {
        Notice::new(
            LocaltaxNotice::BoughtCarNotFined,
            format!(
                "У рядку 6 немає штрафу за автомобіль, придбаний протягом року: подана річна декларація обчислена станом на 1 січня і зобов'язання не занижувала (п. 50.1, пп. 267.6.4 ПКУ). За позицією ДПС (ЗІР 110.01 № 41437) штраф можуть рахувати і з його податку за квартали, строк сплати яких минув, — {} грн. Окремо можливий штраф за несвоєчасну сплату авансових внесків (п. 124.1 ПКУ)",
                module_sdk_ledger::format::amount(fine)
            ),
        )
    })
}
