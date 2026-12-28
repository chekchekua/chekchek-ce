//! «Оприбуткування лишків необоротних активів» (`assets.surplus`): the assets an inventory count
//! found that were not on the books. «Основні засоби, нематеріальні активи, які виявлені в лишках,
//! підлягають оприбуткуванню зі збільшенням доходів майбутніх періодів» (Положення про
//! інвентаризацію активів та зобов'язань, наказ Мінфіну від 02.09.2014 № 879, розд. IV п. 4), at
//! the fair value (розд. III п. 1.5), in the period in which the count ended (розд. IV п. 3):
//! Дт 151–154 Кт 69. «Введення в експлуатацію» then puts them into use, with the same value for the
//! tax depreciation (ПКУ пп. 138.3.1). The income of 69 is recognised by the closing step of the
//! depreciation ([`crate::queries::surplus_income`]).
//!
//! There is no VAT: the receipt is not a supply, and there was no input VAT.

pub mod print {
    pub mod surplus_act;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FromBasis, Kind, Ref, Remainder,
    Taken, TypedRow,
};

use super::asset_count::{AssetCount, SurplusOrigin, check_count};
use super::common::{check_rows, entered, row_card, row_error};
use super::{ASSETS, ASSETS_LABEL};
use crate::model::choice::{AssetState, asset_choices};
use crate::queries::state;

module_sdk_ledger::document_kind!(
    /// «Оприбуткування лишків необоротних активів».
    pub AssetSurplus = "assets.surplus"
);
module_sdk_ledger::typed_document!(
    AssetSurplus => header = SurplusHeader, tables = SurplusTables, totals = SurplusTotals
);

/// Code of the document type.
pub const SURPLUS: &str = AssetSurplus::CODE;

/// The header: the basis.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SurplusHeader {
    #[field(
        label = "Підстава",
        hint = "Протокол інвентаризаційної комісії, затверджений керівником"
    )]
    pub reason: String,
}

/// A row: the card of the asset found and its fair value.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SurplusReceiptLine {
    #[field(
        key,
        label = "Необоротний актив",
        meta = |f| asset_choices(
            f,
            &[AssetState::New],
            "Необоротний актив «{value}» уже введено в експлуатацію або вибув; для лишка створіть нову картку",
        )
    )]
    pub asset: Ref<FixedAsset>,
    #[field(
        label = "Справедлива вартість",
        hint = "Оцінка комісії або суб'єкта оціночної діяльності"
    )]
    pub fair_value: Amount,
    /// The name and the marks in the count, to tell which card the row needs.
    #[field(label = "За інвентаризацією")]
    pub found: Option<String>,
}

/// The table parts of «Оприбуткування лишків необоротних активів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SurplusTables {
    #[table(label = ASSETS_LABEL)]
    pub assets: Vec<SurplusReceiptLine>,
}

/// The total value of the rows.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct SurplusTotals {
    #[field(no_meta)]
    pub fair_value: Option<Amount>,
}

impl DocumentType for AssetSurplus {
    fn meta(&self) -> DocumentTypeMeta {
        let total = SurplusTotals::F.fair_value.name();
        DocumentTypeMeta::of(
            SURPLUS,
            "Оприбуткування лишків необоротних активів",
            "Оприбуткування лишків необоротних активів",
        )
        .total_labels(&[(total, "Справедлива вартість")])
        .number_prefix("ОЛА-")
        .writes_entries()
        .based_on_type::<AssetCount>()
        .base_date(BaseDate::consumes(
            "оприбутковують лишки, які виявила ця інвентаризація",
        ))
        .base_side_none(
            "a count has no side (counterparty, employee): the base fills only the surpluses",
        )
        .lines_total(total, ASSETS, SurplusReceiptLine::F.fair_value.name())
        .header_of::<SurplusHeader>()
        .tables_of::<SurplusTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let total: Amount = doc
            .table_draft(SurplusTables::F.assets)
            .strict()?
            .iter()
            .map(|r| entered(r.fair_value))
            .sum();
        doc.totals.write(SurplusTotals::F.fair_value, total);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let org = ctx.org();
        let mut set = MovementSet::new();
        for (i, line) in doc.table(SurplusTables::F.assets)?.iter().enumerate() {
            let card = row_card(ctx, &org, i, line.asset)?;
            let known = state::ever_in_use(ctx, &org, card.id)?
                || !state::balances(ctx, &org, &card, ctx.at())?
                    .capital
                    .is_zero();
            if known {
                return Err(row_error(
                    i,
                    SurplusReceiptLine::F.asset.name(),
                    format!(
                        "{} уже є в обліку: лишок оприбутковують на нову картку",
                        card.title()
                    ),
                ));
            }
            set.entry(
                GlEntry::between(
                    card.class.capital_account.account(),
                    acc::DEFERRED_INCOME.account(),
                    line.fair_value,
                )
                .dr_subs([card.id])
                .content(format!("Оприбуткування лишка: {}", card.title())),
            );
        }
        Ok(set)
    }
}

/// The invariants of «Оприбуткування лишків необоротних активів»: the rows of assets, each at a
/// positive value.
impl DocInvariants for AssetSurplus {
    type Reading = DocDraft<AssetSurplus>;

    fn check_reads(
        doc: &Self::Reading,
        _r: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let rows = &doc.tables.assets;
        check_rows(rows.iter().map(|l| l.asset), errors);
        for (i, row) in rows.iter().enumerate() {
            if !entered(row.fair_value).is_positive() {
                errors.push(SurplusTables::F.assets.row_error(
                    i,
                    SurplusReceiptLine::F.fair_value,
                    "справедлива вартість має бути більшою за нуль",
                ));
            }
        }
        Ok(())
    }
}

/// «Оприбуткування лишків необоротних активів» на підставі a count: the surpluses whose origin the
/// commission did not establish. The others are recorded another way
/// ([`SurplusOrigin`]), so they are left out.
impl FromBasis<AssetCount> for AssetSurplus {
    fn from_basis(
        count: &DocDraft<AssetCount>,
        taken: &Taken,
        _r: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        check_count(count)?;
        let surpluses = &count.tables.surpluses;
        if surpluses.is_empty() {
            return Err(Error::business(format!(
                "В інвентаризації {} немає лишків — оприбутковувати нічого",
                count.doc.number
            )));
        }
        let unknown: Vec<_> = surpluses
            .iter()
            .filter(|s| matches!(s.surplus_origin, None | Some(SurplusOrigin::Unknown)))
            .collect();
        if unknown.is_empty() {
            return Err(Error::business(format!(
                "В інвентаризації {} немає лишків невстановленого походження. Придбане цього року оприбуткуйте документом «Надходження необоротних активів», придбане в минулих роках — ручною операцією з виправлення помилки (рахунок 441), майно інших осіб на баланс не беруть",
                count.doc.number
            )));
        }

        doc.header.write(
            SurplusHeader::F.reason,
            format!(
                "Протокол інвентаризаційної комісії, інвентаризація № {} від {}",
                count.doc.number,
                format::date(count.doc.date)
            ),
        );

        let rows = doc.rows_mut(SurplusTables::F.assets.name());
        for s in unknown {
            let found: Vec<&str> = [&s.name, &s.marks]
                .into_iter()
                .filter_map(|t| t.as_deref())
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .collect();
            let mut r = Row::new();
            r.write_opt(SurplusReceiptLine::F.fair_value, s.fair_value);
            r.write(SurplusReceiptLine::F.found, found.join(", "));
            rows.push(r);
        }
        Ok(taken.whole())
    }
}

/// Registers the print form of the document.
pub(crate) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::surplus_act::AssetSurplusAct);
}
