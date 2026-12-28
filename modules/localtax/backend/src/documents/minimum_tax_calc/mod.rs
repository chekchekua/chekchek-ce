//! «Розрахунок мінімального податкового зобов'язання» `localtax.minimum_tax_calc`: the total
//! liability of a year for the agricultural plots (ст. 38-1 ПКУ), the taxes paid in the year that
//! reduce it and the difference that increases the tax of the annual return (п. 141.9, ст. 297-1
//! ПКУ). «Заповнити за даними обліку» takes the plots from their cards and the taxes from the
//! payments; the accountant enters the share of agricultural production and corrects the taxes. The
//! posted calculation is what the returns read ([`crate::queries::minimum_tax`]); it writes no
//! entries: the closing of December accrues the difference with the tax of the return.

use chrono::Datelike;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::kernel::words::plural;
use module_sdk_ledger::kernel::{Exact, Percent, Year};
use module_sdk_ledger::ports::{PaidTax, PlotTenure};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, Ref,
};

use crate::domain::units::{Hectares, Valuation};
use crate::model::MODULE;
use crate::model::catalogs::LandPlot;
use crate::model::norms;
use crate::queries::minimum_tax;

pub mod fill;
pub mod print {
    pub mod minimum_tax_calc_form;
}

module_sdk_ledger::document_kind!(
    /// «Розрахунок мінімального податкового зобов'язання».
    pub MinimumTaxCalc = "localtax.minimum_tax_calc"
);
module_sdk_ledger::typed_document!(MinimumTaxCalc => header = MinimumTaxHeader, tables = MinimumTaxTables, totals = MinimumTaxTotals);

pub const MINIMUM_TAX_DOC: &str = MinimumTaxCalc::CODE;

/// The command of the form «Заповнити за даними обліку».
pub const FILL_COMMAND: &str = "localtax.minimumTaxCalc.fill";

/// The header of the calculation; the year is that of the date.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct MinimumTaxHeader {
    #[field(
        label = "Частка сільськогосподарського товаровиробництва, %",
        ctor = decimal,
        hint = "Питома вага доходу від сільськогосподарської продукції в загальному доході за рік (пп. 14.1.262 ПКУ). Потрібна юридичній особі на загальній системі й платнику єдиного податку групи 3: якщо частка менша за 75 %, частину сплачених податків враховують пропорційно"
    )]
    pub agricultural_share: Option<Percent>,
    #[field(
        label = "Загальне мінімальне податкове зобов'язання",
        read_only,
        skip_on_tab,
        hint = "Рахується: сума за всіма ділянками"
    )]
    pub mpz_total: Option<Amount>,
    #[field(
        label = "Враховано сплачених податків",
        read_only,
        skip_on_tab,
        hint = "Рахується: сплачені за рік податки, які зменшують мінімальне податкове зобов'язання"
    )]
    pub counted_taxes: Option<Amount>,
    #[field(
        label = "Різниця",
        read_only,
        skip_on_tab,
        hint = "Мінімальне податкове зобов'язання мінус враховані податки. Додатна різниця збільшує податок у річній декларації, від'ємна нічого не змінює"
    )]
    pub mpz_difference: Option<Amount>,
}

/// An agricultural plot of the calculation (графи додатка МПЗ-З).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct MinimumTaxPlotLine {
    #[field(label = "Ділянка", read_only)]
    pub plot: Ref<LandPlot>,
    #[field(label = "Кадастровий номер", read_only)]
    pub cadastral_number: Option<String>,
    #[field(label = "Власна чи орендована", read_only)]
    pub plot_tenure: PlotTenure,
    #[field(label = "Площа, га", read_only)]
    pub area_ha: Hectares,
    #[field(label = "Рілля, га", read_only)]
    pub arable_ha: Hectares,
    #[field(
        label = "НГО ділянки, грн",
        read_only,
        hint = "Порожньо, якщо НГО ділянки не проведено"
    )]
    pub ngo: Option<Amount>,
    #[field(
        label = "НГО 1 га ріллі по області",
        read_only,
        hint = "Для ділянки, НГО якої не проведено"
    )]
    pub arable_ngo_per_ha: Option<Valuation>,
    #[field(label = "Коефіцієнт", read_only)]
    pub mpz_coefficient: Exact,
    #[field(label = "Місяці", read_only)]
    pub months: i64,
    #[field(label = "За формулою, грн", read_only)]
    pub by_formula: Amount,
    #[field(
        label = "Мінімум для ріллі, грн",
        read_only,
        hint = "1 400 грн з 1 га, якщо рілля — не менше половини площі, а за формулою виходить менше"
    )]
    pub floor_arable: Option<Amount>,
    #[field(
        label = "Мінімум для інших угідь, грн",
        read_only,
        hint = "700 грн з 1 га, якщо рілля — менше половини площі, а за формулою виходить менше"
    )]
    pub floor_other: Option<Amount>,
    #[field(label = "Мінімальне податкове зобов'язання, грн", read_only)]
    pub mpz: Amount,
}

/// A tax paid in the year.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct MinimumTaxPaidLine {
    #[field(label = "Податок")]
    pub tax: PaidTax,
    #[field(
        label = "Сплачено за рік, грн",
        hint = "Без надміру і помилково сплачених сум і без додатної різниці мінімального податкового зобов'язання за попередній рік"
    )]
    pub paid: Amount,
    #[field(
        label = "У т. ч. за групою 2, грн",
        hint = "Для платника єдиного податку, який протягом року перейшов з групи 2 на групу 3: єдиний податок за групою 2 враховують повністю, незалежно від частки (п. 297-1.4 ПКУ)"
    )]
    pub paid_in_second_group: Option<Amount>,
    #[field(
        label = "Враховано, грн",
        read_only,
        hint = "Рахується: сплачене повністю або пропорційно частці сільськогосподарського товаровиробництва"
    )]
    pub counted: Option<Amount>,
}

/// The table parts of the calculation.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct MinimumTaxTables {
    #[table(label = "Земельні ділянки")]
    pub plots: Vec<MinimumTaxPlotLine>,
    #[table(label = "Сплачені податки")]
    pub paid_taxes: Vec<MinimumTaxPaidLine>,
}

/// The totals of the calculation.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct MinimumTaxTotals {
    #[field(label = "Збільшення податку в річній декларації", default)]
    pub tax_increase: Amount,
}

/// The document with its print form and its invariants.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(MinimumTaxDoc)
        .print(print::minimum_tax_calc_form::MinimumTaxForm)
        .typed::<MinimumTaxCalc>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<MinimumTaxCalc>(),
        Placement::new(MODULE, "documents", 30),
    ));
}

/// The calendar year of the calculation.
pub fn year_of(doc: &Document) -> Result<Year> {
    Year::new(doc.date.year()).map_err(|e| Error::field("date", e.to_string()))
}

pub struct MinimumTaxDoc;

impl DocumentType for MinimumTaxDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            MINIMUM_TAX_DOC,
            "Розрахунок мінімального податкового зобов'язання",
            "Розрахунки мінімального податкового зобов'язання",
        )
        .number_prefix("МПЗ-")
        .command(
            DocumentCommand::new(FILL_COMMAND, "Заповнити за даними обліку").hint(
                "Ділянки — з їхніх карток, сплачені податки — з платежів року. Частка лишається введеною",
            ),
        )
        .header_of::<MinimumTaxHeader>()
        .tables_of::<MinimumTaxTables>()
        .totals_of::<MinimumTaxTotals>()
    }

    fn fill_command(&self) -> Option<&'static str> {
        Some(FILL_COMMAND)
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        fill::recalculate(ctx, doc)
    }

    /// The returns read the posted document; it moves nothing.
    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        Ok(MovementSet::new())
    }
}

/// The date is the last day of a year with the liability, the plots are those of the cards today,
/// the share is there when the rule of the payer needs it, a tax is listed once and the year has
/// one calculation.
impl DocInvariants for MinimumTaxCalc {
    type Reading = DocDraft<MinimumTaxCalc>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let year = year_of(&doc.doc)?;
        if doc.doc.date != year.last_day() {
            errors.push(FieldError::new(
                "date",
                format!(
                    "Мінімальне податкове зобов'язання визначають за календарний рік (п. 38-1.1 ПКУ): дата розрахунку — {}",
                    module_sdk_ledger::kernel::format_date_ua(year.last_day())
                ),
            ));
            return Ok(());
        }
        if let Some(other) = minimum_tax::posted(ctx, &doc.doc.org, year)?
            && other.id != doc.doc.id
        {
            errors.push(FieldError::new(
                "date",
                format!(
                    "За {year} рік уже проведено розрахунок № {}: виправте його або скасуйте проведення",
                    other.number
                ),
            ));
        }
        share_errors(doc, ctx, year, errors)?;
        plot_errors(doc, ctx, year, errors)?;
        paid_errors(doc, errors);
        Ok(())
    }
}

fn share_errors(
    doc: &DocDraft<MinimumTaxCalc>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    year: Year,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let field = MinimumTaxHeader::F.agricultural_share.name();
    match doc.header.agricultural_share {
        Some(share) if share < Percent::ZERO || share > Percent::HUNDRED => {
            errors.push(FieldError::new(field, "Частка — від 0 до 100 %"));
        }
        Some(_) => {}
        None if minimum_tax::payer(ctx, &doc.doc.org, year)?.needs_share() => {
            errors.push(FieldError::new(
                field,
                "Вкажіть частку сільськогосподарського товаровиробництва за рік (пп. 14.1.262 ПКУ): від неї залежить, повністю чи частково враховують сплачені податки (пп. 141.9.2, 141.9.3, п. 297-1.3, 297-1.4 ПКУ)",
            ));
        }
        None => {}
    }
    Ok(())
}

fn plot_errors(
    doc: &DocDraft<MinimumTaxCalc>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    year: Year,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let table = MinimumTaxTables::F.plots.name();
    let Some((rows, problems)) = minimum_tax::plots(ctx, &doc.doc.org, year)? else {
        errors.push(FieldError::new("date", norms::MPZ_BEFORE_2022));
        return Ok(());
    };
    for problem in problems {
        errors.push(FieldError::new(table, problem.message().to_string()));
    }
    let now = rows.iter().fold(Amount::ZERO, |sum, r| sum + r.mpz);
    if doc.tables.plots.len() != rows.len() || doc.header.mpz_total != Some(now) {
        errors.push(FieldError::new(
            table,
            format!(
                "Ділянки в розрахунку не збігаються з картками: за картками — {} {}, {} грн. Натисніть «Заповнити за даними обліку»",
                rows.len(),
                plural(
                    rows.len(),
                    ["ділянка", "ділянки", "ділянок"]
                ),
                module_sdk_ledger::kernel::format_amount_ua(now)
            ),
        ));
    } else if rows.is_empty() {
        errors.push(FieldError::new(
            table,
            "У році немає ділянок сільськогосподарських угідь: розрахунок не складають",
        ));
    }
    Ok(())
}

fn paid_errors(doc: &DocDraft<MinimumTaxCalc>, errors: &mut Vec<FieldError>) {
    let table = MinimumTaxTables::F.paid_taxes;
    let line = MinimumTaxPaidLine::F;
    let rows = &doc.tables.paid_taxes;
    for (i, row) in rows.iter().enumerate() {
        if row.paid.is_some_and(|paid| paid < Amount::ZERO) {
            errors.push(table.row_error(i, line.paid, "Сума не може бути від'ємною"));
        }
        if let Some(part) = row.paid_in_second_group.filter(|part| !part.is_zero()) {
            if row.tax != Some(PaidTax::SingleTax) {
                errors.push(table.row_error(
                    i,
                    line.paid_in_second_group,
                    "Заповнюють лише для єдиного податку",
                ));
            } else if part < Amount::ZERO || row.paid.is_some_and(|paid| part > paid) {
                errors.push(table.row_error(
                    i,
                    line.paid_in_second_group,
                    "Сума за групою 2 — від нуля до сплаченого за рік",
                ));
            }
        }
        if row.tax.is_some() && rows.iter().take(i).any(|r| r.tax == row.tax) {
            errors.push(table.row_error(i, line.tax, "Цей податок уже є в таблиці"));
        }
    }
}
