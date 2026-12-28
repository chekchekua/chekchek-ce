//! The checks of «Подорожній лист»: the errors that stop the posting and the warnings shown with
//! the form (the odometer chain, the VAT of a consumption above the norm).

use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{PaidMeasures, WorkMeasure};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, DocDraft, DocInvariants, FieldId, TypedRow};

use super::calc::{Calc, compute};
use super::meta::{
    OverNormReason, RefuelLine, RefuelLineDraft, RouteLine, RouteLineDraft, T, Waybill,
    WaybillHeader,
};
use crate::domain::coefficients::{self, CoefficientCode};
use crate::domain::norms::{self, Km, Segment, Tkm};
use crate::model::catalogs::FuelPlace;
use crate::model::catalogs::fuel_card::card_of;
use crate::model::catalogs::warehouse::fuel_place_of;
use crate::model::driver::may_drive_himself;
use crate::model::norms_in_force::NormsInForce;
use crate::model::policy::WriteoffMethod;
use crate::model::tank;
use crate::queries::waybills::vehicle_waybills;
use crate::rules::notices::FuelNotice;

fn route_path<V>(i: usize, f: FieldId<V, impl Sized>) -> String {
    format!("{}[{i}].{}", T.routes.name(), f.name())
}

fn refuel_path<V>(i: usize, f: FieldId<V, impl Sized>) -> String {
    format!("{}[{i}].{}", T.refuels.name(), f.name())
}

/// Litres in a message: «10,00».
fn l(q: Qty) -> String {
    norms::litres(q)
}

/// The errors of a waybill (`module_sdk_ledger::typed::DocInvariants`): the computation of the
/// waybill ([`compute`]) and every check of it ([`check`]).
impl DocInvariants for Waybill {
    type Reading = DocDraft<Waybill>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        // A malformed value is the error of its field (the checks read the fields strictly).
        doc.strict_problems()?;
        let c = compute(ctx, &doc.doc)?;
        check(ctx, doc, &c, errors)
    }
}

/// The warnings of a waybill (`DocumentType::check`, `Phase::Edit`): an unaccounted mileage between
/// waybills, an odometer above the next waybill, a consumption above the norm without the VAT.
pub(super) fn warnings(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let f = WaybillHeader::F;
    let c = compute(ctx, doc)?;
    let mut out = Vec::new();
    if let (Some(out_odo), Some((prev_in, prev))) =
        (doc.header.read(f.odometer_out)?, &c.odometer_prev)
        && out_odo > *prev_in
    {
        let at = match prev {
            Some(p) => format!(
                "при поверненні в попередньому листі {} від {} — {}",
                p.number,
                kernel::format_date_ua(p.date),
                norms::plain(*prev_in)
            ),
            None => format!("на початок обліку — {}", norms::plain(*prev_in)),
        };
        out.push(
            Notice::new(
                FuelNotice::OdometerGap,
                format!(
                    "Пробіг між листами не облікований: {at}, при виїзді — {} (розрив {} км)",
                    norms::plain(out_odo),
                    norms::plain(prev_in.distance_to(out_odo))
                ),
            )
            .at(f.odometer_out.name()),
        );
    }
    if let (Some(inn), Some(next)) = (doc.header.read(f.odometer_in)?, &c.next)
        && let Some(next_out) = next.header.read(f.odometer_out)?
        && inn > next_out
    {
        out.push(
            Notice::new(
                FuelNotice::OdometerAboveNext,
                format!(
                    "Наступний лист {} від {} починається з {}: перевірте одометр",
                    next.number,
                    kernel::format_date_ua(next.date),
                    norms::plain(next_out)
                ),
            )
            .at(f.odometer_in.name()),
        );
    }
    if over_norm_without_vat(doc, c.over)? && ctx.is_vat_payer(&doc.org, doc.date)? {
        out.push(
            Notice::new(
                FuelNotice::OverNormNoVat,
                format!(
                    "Перевитрату палива {} л понад норму ДПС вважає використанням не в господарській діяльності (п. 198.5 ПКУ): без ПЗ з ПДВ можливе донарахування. Обґрунтуйте перевитрату наказом або позначте «Нараховувати ПЗ з ПДВ»",
                    l(c.over)
                ),
            )
            .at(f.conditional_supply.name()),
        );
    }
    Ok(out)
}

/// Whether the fuel `over` the norm of the waybill `doc` goes without the conditional supply of
/// VAT: it is positive, the reason is not «Обґрунтована» and «Нараховувати ПЗ з ПДВ» is off
/// (п. 198.5 ПКУ). This is one predicate for the warning of the waybill and for the closing check;
/// whether the organization pays VAT is for the caller to check. A blank reason means none, a blank
/// flag means off; a damaged value is an error of its field.
pub(crate) fn over_norm_without_vat(doc: &Document, over: Qty) -> Result<bool> {
    let f = WaybillHeader::F;
    let reason = doc.header.read(f.over_norm_reason)?;
    Ok(over.is_positive()
        && reason != Some(OverNormReason::Justified)
        && !doc.header.read_or_default(f.conditional_supply)?)
}

/// Every check of a waybill.
pub fn check(
    ctx: &dyn module_sdk_ledger::PostingReads,
    doc: &DocDraft<Waybill>,
    c: &Calc,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let mut checks = Checks {
        ctx,
        doc,
        c,
        errors,
    };
    checks.vehicle();
    checks.driver()?;
    checks.return_date();
    checks.odometer();
    checks.routes();
    checks.route_against_odometer();
    checks.refuels()?;
    match c.policy.writeoff_method {
        WriteoffMethod::Actual => checks.fuel_left_entered(),
        WriteoffMethod::Basis => checks.fuel_left_by_norm(),
    }
    checks.trips()?;
    checks.equipment_and_heater();
    checks.over_norm();
    checks.conditional_supply()?;
    checks.overlap()
}

/// The checks of one waybill against what is computed for it; every error found goes to `errors`.
struct Checks<'a> {
    ctx: &'a dyn module_sdk_ledger::PostingReads,
    doc: &'a DocDraft<Waybill>,
    c: &'a Calc,
    errors: &'a mut Vec<FieldError>,
}

impl Checks<'_> {
    fn error(&mut self, field: impl Into<String>, text: impl Into<String>) {
        self.errors.push(FieldError::new(field, text));
    }

    /// The date of departure, the date of the waybill.
    fn date(&self) -> Date {
        self.doc.doc.date
    }

    /// The card of the vehicle names the tank and the fuel, and an order sets its norms.
    fn vehicle(&mut self) {
        let Some(vehicle) = &self.c.vehicle else {
            return;
        };
        let field = WaybillHeader::F.vehicle.name();
        let name = &vehicle.item.name;
        if self.c.tank.is_none() {
            self.error(
                field,
                format!(
                    "У картці ТЗ «{name}» не вказано бак: створіть бак командою картки «{}» або оберіть склад виду «Бак ТЗ»",
                    crate::usecases::CREATE_TANK
                ),
            );
        }
        if self.c.fuel.is_none() {
            self.error(field, format!("У картці ТЗ «{name}» не вказано пальне"));
        }
        if self.c.norms.is_none() {
            self.error(
                field,
                format!(
                    "Немає норми витрати палива для «{name}» на {}: проведіть наказ про норми витрат палива",
                    kernel::format_date_ua(self.date())
                ),
            );
        }
    }

    fn return_date(&mut self) {
        if self.doc.header.date_to.is_some_and(|to| to < self.date()) {
            self.error(
                WaybillHeader::F.date_to.name(),
                "Дата повернення раніше за дату виїзду",
            );
        }
    }

    /// The odometer does not go back, neither within the waybill nor from the previous one.
    fn odometer(&mut self) {
        let f = WaybillHeader::F;
        let h = &self.doc.header;
        let Some(departure) = h.odometer_out else {
            return;
        };
        if let Some(back) = h.odometer_in
            && back < departure
        {
            self.error(
                f.odometer_in.name(),
                format!(
                    "Показник одометра при поверненні ({}) менший за показник при виїзді ({})",
                    norms::plain(back),
                    norms::plain(departure)
                ),
            );
        }
        if let Some((prev_in, Some(prev))) = &self.c.odometer_prev
            && departure < *prev_in
        {
            self.error(
                f.odometer_out.name(),
                format!(
                    "Показник при виїзді ({}) менший за показник при поверненні в попередньому листі {} від {} ({})",
                    norms::plain(departure),
                    prev.number,
                    kernel::format_date_ua(prev.date),
                    norms::plain(*prev_in)
                ),
            );
        }
    }

    fn routes(&mut self) {
        let routes = &self.doc.tables.routes;
        if routes.is_empty() {
            self.error(T.routes.name(), "Додайте хоча б одну ділянку маршруту");
        }
        for (i, row) in routes.iter().enumerate() {
            self.route(i, row);
        }
    }

    fn route(&mut self, i: usize, row: &RouteLineDraft) {
        let r = RouteLine::F;
        let msg = |m: &str| format!("Маршрут, рядок {}: {m}", i + 1);
        if !row.km.is_some_and(Km::is_positive) {
            self.error(route_path(i, r.km), msg("пробіг має бути більшим за нуль"));
        }
        if row.tkm.is_some_and(Tkm::is_negative) {
            self.error(
                route_path(i, r.tkm),
                msg("транспортна робота не може бути від'ємною"),
            );
        }
        // Without an order there are no coefficients: the check of the vehicle reports it.
        let Some(order) = &self.c.norms else {
            return;
        };
        if let Some(code) = row.extra_code
            && !order.has_code(code)
        {
            self.error(
                route_path(i, r.extra_code),
                msg(&format!(
                    "коефіцієнта «{}» немає в наказі про норми {}: він має бути в наказі",
                    code.kind().label,
                    order.order_number
                )),
            );
        }
        if let Some((a, b, norm)) = coefficients::conflict(&acting_codes(order, self.date(), row)) {
            self.error(
                route_path(i, r.extra_code),
                msg(&format!(
                    "коефіцієнти «{}» і «{}» не застосовуються одночасно (МР {norm})",
                    a.kind().label,
                    b.kind().label
                )),
            );
        }
    }

    /// The kilometres of the route are those of the odometer.
    fn route_against_odometer(&mut self) {
        if let Some(mileage) = self.c.mileage
            && !mileage.is_negative()
            && !self.doc.tables.routes.is_empty()
            && self.c.km != mileage
        {
            self.error(
                T.routes.name(),
                format!(
                    "Сума кілометрів маршруту ({} км) не дорівнює пробігу за одометром ({} км)",
                    norms::plain(self.c.km),
                    norms::plain(mileage)
                ),
            );
        }
    }

    fn refuels(&mut self) -> Result<()> {
        for (i, row) in self.doc.tables.refuels.iter().enumerate() {
            let msg = |m: &str| format!("Заправки, рядок {}: {m}", i + 1);
            if let Some(text) = self.refuel_source(row)? {
                self.error(refuel_path(i, RefuelLine::F.source), msg(&text));
            }
            if let (Some(item), Some(fuel)) = (row.item, self.c.fuel)
                && item != fuel
            {
                let text = format!(
                    "у рядку «{}», а пальне ТЗ — {}",
                    self.ctx.repr(&item.id().to_string())?,
                    self.ctx.repr(&fuel.id().to_string())?
                );
                self.error(refuel_path(i, RefuelLine::F.item), msg(&text));
            }
            if let Some(text) = self.refuel_qty(row) {
                self.error(refuel_path(i, RefuelLine::F.qty), msg(&text));
            }
            for text in self.fuel_card(row)? {
                self.error(refuel_path(i, RefuelLine::F.fuel_card), msg(&text));
            }
        }
        Ok(())
    }

    /// What is wrong with the source of a refuel: only a store of fuel, talons or a fuel card of
    /// litres fills the tank.
    fn refuel_source(&self, row: &RefuelLineDraft) -> Result<Option<String>> {
        let Some(source) = row.source else {
            return Ok(None);
        };
        let Some(warehouse) = self.ctx.catalog_item_opt(&source.id())? else {
            return Ok(None);
        };
        let name = &warehouse.name;
        Ok(match fuel_place_of(&warehouse)? {
            Some(FuelPlace::Tank) => {
                let owner = tank::tank_owner(self.ctx, &self.doc.doc.org, source, None)?;
                Some(match owner {
                    Some(owner) if Some(source) != self.c.tank => format!(
                        "«{name}» — бак іншого транспортного засобу («{}»); заправляють зі складу ПММ, талонів або паливної картки",
                        owner.name
                    ),
                    _ => format!(
                        "«{name}» — бак, а не джерело заправки; заправляють зі складу ПММ, талонів або паливної картки"
                    ),
                })
            }
            Some(place) if place.is_refuel_source() => None,
            Some(_) | None => Some(format!(
                "«{name}» — не склад ПММ, не талони і не літрова паливна картка: у картці складу вкажіть вид місця зберігання пального"
            )),
        })
    }

    /// What is wrong with the quantity of a refuel.
    fn refuel_qty(&self, row: &RefuelLineDraft) -> Option<String> {
        let Some(qty) = row.qty.filter(|q| q.is_positive()) else {
            return Some("кількість має бути більшою за нуль".into());
        };
        let capacity = self.tank_capacity().filter(|capacity| qty > *capacity)?;
        Some(format!(
            "заправка {} л більша за місткість бака ({} л)",
            l(qty),
            norms::plain(capacity)
        ))
    }

    /// The capacity of the tank from the card of the vehicle.
    fn tank_capacity(&self) -> Option<Qty> {
        self.c.vehicle.as_ref()?.capacity
    }

    /// What is wrong with the fuel card of a refuel: it is blocked, its term has ended.
    fn fuel_card(&self, row: &RefuelLineDraft) -> Result<Vec<String>> {
        let mut problems = Vec::new();
        let Some(card) = row.fuel_card else {
            return Ok(problems);
        };
        let Some(card) = self.ctx.catalog_item_opt(&card.id())? else {
            return Ok(problems);
        };
        let data = card_of(&card)?;
        if data.blocked == Some(true) {
            problems.push(format!("картку «{}» заблоковано", card.name));
        }
        if let Some(to) = data.valid_to
            && to < self.date()
        {
            problems.push(format!(
                "строк дії картки «{}» закінчився {}",
                card.name,
                kernel::format_date_ua(to)
            ));
        }
        Ok(problems)
    }

    /// A legal entity names the driver; a ФОП may drive himself ([`crate::model::driver`]).
    fn driver(&mut self) -> Result<()> {
        if self.doc.header.driver.is_none() && !may_drive_himself(self.ctx, &self.doc.doc.org)? {
            self.error(WaybillHeader::F.driver.name(), "Не заповнено поле «Водій»");
        }
        Ok(())
    }

    /// The fuel left on return that the driver enters: no more than was in the tank with the
    /// refuels, and no more than the tank holds.
    fn fuel_left_entered(&mut self) {
        let field = WaybillHeader::F.fuel_in.name();
        let Some(left) = self.doc.header.fuel_in else {
            self.error(field, "Не заповнено поле «Залишок при поверненні, л»");
            return;
        };
        let available = self.c.fuel_out + self.c.refuel_qty;
        if left.is_negative() {
            self.error(field, "Залишок при поверненні не може бути від'ємним");
        } else if self.c.tank.is_some() && left > available {
            self.error(
                field,
                format!(
                    "Залишок при поверненні ({} л) більший, ніж було в баку з заправками ({} л)",
                    l(left),
                    l(available)
                ),
            );
        }
        if let Some(capacity) = self.tank_capacity()
            && left > capacity
        {
            self.error(
                field,
                format!(
                    "Залишок при поверненні ({} л) більший за місткість бака ({} л)",
                    l(left),
                    norms::plain(capacity)
                ),
            );
        }
    }

    /// The fuel left on return by the norm: the tank held enough for the trip.
    fn fuel_left_by_norm(&mut self) {
        if self.c.fuel_in.is_some_and(Qty::is_negative) {
            self.error(
                WaybillHeader::F.fuel_in.name(),
                format!(
                    "За нормою в баку не вистачає пального: було {} л, норма {} л",
                    l(self.c.fuel_out + self.c.refuel_qty),
                    l(self.c.norm_qty)
                ),
            );
        }
    }

    /// A waybill is of one trip or more.
    fn trips(&mut self) -> Result<()> {
        let field = WaybillHeader::F.trips.name();
        match self.doc.header.trips {
            Some(n) if n < 1 => self.error(field, "Кількість рейсів — ціле число від 1"),
            None if self.trips_are_due()? => self.error(
                field,
                "Вкажіть кількість рейсів: водій отримує оплату за рейс (розцінка в його картці)",
            ),
            Some(_) | None => {}
        }
        Ok(())
    }

    /// Whether the driver is paid by the trip on the date of the waybill: the number of trips is the
    /// record of the work done (Закон № 108/95 ст. 30 ч. 2). A waybill posted without it, before the
    /// rate, is reposted as it is, and the payroll warns.
    fn trips_are_due(&self) -> Result<bool> {
        let Some(driver) = self.doc.header.driver.filter(|_| !self.doc.doc.is_posted()) else {
            return Ok(false);
        };
        match self.ctx.port::<dyn PaidMeasures>() {
            Some(rates) => rates.is_paid(self.ctx, driver, WorkMeasure::Trips, self.doc.doc.date),
            None => Ok(false),
        }
    }

    /// The hours of the special equipment and of the heater have their norms in the order.
    fn equipment_and_heater(&mut self) {
        let f = WaybillHeader::F;
        let h = &self.doc.header;
        let equipment = h.equipment_hours.is_some_and(|d| d.is_positive());
        let heater = h.heater_hours.is_some_and(|d| d.is_positive());
        // The norms are those of a vehicle: without one there is no order.
        if let (Some(vehicle), Some(order)) = (&self.c.vehicle, &self.c.norms) {
            let name = &vehicle.item.name;
            if equipment && order.norm.equipment.is_none_or(|e| e.is_zero()) {
                self.error(
                    f.equipment_hours.name(),
                    format!("Для «{name}» у наказі {} немає норми на роботу спеціального обладнання (Hоб): доповніть наказ або приберіть години", order.order_number),
                );
            }
            if heater && order.norm.heater.is_none_or(|e| e.is_zero()) {
                self.error(
                    f.heater_hours.name(),
                    format!(
                        "Для «{name}» у наказі {} немає норми автономного обігрівача (Hон)",
                        order.order_number
                    ),
                );
            }
        }
        // KТ is a share of the heater's power: above zero and at most 100 % (МР п. 1.8).
        let share = |p: Percent| p > Percent::ZERO && p <= Percent::HUNDRED;
        if heater && !h.heater_percent.is_some_and(share) {
            self.error(
                f.heater_percent.name(),
                "Вкажіть потужність обігрівача KТ від 1 до 100 % (МР п. 1.8)",
            );
        }
    }

    /// The basis, the culpable person and the recovery of a consumption above the norm. The
    /// platform checks the cost address: the choice of its parts and the values beyond its account.
    fn over_norm(&mut self) {
        let f = WaybillHeader::F;
        let h = &self.doc.header;
        let reason = h.over_norm_reason;
        if self.c.over.is_positive() {
            if reason == Some(OverNormReason::Justified) && h.over_norm_basis.is_none() {
                self.error(
                    f.over_norm_basis.name(),
                    "Вкажіть підставу обґрунтування перевитрати: службова записка, наказ керівника",
                );
            }
            if reason == Some(OverNormReason::Driver) && h.culpable_person.is_none() {
                self.error(
                    f.culpable_person.name(),
                    "Вкажіть винну особу, яка відшкодовує перевитрату палива",
                );
            }
        }
        if h.culpable_person.is_some() && reason != Some(OverNormReason::Driver) {
            self.error(
                f.culpable_person.name(),
                "Винну особу вказують лише для перевитрати за рахунок водія",
            );
        }
        if h.recovery_amount.is_some_and(|a| a.is_negative()) {
            self.error(
                f.recovery_amount.name(),
                "Сума до відшкодування не може бути від'ємною",
            );
        }
    }

    /// Only a VAT payer accrues the liabilities of п. 198.5 ПКУ.
    fn conditional_supply(&mut self) -> Result<()> {
        if self.doc.header.conditional_supply == Some(true)
            && !self.ctx.is_vat_payer(&self.doc.doc.org, self.date())?
        {
            self.error(
                WaybillHeader::F.conditional_supply.name(),
                "Організація не є платником ПДВ: податкові зобов'язання за п. 198.5 ПКУ не нараховуються",
            );
        }
        Ok(())
    }

    /// The vehicle makes one trip at a time: the first posted waybill whose dates overlap.
    fn overlap(&mut self) -> Result<()> {
        let Some(vehicle) = self.doc.header.vehicle else {
            return Ok(());
        };
        let (doc, date) = (&self.doc.doc, self.date());
        let to = return_day(self.doc.header.date_to, date);
        for other in vehicle_waybills(self.ctx, &doc.org, vehicle, Some(AnyDocRef(doc.id)))? {
            let other_to = return_day(other.header.read(WaybillHeader::F.date_to)?, other.date);
            let overlaps = (date < other_to && other.date < to)
                || (date == other.date && (to > date || other_to > other.date));
            if overlaps {
                self.error(
                    "date",
                    format!(
                        "Лист перетинається з {} ({} – {}) того самого ТЗ",
                        other.number,
                        kernel::format_date_ua(other.date),
                        kernel::format_date_ua(other_to)
                    ),
                );
                break;
            }
        }
        Ok(())
    }
}

/// The day of the return: a waybill without one is of a one-day trip.
fn return_day(entered: Option<Date>, departure: Date) -> Date {
    match entered {
        Some(day) => day,
        None => departure,
    }
}

/// The coefficients of the order that act on a segment of the kind of `row`: those the kind takes
/// and the one named in the row.
fn acting_codes(order: &NormsInForce, date: Date, row: &RouteLineDraft) -> Vec<CoefficientCode> {
    let Some(kind) = row.kind else {
        return Vec::new();
    };
    let segment = Segment {
        kind,
        km: Km::from_int(1),
        tkm: Tkm::ZERO,
        extra: row.extra_code,
    };
    order
        .on(date)
        .iter()
        .filter(|c| {
            norms::segment_percent(std::slice::from_ref(c), &segment) != Percent::ZERO
                || row.extra_code == Some(c.code)
        })
        .map(|c| c.code)
        .collect()
}
