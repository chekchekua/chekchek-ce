//! `payroll.burial_aid_form`: «Розрахунок допомоги на поховання» for the document
//! `payroll.burial_aid`: a primary document with the details of ч. 2 ст. 9 Закону № 996-XIV — the
//! persons, the sum, the taxes of the excess and the signatures.

use module_sdk_ledger::kernel::SignatoryName;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{data, format, words};
use module_sdk_ledger::typed::{FieldSet as _, Kind as _};
use serde_json::json;

use crate::domain::text::OrBlank;
use crate::hr::Employee;
use crate::payroll::documents::burial_aid::{BurialAid, BurialAidHeader};
use crate::payroll::print::common::OrderData;
use crate::print::common::expect_document;

const TITLE: &str = "Розрахунок допомоги на поховання";

/// Form `payroll.burial_aid_form`.
pub struct BurialAidForm;

impl PrintForm for BurialAidForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new("payroll.burial_aid_form", TITLE)
            .document(BurialAid::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let h = BurialAidHeader::read_draft(&doc.header).strict()?;

        let mut d = OrderData::new(TITLE, false);
        let deceased = match h.employee {
            Some(e) => Employee::load(ctx, &e.id())?.name,
            None => String::new(),
        };
        let recipient = match h.counterparty {
            Some(c) => ctx.catalog_item(&c.id())?.name,
            None => String::new(),
        };
        d.line("Померлий працівник", deceased, None);
        d.line("Отримувач допомоги", recipient, None);
        d.line("Підстава", h.basis.or_blank(), None);
        let money = |v: Option<Amount>| v.map(format::amount).or_blank();
        d.line("Сума допомоги, грн", money(h.amount), None);
        d.line(
            "Не оподатковується, грн",
            money(h.exempt),
            Some(
                "подвійний граничний дохід для податкової соціальної пільги (пп. 165.1.22 «б» ПКУ)",
            ),
        );
        d.line("ПДФО з перевищення, грн", money(h.pdfo), None);
        d.line(
            "Військовий збір з перевищення, грн",
            money(h.military_levy),
            None,
        );
        d.line("До виплати, грн", money(h.net), None);
        d.words = h.net.map(words::words_uah).or_blank();
        d.words_label = "До виплати";

        // Without the block of the orders: it has the employee's acknowledgement.
        let org = ctx.organization(&doc.org, doc.date)?;
        d.head = false;
        d.signatures = json!([
            data::head_signature("Керівник", &org),
            data::signature("Розрахунок склав", "Бухгалтер", &SignatoryName::BLANK),
            data::accountant_signature("Перевірив", &org),
        ]);
        d.build(ctx, doc)
    }
}
