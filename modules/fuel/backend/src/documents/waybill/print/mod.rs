//! Print forms of «Подорожній лист»: the form of a car or bus ([`fuel.waybill_car`], the default)
//! and the landscape form of a truck, dump truck or special vehicle ([`fuel.waybill_truck`]); both
//! are built by one function from the waybill and the vehicle card, the truck form with the cargo,
//! t·km and the work of the equipment. The data of the template is a structure ([`WaybillPrint`]).
//!
//! There are no standard forms of waybills any more (the forms of the order Мінтрансу і Мінстату
//! від 29.12.1995 № 488/346 and form № 3 of the order Держкомстату від 17.02.1998 № 74 were
//! cancelled by the orders від 10.12.2013 № 1005/1454 and Держстату від 19.03.2013 № 95), so the
//! forms are the enterprise's own, with the mandatory details of a primary document (Закон
//! № 996-XIV, ст. 9: the title, the date and number, the enterprise, the content and volume of the
//! operation with units, the persons responsible with their signatures) and the structure of the
//! former forms.

pub mod waybill_car;
pub mod waybill_truck;

use module_sdk_ledger::Party;
use module_sdk_ledger::core_catalogs::{VehicleData, VehicleType};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Signature, Table},
};
use module_sdk_ledger::typed::{FieldSet, Kind, TypedRow};
use serde::Serialize;

use crate::documents::waybill::meta::{
    OverNormReason, RefuelLineDraft, T, WaybillHeader, WaybillHeaderDraft,
};
use crate::domain::norms::{self, Part};
use crate::model::catalogs::VehicleFuelData;
use crate::model::catalogs::fuel_card::card_of;
use crate::model::driver::driver_name;
use crate::model::norms_in_force::norms_on;
use crate::print::common::{litres, litres_opt, name, or_blank, plain};

const WAYBILL_TEMPLATE: &str = include_str!("../../../../templates/waybill.typ");

/// Whether a vehicle prints on the truck form.
fn is_truck_type(t: Option<VehicleType>) -> bool {
    match t {
        Some(VehicleType::Truck | VehicleType::DumpTruck | VehicleType::Special) => true,
        Some(VehicleType::Car | VehicleType::Bus) | None => false,
    }
}

/// Whether a waybill prints on the truck form.
fn is_truck(ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
    // A draft without a vehicle prints the car form.
    let t = match doc.header.read(WaybillHeader::F.vehicle)? {
        Some(v) => match ctx.catalog_item_opt(&v.id())? {
            Some(i) => i.data_draft::<VehicleData>().strict()?.vehicle_type,
            None => None,
        },
        None => None,
    };
    Ok(is_truck_type(t))
}

/// The data of the template `waybill.typ`.
#[derive(Serialize)]
struct WaybillPrint {
    frame: Frame,
    title: &'static str,
    number: String,
    date: String,
    org: Party,
    /// `[label, value]` of the vehicle.
    vehicle: [(&'static str, String); 6],
    /// `[label, value]` of the driver and the norms.
    driver: [(&'static str, String); 4],
    motion: Table,
    fuel: Table,
    /// `null` without refuels.
    refuels: Option<Table>,
    routes: Table,
    calc: Table,
    /// `[label, value]` pairs of the truck's work (the truck form only).
    equipment: Vec<(&'static str, String)>,
    account: String,
    #[serde(rename = "overNorm")]
    over_norm: String,
    temperature: String,
    marks: [&'static str; 2],
    signatures: Vec<Signature>,
    landscape: bool,
    comment: String,
}

/// The data of the form of a car (`truck = false`) or of a truck.
fn build_waybill(ctx: &PrintCtx<'_>, doc: &Document, truck: bool) -> Result<PrintSource> {
    let title = if truck {
        "Подорожній лист вантажного автомобіля"
    } else {
        "Подорожній лист службового легкового автомобіля"
    };
    let header = WaybillHeader::read_draft(&doc.header).strict()?;
    let org = ctx.organization(&doc.org, doc.date)?;
    let vehicle = match header.vehicle {
        Some(vehicle) => ctx.catalog_item_opt(&vehicle.id())?,
        None => None,
    };
    let form = Form {
        ctx,
        doc,
        header,
        truck,
    };

    let (vehicle_lines, vehicle_type) = vehicle_lines(vehicle.as_ref())?;
    let driver = driver_name(ctx, &doc.org, form.header.driver)?;
    let tab_number = match form.header.driver {
        Some(driver) => or_blank(ctx.catalog_item_opt(&driver.id())?.map(|e| e.code)),
        None => String::new(),
    };
    let motion = form.motion();
    let fuel = form.fuel()?;
    let refuels = form.refuels()?;
    let routes = form.routes()?;
    let calc = form.norm_calc()?;
    let order = form.norms_order(norms::Formula::of_vehicle_type(vehicle_type))?;
    let account = form.account()?;
    let by_hand = &kernel::SignatoryName::BLANK;
    let signatures = vec![
        Signature::new("Видав (диспетчер, механік)", "", by_hand),
        Signature::new("Водій", "", &kernel::SignatoryName::of(&driver)),
        Signature::new("Прийняв (механік)", "", by_hand),
        Signature::new("Бухгалтер", "", &org.accountant_name),
    ];
    let data = WaybillPrint {
        frame: Frame::document(ctx, doc, title).landscape(truck),
        title,
        number: doc.number.clone(),
        date: format::date_long(doc.date),
        vehicle: vehicle_lines,
        driver: [
            ("Водій", driver),
            ("Табельний номер", tab_number),
            ("Період дії листа", form.period()),
            ("Норми", order),
        ],
        org,
        motion,
        fuel,
        refuels,
        routes,
        calc,
        equipment: form.equipment(),
        account,
        over_norm: form.over_norm(),
        temperature: plain(form.header.temperature),
        marks: [
            "Технічно справний, виїзд дозволено",
            "Передрейсовий медичний огляд пройшов, до роботи допущений",
        ],
        signatures,
        landscape: truck,
        comment: doc.comment.clone(),
    };
    data::source(
        WAYBILL_TEMPLATE,
        &data,
        data::document_file_name("Подорожній лист", doc),
    )
}

/// A caption of a line of the form with its text.
type Captioned = (&'static str, String);

/// The lines of the vehicle, blank for a draft without one, with the type of the vehicle.
fn vehicle_lines(vehicle: Option<&CatalogItem>) -> Result<([Captioned; 6], Option<VehicleType>)> {
    let no_card = Row::new();
    let row = match vehicle {
        Some(vehicle) => &vehicle.data,
        None => &no_card,
    };
    let card = VehicleData::read_draft(row).strict()?;
    let fuel_card = VehicleFuelData::read_draft(row).strict()?;
    let lines = [
        ("Транспортний засіб", or_blank(vehicle.map(|v| &v.name))),
        (
            "Марка, модель",
            module_sdk_ledger::core_catalogs::vehicle_model_line(row)?,
        ),
        ("Державний номер", or_blank(card.reg_number)),
        ("Тип", or_blank(card.vehicle_type.map(|t| t.label()))),
        ("Пальне", or_blank(card.fuel_type.map(|t| t.label()))),
        (
            "Підстава користування",
            or_blank(fuel_card.ownership.map(|o| o.label())),
        ),
    ];
    Ok((lines, card.vehicle_type))
}

/// The parts of one form.
struct Form<'a> {
    ctx: &'a PrintCtx<'a>,
    doc: &'a Document,
    header: WaybillHeaderDraft,
    truck: bool,
}

impl Form<'_> {
    /// The width of a table that takes the whole page.
    fn page_width(&self) -> u32 {
        if self.truck {
            data::LANDSCAPE_WIDTH_MM
        } else {
            data::PORTRAIT_WIDTH_MM
        }
    }

    /// The width of the tables of the motion and of the fuel: side by side on the landscape form
    /// of a truck.
    fn half_width(&self) -> u32 {
        if self.truck {
            data::LANDSCAPE_WIDTH_MM / 2 - 5
        } else {
            data::PORTRAIT_WIDTH_MM
        }
    }

    /// The day of the return: a waybill without one is of a one-day trip.
    fn return_day(&self) -> Date {
        match self.header.date_to {
            Some(day) => day,
            None => self.doc.date,
        }
    }

    fn period(&self) -> String {
        let to = self.return_day();
        if to == self.doc.date {
            format::date(to)
        } else {
            format::date_range(self.doc.date, to)
        }
    }

    /// The departure and the return: the time, the odometer, the mileage.
    fn motion(&self) -> Table {
        let h = &self.header;
        let at = |day: Date, time: &Option<String>| {
            let time = or_blank(time.as_ref());
            format!("{} {time}", format::date(day)).trim().to_string()
        };
        let mut motion = Table::new(vec![
            Col::text("Показник", 2),
            Col::center("Виїзд"),
            Col::center("Повернення"),
            Col::center("Пробіг, км"),
        ])
        .size(75);
        motion.row(vec![
            "Дата і час".into(),
            at(self.doc.date, &h.time_out),
            at(self.return_day(), &h.time_in),
            String::new(),
        ]);
        motion.row(vec![
            "Показник одометра, км".into(),
            plain(h.odometer_out),
            plain(h.odometer_in),
            plain(h.mileage),
        ]);
        if let Some(trips) = h.trips {
            motion.row(vec![
                "Кількість рейсів".into(),
                String::new(),
                String::new(),
                trips.to_string(),
            ]);
        }
        motion.fit_width(self.half_width());
        motion
    }

    /// The litres on departure, received, on return, by the norm and in fact.
    fn fuel(&self) -> Result<Table> {
        let h = &self.header;
        let economy = h.economy_qty.filter(|q| q.is_positive());
        let (difference, litres_of_difference) = match economy {
            Some(economy) => ("Економія", economy),
            None => ("Перевитрата", self.over_qty()),
        };
        let mut fuel = Table::new(vec![
            Col::text("Пальне", 1),
            Col::number("Залишок при виїзді"),
            Col::number("Заправлено"),
            // term-exception: pry-zakrytti: a column of the official form, line 12 «Залишок: … при
            // поверненні» of the standard form № 3 of the waybill (наказ Держкомстату № 74, z0149-98;
            // verified)
            Col::number("Залишок при поверненні"),
            Col::number("За нормою"),
            Col::number("Фактично"),
            Col::number(difference),
        ])
        .size(75);
        fuel.row(vec![
            name(self.ctx, h.fuel_item.map(|i| i.id()))?,
            litres_opt(h.fuel_out),
            litres_opt(h.refuel_qty),
            litres_opt(h.fuel_in),
            litres_opt(h.norm_qty),
            litres_opt(h.actual_qty),
            litres(litres_of_difference),
        ]);
        fuel.fit_width(self.half_width());
        Ok(fuel)
    }

    /// The litres above the norm; zero in a draft not calculated yet.
    fn over_qty(&self) -> Qty {
        match self.header.over_norm_qty {
            Some(over) => over,
            None => Qty::ZERO,
        }
    }

    /// The refuels with their talons and cards; `None` without refuels.
    fn refuels(&self) -> Result<Option<Table>> {
        let rows = self.doc.table_draft(T.refuels).strict()?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut refuels = Table::new(vec![
            Col::center("№"),
            Col::text("Джерело заправки", 2),
            Col::number("Кількість, л"),
            Col::text("Талони / картка", 2),
        ])
        .size(75);
        for (i, row) in rows.iter().enumerate() {
            let paid_with = self.paid_with(row)?;
            let qty = match row.qty {
                Some(qty) => qty,
                // The row of a draft shows a blank quantity as «0,00».
                None => Qty::ZERO,
            };
            refuels.row(vec![
                (i + 1).to_string(),
                name(self.ctx, row.source.map(|s| s.id()))?,
                litres(qty),
                paid_with,
            ]);
        }
        refuels.fit_width(self.half_width());
        Ok(Some(refuels))
    }

    /// «талони 0001–0004; картка …4417».
    fn paid_with(&self, row: &RefuelLineDraft) -> Result<String> {
        let mut marks = Vec::new();
        let coupons = or_blank(row.coupon_numbers.as_ref());
        if !coupons.trim().is_empty() {
            marks.push(format!("талони {}", coupons.trim()));
        }
        if let Some(card) = row.fuel_card
            && let Some(card) = self.ctx.catalog_item_opt(&card.id())?
        {
            let number = or_blank(card_of(&card)?.number);
            marks.push(format!("картка …{}", number.trim_start_matches('…')));
        }
        Ok(marks.join("; "))
    }

    /// The segments of the route; the form of a truck has the cargo and the t·km too.
    fn routes(&self) -> Result<Table> {
        let mut cols = vec![
            Col::center("№"),
            Col::short("Вид ділянки"),
            Col::text("Маршрут", 3),
        ];
        if self.truck {
            cols.push(Col::text("Вантаж", 2));
        }
        cols.push(Col::number("Км"));
        if self.truck {
            cols.push(Col::number("Ткм"));
        }
        cols.push(Col::text("Коефіцієнт ділянки", 2));
        let mut routes = Table::new(cols).size(75);
        for (i, row) in self
            .doc
            .table_draft(T.routes)
            .strict()?
            .into_iter()
            .enumerate()
        {
            let mut cells = vec![
                (i + 1).to_string(),
                or_blank(row.kind.map(|k| k.print_label())),
                or_blank(row.description),
            ];
            if self.truck {
                cells.push(or_blank(row.cargo));
            }
            cells.push(plain(row.km));
            if self.truck {
                cells.push(plain(row.tkm));
            }
            cells.push(or_blank(row.extra_code.map(|c| c.title())));
            routes.row(cells);
        }
        routes.fit_width(self.page_width());
        Ok(routes)
    }

    /// The calculation of the norm, part by part.
    fn norm_calc(&self) -> Result<Table> {
        let mut calc = Table::new(vec![
            Col::short("Складова"),
            Col::number("K, %"),
            Col::text("Розрахунок, л", 4),
        ])
        .size(75);
        for row in self.doc.table_draft(T.norm_calc).strict()? {
            let part = match row.part {
                Some(Part::Equipment) => "Спецобладнання".to_string(),
                Some(Part::Heater) => "Обігрівач".to_string(),
                Some(Part::Route) | None => or_blank(row.kind.map(|k| k.print_label())),
            };
            calc.row(vec![part, plain(row.percent), or_blank(row.formula)]);
        }
        calc.bold_row(vec![
            "Разом за нормою".into(),
            String::new(),
            litres_opt(self.header.norm_qty),
        ]);
        calc.fit_width(self.page_width());
        Ok(calc)
    }

    /// The order whose norms the calculation applies; blank without a vehicle or an order.
    fn norms_order(&self, formula: norms::Formula) -> Result<String> {
        let Some(vehicle) = self.header.vehicle else {
            return Ok(String::new());
        };
        let order = norms_on(self.ctx, &self.doc.org, vehicle, self.doc.date)?;
        let Some(order) = order else {
            return Ok(String::new());
        };
        // A truck with a trailer: the norm of the road train the calculation applies and its parts
        // from the order (МР п. 4.4; Закон № 996-XIV ст. 9 ч. 2).
        let norm = &order.norm;
        let road_train = match (norm.trailer_mass, norm.trailer_norm) {
            (Some(mass), Some(per_mass))
                if formula == norms::Formula::Transport && norm.trailer().is_some() =>
            {
                format!(
                    "; причіп: Gпр {} т, Hg {} л/100 ткм; {}",
                    norms::plain(mass),
                    norms::norm_text(per_mass),
                    norms::road_train_text(norm.base, mass, per_mass)
                )
            }
            _ => String::new(),
        };
        Ok(format!(
            "наказ {} (базова норма {} л/100 км{road_train})",
            order.order_number,
            norms::norm_text(norm.base)
        ))
    }

    /// The account of the cost address with its expense item: «92, Паливо».
    fn account(&self) -> Result<String> {
        let Some(address) = &self.header.expense else {
            return Ok(String::new());
        };
        let account = address.account.code();
        let item = name(self.ctx, address.analytics.get(ExpenseItem::CODE))?;
        Ok(if item.is_empty() {
            account.to_string()
        } else {
            format!("{account}, {item}")
        })
    }

    /// The decision on the consumption above the norm; blank without one.
    fn over_norm(&self) -> String {
        let h = &self.header;
        let over = self.over_qty();
        if !over.is_positive() {
            return String::new();
        }
        let reason = match h.over_norm_reason {
            Some(OverNormReason::Justified) => "обґрунтовано наказом — витрати діяльності",
            Some(OverNormReason::Driver) => "за рахунок водія (винна особа)",
            Some(OverNormReason::Unjustified) | None => "не обґрунтовано — інші витрати",
        };
        let basis = or_blank(h.over_norm_basis.as_ref());
        let mut text = format!("{} л — {reason}", litres(over));
        if !basis.trim().is_empty() {
            text.push_str(&format!(" ({})", basis.trim()));
        }
        if h.conditional_supply == Some(true) {
            text.push_str("; ПЗ з ПДВ (п. 198.5 ПКУ)");
        }
        text
    }

    /// The hours of the equipment and of the heater and the t·km of a truck; those not worked are
    /// left out.
    fn equipment(&self) -> Vec<(&'static str, String)> {
        if !self.truck {
            return Vec::new();
        }
        let f = WaybillHeader::F;
        let h = &self.header;
        [
            (f.equipment_hours.label(), plain(h.equipment_hours)),
            (f.heater_hours.label(), plain(h.heater_hours)),
            (f.tkm.label(), plain(h.tkm)),
        ]
        .into_iter()
        .filter(|(_, value)| !value.is_empty() && value != "0")
        .collect()
    }
}
