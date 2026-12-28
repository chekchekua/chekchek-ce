//! «Введення залишків необоротних активів»: assets already in use when the accounting starts. The
//! document books Dt 10x Ct 00 (initial cost) and Dt 00 Ct 131/132/133 (accumulated depreciation),
//! registers the asset as in use from the given commissioning date, and writes the tax cost and the
//! accumulated tax depreciation to `assets.tax_depreciation` (for an empty accumulated tax
//! depreciation see [`default_tax_accumulated`]). The accumulated depreciation, accounting and tax
//! alike, is a historical fact: the closing does not catch up its difference from the plan, and the
//! document warns about that difference.

pub mod print {
    pub mod opening_note;
}

use crate::rules::notices::AssetsNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::BookCost;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, NoFields, Ref,
    RegisterRecord, TypedRow,
};

use super::ASSETS_LABEL;
use super::common::{
    AssetSource, check_rows, entered, path, row_card, row_error, row_msg, tax_group_cost_problem,
    unlawful_terms,
};
use crate::domain::accelerated::Acceleration;
use crate::domain::accrual::{
    default_tax_accumulated, planned_accumulated, planned_tax_accumulated,
};
use crate::domain::method::{Method, YearBasis};
use crate::domain::text::fmt_uah;
use crate::model::AssetCard;
use crate::model::choice::{AssetState, asset_choices};
use crate::model::norms;
use crate::model::policy::AssetsPolicy;
use crate::queries::acceleration::acceleration_of;
use crate::queries::state::{self, Usage};
use crate::registers::{CommissionedOn, InUseRecord, OutputRecord, TaxOp, TaxRecord};

module_sdk_ledger::document_kind!(
    /// «Введення залишків необоротних активів».
    pub AssetOpening = "assets.opening"
);
module_sdk_ledger::typed_document!(
    AssetOpening => header = NoFields, tables = OpeningTables, totals = OpeningTotals
);

/// Code of the document type.
pub const OPENING: &str = AssetOpening::CODE;

/// A row: an asset in use when the accounting starts, with its balances.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct OpeningLine {
    #[field(
        label = "Необоротний актив",
        meta = |f| asset_choices(
            f,
            &[AssetState::New],
            "Необоротний актив «{value}» уже обліковується в експлуатації або як утримуваний для продажу",
        )
    )]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Дата введення в експлуатацію")]
    pub commissioned_on: Date,
    #[field(label = "Первісна вартість")]
    pub cost: Amount,
    #[field(
        label = "Накопичений знос",
        default,
        hint = "Знос на дату залишків з попереднього обліку. Програма бере його як є: різницю з плановим зносом закриття місяців не донараховує, амортизація кожного місяця — за первісними параметрами картки"
    )]
    pub accumulated: Amount,
    /// If blank, the initial cost.
    #[field(
        label = "Податкова вартість",
        hint = "Вартість для податкової амортизації (ст. 138 ПКУ). Якщо не заповнено — первісна вартість"
    )]
    pub tax_cost: Option<Amount>,
    /// If blank, [`default_tax_accumulated`] applies.
    #[field(
        label = "Податковий знос",
        hint = "Накопичена податкова амортизація на дату залишків. Якщо не заповнено — дорівнює зносу, коли податкові метод, строк і ліквідаційна вартість картки такі самі, як бухгалтерські; інакше — плановому податковому зносу за податковим строком картки. Різниця з плановим не доганяється наступними місяцями"
    )]
    pub tax_accumulated: Option<Amount>,
    /// Write-downs of the asset charged to expenses before the opening balances and not since
    /// covered by revaluations recognized as income: the opening value of the limit of п. 138.2
    /// абз. 4 ПКУ.
    #[field(
        label = "Уцінки у витратах, не покриті дооцінками",
        default,
        hint = "Сума уцінок об'єкта, віднесених до витрат до дати залишків, мінус дооцінки, віднесені до доходів. У цих межах наступна дооцінка йде в доходи (НП(С)БО 7 п. 20) і зменшує фінансовий результат для податку на прибуток (п. 138.2 ПКУ). Візьміть з регістрів аналітичного обліку основних засобів; якщо уцінок не було — 0"
    )]
    pub prior_writedowns: Amount,
    /// Impairment losses of the asset charged to expenses before the opening balances and not
    /// reversed since: the opening value of the limit of п. 138.2 абз. 5 ПКУ.
    #[field(
        label = "Втрати від зменшення корисності, не відновлені",
        default,
        hint = "Сума втрат від зменшення корисності об'єкта, віднесених до витрат до дати залишків, мінус вигоди від відновлення корисності (і дооцінки в доходах, що їх покрили). У цих межах відновлення корисності зменшує фінансовий результат для податку на прибуток (п. 138.2 ПКУ, НП(С)БО 28 п. 18)"
    )]
    pub prior_impairment: Amount,
    #[field(
        label = "Виробіток з початку амортизації",
        default,
        hint = "Лише для виробничого методу: обсяг продукції (робіт), за який уже нараховано знос"
    )]
    pub output: Qty,
}

impl OpeningLine {
    /// The tax cost (the initial cost if blank).
    fn tax_cost(&self) -> Amount {
        // saturate: a blank tax cost is the initial cost (the field's hint)
        self.tax_cost.unwrap_or(self.cost)
    }
}

/// The table parts of «Введення залишків необоротних активів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct OpeningTables {
    #[table(label = ASSETS_LABEL)]
    pub assets: Vec<OpeningLine>,
}

/// The totals (not shown under the form): the costs and the accumulated depreciation.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct OpeningTotals {
    #[field(no_meta)]
    pub cost: Option<Amount>,
    #[field(no_meta)]
    pub accumulated: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

impl DocumentType for AssetOpening {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            OPENING,
            "Введення залишків необоротних активів",
            "Введення залишків необоротних активів",
        )
        .total_labels(&[
            ("cost", "Первісна вартість"),
            ("accumulated", "Накопичений знос"),
        ])
        .total_duplicate("total", "Усього", "cost")
        .moves(&[InUseRecord::CODE, TaxRecord::CODE, OutputRecord::CODE])
        .capability(Cap::AssetOpening)
        .number_prefix("ЗНА-")
        .tables_of::<OpeningTables>()
    }

    fn fill(&self, _r: &dyn module_sdk_ledger::InteractiveReads, doc: &mut Document) -> Result<()> {
        let (mut cost, mut accumulated) = (Amount::ZERO, Amount::ZERO);
        for l in doc.table_draft(OpeningTables::F.assets).strict()? {
            cost += entered(l.cost);
            accumulated += entered(l.accumulated);
        }
        let t = OpeningTotals::F;
        doc.totals.write(t.cost, cost);
        doc.totals.write(t.accumulated, accumulated);
        doc.totals.write(t.total, cost);
        Ok(())
    }

    /// Warns how the entered accumulated depreciation differs from the accounting plan, what
    /// accumulated tax depreciation the posting takes and how it differs from the tax plan: an
    /// empty field is taken as the planned amount, and for an amount entered off the plan the
    /// closing will not catch up the difference.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let org = doc.org;
        let basis = AssetsPolicy::for_org(ctx, &org, doc.date)?.year_basis;
        let rows = doc.table_draft(OpeningTables::F.assets).strict()?;
        for (i, row) in rows.into_iter().enumerate() {
            let (Some(asset), Some(commissioned_on)) = (row.asset, row.commissioned_on) else {
                continue;
            };
            let card = AssetCard::load(ctx, &org, asset);
            let Some(card) = module_sdk_ledger::unless_refused(card)? else {
                continue;
            };
            if commissioned_on > doc.date {
                continue;
            }

            let mut warn = |notice, field: &str, message: String| {
                out.notice(Notice::on(
                    notice,
                    FieldError::new(path(i, field), row_msg(i, message)),
                ));
            };
            let f = OpeningLine::F;
            if let Some(message) = tax_production_decision(ctx, &card, commissioned_on)? {
                warn(
                    AssetsNotice::OpeningTaxProductionBefore2020,
                    f.asset.name(),
                    message,
                );
            }
            let entered = Entered::of(&row, commissioned_on, doc.date, basis);
            if let Some(message) = entered.accumulated_gap(&card) {
                warn(
                    AssetsNotice::OpeningAccumulatedGap,
                    f.accumulated.name(),
                    message,
                );
            }
            let acceleration = acceleration_of(ctx, &card, commissioned_on)?;
            if let Some(message) = entered.tax_accumulated_gap(&card, acceleration) {
                warn(
                    AssetsNotice::OpeningTaxAccumulatedGap,
                    f.tax_accumulated.name(),
                    message,
                );
            }
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let org = ctx.org();
        let f = OpeningLine::F;
        let mut set = MovementSet::new();
        for (i, row) in doc.table(OpeningTables::F.assets)?.iter().enumerate() {
            let card = row_card(ctx, &org, i, row.asset)?;
            let usage = state::usage(ctx, &org, card.id, ctx.at())?;
            if let Some(message) = on_books_already(&card, &usage) {
                return Err(row_error(i, f.asset.name(), message));
            }
            // If the field is empty, takes the accounting one or the planned one by the tax
            // estimates; with 0,00 the first closing would catch up the tax depreciation of every
            // month before the balances.
            let tax_accumulated = match row.tax_accumulated {
                Some(entered) => entered,
                None => default_tax_accumulated(
                    &card,
                    row.commissioned_on,
                    doc.date,
                    (row.cost, row.accumulated),
                    row.tax_cost(),
                    (
                        AssetsPolicy::for_org(ctx, &org, doc.date)?.year_basis,
                        acceleration_of(ctx, &card, row.commissioned_on)?,
                    ),
                ),
            };
            if let Some(message) = unlawful_card(ctx, &card, row)? {
                return Err(row_error(i, f.asset.name(), message));
            }

            post_balances(&mut set, &card, row);
            if !row.output.is_zero() {
                if card.method != Method::Production {
                    return Err(row_error(
                        i,
                        f.output.name(),
                        format!(
                            "виробіток вводиться лише для виробничого методу, а для {} застосовується «{}»",
                            card.title(),
                            card.method.label()
                        ),
                    ));
                }
                let output = OutputRecord {
                    asset: card.id,
                    qty: row.output,
                };
                set.movement(output.receipt());
            }
            let tax = TaxRecord {
                asset: card.id,
                operation: TaxOp::Opening,
                cost: row.tax_cost(),
                amount: tax_accumulated,
                book: BookCost::ZERO,
            };
            set.movement(tax.receipt());
        }
        Ok(set)
    }
}

/// Why an asset the books already hold cannot be entered with the opening balances.
fn on_books_already(card: &AssetCard, usage: &Usage) -> Option<String> {
    if usage.in_use {
        Some(format!("{} уже обліковується в експлуатації", card.title()))
    } else if usage.held_for_sale.is_some() {
        Some(format!(
            "{} обліковується як утримуваний для продажу",
            card.title()
        ))
    } else {
        None
    }
}

/// Why the terms of the card were not lawful on the day the asset of `row` was commissioned.
fn unlawful_card(
    ctx: &PostingCtx<'_>,
    card: &AssetCard,
    row: &OpeningLine,
) -> Result<Option<String>> {
    let on = row.commissioned_on;
    // The tax group was decided by the threshold in force at commissioning.
    if let Some(problem) = tax_group_cost_problem(ctx, card, row.tax_cost(), on)? {
        return Ok(Some(format!(
            "{}: на дату введення в експлуатацію {} {problem}. Змініть податкову групу в картці",
            card.title(),
            module_sdk_ledger::kernel::format_date_ua(on)
        )));
    }
    unlawful_terms(ctx, card, on)
}

/// The initial cost and the wear against 00, and the asset in use since the date entered.
fn post_balances(set: &mut MovementSet, card: &AssetCard, row: &OpeningLine) {
    set.entry(
        GlEntry::between(
            card.account.clone(),
            acc::OPENING_BALANCES.account(),
            row.cost,
        )
        .dr_subs([card.id])
        .content(format!(
            "Введення залишків: первісна вартість {}",
            card.title()
        )),
    );
    set.entry(
        GlEntry::between(
            acc::OPENING_BALANCES.account(),
            card.class.depreciation_account.account(),
            row.accumulated,
        )
        .cr_subs([card.id])
        .content(format!("Введення залишків: знос {}", card.title())),
    );
    set.movement(CommissionedOn(row.commissioned_on).receipt(card.id));
}

/// п. 52 підрозд. 4 розд. XX ПКУ: an asset whose depreciation started before the switch
/// `assets.tax_production_method` may use the production method in tax accounting only if the
/// taxpayer decided to move to it (from the II–IV quarters of 2020, with an inventory count). The
/// program does not store that decision, so the accountant confirms it.
fn tax_production_decision(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    card: &AssetCard,
    commissioned_on: Date,
) -> Result<Option<String>> {
    if card.tax_method != Method::Production
        || card.tax_one_off()
        || norms::tax_production_allowed(ctx, norms::production_start(commissioned_on))?
    {
        return Ok(None);
    }
    Ok(Some(format!(
        "податковий виробничий метод для {}, введеного в експлуатацію {}, законний лише якщо платник перейшов на нього рішенням за п. 52 підрозд. 4 розд. XX ПКУ (з II–IV кварталу 2020 року, з інвентаризацією). Якщо такого рішення не було — оберіть у картці податковий метод, яким амортизувався об'єкт",
        card.title(),
        module_sdk_ledger::kernel::format_date_ua(commissioned_on)
    )))
}

/// The balances of a row as entered, with the blank fields as the posting would take them (the
/// check of the required fields reports a blank one itself).
struct Entered {
    commissioned_on: Date,
    /// The date of the balances.
    on: Date,
    basis: YearBasis,
    cost: Amount,
    accumulated: Amount,
    tax_cost: Amount,
    tax_accumulated: Option<Amount>,
    output: Qty,
}

impl Entered {
    fn of(
        row: &<OpeningLine as FieldSet>::Draft,
        commissioned_on: Date,
        on: Date,
        basis: YearBasis,
    ) -> Self {
        // saturate: a blank field is zero until the check of the required fields has it filled
        let cost = entered(row.cost);
        Entered {
            commissioned_on,
            on,
            basis,
            cost,
            // saturate: as the cost above
            accumulated: entered(row.accumulated),
            // saturate: a blank tax cost is the initial cost (the field's hint)
            tax_cost: row.tax_cost.unwrap_or(cost),
            tax_accumulated: row.tax_accumulated,
            // saturate: a blank output is none (the field is only for the production method)
            output: row.output.unwrap_or(Qty::ZERO),
        }
    }

    /// The accounting wear that differs from the plan: a historical fact, so it is a warning, not a
    /// correction.
    fn accumulated_gap(&self, card: &AssetCard) -> Option<String> {
        let planned = planned_accumulated(
            card,
            self.commissioned_on,
            self.on,
            self.cost,
            self.output,
            self.basis,
        )?;
        (planned != self.accumulated).then(|| format!(
            "знос {} відрізняється від планового на дату залишків {}: закриття місяців не донараховує різницю {}, амортизація кожного місяця — за первісними параметрами картки; помилку минулих років виправляють окремою операцією (НП(С)БО 6 п. 4) або переглядають строк корисного використання (НП(С)БО 7 п. 25)",
            fmt_uah(self.accumulated),
            fmt_uah(planned),
            fmt_uah((planned - self.accumulated).abs())
        ))
    }

    /// The tax wear that differs from the plan: entered, or taken by the posting for a blank field.
    fn tax_accumulated_gap(
        &self,
        card: &AssetCard,
        acceleration: Option<Acceleration>,
    ) -> Option<String> {
        let terms = (self.basis, acceleration);
        let planned =
            planned_tax_accumulated(card, self.commissioned_on, self.on, self.tax_cost, terms)?;
        if let Some(entered) = self.tax_accumulated {
            return (entered != planned).then(|| format!(
                "податковий знос {} відрізняється від планового на дату залишків {}: закриття місяців не доганяє різницю {}, податкова амортизація кожного місяця — за податковим планом; помилку минулих податкових періодів виправляють уточнюючим розрахунком (п. 50.1 ПКУ)",
                fmt_uah(entered),
                fmt_uah(planned),
                fmt_uah((planned - entered).abs())
            ));
        }

        let taken = default_tax_accumulated(
            card,
            self.commissioned_on,
            self.on,
            (self.cost, self.accumulated),
            self.tax_cost,
            terms,
        );
        if taken != self.accumulated {
            Some(format!(
                "податковий знос не заповнено — прийнято плановий за податковим строком об'єкта {} (бухгалтерський знос {}): податкові метод, строк або ліквідаційна вартість відрізняються від бухгалтерських; плановий знос не враховує консервації, модернізацій і переоцінок до дати залишків — у такому разі введіть фактичний податковий знос",
                fmt_uah(taken),
                fmt_uah(self.accumulated)
            ))
        } else if taken != planned {
            Some(format!(
                "податковий знос не заповнено — прийнято бухгалтерський {}, а плановий на дату залишків {}: закриття місяців не доганяє різницю {} у податковому обліку, як і в бухгалтерському",
                fmt_uah(taken),
                fmt_uah(planned),
                fmt_uah((planned - taken).abs())
            ))
        } else {
            None
        }
    }
}

/// The invariants of «Введення залишків необоротних активів»
/// (`module_sdk_ledger::typed::DocInvariants`): the rows of assets, the balances within the cost,
/// the commissioning not after the document date.
impl DocInvariants for AssetOpening {
    type Reading = DocDraft<AssetOpening>;

    fn check_reads(
        doc: &Self::Reading,
        _ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let lines = &doc.tables.assets;
        check_rows(lines.iter().map(|l| l.asset), errors);
        let f = OpeningLine::F;
        for (i, row) in lines.iter().enumerate() {
            let cost = entered(row.cost);
            let accumulated = entered(row.accumulated);
            // saturate: a blank tax cost is the initial cost (the field's hint)
            let tax_cost = row.tax_cost.unwrap_or(cost);
            let tax_accumulated = entered(row.tax_accumulated);
            let mut err = |field: &str, msg: &str| {
                errors.push(FieldError::new(path(i, field), row_msg(i, msg)));
            };
            if !cost.is_positive() {
                err(f.cost.name(), "первісна вартість має бути більшою за нуль");
            }
            if accumulated.is_negative() || accumulated > cost {
                err(
                    f.accumulated.name(),
                    "знос не може бути від'ємним або більшим за первісну вартість",
                );
            }
            if tax_cost.is_negative() {
                err(
                    f.tax_cost.name(),
                    "податкова вартість не може бути від'ємною",
                );
            }
            if tax_accumulated.is_negative() || tax_accumulated > tax_cost {
                err(
                    f.tax_accumulated.name(),
                    "податкова амортизація не може бути від'ємною або більшою за податкову вартість",
                );
            }
            if row.output.is_some_and(|v| v.is_negative()) {
                err(f.output.name(), "виробіток не може бути від'ємним");
            }
            if row.prior_writedowns.is_some_and(|v| v.is_negative()) {
                err(
                    f.prior_writedowns.name(),
                    "уцінки у витратах, не покриті дооцінками, не можуть бути від'ємними",
                );
            }
            if row.prior_impairment.is_some_and(|v| v.is_negative()) {
                err(
                    f.prior_impairment.name(),
                    "невідновлені втрати від зменшення корисності не можуть бути від'ємними",
                );
            }
            if row.commissioned_on.is_some_and(|d| d > doc.doc.date) {
                err(
                    f.commissioned_on.name(),
                    "дата введення в експлуатацію не може бути пізнішою за дату документа",
                );
            }
        }
        Ok(())
    }
}

/// A base document («на підставі») that supplies the assets of the opening balances.
impl AssetSource for AssetOpening {
    fn row_assets(basis: &DocDraft<Self>) -> Vec<Option<Ref<FixedAsset>>> {
        basis.tables.assets.iter().map(|l| l.asset).collect()
    }
}

/// Registers the print form of the document.
pub(crate) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::opening_note::OpeningNote);
}
