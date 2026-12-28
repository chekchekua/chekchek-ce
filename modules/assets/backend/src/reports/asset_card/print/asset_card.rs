//! «Інвентарна картка обліку основних засобів» — форма № ОЗ-6 за зразком типової (Наказ Мінстату
//! України від 29.12.1995 № 352 втратив чинність, наказ Держстату від 22.10.2021 № 266, п. 2), the
//! default print form of the report «Картка необоротного активу» (`assets.card`): one asset on a
//! date. An intangible asset (121–127) is printed as «Інвентарна картка обліку об'єкта права
//! інтелектуальної власності у складі нематеріальних активів», типова форма № НА-2 (наказ
//! Міністерства фінансів України від 22.11.2004 № 732). That card shows the term of the right by
//! the title document instead of the serial number, «введення в господарський оборот» and the tax
//! group of ПКУ п. 138.3.4.
//!
//! Mandatory details: the title with the card number (the inventory number) and the date, the
//! enterprise with its ЄДРПОУ code, the object (name, inventory and serial numbers, description,
//! accounts of the asset, its depreciation and expenses), its commissioning (date, document, place
//! of use, materially responsible person), the accounting and tax depreciation terms (methods,
//! useful lives, residual values, the annual rate and the monthly amount for the straight-line
//! method, the tax group of ПКУ п. 138.3.3), the values on the date, the history of the object
//! (columns 1–7) and its disposal, the signatures of the person who keeps the card and of the chief
//! accountant.

use module_sdk_ledger::assets::FixedAssetData;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::{
    data,
    data::{Align, Col, PersonLine, Signature, Table},
};
use module_sdk_ledger::typed::{FieldSet, Kind, Operation};
use serde::Serialize;

use crate::documents::asset_disposal::{DisposalHeader, DisposalOp, DisposalOpKind};
use crate::domain::accrual::{Balances, months_used};
use crate::domain::method::{Method, MnmaMethod};
use crate::domain::term::Months;
use crate::model::AssetCard;
use crate::model::catalogs::fixed_asset::DepreciationFields;
use crate::model::policy::AssetsPolicy;
use crate::print::common::{
    ASSETS_TYP, ASSETS_TYP_PATH, account_text, form_ref, method_text, na_form_ref, tax_method_text,
};
use crate::queries::acceleration::with_tax_terms_in_use;
use crate::queries::card_state::put_in_or;
use crate::queries::history::{self, HistoryLine};
use crate::queries::location::location;
use crate::queries::state::{self, Usage};
use crate::reports::asset_card::ASSET_CARD;
use crate::reports::asset_card::AssetCardParams;
use crate::reports::read_params;

/// Code of the form.
pub const ASSET_CARD_FORM: &str = "assets.card";

const TEMPLATE: &str = include_str!("../../../../templates/asset_card.typ");
const TITLE: &str = "Інвентарна картка обліку основних засобів";
/// The card of an intangible asset (типова форма № НА-2, наказ Мінфіну від 22.11.2004
/// № 732).
const TITLE_NA: &str = "Інвентарна картка обліку об'єкта права інтелектуальної власності у складі нематеріальних активів";
const LABEL: &str = "Інвентарна картка ОЗ / НМА";

/// «Інвентарна картка обліку основних засобів» (ОЗ-6).
pub struct InventoryCard;

/// The data of the card (`asset_card.typ`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CardData {
    frame: Value,
    form_ref: Value,
    use_title: &'static str,
    org: module_sdk_ledger::Party,
    title: String,
    subtitle: String,
    opened: String,
    object: Vec<Value>,
    #[serde(rename = "use")]
    use_rows: Vec<Value>,
    depreciation: Vec<Value>,
    tax: Vec<Value>,
    values: Table,
    values_title: String,
    moves: Table,
    moves_count: usize,
    disposal: Vec<Value>,
    signatures: [Value; 2],
}

fn pair(label: &str, value: impl Into<String>) -> Value {
    json!([label, value.into()])
}

/// Status of the asset on the date as printed.
fn status_text(usage: &Usage) -> String {
    if usage.in_use {
        "В експлуатації".to_string()
    } else if let Some((on, _)) = usage.held_for_sale {
        format!("Утримується для продажу з {}", format::date(on))
    } else if let Some((on, _)) = usage.disposed {
        format!("Вибув {}", format::date(on))
    } else {
        "Не введений в експлуатацію".to_string()
    }
}

/// Graphs of the history table.
fn moves_table(lines: &[HistoryLine]) -> Table {
    // The widths are fixed (175 mm in total); the operation column takes the rest.
    let mut t = Table::new(vec![
        Col::fixed("Дата", 17, Align::Center),
        Col::fixed("Документ", 21, Align::Center),
        Col::text("Операція", 1),
        Col::fixed("Первісна вартість, грн", 22, Align::Right),
        Col::fixed("Знос, грн", 20, Align::Right),
        Col::fixed("Залишкова вартість, грн", 22, Align::Right),
        Col::fixed("Амортизація (податковий облік), грн", 24, Align::Right),
    ])
    .size(75)
    .numbers();
    for l in lines {
        t.row(vec![
            format::date(l.date),
            l.number.clone(),
            l.operation.clone(),
            format::amount_or_blank(l.cost),
            format::amount_or_blank(l.depreciation),
            format::amount(l.book_value),
            format::amount_or_blank(l.tax),
        ]);
    }
    let tot = history::totals(lines);
    t.bold_row(vec![
        String::new(),
        String::new(),
        "Сальдо на дату картки".to_string(),
        format::amount(tot.cost),
        format::amount(tot.depreciation),
        format::amount(tot.book_value()),
        format::amount(tot.tax),
    ]);
    t.fit_width(data::PORTRAIT_WIDTH_MM);
    t
}

/// The asset as it is on the date of the card.
struct CardOnDate {
    org: Id,
    card: AssetCard,
    core: <FixedAssetData as FieldSet>::Draft,
    depreciation: <DepreciationFields as FieldSet>::Draft,
    date: Date,
    mnma: MnmaMethod,
    usage: Usage,
    balances: Balances,
    history: Vec<HistoryLine>,
}

impl CardOnDate {
    fn read(ctx: &PrintCtx<'_>, p: &AssetCardParams) -> Result<Self> {
        let (org, date) = (p.org.id(), p.date);
        let card = AssetCard::load(ctx, &org, p.asset)?;
        let item = ctx.catalog_item(&p.asset.id())?;
        let at = MomentBound::end_of_day(date);
        let usage = state::usage(ctx, &org, p.asset, at)?;
        Ok(CardOnDate {
            org,
            core: FixedAssetData::read_draft(&item.data).strict()?,
            depreciation: DepreciationFields::read_draft(&item.data).strict()?,
            date,
            mnma: AssetsPolicy::from_policy(&ctx.policy(&org, date)?)?.mnma_method,
            balances: state::balances(ctx, &org, &card, at)?,
            history: history::history(ctx, &org, &card, date)?,
            card: with_tax_terms_in_use(ctx, &org, card, put_in_or(&usage, date), date)?,
            usage,
        })
    }

    fn number(&self) -> &str {
        self.card.inventory_number.trim()
    }

    fn caption(&self) -> String {
        let number = self.number();
        match (number.is_empty(), self.card.is_intangible()) {
            (true, false) => TITLE.to_string(),
            (true, true) => TITLE_NA.to_string(),
            (false, false) => format!("Інвентарна картка № {number} обліку основних засобів"),
            (false, true) => format!(
                "Інвентарна картка № {number} обліку об'єкта права інтелектуальної власності у складі нематеріальних активів"
            ),
        }
    }

    /// «1. Об'єкт»: the name, the numbers, the description and the accounts.
    fn object_rows(&self, ctx: &PrintCtx<'_>) -> Result<Vec<Value>> {
        let (card, core) = (&self.card, &self.core);
        let by_kind = if card.is_intangible() {
            let term = match self.depreciation.legal_term_months {
                Some(months) => format!("{months} міс."),
                None => "не встановлено".to_string(),
            };
            pair("Строк дії права за правовстановлюючим документом", term)
        } else {
            pair("Заводський номер", text_or_blank(&core.serial_number))
        };

        // The cost address in effect on the date of the card.
        let expense = card.for_period(Period::of(self.date)).expense;
        let expense_item = match expense.analytics.get(ExpenseItem::CODE) {
            Some(id) => ctx.repr(&id.to_string())?,
            None => String::new(),
        };
        Ok(vec![
            pair("Найменування об'єкта", card.name.clone()),
            pair("Інвентарний номер", self.number()),
            by_kind,
            pair(
                "Опис (індивідуальні ознаки об'єкта)",
                text_or_blank(&core.description),
            ),
            pair("Рахунок обліку", account_text(ctx, card.account.code())?),
            pair(
                "Рахунок зносу",
                account_text(ctx, card.class.depreciation_account.code())?,
            ),
            pair(
                "Рахунок витрат на амортизацію",
                account_text(ctx, expense.account.code())?,
            ),
            pair("Стаття витрат", expense_item),
        ])
    }

    /// The section of the commissioning: when, by what document, where and under whose charge.
    fn use_rows(&self, ctx: &PrintCtx<'_>) -> Result<Vec<Value>> {
        let document = match self.usage.commissioned_by {
            Some(id) => title_of(ctx, &id)?,
            None => String::new(),
        };
        let place = location(
            ctx,
            &self.org,
            self.card.id,
            MomentBound::end_of_day(self.date),
        )?;
        let division = place.division_name(ctx)?;
        // The person with their position on the date of the card.
        let person = module_sdk_ledger::people::signatory_of(ctx, place.responsible, self.date)?;
        let responsible = PersonLine::of(person.as_ref()).to_string();

        let (put_in, put_in_doc) = if self.card.is_intangible() {
            (
                "Дата введення в господарський оборот",
                "Документ про введення в господарський оборот",
            )
        } else {
            (
                "Дата введення в експлуатацію",
                "Документ про введення в експлуатацію",
            )
        };
        let (commissioned_on, months) = match self.usage.commissioned_on {
            Some(on) if self.usage.in_use && !self.card.class.one_off => (
                format::date(on),
                months_used(on, Period::of(self.date)).to_string(),
            ),
            Some(on) => (format::date(on), String::new()),
            None => (String::new(), String::new()),
        };
        Ok(vec![
            pair(put_in, commissioned_on),
            pair(put_in_doc, document),
            pair("Місце експлуатації (підрозділ)", division),
            pair("Матеріально відповідальна особа", responsible),
            pair("Стан об'єкта на дату картки", status_text(&self.usage)),
            pair("Місяців нарахування амортизації на дату", months),
        ])
    }

    /// A useful life; none for a low-value asset.
    fn life_text(&self, life: Months) -> String {
        if self.card.class.one_off || life.is_zero() {
            "—".to_string()
        } else {
            life.get().to_string()
        }
    }

    /// A residual value; none for a low-value asset.
    fn residual_text(&self, residual: Amount) -> String {
        if self.card.class.one_off {
            "—".to_string()
        } else {
            format::amount(residual)
        }
    }

    fn depreciation_rows(&self) -> Vec<Value> {
        let card = &self.card;
        let mut rows = vec![
            pair("Метод амортизації", method_text(card, self.mnma)),
            pair(
                "Строк корисного використання, міс.",
                self.life_text(card.life),
            ),
            pair(
                "Ліквідаційна вартість, грн",
                self.residual_text(card.residual),
            ),
        ];
        if card.class.one_off || card.method != Method::StraightLine {
            return rows;
        }

        // Straight line: annual rate 12 / life × 100% (the 1 200 months of 100 years of 12 months
        // over the useful life), monthly (cost − residual) / life. A card without a useful life has
        // neither.
        let life = card.life.exact();
        if let Some(rate) = Months::of_years(100).exact().checked_div(life) {
            rows.push(pair(
                "Річна норма амортизації",
                format!("{}%", format::decimal(rate.decimal(), 2, 2)),
            ));
        }
        let total = history::totals(&self.history).cost;
        let cost = if total.is_positive() {
            total
        } else {
            self.balances.cost
        };
        if cost.is_positive()
            && let Some(monthly) = (cost - card.residual).exact().checked_div(life)
        {
            rows.push(pair(
                "Сума амортизації за місяць, грн",
                format::amount(monthly.round(Rounding::Kopeck)),
            ));
        }
        rows
    }

    fn tax_rows(&self) -> Vec<Value> {
        let card = &self.card;
        let group = if card.is_intangible() {
            "Група (п. 138.3.4 ПКУ)"
        } else {
            "Група (п. 138.3.3 ПКУ)"
        };
        vec![
            pair(group, card.tax_group.label),
            pair("Метод амортизації", tax_method_text(card, self.mnma)),
            pair(
                "Строк корисного використання, міс.",
                self.life_text(card.tax_life),
            ),
            pair(
                "Ліквідаційна вартість, грн",
                self.residual_text(card.tax_residual),
            ),
        ]
    }

    fn values_table(&self) -> Table {
        let b = &self.balances;
        let mut values = Table::new(vec![
            Col::text("Показник", 1),
            Col::number("Бухгалтерський облік, грн"),
            Col::number("Податковий облік, грн"),
        ]);
        values.row(vec![
            "Первісна вартість".to_string(),
            format::amount(b.cost),
            format::amount(b.tax_cost),
        ]);
        values.row(vec![
            "Сума зносу (накопичена амортизація)".to_string(),
            format::amount(b.accumulated),
            format::amount(b.tax_accumulated),
        ]);
        if !b.held_for_sale.is_zero() {
            values.row(vec![
                "Утримується для продажу (рахунок 286)".to_string(),
                format::amount(b.held_for_sale),
                String::new(),
            ]);
        }
        values.bold_row(vec![
            "Залишкова вартість".to_string(),
            format::amount(b.carrying_amount()),
            format::amount(b.tax_book_value()),
        ]);
        values.fit_width(data::PORTRAIT_WIDTH_MM);
        values
    }

    /// The disposal of an asset that is no longer on the balance sheet (no rows for another).
    fn disposal_rows(&self, ctx: &PrintCtx<'_>) -> Result<Vec<Value>> {
        let Some((on, doc)) = self.usage.disposed.filter(|_| !self.usage.on_balance()) else {
            return Ok(Vec::new());
        };
        let kind = match ctx.document_opt(&doc)? {
            Some(d) => DisposalHeader::read_draft(&d.header)
                .strict()?
                .kind
                .as_ref()
                .map(DisposalOp::draft_kind),
            None => None,
        };
        let kind_text = match kind {
            Some(DisposalOpKind::Sale) => "Продаж",
            Some(DisposalOpKind::Liquidation) | None => "Ліквідація",
        };
        Ok(vec![
            pair("Дата вибуття", format::date(on)),
            pair("Документ", title_of(ctx, &doc)?),
            pair("Вид вибуття", kind_text),
        ])
    }
}

/// A text field of the card as printed.
fn text_or_blank(field: &Option<String>) -> &str {
    // saturate: a text not entered prints blank, to be filled in by hand
    field.as_deref().unwrap_or_default().trim()
}

fn title_of(ctx: &PrintCtx<'_>, document: &Id) -> Result<String> {
    // saturate: a document without a title (deleted) shows blank
    Ok(ctx.document_title(document)?.unwrap_or_default())
}

impl PrintForm for InventoryCard {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(ASSET_CARD_FORM, LABEL)
            .report(ASSET_CARD)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Report { params, .. } = input else {
            return Err(Error::internal(
                "«Інвентарна картка ОЗ» друкується зі звіту «Картка необоротного активу»",
            ));
        };
        let p: AssetCardParams = read_params(params)?;
        let org = ctx.organization(&p.org.id(), p.date)?;
        let asset = CardOnDate::read(ctx, &p)?;

        let (caption, on) = (asset.caption(), format::date(p.date));
        let file_name = format!(
            "Інвентарна картка {} {} на {on}",
            asset.number(),
            asset.card.name
        );
        let (form, use_title) = if asset.card.is_intangible() {
            (na_form_ref("НА-2"), "2. Введення в господарський оборот")
        } else {
            (form_ref("ОЗ-6"), "2. Введення в експлуатацію")
        };
        let blank = SignatoryName::BLANK;
        let data = CardData {
            frame: data::report_frame(&caption, &format!("на {on}"), false),
            form_ref: form,
            use_title,
            title: caption,
            subtitle: format!("станом на {}", format::date_long(p.date)),
            opened: match asset.usage.commissioned_on {
                Some(commissioned_on) => format::date_long(commissioned_on),
                None => String::new(),
            },
            object: asset.object_rows(ctx)?,
            use_rows: asset.use_rows(ctx)?,
            depreciation: asset.depreciation_rows(),
            tax: asset.tax_rows(),
            values: asset.values_table(),
            values_title: format!("Вартість об'єкта на {on}"),
            moves: moves_table(&asset.history),
            moves_count: asset.history.len(),
            disposal: asset.disposal_rows(ctx)?,
            signatures: [
                Signature::new("Картку склав", "Бухгалтер", &blank).to_json(),
                data::accountant_signature("Перевірив", &org),
            ],
            org,
        };
        Ok(data::source(TEMPLATE, &data, file_name)?.with_file(ASSETS_TYP_PATH, ASSETS_TYP))
    }
}
