//! «Розрахунок вартості частки учасника» (`finance.participant_exit_note`): the default print form of
//! «Вихід учасника» — the nominal value, the part paid in, the value of the stake and what is paid out.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::typed::{FieldSet, Kind};

use crate::documents::participant_exit::{ExitHeader, ParticipantExit};
use crate::model::draft::or_zero;
use crate::print::capital::{CapitalForm, source};
use crate::print::common::or_blank;

/// Code of the form.
pub const PARTICIPANT_EXIT_PRINT: &str = "finance.participant_exit_note";

const TITLE: &str = "Розрахунок вартості частки учасника";

pub struct ParticipantExitNote;

impl PrintForm for ParticipantExitNote {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(PARTICIPANT_EXIT_PRINT, TITLE)
            .document(ParticipantExit::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "розрахунок друкується з документа «Вихід учасника»",
            ));
        };
        let h = ExitHeader::read_draft(&doc.header).strict()?;
        let money = |a: Option<Amount>| or_blank(a.map(format::amount));
        source(
            ctx,
            doc,
            CapitalForm {
                title: TITLE,
                info: vec![
                    ("Учасник", ctx.names().get(&or_blank(h.counterparty))),
                    ("Підстава", or_blank(h.basis)),
                    ("Номінальна вартість частки", money(h.nominal)),
                    ("З неї не внесено", money(h.unpaid)),
                    ("Вартість частки", money(h.share_value)),
                    ("До виплати", money(h.to_pay)),
                    (
                        "Статутний капітал після виходу",
                        money(h.registered_capital),
                    ),
                ],
                rows: Value::Null,
                total: or_zero(h.to_pay),
                note: "Частка виплачується пропорційно до внесеної частини вкладу (Закон № 2275-VIII ст. 24 ч. 10). Податок з інвестиційного прибутку фізична особа — резидент декларує самостійно (пп. 170.2.2, 170.2.9 ПКУ).",
                from: None,
            },
        )
    }
}
