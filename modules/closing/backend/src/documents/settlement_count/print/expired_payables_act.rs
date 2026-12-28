//! «Акт про кредиторську заборгованість, строк позовної давності якої минув», the second print form
//! of `closing.settlement_count`: the payables planned for the write-off have a separate act
//! (Положення № 879, розд. III п. 7.5).

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::print::sheet::Sheet;
use module_sdk_ledger::typed::FieldSet;

use super::settlement_count_act::{expired, origins};
use crate::documents::count_common::opened;
use crate::documents::settlement_count::{
    SETTLEMENT_COUNT, SettlementHeader, SettlementRow, SettlementTables,
};

/// Code of the form.
pub const EXPIRED_PAYABLES_ACT: &str = "closing.expired_payables_act";
const TITLE: &str = "Акт про кредиторську заборгованість, строк позовної давності якої минув";

/// «Акт про кредиторську заборгованість, строк позовної давності якої минув».
pub struct ExpiredPayablesAct;

/// The payables of the act past the limitation period, each with that part of it alone.
fn payables(doc: &Document) -> Result<Vec<<SettlementRow as FieldSet>::Draft>> {
    let rows = doc
        .table_draft(SettlementTables::F.counted_debts)
        .strict()?;
    let mut past = expired(rows);
    past.retain(|r| r.payable_amount.is_some_and(|a| a.is_positive()));
    Ok(past)
}

impl PrintForm for ExpiredPayablesAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(EXPIRED_PAYABLES_ACT, TITLE).document(SETTLEMENT_COUNT)
    }

    fn applies(&self, _ctx: &PrintCtx<'_>, doc: &Document) -> Result<bool> {
        Ok(!payables(doc)?.is_empty())
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "акт друкується з документа «Інвентаризація розрахунків з контрагентами»",
            ));
        };
        let h = SettlementHeader::read_draft(&doc.header).strict()?;
        let rows = payables(doc)?;
        let total: Amount = rows.iter().filter_map(|r| r.payable_amount).sum();

        let mut sheet = Sheet::of(ctx, doc, TITLE)?;
        sheet.approved();
        opened(
            ctx,
            doc,
            &mut sheet,
            &h.order,
            &doc.table(SettlementTables::F.commission)?,
            &format!(
                "під час інвентаризації розрахунків станом на {} виявила кредиторську заборгованість, строк позовної давності якої минув і яку планується списати.",
                format::date(doc.date)
            ),
        )?;
        sheet
            .lines(origins(ctx, doc, &rows)?)
            .total("Разом, грн", format::amount(total))
            .in_words("Разом", CurAmount::uah(total))
            .accountant("Результат звірено з обліком");
        sheet.source(doc)
    }
}
