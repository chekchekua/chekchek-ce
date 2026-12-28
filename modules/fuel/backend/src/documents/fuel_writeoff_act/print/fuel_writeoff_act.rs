//! «Акт списання паливно-мастильних матеріалів» (`fuel.writeoff_act`, the default form of the act):
//! the posted waybills grouped by vehicle and fuel, the amounts within and above the norm, the
//! commission and the approval of the head (Закон № 996-XIV, ст. 9; Положення № 88, п. 2.1, 2.3).
//! The data of the template is a structure ([`ActPrint`]).

use module_sdk_ledger::Party;
use module_sdk_ledger::core_catalogs::VehicleData;
use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::commission;
use module_sdk_ledger::print::commission::Member;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::fuel_writeoff_act::{self as act, ActHeader, ActLineDraft, ActTables, T};
use crate::domain::norms::{self, Km};
use crate::model::driver::driver_name;
use crate::print::common::{document, litres, name, or_blank, plain};

pub const ACT: &str = "fuel.writeoff_act";

const ACT_TEMPLATE: &str = include_str!("../../../../templates/fuel_writeoff_act.typ");

/// «Затверджую»: the position and the name of the head.
#[derive(Serialize)]
struct Approve {
    position: String,
    name: kernel::SignatoryName,
}

/// The data of the template `fuel_writeoff_act.typ`.
#[derive(Serialize)]
struct ActPrint {
    frame: Frame,
    title: &'static str,
    number: String,
    date: String,
    org: Party,
    approve: Approve,
    period: String,
    vehicle: String,
    commission: String,
    opening: &'static str,
    lines: Table,
    /// `[label, amount]`.
    totals: [(&'static str, String); 2],
    words: String,
    /// The commission (`module_sdk_ledger::print::commission::signatures`).
    signatures: Vec<Value>,
    comment: String,
}

/// «Акт списання паливно-мастильних матеріалів».
pub struct WriteoffActForm;

impl PrintForm for WriteoffActForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ACT, "Акт списання паливно-мастильних матеріалів")
            .document(act::DOC_TYPE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Акт списання паливно-мастильних матеріалів";
        let doc = document(input, title)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let (from, to) = act::period(doc)?;
        let header = ActHeader::read_draft(&doc.header).strict()?;
        let lines = lines(ctx, doc)?;
        let members = commission::members_of(ctx, &doc.table(ActTables::F.commission)?, doc.date)?;
        // The line «Комісія» of the form: the members as the signatures name them.
        let commission = members
            .iter()
            .map(Member::text)
            .collect::<Vec<_>>()
            .join(", ");
        let signatures = commission::signatures(&members);
        // The approver of the act is shown with the position on the date of the act and the name
        // from the person card; without an approver it is the head of the organization from its
        // card.
        let approve =
            match module_sdk_ledger::people::signatory_of(ctx, header.approved_by, doc.date)? {
                Some(p) => Approve {
                    name: p.signature(),
                    position: p.position,
                },
                None => Approve {
                    position: data::head_position(&org).to_string(),
                    name: org.director_name.clone(),
                },
            };
        let data = ActPrint {
            frame: Frame::document(ctx, doc, title).landscape(true),
            title,
            number: doc.number.clone(),
            date: format::date_long(doc.date),
            approve,
            period: format::date_range(from, to),
            vehicle: name(ctx, header.vehicle.map(|v| v.id()))?,
            commission,
            opening: "Комісія перевірила подорожні листи за період і встановила, що паливно-мастильні матеріали, наведені нижче, використано на господарські потреби підприємства і підлягають списанню.",
            lines: lines.table,
            totals: [
                ("Усього списано", format::amount(lines.total)),
                ("у тому числі понад норму", format::amount(lines.over_total)),
            ],
            words: words::words_uah(lines.total),
            signatures,
            comment: doc.comment.clone(),
            org,
        };
        data::source(ACT_TEMPLATE, &data, data::document_file_name(title, doc))
    }
}

/// The table of the act with its totals in hryvnias.
struct Lines {
    table: Table,
    total: Amount,
    /// The part above the norm.
    over_total: Amount,
}

/// The waybills of a vehicle and a fuel, in the order of the act.
struct Group<'a> {
    vehicle: String,
    item: String,
    rows: Vec<&'a ActLineDraft>,
}

/// The rows of the act, grouped by vehicle and fuel.
fn lines(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Lines> {
    let mut lines = Lines {
        table: Table::new(vec![
            Col::text("ТЗ, пальне / подорожній лист", 3),
            Col::center("Дата"),
            Col::text("Водій", 2),
            Col::number("Км"),
            Col::number("Норма, л"),
            Col::number("Факт, л"),
            Col::number("Понад норму, л"),
            Col::number("Сума, грн"),
            Col::center("Дт рахунку"),
        ])
        .size(75),
        total: Amount::ZERO,
        over_total: Amount::ZERO,
    };
    let rows = doc.table_draft(T.lines).strict()?;
    for group in groups(ctx, &rows)? {
        lines.group(ctx, &doc.org, &group)?;
    }
    lines.table.fit_width(data::LANDSCAPE_WIDTH_MM);
    Ok(lines)
}

fn groups<'a>(ctx: &PrintCtx<'_>, rows: &'a [ActLineDraft]) -> Result<Vec<Group<'a>>> {
    let mut groups: Vec<Group<'a>> = Vec::new();
    for row in rows {
        let vehicle = name(ctx, row.vehicle.map(|v| v.id()))?;
        let item = name(ctx, row.item.map(|i| i.id()))?;
        let same = groups
            .iter_mut()
            .find(|g| g.vehicle == vehicle && g.item == item);
        match same {
            Some(group) => group.rows.push(row),
            None => groups.push(Group {
                vehicle,
                item,
                rows: vec![row],
            }),
        }
    }
    Ok(groups)
}

impl Lines {
    /// The row of the totals of a group, then its waybills.
    fn group(&mut self, ctx: &PrintCtx<'_>, org: &Id, group: &Group<'_>) -> Result<()> {
        let title = group_title(ctx, group)?;
        let mut km = Km::ZERO;
        let (mut norm, mut actual, mut over) = (Qty::ZERO, Qty::ZERO, Qty::ZERO);
        let mut amount = Amount::ZERO;
        let mut waybills = Vec::new();
        for row in &group.rows {
            let line = LineFigures::of(row);
            km += line.km;
            norm += line.norm;
            actual += line.actual;
            over += line.over;
            amount += line.amount;
            self.over_total += line.over_amount;
            waybills.push(vec![
                format!("Подорожній лист {}", waybill_number(ctx, row)?),
                or_blank(row.date.map(format::date)),
                driver_name(ctx, org, row.driver)?,
                plain(row.km),
                litres(line.norm),
                litres(line.actual),
                litres(line.over),
                format::amount(line.amount),
                or_blank(row.account.as_ref()),
            ]);
        }
        self.total += amount;
        self.table.level_row(
            0,
            true,
            vec![
                title,
                String::new(),
                String::new(),
                norms::plain(km),
                litres(norm),
                litres(actual),
                litres(over),
                format::amount(amount),
                String::new(),
            ],
        );
        for waybill in waybills {
            self.table.level_row(1, false, waybill);
        }
        Ok(())
    }
}

/// «MAN TGS (АА 1234 ВВ), Дизельне пальне»: the registration number unless the name has it.
fn group_title(ctx: &PrintCtx<'_>, group: &Group<'_>) -> Result<String> {
    let (vehicle, item) = (&group.vehicle, &group.item);
    let card = match group.rows.first().and_then(|r| r.vehicle) {
        Some(v) => ctx.catalog_item_opt(&v.id())?,
        None => None,
    };
    let reg_number = match card {
        Some(card) => card.data_draft::<VehicleData>().strict()?.reg_number,
        None => None,
    };
    Ok(match reg_number {
        Some(number) if !number.is_empty() && !vehicle.contains(&number) => {
            format!("{vehicle} ({number}), {item}")
        }
        _ => format!("{vehicle}, {item}"),
    })
}

/// The number of the waybill of a row; blank for a waybill that is not found (deleted).
fn waybill_number(ctx: &PrintCtx<'_>, row: &ActLineDraft) -> Result<String> {
    Ok(match row.waybill {
        Some(waybill) => or_blank(ctx.document_opt(&waybill.id())?.map(|d| d.number)),
        None => String::new(),
    })
}

/// The figures of a row of the act; a blank one of a draft prints as zero, as the form shows it.
struct LineFigures {
    km: Km,
    norm: Qty,
    actual: Qty,
    over: Qty,
    amount: Amount,
    over_amount: Amount,
}

impl LineFigures {
    fn of(row: &ActLineDraft) -> LineFigures {
        fn or_zero<T: Default>(value: Option<T>) -> T {
            // saturate: a blank figure of a draft is zero in the act and in its totals
            value.unwrap_or_default()
        }
        LineFigures {
            km: or_zero(row.km),
            norm: or_zero(row.norm_qty),
            actual: or_zero(row.actual_qty),
            over: or_zero(row.over_norm_qty),
            amount: or_zero(row.amount),
            over_amount: or_zero(row.over_norm_amount),
        }
    }
}
