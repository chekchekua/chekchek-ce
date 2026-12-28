//! «Розрахунок фінансових витрат, включених до вартості активу»
//! (`finance.interest_capitalization_note`): the default print form of «Капіталізація фінансових
//! витрат» — the loan, the object, the days, the interest and what goes into the cost.

use module_sdk_ledger::kernel;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::interest_capitalization::{CapitalizationHeader, InterestCapitalization};
use crate::model::draft::or_zero;
use crate::print::capital::{CapitalForm, source};
use crate::print::common::or_blank;

/// Code of the form.
pub const INTEREST_CAPITALIZATION_PRINT: &str = "finance.interest_capitalization_note";

const TITLE: &str = "Розрахунок фінансових витрат, включених до вартості активу";

pub struct InterestCapitalizationNote;

impl PrintForm for InterestCapitalizationNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(INTEREST_CAPITALIZATION_PRINT, TITLE)
            .document(InterestCapitalization::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "розрахунок друкується з документа «Капіталізація фінансових витрат»",
            ));
        };
        let h = CapitalizationHeader::read_draft(&doc.header).strict()?;
        let names = ctx.names();
        let money = |a: Option<Amount>| or_blank(a.map(format::amount));
        let date = |d: Option<Date>| or_blank(d.map(kernel::format_date_ua));
        source(
            ctx,
            doc,
            CapitalForm {
                title: TITLE,
                info: vec![
                    ("Договір позики", names.get(&or_blank(h.contract))),
                    (
                        "Кваліфікаційний актив",
                        names.get(&or_blank(h.qualifying_asset)),
                    ),
                    ("Капіталізовано з", date(h.date_from)),
                    ("по", date(h.date_to)),
                    ("Відсотки за ці дні", money(h.interest)),
                    ("Дохід від розміщення позики", money(h.investment_income)),
                ],
                rows: Value::Null,
                total: or_zero(h.capitalized),
                note: "Відсотки за позикою, взятою на створення кваліфікаційного активу, включено до його вартості (НП(С)БО 31 п. 4, 6).",
                from: None,
            },
        )
    }
}
