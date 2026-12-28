//! `fop.goodsStockSheet.fill {doc}` — a command of the form of the goods in stock: fills the records
//! from the documents of the period and returns the document recalculated (not saved).

use module_sdk_ledger::access::DocAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DocInput, ErrorCode};
use module_sdk_ledger::usecase::{Rule, Target};

use super::FilledDocument;
use crate::documents::GOODS_STOCK_SHEET;
use crate::documents::fop_goods_stock_sheet::{FILL_COMMAND, fill_document};

pub struct GoodsStockSheetFill;

impl Query for GoodsStockSheetFill {
    const NAME: &'static str = FILL_COMMAND;
    /// A command of the form: needs `EDIT` on the document's type, or `CREATE` for an unsaved
    /// document.
    const ACCESS: Access =
        Access::document(DocAction::Edit, Target::Body("doc")).rule(Rule::New("doc"));
    const DESCRIPTION: &'static str =
        "Записи форми обліку товарних запасів ФОП з документів за період, без запису";
    /// A form that already has its version (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::Business];
    type Speed = SlowOnLargeData;
    type Input = DocInput;
    type Output = FilledDocument;

    fn execute(&self, input: DocInput, ctx: &ReadCtx<'_>) -> Result<FilledDocument> {
        input.fill_read(ctx, FILL_COMMAND, |mut doc| {
            if doc.doc_type != GOODS_STOCK_SHEET {
                return Err(Error::field(
                    "doc.type",
                    "Заповнити за даними обліку тут можна лише форму обліку товарних запасів",
                ));
            }
            fill_document(ctx, &mut doc)?;
            let doc = ctx.draft_recalc(doc, &[])?.0;
            module_sdk_ledger::actions::document_response(ctx, &doc).map(FilledDocument)
        })
    }
}
