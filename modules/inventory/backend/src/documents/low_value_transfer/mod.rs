//! «Переміщення МШП в експлуатації» (`inventory.low_value_transfer`): items in use pass from one
//! responsible person or place to another. There are no entries: their value left the balance sheet
//! when they were put into use (НП(С)БО 9 п. 23); only the register `inventory.low_value_in_use`
//! moves.

/// Print forms of the document.
pub mod print {
    pub mod low_value_transfer_act;
}

use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTotals, FieldSet, Kind, Ref,
};

use super::low_value::{self, FILL_IN_USE, Holder, InUseTables};
use crate::registers::LowValueRecord;

module_sdk_ledger::document_kind!(
    /// «Переміщення МШП в експлуатації».
    pub LowValueTransfer = "inventory.low_value_transfer"
);
module_sdk_ledger::typed_document!(
    LowValueTransfer => header = LowValueTransferHeader, tables = InUseTables,
    totals = NoTotals
);

/// The document has no sums: the items carry no value.
#[derive(DocTotals, Debug, Clone, PartialEq, Default)]
pub struct NoTotals {}

/// The header of «Переміщення МШП в експлуатації».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LowValueTransferHeader {
    /// May be dismissed already: what they had is handed on after they leave.
    #[field(
        label = "Від кого",
        hint = "Відповідальна особа, за якою предмети обліковуються; можна й звільненого працівника",
        meta = low_value::former_holder
    )]
    pub responsible_from: Ref<Employee>,
    #[field(
        label = "Звідки (місце експлуатації)",
        meta = low_value::place,
        derived(low_value::PLACE_OF_ITEMS, &["responsibleFrom", "date"])
    )]
    pub division_from: Option<Ref<Division>>,
    #[field(label = "Кому", meta = low_value::new_holder)]
    pub responsible_to: Ref<Employee>,
    #[field(
        label = "Куди (місце експлуатації)",
        meta = low_value::place,
        derived(low_value::PLACE_OF_RECEIVER, &["responsibleTo", "date"])
    )]
    pub division_to: Option<Ref<Division>>,
}

impl LowValueTransferHeaderDraft {
    fn from(&self) -> Option<Holder> {
        self.responsible_from.map(|responsible| Holder {
            responsible,
            division: self.division_from,
        })
    }

    fn to(&self) -> Option<Holder> {
        self.responsible_to.map(|responsible| Holder {
            responsible,
            division: self.division_to,
        })
    }
}

/// The holder the items leave, for the fill command.
pub(crate) fn holder(doc: &Document) -> Result<Option<Holder>> {
    Ok(LowValueTransferHeader::read_draft(&doc.header)
        .strict()?
        .from())
}

/// «Переміщення МШП в експлуатації».
pub struct LowValueTransferType;

impl DocumentType for LowValueTransferType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            LowValueTransfer::CODE,
            "Переміщення МШП в експлуатації",
            "Переміщення МШП в експлуатації",
        )
        .moves(&[LowValueRecord::CODE])
        .number_prefix("МП-")
        .printable()
        .command(
            DocumentCommand::new(FILL_IN_USE, "Заповнити предметами особи")
                .hint("Додає всі предмети, які особа має в експлуатації на дату документа")
                .needs(&[LowValueTransferHeader::F.responsible_from.name()]),
        )
        .header_of::<LowValueTransferHeader>()
        .tables_of::<InUseTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let from = holder(doc)?;
        low_value::fill_rows(ctx, doc, from)
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = LowValueTransferHeader::read(&doc.header)?;
        let from = Holder {
            responsible: h.responsible_from,
            division: h.division_from,
        };
        let to = Holder {
            responsible: h.responsible_to,
            division: h.division_to,
        };
        let mut set = MovementSet::new();
        for row in doc.table(InUseTables::F.items)? {
            set.movement(from.movement(-1, row.item, row.qty));
            set.movement(to.movement(1, row.item, row.qty));
        }
        Ok(set)
    }
}

/// The invariants: another person or place, and no more than the holder has.
impl DocInvariants for LowValueTransfer {
    type Reading = DocDraft<LowValueTransfer>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let from = doc.header.from();
        if from.is_some() && from == doc.header.to() {
            errors.push(FieldError::new(
                LowValueTransferHeader::F.responsible_to.name(),
                "Предмети вже обліковуються за цим місцем: переміщення на ту саму особу й місце нічого не змінює",
            ));
        }
        low_value::check_taken(ctx, &doc.doc, from, &doc.tables.items, errors)
    }
}

/// Registers the document type with its print form and invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(LowValueTransferType)
        .print(print::low_value_transfer_act::LowValueTransferAct)
        .typed::<LowValueTransfer>()
        .invariants();
}
