//! «Переміщення необоротних активів»: assets in use move to another division or to another
//! materially responsible person («…забезпечують … обов'язкове документування господарських
//! операцій», Закон № 996-XIV ст. 9). The document has no entries and moves no register: the asset
//! stays on its account at its value, and only the place changes (`queries::location`). A blank
//! field of the header leaves the division or the person as it was.
//!
//! The account and the division the depreciation is charged to belong to the card («Витрати на
//! амортизацію») and are changed there, from a date.

pub mod print {
    pub mod transfer_waybill;
}

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::meta::PartyMeta;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldSet, FromBasis, Kind, NoFields, Ref,
    Remainder, Taken, TypedRow,
};

use super::common::{AssetSource, check_rows, display_bound, row_card, row_error, source_assets};
use super::{ASSETS_LABEL, AssetCommissioning, AssetOpening};
use crate::model::choice::{AssetState, asset_choices};
use crate::queries::location::{Location, location};
use crate::queries::state;

module_sdk_ledger::document_kind!(
    /// «Переміщення необоротних активів».
    pub AssetTransfer = "assets.transfer"
);
module_sdk_ledger::typed_document!(
    AssetTransfer => header = TransferHeader, tables = TransferTables, totals = NoFields
);

/// Code of the document type.
pub const TRANSFER: &str = AssetTransfer::CODE;

/// The header: where the assets go, to whom, and the basis.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TransferHeader {
    #[field(
        label = "Підрозділ-одержувач",
        hint = "Порожньо — підрозділ не змінюється"
    )]
    pub division: Option<Ref<Division>>,
    #[field(
        label = "Матеріально відповідальна особа після переміщення",
        hint = "Порожньо — особа не змінюється",
        meta = module_sdk_ledger::people::mvo
    )]
    pub responsible: Option<Ref<Employee>>,
    #[field(label = "Підстава", hint = "Наказ чи розпорядження керівника")]
    pub reason: Option<String>,
}

impl TransferHeader {
    /// Where the document moves its assets to.
    pub fn place_of(doc: &Document) -> Result<Location> {
        let h = TransferHeader::read_draft(&doc.header).strict()?;
        Ok(Location {
            division: h.division,
            responsible: h.responsible,
        })
    }
}

/// The person the asset leaves. Its role is not declared: the role of the materially responsible
/// person is the one of the header, whom the document names.
fn former_person(f: FieldMeta) -> FieldMeta {
    f.party(PartyMeta::default().extra())
}

/// A row: the asset and where it was before the document.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TransferLine {
    #[field(
        key,
        label = "Необоротний актив",
        meta = |f| asset_choices(
            f,
            &[AssetState::InUse],
            "Необоротний актив «{value}» не перебуває в експлуатації (не введений або вже вибув)",
        )
    )]
    pub asset: Ref<FixedAsset>,
    #[field(label = "Підрозділ до переміщення", read_only)]
    pub from_division: Option<Ref<Division>>,
    #[field(
        label = "Відповідальна особа до переміщення",
        read_only,
        meta = former_person
    )]
    pub from_responsible: Option<Ref<Employee>>,
}

/// The table parts of «Переміщення необоротних активів».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TransferTables {
    #[table(label = ASSETS_LABEL)]
    pub assets: Vec<TransferLine>,
}

impl DocumentType for AssetTransfer {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            TRANSFER,
            "Переміщення необоротних активів",
            "Переміщення необоротних активів",
        )
        .number_prefix("ПА-")
        .based_on_type::<AssetCommissioning>()
        .based_on_type::<AssetOpening>()
        .base_date(BaseDate::consumes(
            "переміщують об'єкт, введений в експлуатацію цим документом",
        ))
        .base_side_none(
            "an asset document has no side (counterparty, employee): the base only fills the assets",
        )
        .header_of::<TransferHeader>()
        .tables_of::<TransferTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let (org, at) = (doc.org, display_bound(doc));
        let f = TransferLine::F;
        for row in doc.rows_mut(TransferTables::F.assets.name()) {
            let from = match row.read(f.asset)? {
                Some(asset) => location(ctx, &org, asset, at)?,
                None => Location::default(),
            };
            row.write_opt(f.from_division, from.division);
            row.write_opt(f.from_responsible, from.responsible);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let org = ctx.org();
        let to = TransferHeader::place_of(doc)?;
        let refuse = |i, text| Err(row_error(i, TransferLine::F.asset.name(), text));
        for (i, line) in doc.table(TransferTables::F.assets)?.iter().enumerate() {
            let card = row_card(ctx, &org, i, line.asset)?;
            if !state::usage(ctx, &org, card.id, ctx.at())?.in_use {
                return refuse(
                    i,
                    format!(
                        "{} не перебуває в експлуатації (не введений, утримується для продажу або вже вибув)",
                        card.title()
                    ),
                );
            }
            let from = location(ctx, &org, card.id, ctx.at())?;
            if from.clone().moved(&to) == from {
                return refuse(
                    i,
                    format!(
                        "{} уже в цьому підрозділі й у цієї відповідальної особи: переміщувати нічого",
                        card.title()
                    ),
                );
            }
        }
        Ok(MovementSet::new())
    }
}

/// «Переміщення необоротних активів» на підставі a document that put the assets into use: the
/// assets of its rows, each once (`module_sdk_ledger::typed::FromBasis`).
impl<B> FromBasis<B> for AssetTransfer
where
    B: AssetSource + module_sdk_ledger::typed::Basis<Read = DocDraft<B>>,
{
    fn from_basis(
        basis: &DocDraft<B>,
        taken: &Taken,
        _r: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let rows = doc.rows_mut(TransferTables::F.assets.name());
        for asset in source_assets(basis) {
            let mut r = Row::new();
            r.write(TransferLine::F.asset, asset);
            rows.push(r);
        }
        Ok(taken.whole())
    }
}

/// The invariants of «Переміщення необоротних активів» (`module_sdk_ledger::typed::DocInvariants`):
/// a new division or a new person, and the rows of assets.
impl DocInvariants for AssetTransfer {
    type Reading = DocDraft<AssetTransfer>;

    fn check_reads(
        doc: &Self::Reading,
        _r: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        if doc.header.division.is_none() && doc.header.responsible.is_none() {
            errors.push(FieldError::new(
                TransferHeader::F.division.name(),
                "Вкажіть новий підрозділ або нову матеріально відповідальну особу",
            ));
        }
        check_rows(doc.tables.assets.iter().map(|l| l.asset), errors);
        Ok(())
    }
}

/// Registers the print form of the document.
pub(crate) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::transfer_waybill::AssetTransferWaybill);
}
