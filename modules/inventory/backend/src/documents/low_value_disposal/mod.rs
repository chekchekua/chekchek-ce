//! «Списання МШП з експлуатації» (`inventory.low_value_disposal`): items in use leave the
//! operational record by an act: worn out, broken, short at the inventory, returned to the
//! warehouse. There are no entries: their value left the balance sheet when they were put into use
//! (НП(С)БО 9 п. 23).
//!
//! The inventory of the items in use is a comparison of what a person really has with the statement
//! of the operational record, not an inventory list; «Виявлена при цьому нестача предметів
//! оформлюється актом» (Положення № 879 розд. III п. 4.1 абз. 2): the act is this document with the
//! reason «Нестача».
//!
//! Items fit for use that return to the warehouse are taken in Дт 22 Кт 71 (Інструкція № 291,
//! рахунок 22) by «Оприбуткування лишків», whose value the accountant enters.

/// Print forms of the document.
pub mod print {
    pub mod low_value_disposal_act;
}

use module_sdk_ledger::kinds::{Division, Employee};
use module_sdk_ledger::people::{CommissionMember, check_commission};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldEnum, FieldSet, Kind, Ref,
};

use super::low_value::{self, FILL_IN_USE, Holder, ITEMS_LABEL, InUseLine};
use super::low_value_transfer::NoTotals;
use crate::registers::LowValueRecord;

module_sdk_ledger::document_kind!(
    /// «Списання МШП з експлуатації».
    pub LowValueDisposal = "inventory.low_value_disposal"
);
module_sdk_ledger::typed_document!(
    LowValueDisposal => header = LowValueDisposalHeader, tables = LowValueDisposalTables,
    totals = NoTotals
);

/// Why the items leave the use.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum LowValueDisposalReason {
    #[value(code = "WORN_OUT", label = "Зношення")]
    WornOut,
    #[value(code = "BREAKAGE", label = "Поломка, непридатність")]
    Breakage,
    /// Положення № 879 розд. III п. 4.1 абз. 2.
    #[value(
        code = "SHORTAGE",
        label = "Нестача за результатами звіряння з відомістю"
    )]
    Shortage,
    #[value(code = "RETURN", label = "Повернення на склад")]
    Return,
    #[value(code = "OTHER", label = "Інша причина")]
    Other,
}

/// The header of «Списання МШП з експлуатації».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LowValueDisposalHeader {
    /// May be dismissed already: a shortage is often found when they leave.
    #[field(
        label = "Матеріально відповідальна особа",
        hint = "За ким предмети обліковуються; можна й звільненого працівника",
        meta = low_value::former_holder
    )]
    pub responsible: Ref<Employee>,
    #[field(
        label = "Місце експлуатації",
        meta = low_value::place,
        derived(low_value::PLACE_OF_ITEMS, &["responsible", "date"])
    )]
    pub division: Option<Ref<Division>>,
    #[field(
        label = "Причина",
        default_value(json!(LowValueDisposalReason::WornOut.code())),
        hint = "Придатні предмети, повернуті на склад, додатково оприбуткуйте документом «Оприбуткування лишків» (Дт 22 Кт 719)"
    )]
    pub reason: LowValueDisposalReason,
    #[field(
        label = "Примітка",
        hint = "Що сталося з предметами; обов'язково для причини «Інша причина»"
    )]
    pub note: Option<String>,
}

impl LowValueDisposalHeaderDraft {
    fn holder(&self) -> Option<Holder> {
        self.responsible.map(|responsible| Holder {
            responsible,
            division: self.division,
        })
    }
}

/// The table parts: the items and the commission that signs the act.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct LowValueDisposalTables {
    #[table(label = ITEMS_LABEL)]
    pub items: Vec<InUseLine>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<CommissionMember>,
}

/// The holder the items leave, for the fill command.
pub(crate) fn holder(doc: &Document) -> Result<Option<Holder>> {
    Ok(LowValueDisposalHeader::read_draft(&doc.header)
        .strict()?
        .holder())
}

/// «Списання МШП з експлуатації».
pub struct LowValueDisposalType;

impl DocumentType for LowValueDisposalType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            LowValueDisposal::CODE,
            "Списання МШП з експлуатації",
            "Списання МШП з експлуатації",
        )
        .moves(&[LowValueRecord::CODE])
        .number_prefix("МС-")
        .printable()
        .command(
            DocumentCommand::new(FILL_IN_USE, "Заповнити предметами особи")
                .hint("Додає всі предмети, які особа має в експлуатації на дату документа")
                .needs(&[LowValueDisposalHeader::F.responsible.name()]),
        )
        .header_of::<LowValueDisposalHeader>()
        .tables_of::<LowValueDisposalTables>()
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
        let h = LowValueDisposalHeader::read(&doc.header)?;
        let from = Holder {
            responsible: h.responsible,
            division: h.division,
        };
        let mut set = MovementSet::new();
        for row in doc.table(LowValueDisposalTables::F.items)? {
            set.movement(from.movement(-1, row.item, row.qty));
        }
        Ok(set)
    }
}

/// The invariants: no more than the holder has, an explained other reason, the rows of the
/// commission (the holder signs separately, Положення № 879 розд. II п. 2.4).
impl DocInvariants for LowValueDisposal {
    type Reading = DocDraft<LowValueDisposal>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let h = &doc.header;
        let explained = h.note.as_deref().is_some_and(|t| !t.trim().is_empty());
        if h.reason == Some(LowValueDisposalReason::Other) && !explained {
            errors.push(FieldError::new(
                LowValueDisposalHeader::F.note.name(),
                "Опишіть обставини: для причини «Інша причина» вони обов'язкові",
            ));
        }
        check_commission(
            LowValueDisposalTables::F.commission,
            &doc.tables.commission,
            h.responsible,
            errors,
        );
        low_value::check_taken(ctx, &doc.doc, h.holder(), &doc.tables.items, errors)
    }
}

/// Registers the document type with its print form and invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(LowValueDisposalType)
        .print(print::low_value_disposal_act::LowValueDisposalAct)
        .typed::<LowValueDisposal>()
        .invariants();
}
