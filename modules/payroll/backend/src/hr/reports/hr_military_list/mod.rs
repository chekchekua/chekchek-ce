//! Report `hr.military_list` «Список персонального військового обліку»: the staff
//! on military registration on a date, in the groups of п. 36 of Порядок № 1487 (додаток 5:
//! 18 columns), printed by the form `hr.military_list_print`.

pub mod print {
    pub mod military_list_print;
}

use chrono::NaiveDate;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRowValues};

use crate::domain::text::{OrBlank, fmt_date};
use crate::hr::documents::tck_notice::person_of;
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::catalogs::person::{
    MilitaryCategory, MilitaryRowDraft, StaffKind, military_row_on, person_hr,
};
use crate::hr::queries::employment::{Timeline, record_event};
use crate::hr::queries::events::expense_only;
use crate::hr::queries::military::{ReservationState, reservation_on};
use crate::hr::registers::hr_tck_notices::NOTICE_REGISTER;
use crate::hr::registers::payroll_hr::{HR_REGISTER, TermsEvent};
use crate::hr::reports::common::{OnDateParams, read_params};
use module_sdk_ledger::core_catalogs::PersonData;
use module_sdk_ledger::typed::TypedRow;

/// The groups of the personal military registration lists (п. 36 Порядку № 1487), in the order of
/// the lists: separate lists of officers, of soldiers, sergeants and petty officers, of women and
/// of conscripts; reservists join the group of their rank category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ListGroup {
    Officers,
    Soldiers,
    Women,
    Conscripts,
}

impl ListGroup {
    /// The title of the list.
    pub fn label(self) -> &'static str {
        match self {
            ListGroup::Officers => "Офіцерський склад",
            ListGroup::Soldiers => "Рядовий, сержантський і старшинський склад",
            ListGroup::Women => "Жінки",
            ListGroup::Conscripts => "Призовники",
        }
    }
}

/// The group of a person, by the category and the rank category in the card's table «Військовий
/// облік», and by the sex.
fn list_group(
    category: Option<MilitaryCategory>,
    staff_kind: Option<StaffKind>,
    female: bool,
) -> ListGroup {
    if category == Some(MilitaryCategory::Conscript) {
        ListGroup::Conscripts
    } else if female {
        ListGroup::Women
    } else if staff_kind == Some(StaffKind::Officer) {
        ListGroup::Officers
    } else {
        ListGroup::Soldiers
    }
}

/// A row of the list (додаток 5, 18 columns, and the list of п. 36).
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq)]
pub struct MilitaryListRow {
    #[column(label = "Список (п. 36)")]
    pub group: String,
    /// Within the list.
    #[column(label = "№ з/п")]
    pub n: i64,
    #[column(label = "Категорія обліку")]
    pub category: String,
    #[column(label = "Військове звання")]
    pub rank: String,
    #[column(label = "Прізвище, ім'я, по батькові")]
    pub name: String,
    #[column(label = "Дата народження")]
    pub birth_date: Option<NaiveDate>,
    #[column(label = "Номер облікового запису в Реєстрі")]
    pub registry_number: String,
    #[column(label = "РНОКПП")]
    pub rnokpp: String,
    #[column(label = "ВОС")]
    pub vos: String,
    #[column(label = "Військово-обліковий документ")]
    pub vod: String,
    #[column(label = "Паспорт")]
    pub passport: String,
    #[column(label = "Місце проживання")]
    pub address: String,
    #[column(label = "ТЦК та СП")]
    pub tck: String,
    #[column(label = "Строк відстрочки (бронювання)")]
    pub deferral: String,
    #[column(label = "Спеціальний облік")]
    pub special_record: String,
    #[column(label = "Відомості про службу")]
    pub service_info: String,
    #[column(label = "Мобілізаційне розпорядження")]
    pub mobilization: String,
    #[column(label = "Посада, дата і номер наказу")]
    pub position: String,
    #[column(label = "Повідомлення до ТЦК")]
    pub notice: String,
}

/// The reservation of an employee in force on `date`.
fn granted_reservation(
    ctx: &ReadCtx<'_>,
    org: &Id,
    emp: &Employee,
    date: NaiveDate,
) -> Result<Option<ReservationState>> {
    Ok(reservation_on(ctx, org, emp.reference(), date)?
        .filter(|r| r.status == "GRANTED" && r.valid_to.is_none_or(|v| v >= date)))
}

/// Графа 14: a reserved employee has the term of the reservation (Перелік до додатка 5), the others
/// have the deferral of the card.
fn deferral_text(m: &MilitaryRowDraft, reserved: Option<&ReservationState>) -> String {
    if let Some(r) = reserved {
        return match r.valid_to {
            Some(v) => format!("заброньовано до {}", fmt_date(v)),
            None => "заброньовано".to_string(),
        };
    }
    let basis = m.deferral_basis.clone().or_blank();
    match m.deferral_to {
        Some(t) if !basis.is_empty() => format!("{basis} до {}", fmt_date(t)),
        Some(t) => format!("до {}", fmt_date(t)),
        None => basis,
    }
}

/// The orders of an employee that the list names, each blank if there is none.
struct MilitaryOrders {
    /// Графа 17: the order of the hire or of the last transfer («посада, дата та номер наказу …
    /// (останнього переведення, переміщення)»).
    position: String,
    /// The notice to the ТЦК about the hire.
    notice: String,
}

impl MilitaryOrders {
    fn of(ctx: &ReadCtx<'_>, org: &Id, emp: &Employee, date: NaiveDate) -> Result<Self> {
        let (mut hire, mut last) = (None, None);
        for r in ctx.info_history(HR_REGISTER, Some(org), &[&emp.id.to_string()])? {
            if r.period > date {
                continue;
            }
            let event = record_event(&r)?;
            if event == Some(TermsEvent::Hire) {
                hire = r.recorder;
            }
            // An accounting change of the expense account is no order about the position.
            if matches!(event, Some(TermsEvent::Hire | TermsEvent::Transfer))
                && !expense_only(&r.value)
            {
                last = r.recorder;
            }
        }

        let notice = match hire {
            Some(hire) => ctx
                .info_history(NOTICE_REGISTER, Some(org), &[&hire.to_string()])?
                .into_iter()
                .last()
                .and_then(|r| r.recorder),
            None => None,
        };
        let number_and_date = |d: Document| format!("{} від {}", d.number, fmt_date(d.date));
        let document = |id: Option<Id>| id.map(|id| ctx.document(&id)).transpose();
        Ok(MilitaryOrders {
            position: document(last)?
                .map(|d| format!("наказ {}", number_and_date(d)))
                .or_blank(),
            notice: document(notice)?.map(number_and_date).or_blank(),
        })
    }
}

/// A person of the list: the card, the military row in force and the position on the date.
struct Enlisted<'a> {
    emp: &'a Employee,
    person: &'a CatalogItem,
    m: &'a MilitaryRowDraft,
    group: ListGroup,
    position: Option<Id>,
}

impl Enlisted<'_> {
    fn row(
        &self,
        ctx: &ReadCtx<'_>,
        deferral: String,
        orders: MilitaryOrders,
    ) -> Result<MilitaryListRow> {
        let (emp, m, data) = (self.emp, self.m, &self.person.data);
        let p = PersonData::F;
        let hr = person_hr(self.person)?;
        let text = |v: &Option<String>| v.clone().or_blank();
        let name_of = |id: Option<Id>| -> Result<String> {
            Ok(id
                .map(|id| ctx.repr(&id.to_string()))
                .transpose()?
                .or_blank())
        };

        // In графа 11 goes the declared (registered) place of residence, else the actual one.
        let address = match text(&hr.address_registered) {
            registered if registered.is_empty() => text(&hr.address_actual),
            registered => registered,
        };
        let passport = [
            data.read_or_default(p.passport)?,
            text(&hr.passport_issued_by),
            hr.passport_issue_date.or_blank(),
        ];
        Ok(MilitaryListRow {
            group: self.group.label().to_string(),
            n: 0,
            category: m.category.map(|c| c.label()).or_blank(),
            rank: text(&m.rank),
            name: emp.name.clone(),
            birth_date: data.read(p.birth_date)?,
            registry_number: text(&m.registry_number),
            rnokpp: emp.rnokpp.clone(),
            vos: text(&m.vos),
            vod: format!("{} {}", text(&m.vod_number), text(&m.vod_issued_by))
                .trim()
                .to_string(),
            passport: passport
                .into_iter()
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(", "),
            address,
            tck: name_of(m.tck.map(|t| t.id()))?,
            deferral,
            special_record: if m.special_record == Some(true) {
                "так"
            } else {
                ""
            }
            .to_string(),
            service_info: text(&m.service_info),
            mobilization: m.mobilization_order_date.or_blank(),
            position: format!("{}; {}", name_of(self.position)?, orders.position),
            notice: orders.notice,
        })
    }
}

/// `hr.military_list` «Список персонального військового обліку» (додаток 5 Порядку № 1487 у ред.
/// постанови № 916 зі змінами № 812): the persons on registration who work on the date, by the
/// groups of п. 36. Within a group come first those with mobilization orders (п. 36), then the
/// reserved (п. 43), then the rest, by name. Графа 14 is the term of the reservation (for the
/// others, the deferral); графа 17 is the position with the order of the hire or of the last
/// transfer.
pub struct MilitaryList;

impl Report for MilitaryList {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "hr.military_list",
            "Список персонального військового обліку",
        )
        .params(OnDateParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: OnDateParams = read_params(params)?;
        let (org, date) = (p.org.id(), p.date);
        let mut result = ReportResult::new(
            "Список персонального військового обліку",
            format!(
                "на {} (додаток 5 Порядку № 1487; групи — п. 36)",
                fmt_date(date)
            ),
            MilitaryListRow::columns(),
        );

        // (group, priority, name) → row
        let mut rows: Vec<((ListGroup, u8, String), MilitaryListRow)> = Vec::new();
        for emp in Employee::list(ctx, &org)? {
            if emp.employment.is_contractor() {
                continue;
            }
            let tl = Timeline::load(ctx, &org, &emp)?;
            let Some(terms) = tl.terms_on(date).map(OnDate::into_value) else {
                continue;
            };
            let person = person_of(ctx, &emp)?;
            let Some(m) = military_row_on(&person, date)? else {
                continue;
            };
            if !m.category.is_some_and(MilitaryCategory::is_liable) {
                continue;
            }
            let reserved = granted_reservation(ctx, &org, &emp, date)?;
            let orders = MilitaryOrders::of(ctx, &org, &emp, date)?;
            let female = crate::hr::person_sex(&person)?.is_female();
            let group = list_group(m.category, m.staff_kind, female);
            let priority = if m.mobilization_order_date.is_some() {
                0
            } else if reserved.is_some() {
                1
            } else {
                2
            };
            let row = Enlisted {
                emp: &emp,
                person: &person,
                m: &m,
                group,
                position: terms.position,
            }
            .row(ctx, deferral_text(&m, reserved.as_ref()), orders)?;
            rows.push((
                (
                    group,
                    priority,
                    module_sdk_ledger::catalog::uk_sort_key(&emp.name),
                ),
                row,
            ));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0));

        // numbered within each list
        let mut n = 0;
        let mut current = None;
        for ((group, _, _), mut row) in rows {
            if current != Some(group) {
                current = Some(group);
                n = 0;
            }
            n += 1;
            row.n = n;
            result.rows.push(ReportRow::of(0, &row));
        }

        Ok(result)
    }
}

/// Registers the report and its print forms.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.report(MilitaryList)
        .place("hr", 70)
        .print(print::military_list_print::MilitaryListPrint);
}
