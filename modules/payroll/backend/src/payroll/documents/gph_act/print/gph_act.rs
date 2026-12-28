//! `payroll.gph_act`: «Акт приймання-передачі виконаних робіт (наданих послуг)» for the document
//! `payroll.gph_act`.
//!
//! There is no standard form, so it carries the mandatory details of a primary document (ст. 9
//! Закону № 996-XIV).

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use crate::payroll::documents::gph_act::authorship::FeeParts;
use crate::payroll::documents::gph_act::breaks::BREAKS;
use crate::payroll::documents::gph_act::{ESV_ROWS, GigConfirmation, GphActHeader, WORKS};
use crate::payroll::model::catalogs::gph_contract::{
    AuthorContract, GphContractData, GphContractKind,
};
use module_sdk_ledger::print::{
    PartyPerson, data,
    data::{Align, Col, Table},
};
use module_sdk_ledger::print::{format, words};

use crate::hr::Employee;
use crate::print::common::{expect_document, hryvnias, source};

const ACT_TYP: &str = include_str!("../../../../../templates/gph_act.typ");

/// The table of the paid breaks of a gig specialist (Закон № 1667-IX, ч. 4–7 ст. 21) and its total;
/// no breaks — none.
fn break_table(doc: &Document) -> Result<(Option<Table>, Amount)> {
    let mut total = Amount::ZERO;
    let rows = doc.table_draft(BREAKS).strict()?;
    if rows.is_empty() {
        return Ok((None, total));
    }
    let mut t = Table::new(vec![
        Col::fixed("№", 8, Align::Center),
        Col::text("Щорічна оплачувана перерва", 1),
        Col::fixed("Робочих днів", 26, Align::Right),
        Col::fixed("Сума, грн", 26, Align::Right),
    ]);
    for (i, r) in rows.into_iter().enumerate() {
        // saturate: print: a missing or unreadable value prints as a blank cell (the document
        // was checked when posted)
        let amount = r.amount.unwrap_or_default();
        total += amount;
        t.row(vec![
            (i + 1).to_string(),
            format!(
                "з {} по {}",
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                r.date_from.map(format::date).unwrap_or_default(),
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                r.date_to.map(format::date).unwrap_or_default()
            ),
            // saturate: print: a missing or unreadable value prints as a blank cell (the document
            // was checked when posted)
            r.days.map(|d| d.to_string()).unwrap_or_default(),
            format::amount(amount),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".into(),
        String::new(),
        format::amount(total),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((Some(t), total))
}

/// What the resident's report document stands on instead of the signature of the specialist.
const REPORT_NOTE: &str = "Документ сформовано резидентом Дія Сіті в інформаційно-комунікаційній системі. Разом із документами про оплату він підтверджує факт виконання робіт (надання послуг) і не потребує складення акта (ч. 8 ст. 20 Закону № 1667-IX).";

/// Form `payroll.gph_act`.
pub struct GphActForm;

/// Which act is printed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ActKind {
    /// Under a civil-law contract.
    Civil,
    /// Under a licence contract: the author gives the right to use a work (ЦК ст. 1109).
    Licence,
    /// Under a gig contract of a Дія Сіті resident, signed by both parties.
    Gig,
    /// The report document of the resident: it needs no signature of the specialist (Закон
    /// № 1667-IX, ч. 8 ст. 20).
    GigReport,
}

impl ActKind {
    fn title(self) -> &'static str {
        match self {
            ActKind::Civil => "Акт приймання-передачі виконаних робіт (наданих послуг)",
            ActKind::Licence => "Акт про надання права використання твору",
            ActKind::Gig => {
                "Акт приймання-передачі виконаних робіт (наданих послуг) за гіг-контрактом"
            }
            ActKind::GigReport => {
                "Звітний документ про виконані роботи (надані послуги) за гіг-контрактом"
            }
        }
    }

    /// How the form names the customer and the contractor.
    fn party_labels(self) -> (&'static str, &'static str) {
        match self {
            ActKind::Civil => ("Замовник", "Виконавець"),
            ActKind::Licence => ("Ліцензіат", "Ліцензіар (автор)"),
            ActKind::Gig | ActKind::GigReport => (
                "Резидент Дія Сіті (замовник)",
                "Гіг-спеціаліст (виконавець)",
            ),
        }
    }

    /// Who signs: the customer, and the contractor unless it is a report document.
    fn signatures(self, org: &Party, contractor: &str) -> Vec<Value> {
        let customer = match self {
            ActKind::Civil => "Від Замовника",
            ActKind::Licence => "Від Ліцензіата",
            ActKind::Gig | ActKind::GigReport => "Від резидента Дія Сіті",
        };
        let performer = match self {
            ActKind::Civil => Some("Виконавець"),
            ActKind::Licence => Some("Ліцензіар"),
            ActKind::Gig => Some("Гіг-спеціаліст"),
            ActKind::GigReport => None,
        };
        let mut out = vec![data::head_signature(customer, org)];
        if let Some(performer) = performer {
            let name = SignatoryName::of(contractor);
            out.push(data::signature(performer, "", &name));
        }
        out
    }
}

impl PrintForm for GphActForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(
            "payroll.gph_act",
            "Акт приймання-передачі виконаних робіт (наданих послуг)",
        )
        .document(crate::payroll::documents::gph_act::GPH_ACT)
        .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, "Акт приймання-передачі виконаних робіт")?;
        let org = ctx.organization(&doc.org, doc.date)?;
        let f = GphActHeader::F;
        let h = GphActHeader::read_draft(&doc.header).strict()?;
        let contract = match h.contract {
            Some(c) => ctx.catalog_item_opt(&c.id())?,
            None => None,
        };
        let contract_data = match &contract {
            Some(c) => Some(c.data_draft::<GphContractData>().strict()?),
            None => None,
        };
        // Prints an act under a gig contract of a Дія Сіті resident (Закон № 1667-IX; реквізити —
        // ст. 9 Закону № 996-XIV): the parties are the resident and the gig specialist, and the
        // withholdings use the rate of the act (5 % from the month after acquiring the status,
        // пп. 170.14¹.2 ПКУ).
        let gig = contract_data
            .as_ref()
            .is_some_and(|c| c.kind == Some(GphContractKind::Gig));
        let kind = if h.confirmation == Some(GigConfirmation::Report) {
            ActKind::GigReport
        } else if gig {
            ActKind::Gig
        } else if h.author_contract == Some(AuthorContract::Licence) {
            ActKind::Licence
        } else {
            ActKind::Civil
        };
        let title = kind.title();
        let pdfo_label = pdfo_label(ctx, doc, &h)?;
        let esv_text = esv_label(doc, kind)?;
        let emp = Employee::load(ctx, &doc.header.read_req(f.employee)?.id())?;
        let info = crate::hr::PersonInfo::of(ctx, &emp)?;
        let mut contractor = Party {
            full_name: emp.name.clone(),
            iban: emp.iban.clone(),
            ..Party::default()
        };
        contractor.identify(PartyPerson::Person, info.rnokpp);
        let (t, total) = works_table(doc)?;
        let (breaks, break_total) = break_table(doc)?;
        let contract_text = contract_text(contract_data);
        let period = format!(
            "з {} по {}",
            // saturate: print: a missing or unreadable value prints as a blank cell (the document
            // was checked when posted)
            h.period_from.map(format::date).unwrap_or_default(),
            // saturate: print: a missing or unreadable value prints as a blank cell (the document
            // was checked when posted)
            h.period_to.map(format::date).unwrap_or_default()
        );
        // saturate: print: a missing or unreadable value prints as a blank cell (the document
        // was checked when posted)
        let amount = |v: Option<Amount>| hryvnias(v.unwrap_or_default());
        let signatures = kind.signatures(&org, &emp.name);
        let data = json!({
            "frame": data::document_frame(ctx, doc, title),
            "title": title,
            "licence": kind == ActKind::Licence,
            "subtitle": if gig {
                "до гіг-контракту (Закон № 1667-IX «Про стимулювання розвитку цифрової економіки в Україні»)"
            } else if kind == ActKind::Licence {
                "до ліцензійного договору"
            } else {
                "до цивільно-правового договору"
            },
            "customerLabel": kind.party_labels().0,
            "contractorLabel": kind.party_labels().1,
            "number": doc.number,
            "date": format::date(doc.date),
            "customer": org,
            "contractor": contractor,
            "contract": contract_text,
            "period": period,
            "place": "",
            "works": if doc.rows(WORKS.name()).is_empty() { Value::Null } else { t.to_json() },
            "words": words::words_uah(total),
            "breaks": breaks.map(|t| t.to_json()),
            "breakWords": words::words_uah(break_total),
            "withholdings": royalty_line(doc, kind)?
                .into_iter()
                .chain(premium_lines(doc)?)
                .chain([
                    json!([pdfo_label, amount(h.pdfo)]),
                    json!(["Військовий збір, 5 % (п. 16¹ підрозд. 10 розд. XX ПКУ)", amount(h.military_levy)]),
                    json!(["До виплати виконавцю", amount(h.to_pay)]),
                    json!([esv_text, amount(h.esv)]),
                ])
                .collect::<Vec<Value>>(),
            "withholdingsNote": if gig {
                "ПДФО і військовий збір утримує резидент Дія Сіті як податковий агент з нарахованої винагороди (пп. 168.1.1, 170.14¹.1 ПКУ) і перераховує до бюджету під час її виплати (пп. 168.1.2), а якщо її не виплачено — у місячний строк (пп. 168.1.5 ПКУ)."
            } else {
                "ПДФО і військовий збір утримує замовник як податковий агент з нарахованої винагороди (пп. 168.1.1 ПКУ) і перераховує до бюджету під час її виплати (пп. 168.1.2), а якщо її не виплачено — у місячний строк (пп. 168.1.5 ПКУ)."
            },
            "confirmationNote": (kind == ActKind::GigReport).then_some(REPORT_NOTE),
            "signatures": signatures,
        });
        Ok(source(ACT_TYP, data, data::document_file_name(title, doc)))
    }
}

/// What the line of the ЄСВ says.
fn esv_label(doc: &Document, kind: ActKind) -> Result<&'static str> {
    if kind == ActKind::Licence {
        return Ok(
            "Єдиний внесок: роялті — не винагорода за роботу (п. 1 ч. 1 ст. 7 Закону № 2464-VI)",
        );
    }

    let rows = doc.table_draft(ESV_ROWS).strict()?;
    let minimum = rows.iter().any(|r| r.note.is_some());
    Ok(if minimum {
        "Єдиний внесок — мінімальний страховий внесок (нараховується резидентом, ч. 14¹ ст. 8 Закону № 2464-VI)"
    } else {
        "Єдиний внесок, 22 % (нараховується замовником, Закон № 2464-VI)"
    })
}

/// The part of the fee of a mixed author's contract for the right to use the work.
fn royalty_line(doc: &Document, kind: ActKind) -> Result<Option<Value>> {
    let Some(fee) = doc.header.read(GphActHeader::F.amount)? else {
        return Ok(None);
    };
    let royalty = FeeParts::of(doc, fee)?.royalty;
    if kind == ActKind::Licence || !royalty.is_positive() {
        return Ok(None);
    }
    Ok(Some(json!([
        "У тому числі винагорода за право використання твору (роялті)",
        hryvnias(royalty)
    ])))
}

/// The premiums of the performer's insurance: the income outside the fee, and the tax-free part.
fn premium_lines(doc: &Document) -> Result<Vec<Value>> {
    let f = GphActHeader::F;
    let Some(premium) = doc.header.read(f.insurance_premium)? else {
        return Ok(Vec::new());
    };
    let exempt = doc.header.read_or_default(f.insurance_exempt)?;
    Ok(vec![
        json!([
            "Страхові платежі за виконавця (дохід не грішми)",
            hryvnias(premium)
        ]),
        json!([
            "з них не оподатковується (пп. 164.2.16 ПКУ)",
            hryvnias(exempt)
        ]),
    ])
}

/// The PDFO of the act by its rates: of the fee and of the paid break.
fn pdfo_label(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    h: &<GphActHeader as FieldSet>::Draft,
) -> Result<String> {
    // The rate of an act saved before the field: 18 % (п. 167.1 ПКУ).
    let pdfo_rate = h
        .pdfo_rate_percent
        .map_or_else(|| "18".to_string(), |p| p.value().normalize().to_string());
    // The rate of the pay for a break — the general one on the date of the act.
    let general_rate =
        crate::payroll::model::rates::Rates::of_month(ctx, &doc.org, Period::of(doc.date))?
            .pdfo_rate
            .value()
            .normalize()
            .to_string();
    let pdfo_norm = if h.diia_preferential.is_some_and(|b| b) {
        "ПКУ п. 167.2, пп. 170.14¹.2 — спеціаліст резидента Дія Сіті"
    } else {
        "ПКУ п. 167.1"
    };
    let paid_break = h.break_pay.is_some_and(|a| a.is_positive());
    let paid_fee = h.amount.is_some_and(|a| a.is_positive());
    Ok(match (paid_fee, paid_break) {
        (_, false) => format!("Податок на доходи фізичних осіб, {pdfo_rate} % ({pdfo_norm})"),
        (true, true) => format!(
            "Податок на доходи фізичних осіб: винагорода — {pdfo_rate} % ({pdfo_norm}), оплата перерви — {general_rate} % (ПКУ п. 167.1)"
        ),
        (false, true) => {
            format!("Податок на доходи фізичних осіб, {general_rate} % (ПКУ п. 167.1)")
        }
    })
}

/// The table of the works and its total.
fn works_table(doc: &Document) -> Result<(Table, Amount)> {
    let mut t = Table::new(vec![
        Col::fixed("№", 8, Align::Center),
        Col::text("Найменування робіт (послуг)", 1),
        Col::fixed("Од.", 14, Align::Center),
        Col::fixed("Кількість", 20, Align::Right),
        Col::fixed("Ціна, грн", 24, Align::Right),
        Col::fixed("Сума, грн", 26, Align::Right),
    ]);
    let mut total = Amount::ZERO;
    for (i, r) in doc.table_draft(WORKS).strict()?.into_iter().enumerate() {
        // saturate: print: a missing or unreadable value prints as a blank cell (the document
        // was checked when posted)
        let amount = r.amount.unwrap_or_default();
        total += amount;
        t.row(vec![
            (i + 1).to_string(),
            // saturate: print: a missing or unreadable value prints as a blank cell (the document
            // was checked when posted)
            r.name.unwrap_or_default(),
            // saturate: print: a missing or unreadable value prints as a blank cell (the document
            // was checked when posted)
            r.unit.unwrap_or_default(),
            r.qty
                .map(|q| format::decimal(q.decimal(), 0, 3))
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                .unwrap_or_default(),
            r.price
                .map(|p| format::decimal(p.decimal(), 2, 4))
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                .unwrap_or_default(),
            format::amount(amount),
        ]);
    }
    t.bold_row(vec![
        String::new(),
        "Разом".into(),
        String::new(),
        String::new(),
        String::new(),
        format::amount(total),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    Ok((t, total))
}

/// The number, the date and the subject of the contract.
fn contract_text(contract_data: Option<<GphContractData as FieldSet>::Draft>) -> String {
    contract_data
        .map(|c| {
            format!(
                "№ {} від {}: {}",
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                c.number.unwrap_or_default(),
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                c.date.map(format::date).unwrap_or_default(),
                // saturate: print: a missing or unreadable value prints as a blank cell (the document
                // was checked when posted)
                c.subject.unwrap_or_default()
            )
        })
        // saturate: print: a missing or unreadable value prints as a blank cell (the document
        // was checked when posted)
        .unwrap_or_default()
}
