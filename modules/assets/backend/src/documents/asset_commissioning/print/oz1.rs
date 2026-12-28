//! «Акт приймання-передачі (внутрішнього переміщення) основних засобів», форма № ОЗ-1 за зразком
//! типової (Наказ Мінстату України від 29.12.1995 № 352 втратив чинність, наказ Держстату від
//! 22.10.2021 № 266, п. 2), is the default print form of «Введення в експлуатацію необоротних
//! активів» (`assets.commissioning`).
//!
//! Under Мінстат order № 352 an act is drawn up for every object; one act may cover a group of
//! identical objects of the same value. So the form prints one act (on its own page) per object and
//! joins only identical objects (name, account, tax group, cost and depreciation terms); the acts
//! of a document with several objects are numbered «ВЕ-000001/1», «/2», … Intangible assets of the
//! document are not printed here: they go on НА-1 ([`super::na1::Na1`]).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title with the number and the date, the
//! enterprise with its ЄДРПОУ code and «ЗАТВЕРДЖУЮ» of the director, the operation (commissioning),
//! the place of use and the materially responsible person, the objects with inventory and serial
//! numbers, accounts and initial values (columns 1–6), the depreciation terms in accounting
//! (methods, useful lives, residual values) and in tax accounting (groups of ПКУ п. 138.3.3), the
//! total in words, the conclusion and the signatures of the commission, of the persons who handed
//! over and accepted the objects and of the chief accountant.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::people::Signatory;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, PersonLine, Signature, Table},
};
use module_sdk_ledger::print::{format, words};
use serde::Serialize;

use crate::documents::COMMISSIONING;
use crate::documents::asset_commissioning::{CommissioningHeader, CommissioningTables};
use crate::domain::method::MnmaMethod;
use crate::domain::term::Months;
use crate::model::AssetCard;
use crate::model::catalogs::fixed_asset::validate::by_article_138;
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, Approve, COMMISSION_ORDER, Obj, account_of, approve, basis_title,
    commission_signatures, expect_document, form_ref, method_text, number_or_blank, printed,
    serial_column, serial_text, tax_method_text,
};
use crate::queries::acceleration::with_tax_terms_on;
use module_sdk_ledger::typed::FieldSet;

/// The data of the form (`oz1.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Oz1Data {
    frame: Value,
    form_ref: Value,
    org: module_sdk_ledger::Party,
    approve: Approve,
    date: String,
    what: &'static str,
    acts: Vec<Act>,
    comment: String,
}

/// The data of one act: its objects (graphs 1–6), the depreciation terms, totals and
/// signatures.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Act {
    number: String,
    info: [[String; 2]; 5],
    intro: String,
    objects: Table,
    accounting_title: &'static str,
    accounting: Option<Table>,
    tax_title: &'static str,
    /// The terms of ст. 138 ПКУ; none for an entrepreneur, whom the article does not bind.
    tax: Option<Table>,
    count: usize,
    totals: [[String; 2]; 1],
    words: String,
    conclusion: String,
    commission: Vec<Value>,
    handover: [Value; 2],
    accounting_note: &'static str,
    chief_accountant: [Value; 1],
}

/// Code of the form.
pub const OZ1: &str = "assets.oz1";

const TEMPLATE: &str = include_str!("../../../../templates/oz1.typ");
const TITLE: &str = "Акт приймання-передачі (внутрішнього переміщення) основних засобів";
const LABEL: &str = "Акт приймання-передачі (внутрішнього переміщення) необоротних активів";

/// «Акт приймання-передачі (внутрішнього переміщення) основних засобів» (ОЗ-1).
pub struct Oz1;

/// An object of a row with the cost of the row.
struct Line {
    index: usize,
    obj: Obj,
    cost: Amount,
}

/// The objects printed in one act: identical objects with the same account, tax group, cost and
/// depreciation terms (Мінстат order № 352 allows one act for a group of identical objects of the
/// same value; any other object gets its own act).
fn group_key(l: &Line) -> Option<String> {
    let c = l.obj.card.as_ref()?;
    Some(format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        l.obj.name,
        l.obj.account,
        c.tax_group.code,
        l.cost,
        c.method.code(),
        c.life,
        c.residual,
        c.tax_method.code(),
        c.tax_life,
        c.tax_residual,
        c.accelerated
    ))
}

/// Whether a row's asset is a tangible one (fixed assets and other tangible non-current assets
/// are printed on ОЗ-1, intangible assets on НА-1).
pub(crate) fn is_tangible(account: &str) -> bool {
    crate::model::groups::asset_class(account)
        .is_some_and(|c| c.group_kind != crate::model::groups::GroupKind::Intangible)
}

/// How the objects of the organization are depreciated on the date of the act.
#[derive(Clone, Copy)]
struct DepreciationRules {
    mnma: MnmaMethod,
    /// Whether ст. 138 ПКУ binds the organization.
    article_138: bool,
}

impl PrintForm for Oz1 {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(OZ1, LABEL)
            .document(COMMISSIONING)
            .default_form()
    }

    /// ОЗ-1 is the act for tangible assets; a commissioning of intangible assets only is printed
    /// on НА-1 (наказ Мінфіну від 22.11.2004 № 732).
    fn applies(&self, ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        for line in doc.table_draft(CommissioningTables::F.assets).strict()? {
            if let Some(asset) = line.asset
                && let Some(item) = ctx.catalog_item_opt(&asset.id())?
                && is_tangible(&account_of(&item)?)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, LABEL)?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let mnma =
            crate::model::policy::AssetsPolicy::from_policy(&ctx.policy(&doc.org, doc.date)?)?
                .mnma_method;
        // An entrepreneur depreciates by пп. 177.4.6–177.4.9 ПКУ and a passenger car not at all
        // (the closing of the month does it on the general system); ст. 138 is about the profit tax.
        let rules = DepreciationRules {
            mnma,
            article_138: by_article_138(ctx, &doc.org, doc.date)?,
        };
        let mut lines: Vec<Line> = Vec::new();
        let rows = doc.table_draft(CommissioningTables::F.assets).strict()?;
        for (index, row) in rows.into_iter().enumerate() {
            let Some(asset) = row.asset else {
                continue;
            };
            let mut obj = Obj::load(ctx, &asset.id())?;
            obj.card = match obj.card.take() {
                Some(card) => Some(with_tax_terms_on(ctx, card, doc.date, doc.date)?),
                None => None,
            };
            if !is_tangible(&obj.account) {
                continue;
            }
            let cost = printed(row.cost);
            lines.push(Line { index, obj, cost });
        }
        // Acts follow the order of the rows; an identical object joins the act of the first one.
        let mut groups: Vec<(Option<String>, Vec<Line>)> = Vec::new();
        for l in lines {
            let key = group_key(&l);
            match groups.iter_mut().find(|(k, _)| k.is_some() && *k == key) {
                Some((_, g)) => g.push(l),
                None => groups.push((key, vec![l])),
            }
        }
        let based_on = basis_title(ctx, doc)?;
        let h = CommissioningHeader::read_draft(&doc.header).strict()?;
        let location = match h.location {
            Some(d) => ctx.repr(&d.id().to_string())?,
            None => String::new(),
        };
        // Reads the name from the person card and the position on the date of commissioning.
        let responsible = module_sdk_ledger::people::signatory_of(ctx, h.responsible, doc.date)?;
        let date = format::date(doc.date);
        let number = number_or_blank(doc);
        let several = groups.len() > 1;
        let mut acts = Vec::with_capacity(groups.len());
        for (n, (_, group)) in groups.iter().enumerate() {
            let act_number = if several && !number.is_empty() {
                format!("{number}/{}", n + 1)
            } else {
                number.clone()
            };
            acts.push(act(
                group,
                rules,
                act_number,
                &date,
                [&location, &based_on],
                responsible.as_ref(),
                &org,
            ));
        }
        let data = Oz1Data {
            frame: data::document_frame(ctx, doc, TITLE),
            form_ref: form_ref("ОЗ-1"),
            approve: approve(&org),
            org,
            date: format::date_long(doc.date),
            what: "приймання-передачі (внутрішнього переміщення) основних засобів",
            acts,
            comment: doc.comment.clone(),
        };
        Ok(
            data::source(TEMPLATE, &data, data::document_file_name(TITLE, doc))?
                .with_file(ASSETS_TYP_PATH, ASSETS_TYP),
        )
    }
}

/// The tables of one act with the number of its objects and their cost.
struct ActTables {
    objects: Table,
    /// The depreciation terms of the two records; `None` if no object has a card.
    accounting: Option<Table>,
    tax: Option<Table>,
    count: usize,
    total: Amount,
}

fn act_tables(group: &[Line], rules: DepreciationRules) -> ActTables {
    // Fixed widths of the graphs (175 mm in total at 7.5 pt): the text columns take the rest.
    let mut objects = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::text("Найменування об'єкта", 1),
        Col::fixed("Інвентарний номер", 20, Align::Center),
        serial_column(),
        Col::fixed("Рахунок, субрахунок", 18, Align::Center),
        Col::fixed("Первісна вартість, грн", 25, Align::Right),
    ])
    .size(75)
    .numbers();
    let mut accounting = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::fixed("Інвентарний номер", 20, Align::Center),
        Col::text("Метод амортизації", 1),
        Col::fixed("Строк корисного використання, міс.", 24, Align::Center),
        Col::fixed("Ліквідаційна вартість, грн", 25, Align::Right),
    ])
    .size(75);
    let mut tax = Table::new(vec![
        Col::fixed("№ з/п", 10, Align::Center),
        Col::fixed("Інвентарний номер", 20, Align::Center),
        Col::text("Група (п. 138.3.3 ПКУ)", 3),
        Col::text("Метод амортизації", 2),
        Col::fixed("Строк корисного використання, міс.", 24, Align::Center),
        Col::fixed("Ліквідаційна вартість, грн", 25, Align::Right),
    ])
    .size(75);
    let mut total = Amount::ZERO;
    for l in group {
        let obj = &l.obj;
        total += l.cost;
        let n = (l.index + 1).to_string();
        objects.row(vec![
            n.clone(),
            obj.name.clone(),
            obj.inventory.clone(),
            serial_text(&obj.serial),
            obj.account.clone(),
            format::amount(l.cost),
        ]);
        if let Some(card) = &obj.card {
            accounting.row(accounting_terms(&n, obj, card, rules.mnma));
            tax.row(tax_terms(&n, obj, card, rules.mnma));
        }
    }
    let count = objects.rows.len();
    objects.bold_row(vec![
        String::new(),
        "Разом".to_string(),
        String::new(),
        String::new(),
        String::new(),
        format::amount(total),
    ]);
    for t in [&mut objects, &mut accounting, &mut tax] {
        t.fit_width(data::PORTRAIT_WIDTH_MM);
    }
    ActTables {
        objects,
        accounting: (!accounting.rows.is_empty()).then_some(accounting),
        tax: (!tax.rows.is_empty()).then_some(tax),
        count,
        total,
    }
}

/// A term in months; none for an asset depreciated at once.
fn term_text(card: &AssetCard, life: Months) -> String {
    if card.class.one_off || life.get() == 0 {
        "—".to_string()
    } else {
        life.get().to_string()
    }
}

/// A residual value; none for an asset depreciated at once.
fn residual_text(card: &AssetCard, residual: Amount) -> String {
    if card.class.one_off {
        "—".to_string()
    } else {
        format::amount(residual)
    }
}

fn accounting_terms(n: &str, obj: &Obj, card: &AssetCard, mnma: MnmaMethod) -> Vec<String> {
    vec![
        n.to_string(),
        obj.inventory.clone(),
        method_text(card, mnma),
        term_text(card, card.life),
        residual_text(card, card.residual),
    ]
}

fn tax_terms(n: &str, obj: &Obj, card: &AssetCard, mnma: MnmaMethod) -> Vec<String> {
    vec![
        n.to_string(),
        obj.inventory.clone(),
        card.tax_group.label.to_string(),
        tax_method_text(card, mnma),
        term_text(card, card.tax_life),
        residual_text(card, card.tax_residual),
    ]
}

/// The data of one act: its objects (graphs 1–6), the depreciation terms, totals and
/// signatures.
fn act(
    group: &[Line],
    rules: DepreciationRules,
    number: String,
    date: &str,
    [location, based_on]: [&String; 2],
    responsible: Option<&Signatory>,
    org: &module_sdk_ledger::Party,
) -> Act {
    let tables = act_tables(group, rules);
    let objects_kind = if group.iter().all(|l| l.obj.one_off()) {
        "малоцінних необоротних матеріальних активів"
    } else {
        "основних засобів"
    };
    let one = tables.count == 1;
    Act {
        number,
        info: [
            ["Вид операції".into(), "Введення в експлуатацію".into()],
            ["Дата введення в експлуатацію".into(), date.to_string()],
            ["Місце експлуатації (підрозділ)".into(), location.clone()],
            [
                "Матеріально відповідальна особа".into(),
                PersonLine::of(responsible).to_string(),
            ],
            ["Підстава".into(), based_on.clone()],
        ],
        intro: format!(
            "Комісія, призначена {COMMISSION_ORDER}, провела огляд {} {objects_kind}, що {} в експлуатацію, і встановила таке:",
            if one {
                "об'єкта"
            } else {
                "однотипних об'єктів"
            },
            if one {
                "приймається"
            } else {
                "приймаються"
            }
        ),
        objects: tables.objects,
        accounting_title: "Амортизація в бухгалтерському обліку (НП(С)БО 7)",
        accounting: tables.accounting,
        tax_title: "Амортизація в податковому обліку (ст. 138 Податкового кодексу України)",
        tax: tables.tax.filter(|_| rules.article_138),
        count: tables.count,
        totals: [[
            "Разом первісна вартість".into(),
            format::amount(tables.total),
        ]],
        words: words::words_uah(tables.total),
        conclusion: format!(
            "Висновок комісії: {} технічним умовам, {}, {} до використання за призначенням і {} в експлуатацію з {date}.",
            if one {
                "об'єкт відповідає"
            } else {
                "об'єкти відповідають"
            },
            if one {
                "укомплектований"
            } else {
                "укомплектовані"
            },
            if one {
                "придатний"
            } else {
                "придатні"
            },
            if one {
                "введений"
            } else {
                "введені"
            },
        ),
        commission: commission_signatures(),
        handover: [
            Signature::new("Об'єкти здав", "", &SignatoryName::BLANK).to_json(),
            Signature::of("Об'єкти прийняв", responsible)
                .with_note("(матеріально відповідальна особа)")
                .to_json(),
        ],
        accounting_note: "Відмітка бухгалтерії: інвентарні картки відкрито (зроблено записи в інвентарних картках).",
        chief_accountant: [data::accountant_signature("", org)],
    }
}
