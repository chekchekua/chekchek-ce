//! «Акт про брак» is the default form of `production.defect_act` (Інструкція № 291, рахунок 24):
//! the product and the quantity, the kind of defect (final / fixable, within or above the norms),
//! the reason and the culpable person, the cost of the defect by costing articles, the materials
//! returned from the defect, and the amounts to recover and to claim. It carries the signatures of
//! the commission (three persons) and the shop head, and the director's «ЗАТВЕРДЖУЮ».
//!
//! An act posted without a planned cost is valued by the closing at the actual cost. Until then the
//! form says so instead of showing a zero cost and a negative «net loss» (Art. 9 of Law 996-XIV);
//! after the closing it prints the act's share of the valuation.

use module_sdk_ledger::acc;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Frame, Table},
};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::FieldSet;
use serde::Serialize;

use crate::documents::DEFECT_ACT;
use crate::documents::defect_act::{
    DefectActHeader, DefectActTables, DefectKind, DefectSource, WASTE, closing_valuation,
    valued_by_closing,
};
use crate::print::common::{document, item_text, name, person_sign, shown};

/// The «ЗАТВЕРДЖУЮ» block of the organization's head.
#[derive(Serialize)]
struct Approve {
    position: String,
    name: module_sdk_ledger::kernel::SignatoryName,
}

/// The data of the form (`templates/defect_act.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DefectActData<'a> {
    frame: Frame,
    title: &'a str,
    number: &'a str,
    date: String,
    org: &'a Party,
    approve: Approve,
    info: Vec<(&'a str, String)>,
    cost: Table,
    has_cost: bool,
    waste: Table,
    has_waste: bool,
    summary: Vec<(&'a str, String)>,
    words: Option<String>,
    note: String,
    signatures: Vec<Value>,
}

pub const DEFECT_ACT_FORM: &str = "production.defect_act_form";
const TITLE: &str = "Акт про брак";
const TEMPLATE: &str = include_str!("../../../../templates/defect_act.typ");

pub struct DefectActForm;

/// The cost of the defect by the costing articles.
struct Cost {
    table: Table,
    has_rows: bool,
    total: Amount,
    /// The closing has not valued the defect yet.
    pending: bool,
    note: &'static str,
}

impl Cost {
    /// The cost comes from the act's Дт 24 entries, or from the valuation of the closing.
    fn of(ctx: &PrintCtx<'_>, doc: &Document) -> Result<Cost> {
        let mut articles: Vec<(String, Amount)> = Vec::new();
        for entry in ctx.document_entries(doc)? {
            if !entry.dr.starts_with(acc::PRODUCTION_DEFECTS.code()) {
                continue;
            }
            let from_production = entry.cr.starts_with(acc::PRODUCTION.code());
            let article = match entry.cr_subs.first() {
                Some(article) if from_production && !article.is_empty() => article.clone(),
                Some(_) | None => format!(
                    "Собівартість продукції (рахунок {} «{}»)",
                    entry.cr, entry.cr_name
                ),
            };
            articles.push((article, entry.amount));
        }
        let at_closing = valued_by_closing(ctx, doc)?;
        if at_closing {
            for (article, amount) in closing_valuation(ctx, doc)? {
                let article = if article.is_empty() {
                    "Без статті".to_string()
                } else {
                    ctx.repr(&article)?
                };
                articles.push((article, amount));
            }
        }

        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Стаття калькуляції", 2),
            Col::number("Сума, грн"),
        ]);
        for (i, (article, amount)) in articles.iter().enumerate() {
            table.row(vec![
                (i + 1).to_string(),
                article.clone(),
                format::amount(*amount),
            ]);
        }
        let total: Amount = articles.iter().map(|(_, amount)| *amount).sum();
        table.bold_row(vec![
            String::new(),
            "Разом вартість браку".into(),
            format::amount(total),
        ]);
        table.fit_width(data::PORTRAIT_WIDTH_MM);
        let has_rows = !articles.is_empty();
        Ok(Cost {
            table,
            has_rows,
            total,
            pending: at_closing && !has_rows,
            note: match (at_closing, has_rows) {
                (false, _) => "",
                (true, true) => {
                    "Брак оцінено під час закриття місяця за фактичною собівартістю одиниці продукції (продукт не має планової собівартості)"
                }
                (true, false) => {
                    "Продукт не має планової собівартості: вартість браку визначається під час закриття місяця за фактичною собівартістю одиниці продукції"
                }
            },
        })
    }
}

/// The materials returned from the defect and their total.
fn waste_table(ctx: &PrintCtx<'_>, doc: &Document) -> Result<(Table, Amount)> {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Матеріали від браку", 2),
        Col::center("Од. вим."),
        Col::number("Кількість"),
        Col::number("Ціна можливого використання"),
        Col::number("Сума, грн"),
    ]);
    let mut total = Amount::ZERO;
    for (i, row) in doc.table_draft(WASTE).strict()?.iter().enumerate() {
        let item = item_text(ctx, row.item)?;
        let amount = shown(row.amount);
        total += amount;
        table.row(vec![
            (i + 1).to_string(),
            item.name,
            item.unit,
            format::qty(shown(row.qty)),
            format::price(shown(row.price)),
            format::amount(amount),
        ]);
    }
    table.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((table, total))
}

/// Where the defect was found; an external one names the claim of the buyer and the return.
fn found_at(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    header: &<DefectActHeader as FieldSet>::Draft,
) -> Result<String> {
    match header.source {
        Some(DefectSource::Warehouse) => {
            return Ok("на складі готової продукції".to_string());
        }
        Some(DefectSource::Production) | None => return Ok("у виробництві".to_string()),
        Some(DefectSource::Customer) => {}
    }
    let mut found = "покупцем (зовнішній брак)".to_string();
    let claim = header.customer_claim_number.as_deref().map(str::trim);
    if let Some(claim) = claim.filter(|claim| !claim.is_empty()) {
        found.push_str(&format!(", претензія № {claim}"));
        if let Some(date) = header.customer_claim_date {
            found.push_str(&format!(" від {}", format::date(date)));
        }
    }
    if let Some(returned) = doc.based_on
        && let Some(title) = ctx.document_title(&returned)?
    {
        found.push_str(&format!("; {title}"));
    }
    Ok(found)
}

impl PrintForm for DefectActForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(DEFECT_ACT_FORM, TITLE)
            .document(DEFECT_ACT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = document(input, TITLE)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let h = DefectActHeader::read_draft(&doc.header).strict()?;
        let product = item_text(ctx, h.product)?;
        let qty = shown(h.qty);
        let cost = Cost::of(ctx, doc)?;
        let (waste, waste_total) = waste_table(ctx, doc)?;
        let recovery = shown(h.recovery_amount);
        let claim = shown(h.claim_amount);
        let net = cost.total - waste_total - recovery - claim;
        let kind = match h.defect_kind {
            Some(DefectKind::Final) => "невиправний (остаточний)",
            Some(DefectKind::Fixable) | None => "виправний",
        };
        let norm = if h.within_norm == Some(true) {
            "у межах норм (технологічний) — втрати входять у собівартість продукції"
        } else {
            "понад норми — втрати списуються на собівартість реалізації (НП(С)БО 16 п. 11)"
        };
        let text = |v: &Option<String>| shown(v.clone());
        let members = module_sdk_ledger::print::commission::members_of(
            ctx,
            &doc.table(DefectActTables::F.commission)?,
            doc.date,
        )?;
        let mut signatures = module_sdk_ledger::print::commission::signatures(&members);
        signatures.push(
            person_sign(
                ctx,
                "Начальник цеху",
                "Начальник цеху",
                h.shop_head,
                doc.date,
            )?
            .to_json(),
        );
        let data = DefectActData {
            frame: Frame::document(ctx, doc, TITLE),
            title: TITLE,
            number: &doc.number,
            date: format::date_long(doc.date),
            org: &org,
            approve: Approve {
                position: data::head_position(&org).to_string(),
                name: org.director_name.clone(),
            },
            info: vec![
                ("Підрозділ", name(ctx, h.division)?),
                (
                    "Продукт",
                    format!("{} (код {})", product.name, product.code),
                ),
                (
                    "Кількість бракованої продукції",
                    format!("{} {}", format::qty(qty), product.unit),
                ),
                ("Вид браку", kind.to_string()),
                ("Норма", norm.to_string()),
                ("Де виявлено", found_at(ctx, doc, &h)?),
                ("Причина браку", text(&h.reason)),
                ("Винна особа", name(ctx, h.culpable_person)?),
            ],
            has_waste: !waste.rows.is_empty(),
            waste,
            summary: vec![
                (
                    "Вартість браку",
                    if cost.pending {
                        "визначається під час закриття місяця".to_string()
                    } else {
                        format::amount(cost.total)
                    },
                ),
                ("Вартість матеріалів від браку", format::amount(waste_total)),
                (
                    "Підлягає утриманню з винної особи",
                    format::amount(recovery),
                ),
                ("Претензія постачальнику", format::amount(claim)),
                (
                    "Чисті втрати від браку",
                    if cost.pending {
                        String::new()
                    } else {
                        format::amount(net)
                    },
                ),
            ],
            words: (!cost.pending).then(|| words::words_uah(net)),
            has_cost: cost.has_rows,
            note: cost.note.to_string(),
            cost: cost.table,
            signatures,
        };
        data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))
    }
}
