//! `hr.tck_notice_print` — «Повідомлення про зміну облікових даних» (додаток 4 Порядку № 1487),
//! document `hr.tck_notice`.
//!
//! The appendix is published as a file on zakon.rada.gov.ua; its columns are taken from secondary
//! sources, so the layout carries «(перевірити)» in its subtitle.

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::PersonData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format};
use module_sdk_ledger::typed::TypedRow;
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::documents::tck_notice::{
    NoticeSource, T_ROWS as NOTICE_ROWS, TCK_NOTICE, TckEvent, TckNoticeHeader, TckNoticeRow,
    change_row, event_date,
};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::person::{MilitaryRowDraft, VodKind, military_row_on, person_hr};
use crate::hr::print::common::{data_value, item_name, position_on};
use crate::print::common::{expect_document, head_signature, org_block, source};

pub const TCK_NOTICE_PRINT: &str = "hr.tck_notice_print";

const TCK_NOTICE_TEMPLATE: &str = include_str!("../../../../../templates/tck_notice.typ");

/// «Повідомлення про зміну облікових даних» (додаток 4 Порядку № 1487 у ред. постанови КМУ від
/// 10.12.2025 № 1644): one portrait sheet per row of the document, with the addressee and the 11
/// points of the form (the form has no РНОКПП), signed by the head.
pub struct TckNoticePrint;

/// A sheet of the notice: the items of додаток 4.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TckSheet {
    items: Value,
}

/// Data for the template of the ТЦК notice.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TckNoticeData {
    frame: Value,
    org: Value,
    org_address: String,
    number: String,
    date: String,
    subtitle: String,
    tck: String,
    sheets: Vec<Value>,
    deadline: String,
    sent: String,
    registry_ref: String,
    head: Value,
}

impl PrintForm for TckNoticePrint {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            TCK_NOTICE_PRINT,
            "Повідомлення до ТЦК про зміну облікових даних (додаток 4)",
        )
        .document(TCK_NOTICE)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let title = "Повідомлення про зміну облікових даних";
        let doc = expect_document(input, title)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = TckNoticeHeader::F;
        let tck = item_name(ctx, doc.header.read(h.tck)?.map(|r| r.id()))?;
        let mut sheets = Vec::new();
        for row in doc.rows(NOTICE_ROWS) {
            sheets.extend(sheet(ctx, doc, row)?);
        }
        let method = doc.header.read(h.method)?.map(|m| m.label()).or_blank();
        let sent = doc
            .header
            .read(h.sent_on)?
            .map(|s| format!("Надіслано {} ({method})", format::date(s)))
            .or_blank();
        let data = data_value(&TckNoticeData {
            frame: data::document_frame(ctx, doc, title),
            org: org_block(&org),
            org_address: org.address.clone(),
            number: doc.number.clone(),
            date: format::date(doc.date),
            subtitle: "Додаток 4 до Порядку організації та ведення військового обліку призовників, військовозобов'язаних та резервістів (постанова КМУ від 30.12.2022 № 1487, у ред. постанови від 10.12.2025 № 1644)".to_string(),
            tck,
            sheets,
            deadline: "Про прийняття на роботу і звільнення — у семиденний строк з дня видання наказу (абз. 5 п. 34 Порядку № 1487); про зміну облікових даних, зокрема місця роботи і посади, — щомісяця до 5 числа (абз. 14 п. 34). Повідомлення через Дію або кабінет персонального обліку паперового примірника не потребує.".to_string(),
            sent,
            registry_ref: doc.header.read_or_default(h.registry_ref)?,
            head: head_signature(&org),
        });
        Ok(source(
            TCK_NOTICE_TEMPLATE,
            data,
            data::document_file_name(title, doc),
        ))
    }
}

/// The sheet of a person: the items of the form; none for a row without an employee or a source.
fn sheet(ctx: &PrintCtx<'_>, doc: &Document, row: &Row) -> Result<Option<Value>> {
    let f = TckNoticeRow::F;
    let (Some(employee), Some(source)) = (row.read(f.employee)?, TckNoticeRow::source_of(row)?)
    else {
        return Ok(None);
    };
    let emp = Employee::load(ctx, &employee.id())?;
    let person = emp.person_card(ctx)?;
    let reported = Reported::of(ctx, &person, source)?;
    let position = position_on(ctx, &doc.org, &emp, reported.on)?;
    let change = reported.change_text(row.read(f.event)?, &position);

    let military = military_row_on(&person, reported.on)?;
    let military_text = |pick: fn(&MilitaryRowDraft) -> &Option<String>| {
        military.as_ref().and_then(|m| pick(m).clone()).or_blank()
    };
    let registered_tck = item_name(
        ctx,
        military.as_ref().and_then(|m| m.tck).map(|tck| tck.id()),
    )?;
    let hr = person_hr(&person)?;
    let birth = person.data.read(PersonData::F.birth_date)?.or_blank();
    Ok(Some(data_value(&TckSheet {
        items: json!([
            [
                "1. Прізвище, власне ім'я та по батькові (за наявності)",
                emp.name
            ],
            [
                "2. Реєстраційний номер облікового запису в Єдиному державному реєстрі призовників, військовозобов'язаних та резервістів",
                military_text(|m| &m.registry_number)
            ],
            [
                "3. Військово-обліковий документ",
                military.as_ref().map(military_document).or_blank()
            ],
            [
                "4. Номер військово-облікової спеціальності",
                military_text(|m| &m.vos)
            ],
            ["5. Військове звання", military_text(|m| &m.rank)],
            ["6. Дата народження", birth],
            ["7. Зміна облікових даних", change],
            [
                "8. Підстава для зміни облікових даних (найменування документа, номер та дата видачі)",
                reported.basis
            ],
            [
                "9. Перебування на військовому обліку (найменування районного (міського) територіального центру комплектування та соціальної підтримки, органу СБУ, відповідного підрозділу розвідувального органу)",
                registered_tck
            ],
            [
                "10. Адреса задекларованого/зареєстрованого місця проживання",
                hr.address_registered.or_blank()
            ],
            [
                "11. Адреса фактичного місця проживання",
                hr.address_actual.or_blank()
            ],
        ]),
    })))
}

/// What the notice reports: an order, or a change of the card (абз. 14 п. 34).
struct Reported {
    source: NoticeSource,
    /// The date of the event.
    on: NaiveDate,
    /// The basis of п. 8.
    basis: String,
}

impl Reported {
    fn of(ctx: &PrintCtx<'_>, person: &CatalogItem, source: NoticeSource) -> Result<Self> {
        let (on, basis) = match source {
            NoticeSource::Order(id) => {
                let order = ctx.document(&id)?;
                // An order without a date of the event acts from its own date.
                // saturate: an order without a date of the event is of its own date
                let on = event_date(&order)?.unwrap_or(order.date);
                let basis = format!("наказ № {} від {}", order.number, format::date(order.date));
                (on, basis)
            }
            NoticeSource::Change { from, kind, .. } => {
                let stated = change_row(person, from, kind)?
                    .and_then(|r| r.basis)
                    .filter(|b| !b.trim().is_empty());
                let basis = match stated {
                    Some(basis) => basis,
                    None => format!("картка фізичної особи, зміна від {}", format::date(from)),
                };
                (from, basis)
            }
        };
        Ok(Reported { source, on, basis })
    }

    /// П. 7: what changed, with the position after the event; a blank event is a transfer.
    fn change_text(&self, event: Option<TckEvent>, position: &str) -> String {
        if let NoticeSource::Change { from, kind, .. } = self.source {
            return format!("{} з {}", kind.changed_text(), format::date(from));
        }
        let to_position = if position.is_empty() {
            String::new()
        } else {
            format!(" на посаду {position}")
        };
        let on = format::date(self.on);
        match event {
            Some(TckEvent::Hire) => format!("прийнято на роботу з {on}{to_position}"),
            Some(TckEvent::Dismissal) => format!("звільнено з роботи {on}"),
            Some(TckEvent::Transfer | TckEvent::DataChange) | None => {
                format!("переведено{to_position} з {on}")
            }
        }
    }
}

/// п. 3 of the form: «Військово-обліковий документ: серія ___ № ____, виданий ___ __ 20__ р. (за
/// наявності) ___, (найменування органу, що видав військово-обліковий документ) ___ (час та дата
/// формування)*». The parts follow the order of the form; a document generated in the Реєстр
/// carries its generation date (the footnote «*»).
fn military_document(m: &MilitaryRowDraft) -> String {
    let issued = if m.vod_kind == Some(VodKind::Electronic) {
        "сформовано"
    } else {
        "виданий"
    };
    [
        m.vod_kind.map(|k| k.label().to_string()),
        m.vod_number
            .as_ref()
            .filter(|number| !number.is_empty())
            .map(|number| format!("серія та № {number}")),
        m.vod_date
            .map(|date| format!("{issued} {}", format::date(date))),
        m.vod_issued_by.clone().filter(|by| !by.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}
