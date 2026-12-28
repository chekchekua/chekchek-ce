//! The header of the form and the sections with one figure of the enterprise in a line: 1, 2, 4, 5,
//! 6, 7 and 10.

use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::catalog::CatalogItem;
use module_sdk_ledger::core_catalogs::OrganizationData;
use module_sdk_ledger::format::money;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::WorkerKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use super::activities::Activities;
use super::{Node, Value, cell, fmt0, info, line, note, section, total_and_lines, units1};
use crate::queries::survey::compute::Survey;
use crate::queries::survey::edition::{ProductRow, SurveyEdition};
use crate::queries::survey::rounding;
use crate::queries::survey::workers::even;
use crate::rules::notices::survey::SurveyNotice;

/// The section 4 line for costs without an ОНП-2020 code (not a row of the form).
const UNCLASSIFIED: &str = "-";

/// The events of section 1: `(line, label)`.
const EVENT_LINES: &[(&str, &str)] = &[
    (
        "101",
        "Зменшення активів унаслідок виділу частини майна для створення нового підприємства-юридичної особи",
    ),
    (
        "102",
        "Зменшення активів унаслідок їх передавання (відчуження, продажу), що призвело до зміни/зникнення одного з видів економічної діяльності підприємства",
    ),
    (
        "103",
        "Збільшення активів унаслідок приєднання інших підприємств-юридичних осіб, які припинили свою діяльність",
    ),
    (
        "104",
        "Збільшення активів унаслідок їх отримання (купівлі), що призвело до появи нового виду економічної діяльності підприємства",
    ),
];

/// A line of the form: its code and its name.
type Line = (&'static str, &'static str);

// The other lines with one figure, or a mark, of the enterprise: the codes and the names of the form.
const L100: Line = (
    "100",
    "Господарська діяльність здійснювалась протягом … місяців звітного року",
);
const L105: Line = ("105", "Узято в оренду основні засоби іншого підприємства");
const L106: Line = ("106", "Передано в оренду основні засоби свого підприємства");
const L107: Line = (
    "107",
    "На підприємстві не було жодної з вищенаведених подій",
);
const L200: Line = (
    "200",
    "Чи здійснювало Ваше підприємство експорт-імпорт продукції (товарів, послуг) протягом звітного року?",
);
const L201: Line = (
    "201",
    "Чи здійснювало Ваше підприємство експорт-імпорт послуг протягом звітного року?",
);
const L400: Line = (
    "400",
    "Усього по підприємству (ряд. 400 = ряд. 300 гр. 6 розділу 3)",
);
const L500: Line = (
    "500",
    "Дохід від продажу основних засобів (без ПДВ), утримуваних для продажу (рахунок 71, субрахунок 712)",
);
const L501: Line = (
    "501",
    "Дохід від виконання будівельних робіт на умовах підряду (без ПДВ) (рахунок 70)",
);
const L502: Line = ("502", "Субсидії та дотації на виробництво (рахунки 48, 71)");
const L503: Line = (
    "503",
    "Витрати на навчальні відпустки, у зв'язку з реорганізацією та скороченням штату, доплати в разі тимчасової непрацездатності (рахунки 47, 66, 81)",
);
const L504: Line = (
    "504",
    "Витрати на придбання енергопродуктів для власних потреб (крім використаних як сировина та для перепродажу) (без ПДВ) (із рахунку 63 або 68)",
);
const L505: Line = (
    "505",
    "Податки та збори, пов'язані з виробництвом продукції (товарів, послуг) (із рахунку 64)",
);
const L506: Line = (
    "506",
    "Податки та збори, пов'язані з обсягом реалізованої продукції (товарів, послуг), крім ПДВ та акцизного податку (із рахунку 64)",
);
const L507: Line = ("507", "Кількість магазинів роздрібної торгівлі, од");
const L508: Line = ("508", "Торгова площа магазинів роздрібної торгівлі, м2");
const L600: Line = (
    "600",
    "Середня кількість працівників в еквіваленті повної зайнятості, осіб",
);
const L601: Line = (
    "601",
    "Кількість відпрацьованих годин працівниками, указаними в рядку 300 гр. 1 розділу 3, людиногодин",
);
const L602: Line = (
    "602",
    "Кількість неоплачуваних власників, засновників підприємства та членів їхніх сімей, осіб",
);
const L700: Line = (
    "700",
    "Виробничі запаси (сировина, основні й допоміжні матеріали, комплектуючі вироби та інші матеріальні цінності, уключаючи малоцінні та швидкозношувані предмети) без ПДВ (рахунки 20, 22)",
);

/// The lines above, in the order of the form.
const LINES: &[Line] = &[
    L100, L105, L106, L107, L200, L201, L400, L500, L501, L502, L503, L504, L505, L506, L507, L508,
    L600, L601, L602, L700,
];

/// The columns of section 7.
pub(super) const STOCK_COLUMNS: &[(&str, &str)] =
    &[("1", "На початок року"), ("2", "На кінець року")];

/// A line of the form with its value.
fn figure((code, name): Line, value: Value) -> Node {
    line(code, name, Some(value))
}

/// The names of the lines with one figure in the sections 1, 2, 4–7 of the edition.
pub(super) fn line_names(ed: &SurveyEdition) -> Vec<(String, String)> {
    let fixed = EVENT_LINES
        .iter()
        .chain(LINES)
        .map(|(code, label)| ((*code).to_string(), (*label).to_string()));
    let products = ed
        .products
        .iter()
        .map(|p| (p.line.clone(), product_name(p)));

    fixed.chain(products).chain(of_which_names(ed)).collect()
}

/// The name of a line of section 4: the groups of ОНП-2020 and their products.
fn product_name(p: &ProductRow) -> String {
    format!("{} {}", p.onp_text, p.label)
}

/// The lines «із рядків …» of section 4 and the per diem: the code and the name of each.
fn of_which_names(ed: &SurveyEdition) -> [(String, String); 3] {
    [
        (
            ed.lease_line.clone(),
            format!(
                "Із рядків {} гр. 1 розділу 4: витрати з оперативної оренди (лізингу) зі строком більше одного року",
                ed.lease_of.join(", ")
            ),
        ),
        (
            ed.agency_line.clone(),
            format!(
                "Із рядка {} гр. 1 розділу 4: платежі агентствам з працевлаштування за послуги з підбору працівників",
                ed.agency_of.join(", ")
            ),
        ),
        (
            ed.per_diem_line.clone(),
            "Добові витрати (рахунок 37, субрахунок 372)".to_string(),
        ),
    ]
}

/// The header of the form. The fields of the organization card are read by their identifiers: a
/// damaged value is an error of that card field, named by its label.
pub(super) fn header(s: &Survey, card: &CatalogItem) -> Result<Node> {
    let mut head = section("Ідентифікаційні дані респондента".into());
    let (d, o) = (&card.data, OrganizationData::F);
    let full_name = d.read_or_default(o.full_name)?;
    for (label, v) in [
        ("Ідентифікаційний код ЄДРПОУ", d.read_or_default(o.edrpou)?),
        (
            "Найменування",
            if full_name.is_empty() {
                card.name.clone()
            } else {
                full_name
            },
        ),
        (
            "Місцезнаходження",
            d.read(o.address)?
                .map_or_else(String::new, |a| a.presentation()),
        ),
        ("Код території за КАТОТТГ", d.text_at(o.katottg)?),
    ] {
        head = head.child(info(label, v));
    }
    if !s.inputs.no_data.is_empty() {
        let reason = match s.inputs.no_data.as_str() {
            "TERMINATED" => "Одиниця припинена або перебуває в стадії припинення",
            _ => {
                "Проведено чи проводиться реорганізація або передано виробничі фактори іншій одиниці"
            }
        };
        head = head.child(info(
            "Інформація щодо відсутності даних",
            format!("V {reason}"),
        ));
    }
    Ok(head)
}

/// Section 1, the structural changes and the leases.
pub(super) fn structural_changes(s: &Survey) -> Node {
    let mut out = section(format!(
        "{}. Структурні зміни та інші події, що відбулися на підприємстві у звітному році",
        s.edition.section_number(1)
    ))
    .child(figure(L100, Value::Int(s.inputs.activity_months)));

    for (code, label) in EVENT_LINES {
        // A line of an event that did not happen has an empty date.
        let date = match &s.inputs.event {
            Some((event, date)) if event == code => date.format("%d.%m").to_string(),
            Some(_) | None => String::new(),
        };
        out = out.child(line(code, *label, Some(Value::Text(date))));
    }

    let none = s.inputs.event.is_none() && !s.leases.leased_in && !s.leases.leased_out;
    out.child(figure(L105, Value::Mark(s.leases.leased_in)))
        .child(figure(L106, Value::Mark(s.leases.leased_out)))
        .child(figure(L107, Value::Mark(none)))
}

/// Section 2, the foreign economic activity.
pub(super) fn foreign_trade(s: &Survey) -> Node {
    section(format!(
        "{}. Інформація щодо зовнішньоекономічної діяльності у звітному році",
        s.edition.section_number(2)
    ))
    .child(figure(L200, Value::YesNo(s.abroad.trade)))
    .child(figure(L201, Value::YesNo(s.abroad.services)))
}

/// Section 4, the material costs and services by kind of product, with the costs not classified by
/// ОНП-2020: «ряд. 400 … (сума рядків 401÷488 гр.1)».
pub(super) fn products(s: &Survey, checks: &mut Vec<String>) -> Node {
    let ed = &s.edition;
    let mut parts: Vec<(String, Amount)> = ed
        .products
        .iter()
        .map(|p| {
            // saturate: a product line with no sales in the year is zero
            let v = s.products.get(&p.line).copied().unwrap_or(Amount::ZERO);
            (p.line.clone(), v)
        })
        .collect();
    let unclassified: Amount = s.unclassified.values().fold(Amount::ZERO, |x, y| x + *y);
    parts.push((UNCLASSIFIED.to_string(), unclassified));
    let (total, rows) = total_and_lines("400", &parts, rounding::TENTHS);

    let mut out = section(format!(
        "{}. Розподіл матеріальних витрат і витрат на оплату послуг, використаних у виробництві продукції (товарів, послуг), за видами продукції (уключаючи послуги) (тис. грн з одним десятковим знаком)",
        ed.section_number(4)
    ))
    .child(figure(L400, Value::Tenths(total)));

    // The last of `rows` is the unclassified one.
    let mut kinds_used = 0;
    for (p, value) in ed.products.iter().zip(&rows) {
        if *value != 0 {
            kinds_used += 1;
            out = out.child(line(&p.line, product_name(p), Some(Value::Tenths(*value))));
        }
    }
    if !unclassified.is_zero() {
        out = out.child(line(
            "",
            "Не розподілено за видами продукції: вкажіть код ОНП у статтях витрат або номенклатурі",
            Some(Value::Tenths(rows[ed.products.len()])),
        ));
        let names: Vec<String> = s.unclassified.keys().cloned().collect();
        checks.push(format!(
            "Розділ 4: витрати {} грн не мають коду ОНП-2020 — вкажіть «Вид продукції за ОНП-2020» у статтях витрат: {}",
            money(unclassified),
            names.join("; ")
        ));
    }
    if total > 0 && kinds_used < 2 {
        checks.push("Розділ 4: якщо графа 6 розділу 3 заповнена, наводиться не менше двох видів продукції (Роз'яснення, розд. V.2)".into());
    }

    of_which_lines(s, out)
}

/// The lines «із рядків …» of section 4 and the per diem.
fn of_which_lines(s: &Survey, products: Node) -> Node {
    of_which_names(&s.edition)
        .into_iter()
        .zip([s.lease, s.agency, s.per_diem])
        .fold(products, |out, ((code, label), value)| {
            out.child(line(&code, label, Some(Value::Tenths(units1(value)))))
        })
}

/// Section 5, the other figures.
pub(super) fn other_figures(s: &Survey, acts: &Activities<'_>, checks: &mut Vec<String>) -> Node {
    let energy = units1(s.energy);
    let line503 = units1(s.inputs.line503);
    if energy > 0 && energy >= acts.materials() {
        checks.push("Рядок 504 має бути менший за графу 6 розділу 3".into());
    }
    if line503 > 0 && line503 >= acts.labor() {
        checks.push("Рядок 503 має бути менший за графу 9 розділу 3".into());
    }

    section(format!(
        "{}. Інші показники (тис. грн з одним десятковим знаком, крім ряд. 507, 508)",
        s.edition.section_number(5)
    ))
    .child(figure(L500, Value::Tenths(units1(s.asset_sale))))
    .child(figure(L501, Value::Tenths(units1(s.construction))))
    .child(figure(L502, Value::Tenths(units1(s.subsidies))))
    .child(figure(L503, Value::Tenths(line503)))
    .child(figure(L504, Value::Tenths(energy)))
    .child(figure(L505, Value::Tenths(units1(s.taxes))))
    .child(figure(L506, Value::Tenths(0)))
    .child(figure(L507, Value::Int(s.inputs.shops)))
    .child(figure(L508, Value::Int(s.inputs.shop_area)))
}

/// Section 6, the workers and the hours.
pub(super) fn workers(
    cal: &NormCalendar,
    s: &Survey,
    total_persons: i64,
    checks: &mut Vec<String>,
) -> Node {
    let fte: i64 = s.workers.fte.values().sum();
    let hours = even(s.workers.hours);

    let norm = i64::from(cal.working_days_between(s.year.first_day(), s.year.last_day())) * 8;
    if total_persons > 0 && hours > total_persons * norm {
        checks.push(format!(
            "Рядок 601 / графа 1 розділу 3 = {} год більше за норму робочого часу року {} год: середня кількість кожного виду працівників округлюється окремо (тимчасове рішення, правило уточнюється)",
            fmt0(hours / total_persons),
            fmt0(norm)
        ));
    }
    if (total_persons > 0) != (fte > 0) {
        checks.push(
            "Графа 1 розділу 3 і рядок 600 заповнюються разом (Роз'яснення, розд. VII.1)".into(),
        );
    }

    section(format!(
        "{}. Кількість працівників та відпрацьований час (у цілих числах)",
        s.edition.section_number(6)
    ))
    .child(figure(L600, Value::Int(fte)))
    .child(figure(L601, Value::Int(hours)))
    .child(figure(L602, Value::Int(s.inputs.unpaid_owners)))
}

/// The remark on column 1 of section 3. The worker kinds explain a figure: without workers, графа 1
/// is zero and there is nothing to explain (the payroll module reads no worker of the year).
pub(super) fn worker_kinds_remark(s: &Survey, total_persons: i64) -> Option<Notice> {
    if !s.workers.available || total_persons == 0 {
        return None;
    }
    // saturate: without workers of the kind, the average is zero
    let kinds = |k: WorkerKind| s.workers.average.get(&k).copied().unwrap_or(0);
    Some(Notice::new(
        SurveyNotice::Remark,
        format!(
            "Графа 1 розділу 3: штатні — {}, зовнішні сумісники — {}, за цивільно-правовими договорами (з гіг-спеціалістами) — {}; кожен вид — сума місячних середніх / 12 з округленням за правилом парної цифри",
            kinds(WorkerKind::Staff),
            kinds(WorkerKind::ExternalCombined),
            kinds(WorkerKind::CivilContract)
        ),
    ))
}

/// Section 7, the materials in stock.
pub(super) fn materials(s: &Survey) -> Node {
    section(format!(
        "{}. Виробничі запаси (тис. грн з одним десятковим знаком)",
        s.edition.section_number(7)
    ))
    .child(
        line(L700.0, L700.1, None)
            .child(cell(
                "700",
                STOCK_COLUMNS[0].0,
                STOCK_COLUMNS[0].1,
                Value::Tenths(units1(s.materials_stock.0)),
            ))
            .child(cell(
                "700",
                STOCK_COLUMNS[1].0,
                STOCK_COLUMNS[1].1,
                Value::Tenths(units1(s.materials_stock.1)),
            )),
    )
}

/// Section 10, the local units (the program keeps none).
pub(super) fn local_units(s: &Survey) -> Node {
    section(format!("{}. Основні показники по місцевих одиницях", s.edition.section_number(10))).child(
        note("Заповнюється, якщо підприємство має 2 і більше місцевих одиниць (філія, офіс, склад, магазин у різних місцях); програма не веде місцевих одиниць — для одного місця діяльності розділ не заповнюється",
        ),
    )
}
