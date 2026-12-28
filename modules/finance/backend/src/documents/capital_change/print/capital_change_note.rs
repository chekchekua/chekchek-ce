//! «Бухгалтерська довідка про зміну статутного капіталу» (`finance.capital_change_note`): the default
//! print form of «Зміна статутного капіталу». The primary document of the change itself is the
//! decision of the participants, which the note names.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{
    data,
    data::{Col, Table},
    format,
};
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::capital_change::{
    CapitalChangeDoc, ChangeHeader, ChangeTables, ChangeTotals,
};
use crate::model::draft::or_zero;
use crate::print::capital::{CapitalForm, source};
use crate::print::common::or_blank;

/// Code of the form.
pub const CAPITAL_CHANGE_PRINT: &str = "finance.capital_change_note";

const TITLE: &str = "Бухгалтерська довідка про зміну статутного капіталу";

pub struct CapitalChangeNote;

impl PrintForm for CapitalChangeNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(CAPITAL_CHANGE_PRINT, TITLE)
            .document(CapitalChangeDoc::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "довідка друкується з документа «Зміна статутного капіталу»",
            ));
        };
        let h = ChangeHeader::read_draft(&doc.header).strict()?;
        let total = or_zero(ChangeTotals::read_draft(&doc.totals).strict()?.total);

        let names = ctx.names();
        let mut t = Table::new(vec![
            Col::center("№"),
            Col::text("Учасник", 4),
            Col::number("Сума"),
        ]);
        let rows = doc.table_draft(ChangeTables::F.participants).strict()?;
        for (i, r) in rows.iter().enumerate() {
            t.row(vec![
                (i + 1).to_string(),
                names.get(&or_blank(r.counterparty)),
                or_blank(r.amount.map(format::amount)),
            ]);
        }
        t.bold_row(vec![String::new(), "Разом".into(), format::amount(total)]);
        t.fit_width(data::PORTRAIT_WIDTH_MM);

        source(
            ctx,
            doc,
            CapitalForm {
                title: TITLE,
                info: vec![
                    ("Вид операції", or_blank(h.operation.map(|o| o.label()))),
                    ("Рішення учасників", or_blank(h.decision)),
                    ("Дата державної реєстрації", format::date_long(doc.date)),
                ],
                rows: t.to_json(),
                total,
                note: "Сальдо рахунку 401 дорівнює статутному капіталу, зареєстрованому в Єдиному державному реєстрі.",
                from: None,
            },
        )
    }
}
