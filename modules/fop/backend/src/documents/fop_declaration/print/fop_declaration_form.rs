//! «Податкова декларація платника єдиного податку» `fop.declaration_form` — наказ Мінфіну від
//! 19.06.2015 № 578 у ред. наказу від 31.01.2025 № 57. Prints the declaration documents (the
//! filed snapshot of rows) and the report `fop.declaration_preview` (any period).

use module_sdk_ledger::kernel::Month;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
};
use module_sdk_ledger::report::{Params, params_object};

use module_sdk_ledger::typed::{FieldSet, TypedRow};
use module_sdk_ledger::xml::{DocState, filing};

use crate::documents::fop_declaration::model::{
    DeclarationHeader, DeclarationHeaderDraft, DeclarationTables,
};
use crate::documents::fop_declaration::{DeclDocType, DeclForm, is_filed, report_of};
use crate::documents::{FOP_DECLARATION, LEGAL_DECLARATION};
use crate::domain::calendar;
use crate::domain::decl_period::DeclPeriod;
use crate::model::status::Timeline;
use crate::print::common::payer;
use crate::queries::declaration::{self, Activity, Declaration};
use crate::regforms::common::{ESV_CATEGORY, EsvAnnex, esv_annex_facts};
use crate::reports::params::{DeclarationParams, YearParams};

const DECLARATION_TEMPLATE: &str = include_str!("../../../../templates/declaration.typ");

pub const DECLARATION_FORM: &str = "fop.declaration_form";

/// Registers the form.
/// The form of both declarations (of a ФОП and of a legal entity): a form of two targets.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.print_form(DeclarationForm);
}

/// «Податкова декларація платника єдиного податку».
pub struct DeclarationForm;

impl PrintForm for DeclarationForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            DECLARATION_FORM,
            "Податкова декларація платника єдиного податку",
        )
        .report("fop.declaration_preview")
        .document(FOP_DECLARATION)
        .document(LEGAL_DECLARATION)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        match input {
            PrintInput::CatalogItem(_) => Err(Error::internal(
                "декларація друкується з документа або звіту",
            )),
            PrintInput::Report { params, .. } => from_report(ctx, params),
            PrintInput::Document(doc) => from_document(ctx, doc),
        }
    }
}

/// The declaration of the period of the report, computed from the data.
fn from_report(ctx: &PrintCtx<'_>, params: &Value) -> Result<PrintSource> {
    let p = params_object(params)?;
    let org = Params(&p).org()?;
    let year = YearParams::read_draft(&p).strict()?.year;
    let year = calendar::year_of_field(year, YearParams::F.year.name(), "Вкажіть рік")?;
    let period = DeclarationParams::read_draft(&p)
        .strict()?
        .period
        // saturate: a blank period in the parameters prints the annual declaration
        .unwrap_or(DeclPeriod::Year);
    let d = declaration::declaration(ctx, &org, year, period)?;
    let what = Printed {
        kind: "звітна",
        state: Some(DocState::Original),
        annex: annex_of(&d),
        file: format!("Декларація ЄП {} {}", d.form.code(), d.period_label),
    };
    declaration_source(ctx, &org, year, period, &d, what)
}

/// The declaration of a document. A declaration not filed prints the current data, as the form
/// shows it after «Заповнити»: a draft saved before a back-dated change of the books must not print
/// the old figures. A filed one prints what was filed.
fn from_document(ctx: &PrintCtx<'_>, doc: &Document) -> Result<PrintSource> {
    let mut fresh;
    let doc = if is_filed(ctx, doc)? {
        doc
    } else {
        fresh = doc.clone();
        match crate::documents::fop_declaration::fill_document(ctx, &mut fresh) {
            Ok(_) => &fresh,
            Err(Error::Business(_) | Error::Validation { .. }) => doc,
            Err(e) => return Err(e),
        }
    };

    let f = DeclarationHeader::F;
    let year = calendar::year_of_field(doc.header.read(f.year)?, f.year.name(), "Вкажіть рік")?;
    let period = doc
        .header
        .read(f.period_type)?
        .ok_or_else(|| Error::field(f.period_type.name(), "Оберіть звітний період"))?;
    let h = DeclarationHeader::read_draft(&doc.header).strict()?;
    let kind = h
        .doc_type
        .map(|t: DeclDocType| t.label().to_lowercase())
        .unwrap_or_else(|| "звітна".into());
    let mut d = declaration::declaration(ctx, &doc.org, year, period)?;
    take_snapshot(&mut d, doc, h)?;
    let what = Printed {
        kind: &kind,
        state: report_of(doc)?.map(|report| report.state),
        annex: annex_of_document(doc, year)?,
        file: format!(
            "Декларація ЄП {} {} {}",
            doc.number,
            d.form.code(),
            d.period_label
        ),
    };
    declaration_source(ctx, &doc.org, year, period, &d, what)
}

/// The document is the snapshot of what is filed: its rows, flags, КВЕД and deadlines take
/// precedence over the current data.
fn take_snapshot(d: &mut Declaration, doc: &Document, h: DeclarationHeaderDraft) -> Result<()> {
    let rows = crate::documents::fop_declaration::rows_of(doc)?;
    if !rows.is_empty() {
        d.rows = rows;
    }
    d.termination = h.termination == Some(true);
    d.to_general = h.to_general == Some(true);
    if let Some(form) = h.form {
        d.form = form;
    }
    let kveds = doc.table_draft(DeclarationTables::F.kveds).strict()?;
    if !kveds.is_empty() {
        d.kveds = kveds
            .into_iter()
            .map(|r| Activity {
                // saturate: a blank text field of a draft prints blank
                code: r.code.unwrap_or_default(),
                // saturate: a blank text field of a draft prints blank
                name: r.name.unwrap_or_default(),
                main: r.main == Some(true),
            })
            .collect();
    }
    if let Some(v) = h.submit_by {
        d.submit = v;
    }
    if let Some(v) = h.pay_by {
        d.pay = v;
    }
    Ok(())
}

/// The months of annex 1 of a document, written by «Заповнити» (1–12).
fn annex_of_document(doc: &Document, year: Year) -> Result<Vec<AnnexRow>> {
    let table = DeclarationTables::F.esv_annex;
    let wrong = || Error::field(table.name(), "Некоректний місяць додатка 1");
    let mut annex = Vec::new();
    for r in doc.table_draft(table).strict()? {
        let month = u32::try_from(r.month.ok_or_else(wrong)?).map_err(|_| wrong())?;
        let month = Month::new(month).map_err(|_| wrong())?;
        annex.push(AnnexRow {
            month: Period::from_parts(year, month),
            // saturate: a blank field of a draft prints as zero, as the form shows it
            base: r.base.unwrap_or_default(),
            // saturate: a blank field of a draft prints as zero, as the form shows it
            esv: r.esv.unwrap_or_default(),
        });
    }
    Ok(annex)
}

/// The data for the declaration template.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct DeclarationPrint<'a> {
    frame: Value,
    form_ref: [&'a str; 5],
    title: &'a str,
    subtitle: String,
    head: Vec<Value>,
    kveds_title: &'a str,
    kveds: Value,
    lines: Value,
    months: Value,
    advances: Value,
    /// Annex 1: пп. 7, 8, 8.1 (`[label, value]`).
    annex_head: Vec<Value>,
    annex: Value,
    /// Why the declaration has no annex 1; `None` for a legal entity, whose form has no such annex.
    annex_note: Option<&'static str>,
    /// `[label, date]` pairs (a tuple is a JSON array).
    footer: [(&'a str, String); 2],
    note: &'a str,
    signatures: Vec<Value>,
}

/// Why a FOP's declaration has no annex 1. Annex 1 accompanies the declaration for the year, or for
/// the last period before termination (п. 296.3 ПКУ; примітка 10 до бланка). Such a declaration
/// lacks it because the payer has no months of the single contribution for himself on the
/// simplified system (the exemption from paying for oneself, ч. 4, 6 ст. 4 Закону № 2464-VI:
/// «Додаток 1 … не подається та не заповнюється», примітка 10). `None` for a legal entity (the form
/// J0103509 has no annex 1).
fn annex_absent(d: &Declaration, period: DeclPeriod) -> Option<&'static str> {
    if d.legal {
        None
    } else if period == DeclPeriod::Year || d.termination {
        Some(
            "Додаток 1 не складається: у році немає місяців, за які нараховано єдиний внесок за себе як платника єдиного податку (зокрема звільнення від сплати внеску за себе — ч. 4, 6 ст. 4 Закону № 2464-VI, примітка 10 до бланка)",
        )
    } else {
        Some(
            "Додаток 1 подається з декларацією за рік або за останній період перед державною реєстрацією припинення (п. 296.3 ПКУ, примітка 10 до бланка)",
        )
    }
}

/// A month in п. 9 of annex 1 (ЄСВ за себе): графа 1 «Місяць», графа 2 the base, графа 4 the
/// contribution; графа 3 is the rate of the month ([`EsvAnnex::rates`]).
struct AnnexRow {
    month: Period,
    base: Amount,
    esv: Amount,
}

fn annex_of(d: &Declaration) -> Vec<AnnexRow> {
    d.esv
        .iter()
        .map(|m| AnnexRow {
            month: m.period,
            base: m.base,
            esv: m.esv,
        })
        .collect()
}

/// What a print of the declaration shows besides its rows: the type of the declaration («звітна»,
/// «уточнююча»), the months of annex 1 and the file name.
struct Printed<'a> {
    kind: &'a str,
    /// The state the declaration is filed in; `None` for «довідково», which is not filed.
    state: Option<DocState>,
    annex: Vec<AnnexRow>,
    file: String,
}

/// The declaration form from the computed (or filed) declaration.
fn declaration_source(
    ctx: &PrintCtx<'_>,
    org: &Id,
    year: Year,
    period: DeclPeriod,
    d: &Declaration,
    what: Printed<'_>,
) -> Result<PrintSource> {
    let end = period.end(year);
    let (name, payer) = payer(ctx, org, end)?;
    let title = if d.legal {
        "Податкова декларація платника єдиного податку третьої групи (юридичної особи)"
    } else {
        "Податкова декларація платника єдиного податку — фізичної особи — підприємця"
    };
    let kind = match d.form {
        DeclForm::F0103407 => "податковий (звітний) період — рік",
        DeclForm::J0103509 | DeclForm::F0103309 => "податковий (звітний) період — квартал",
    };
    let subtitle = format!("{} ({kind}; форма {})", d.period_label, d.form.code());
    let annex = printed_annex(ctx, org, year, period, d, &what.annex)?;
    let number = number_in_year(ctx, org, year, period, d, what.state)?;
    let data = serde_json::to_value(DeclarationPrint {
        frame: data::report_frame(title, &subtitle, false),
        form_ref: [
            "ЗАТВЕРДЖЕНО",
            "наказом Міністерства фінансів України",
            "19 червня 2015 року № 578",
            "(у редакції наказу Міністерства фінансів України",
            "від 31 січня 2025 року № 57)",
        ],
        title,
        subtitle,
        head: head(ctx, org, end, d, (what.kind, number), payer)?,
        // J0103509 has them in розд. I ряд. 4, a FOP form in рядок 10.
        kveds_title: if d.legal {
            "Розділ I, рядок 4. Код виду економічної діяльності (КВЕД)"
        } else {
            "Рядок 10. Види підприємницької діяльності у звітному періоді"
        },
        kveds: kveds_table(d),
        lines: lines_table(d),
        months: months_table(d),
        advances: advances_table(d),
        annex_head: annex.head,
        annex: annex.table,
        annex_note: annex.note,
        footer: [
            ("Граничний строк подання", format::date(d.submit)),
            ("Граничний строк сплати", format::date(d.pay)),
        ],
        note: if d.legal {
            "Суми — у гривнях з копійками; порожні рядки не заповнюються. Рядки 9 і 20 — з поданої декларації за попередній звітний період; рядки 13–18 і 22–25 заповнюються лише в уточнюючій декларації."
        } else {
            "Суми — у гривнях з копійками; порожні рядки не заповнюються. Рядки 13 і 24 — з поданої декларації за попередній звітний період."
        },
        signatures: signatures(ctx, org, end, d, &name)?,
    })?;
    Ok(PrintSource::new(DECLARATION_TEMPLATE, data, what.file))
}

/// «Порядковий № за рік» of the form of a legal entity (HNY of J0103509), the same as in its XML;
/// the forms of a ФОП have no such field.
fn number_in_year(
    ctx: &PrintCtx<'_>,
    org: &Id,
    year: Year,
    period: DeclPeriod,
    d: &Declaration,
    state: Option<DocState>,
) -> Result<Option<usize>> {
    let Some(state) = state.filter(|_| d.legal) else {
        return Ok(None);
    };
    let book = filing::book(ctx, org)?;
    Ok(Some(book.number_in_year(
        d.form.code(),
        &period.report_period(year),
        state,
    )))
}

/// The rows «label, value» above the tables: the type and the period of the declaration, the payer,
/// the special marks of a ФОП and the status. The wording is that of the official form (наказ № 578
/// у ред. № 57).
fn head(
    ctx: &PrintCtx<'_>,
    org: &Id,
    end: Date,
    d: &Declaration,
    (kind, number): (&str, Option<usize>),
    payer: Vec<Value>,
) -> Result<Vec<Value>> {
    let mut head = vec![json!(["1. Тип декларації", kind])];
    if let Some(number) = number {
        head.push(json!(["Порядковий № за рік", number.to_string()]));
    }
    head.push(json!([
        "2. Звітний (податковий) період",
        d.period_label.clone()
    ]));
    head.extend(payer);
    if !d.legal {
        head.push(json!([
            "8.1 Особливі відмітки: за останній податковий (звітний) період, на який припадає дата державної реєстрації припинення",
            if d.termination { "так" } else { "" }
        ]));
        head.push(json!([
            "8.2 Особливі відмітки: за останній податковий (звітний) період, в якому здійснено перехід на сплату інших податків і зборів",
            if d.to_general { "так" } else { "" }
        ]));
        head.push(json!([
            "9. Фактична чисельність найманих працівників у звітному періоді (осіб)",
            d.employees.to_string()
        ]));
    }
    let timeline = Timeline::load(ctx, org)?;
    if let Some(status) = timeline.on(end).map(OnDate::into_value) {
        head.push(json!(["Статус", status.label_on(ctx, end)?]));
    }
    Ok(head)
}

fn kveds_table(d: &Declaration) -> Value {
    let mut table = Table::new(vec![
        Col::center("Код КВЕД"),
        Col::text("Назва", 1),
        Col::short("Основний"),
    ]);
    for activity in &d.kveds {
        table.row(vec![
            activity.code.clone(),
            activity.name.clone(),
            if activity.main {
                "так".into()
            } else {
                String::new()
            },
        ]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table.to_json()
}

fn lines_table(d: &Declaration) -> Value {
    let mut table = Table::new(vec![
        Col::center("Рядок"),
        Col::text("Показник", 1),
        Col::number("Сума, грн"),
    ])
    .numbers();
    for l in d.rows.lines() {
        let amount = if l.value.is_zero() {
            String::new()
        } else {
            format::amount(l.value)
        };
        // Prints the number of the line as the form does (J0103509: «1»).
        table.row(vec![l.number.to_string(), l.label.to_string(), amount]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table.to_json()
}

/// The «Х» marks of row 22 by month; null without them.
fn months_table(d: &Declaration) -> Value {
    if d.ml_months.is_empty() {
        return Value::Null;
    }
    let mark = |month: u32| {
        if d.ml_months.contains(&month) {
            "Х".to_string()
        } else {
            String::new()
        }
    };
    let mut table = Table::new((1..=12).map(|i| Col::center(&format!("{i:02}"))).collect());
    table.row((1..=12u32).map(mark).collect());
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table.to_json()
}

/// розд. II / III: авансові внески 1 / 2 групи за кварталами (графи 1–4 бланка), як у XML; null
/// without them.
fn advances_table(d: &Declaration) -> Value {
    if d.advances.is_empty() {
        return Value::Null;
    }
    let mut table = Table::new(vec![
        Col::text("Група", 1),
        Col::number("I квартал"),
        Col::number("II квартал"),
        Col::number("III квартал"),
        Col::number("IV квартал"),
    ])
    .numbers();
    for group in [1u8, 2] {
        let of_group = || d.advances.iter().filter(move |a| a.group == group);
        if of_group().next().is_none() {
            continue;
        }
        let quarter = |quarter: u32| {
            of_group()
                .find(|a| a.quarter == quarter)
                .map_or_else(String::new, |a| format::amount(a.amount))
        };
        let mut row = vec![format!("Група {group}")];
        row.extend((1..=4).map(quarter));
        table.row(row);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table.to_json()
}

/// Annex 1 as it is printed.
struct PrintedAnnex {
    /// пп. 7, 8, 8.1.
    head: Vec<Value>,
    /// п. 9 by the графи of the form.
    table: Value,
    /// Why there is no annex.
    note: Option<&'static str>,
}

/// The додаток 1 printout has the same п. 8 and графа 3 as the XML
/// (`regforms::common::esv_annex_facts`). The months printed are those of the filed document (its
/// annex) or of the computed declaration.
fn printed_annex(
    ctx: &PrintCtx<'_>,
    org: &Id,
    year: Year,
    period: DeclPeriod,
    d: &Declaration,
    rows: &[AnnexRow],
) -> Result<PrintedAnnex> {
    let months: Vec<Period> = rows.iter().map(|r| r.month).collect();
    let Some(facts) = esv_annex_facts(ctx, org, year, period, &months)? else {
        // Without annex 1, the printout says why instead of leaving it out silently.
        return Ok(PrintedAnnex {
            head: Vec::new(),
            table: Value::Null,
            note: annex_absent(d, period),
        });
    };

    // The main class of the declaration (п. 7), as HKVED of the XML.
    let main = d
        .main_activity()
        // saturate: a declaration without an activity has no main one: the row prints blank
        .map_or("", |k| k.code.as_str());
    let head = vec![
        json!(["7. Код основного виду економічної діяльності", main]),
        json!([
            "8. Період перебування фізичної особи – підприємця на спрощеній системі оподаткування",
            format!(
                "з {} по {}",
                format::date(facts.from),
                format::date(facts.to)
            )
        ]),
        json!([
            "8.1 Код категорії застрахованої особи",
            ESV_CATEGORY.to_string()
        ]),
    ];
    Ok(PrintedAnnex {
        head,
        table: annex_table(rows, &facts),
        note: None,
    })
}

fn annex_table(rows: &[AnnexRow], facts: &EsvAnnex) -> Value {
    let mut table = Table::new(vec![
        Col::short("Місяць"),
        Col::number(
            "Самостійно визначена сума доходу, на яку нараховується єдиний внесок з урахуванням максимальної величини",
        ),
        Col::number("Розмір єдиного внеску, відсоток"),
        Col::number(
            "Сума єдиного внеску, яка підлягає сплаті на небюджетні рахунки, за даними звітного (податкового) періоду (графа 2 × графа 3)",
        ),
    ])
    .numbers();
    let (mut base, mut esv) = (Amount::ZERO, Amount::ZERO);
    for r in rows {
        // The lines of п. 9 are the months of the period of п. 8, as in the XML.
        let rate = facts
            .rates
            .iter()
            .find(|(month, _)| *month == r.month.month());
        let Some((_, rate)) = rate else {
            continue;
        };
        base += r.base;
        esv += r.esv;
        table.row(vec![
            r.month.label_ua(),
            format::amount(r.base),
            format::decimal(rate.value(), 2, 2),
            format::amount(r.esv),
        ]);
    }
    table.bold_row(vec![
        "Усього".into(),
        format::amount(base),
        "Х".into(),
        format::amount(esv),
    ]);
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    table.to_json()
}

/// The signatories of the form are the same persons the XML names (`HBOS`, `HBUH`): for a legal
/// entity, the head and the chief accountant.
fn signatures(
    ctx: &PrintCtx<'_>,
    org: &Id,
    end: Date,
    d: &Declaration,
    name: &module_sdk_ledger::kernel::SignatoryName,
) -> Result<Vec<Value>> {
    if !d.legal {
        return Ok(vec![data::signature(
            "Фізична особа — платник податку або уповноважена особа",
            "",
            name,
        )]);
    }
    let accountant = ctx.organization(org, end)?.accountant_name;
    Ok(vec![
        data::signature("Керівник платника податку або уповноважена особа", "", name),
        data::signature(
            "Головний бухгалтер або особа, яка відповідає за ведення бухгалтерського обліку",
            "",
            &accountant,
        ),
    ])
}
