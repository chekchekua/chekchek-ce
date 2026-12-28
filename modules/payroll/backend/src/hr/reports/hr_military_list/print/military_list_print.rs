//! `hr.military_list_print`: «Списки персонального військового обліку» (додаток 5 Порядку № 1487),
//! landscape, for the report `hr.military_list`.
//!
//! The appendix is published as a file on zakon.rada.gov.ua.

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, Table},
};
use serde::Serialize;

use crate::domain::text::OrBlank;
use crate::hr::model::policy::HrPolicy;
use crate::hr::print::common::{data_value, officer_signature};
use crate::hr::reports::common::{OnDateParams, read_params};
use crate::print::common::{date_quoted, head_signature, org_block, source};

pub const MILITARY_LIST_PRINT: &str = "hr.military_list_print";

const MILITARY_LIST_TEMPLATE: &str = include_str!("../../../../../templates/military_list.typ");

/// A list of a group of п. 36 in the data of `military_list.typ`.
#[derive(Serialize, Debug, Clone, PartialEq)]
struct GroupData {
    title: String,
    rows: Value,
    count: String,
}

/// The data of the template `military_list.typ`.
#[derive(Serialize, Debug, Clone, PartialEq)]
struct MilitaryListData {
    frame: Value,
    org: Value,
    date: String,
    subtitle: &'static str,
    groups: Vec<GroupData>,
    count: String,
    note: &'static str,
    head: Value,
    signatures: Vec<Value>,
}

/// The person responsible for the military registration (policy `hr.militaryOfficer`), else
/// blank lines to fill in.
fn military_officer(ctx: &ReadCtx<'_>, org: &Id, date: NaiveDate, role: &str) -> Result<Value> {
    let policy = HrPolicy::for_org(ctx, org, date)?;
    officer_signature(ctx, org, date, role, policy.military_officer)
}

/// «Списки персонального військового обліку» (додаток 5 Порядку № 1487), from the report.
pub struct MilitaryListPrint;

impl PrintForm for MilitaryListPrint {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            MILITARY_LIST_PRINT,
            "Списки персонального військового обліку (додаток 5)",
        )
        .report("hr.military_list")
        .default_form()
        .landscape()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, result, .. } = input else {
            return Err(Error::internal(
                "Списки персонального військового обліку друкуються зі звіту «Список персонального військового обліку»",
            ));
        };
        let p: OnDateParams = read_params(params)?;
        let (org_id, date) = (p.org.id(), p.date);
        let org = ctx.organization(&org_id, date)?;
        let groups = result
            .rows
            .chunk_by(|a, b| group_of(a) == group_of(b))
            .enumerate()
            .map(|(i, rows)| group_list(i + 1, rows))
            .collect();
        let title = "Списки персонального військового обліку";
        let data = MilitaryListData {
            frame: data::report_frame(title, &format!("на {}", format::date(date)), true),
            org: org_block(&org),
            date: date_quoted(date),
            subtitle: "Додаток 5 до Порядку організації та ведення військового обліку призовників, військовозобов'язаних та резервістів (постанова КМУ від 30.12.2022 № 1487)",
            groups,
            count: result.rows.len().to_string(),
            note: "Списки складаються окремо за групами (п. 36): у кожній групі спершу особи, які мають мобілізаційні розпорядження, далі заброньовані (п. 43). Щороку станом на 1 січня до 25 січня списки підписують керівник і особа, відповідальна за ведення військового обліку, і реєструють у службі діловодства підприємства (п. 40 Порядку № 1487); зміни вносяться у п'ятиденний строк (п. 34, 41, 42).",
            head: head_signature(&org),
            signatures: vec![military_officer(
                ctx,
                &org_id,
                date,
                "Відповідальний за ведення військового обліку",
            )?],
        };
        Ok(source(
            MILITARY_LIST_TEMPLATE,
            data_value(&data),
            format!("{title} на {}", format::date(date)),
        ))
    }
}

// 18 columns of додаток 5 (ред. № 916 зі змінами № 812; the set of columns and their order
// are checked). The headers are those of the form word for word: a form of the Cabinet of
// Ministers is printed as it is established, and its text has been read.
// not-a-norm: form: the 18 columns of annex 5 to Порядок № 1487 and their width weights are
// the structure of the approved form and its layout
const COLS: &[(&str, &str, u32)] = &[
    ("n", "Порядковий номер", 0),
    ("category", "Категорія військового обов'язку", 2),
    ("rank", "Військове звання", 2),
    (
        "name",
        "Прізвище, власне ім'я та по батькові (за наявності)",
        3,
    ),
    ("birthDate", "Число, місяць, рік народження", 0),
    (
        "registryNumber",
        "Реєстраційний номер облікового запису в Єдиному державному реєстрі призовників, військовозобов'язаних та резервістів",
        2,
    ),
    (
        "rnokpp",
        "Реєстраційний номер облікової картки платника податків (за наявності)",
        0,
    ),
    ("vos", "Військово-облікова спеціальність", 1),
    (
        "vod",
        "Реквізити військово-облікового документа (серія (за наявності), номер, ким та коли видано, час та дата формування)",
        2,
    ),
    (
        "passport",
        "Реквізити паспорта громадянина України (серія (за наявності), номер, ким та коли видано)",
        2,
    ),
    (
        "address",
        "Адреса задекларованого/зареєстрованого або фактичного місця проживання",
        3,
    ),
    (
        "tck",
        "Найменування територіального центру комплектування та соціальної підтримки, органу СБУ, відповідного підрозділу розвідувального органу, в якому перебуває на військовому обліку",
        2,
    ),
    (
        "deferral",
        "Відомості про наявність відстрочки від призову на військову службу (направлення для проходження базової військової служби)",
        2,
    ),
    (
        "specialRecord",
        "Відомості про перебування на спеціальному військовому обліку",
        1,
    ),
    (
        "serviceInfo",
        "Відомості про проходження військової служби",
        2,
    ),
    (
        "mobilization",
        "Відомості про наявність мобілізаційного розпорядження (дата видачі)",
        1,
    ),
    (
        "position",
        "Посада, реквізити акта про призначення на посаду/ звільнення з посади",
        3,
    ),
    (
        "notice",
        "Реквізити повідомлення про призначення на посаду/ звільнення з посади",
        2,
    ),
];

/// The list of a group of п. 36 (the report rows are sorted by group).
fn group_list(number: usize, rows: &[ReportRow]) -> GroupData {
    let columns = COLS
        .iter()
        .map(|(key, label, w)| match (*key, *w) {
            ("n", _) => Col::fixed(label, 10, Align::Center),
            ("rnokpp", _) => Col::fixed(label, 20, Align::Center),
            (_, 0) => Col::fixed(label, 16, Align::Center),
            (_, w) => Col::text(label, w),
        })
        .collect();
    let mut t = Table::new(columns).size(60).numbers();
    for r in rows {
        t.row(
            COLS.iter()
                .map(|(key, _, _)| cell_text(key, r.cells.get(*key)))
                .collect(),
        );
    }
    t.fit_width(data::LANDSCAPE_WIDTH_MM);
    GroupData {
        title: format!("{number}. {}", rows.first().map(group_of).or_blank()),
        rows: t.to_json(),
        count: rows.len().to_string(),
    }
}

/// The group of a row of the report.
fn group_of(row: &ReportRow) -> &str {
    match row.cells.get("group") {
        Some(Value::String(group)) => group,
        _ => "",
    }
}

fn cell_text(key: &str, value: Option<&Value>) -> String {
    match value {
        Some(Value::String(date)) if key == "birthDate" => {
            // saturate: the report writes a typed date; any other text would print as it is
            module_sdk_ledger::kernel::parse_date(date).map_or_else(|_| date.clone(), format::date)
        }
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}
