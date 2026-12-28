//! `payroll.insured_register`: «Розподіл страхового платежу за застрахованими особами» for the
//! document `payroll.staff_insurance`: a statement of the accounting department with the details of
//! ч. 2 ст. 9 Закону № 996-XIV — the insurer, the contract, the term and the share of each person.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet as _, Kind as _};

use crate::domain::text::OrBlank;
use crate::payroll::documents::staff_insurance::{INSURED, StaffInsurance, StaffInsuranceHeader};
use crate::payroll::print::common::OrderData;
use crate::print::common::expect_document;

const TITLE: &str = "Розподіл страхового платежу за застрахованими особами";

/// The basis under the total.
const NOTE: &str = "ПКУ пп. 164.2.16: страхові платежі роботодавця за договорами добровільного медичного страхування — дохід застрахованої особи в місяці сплати; не оподатковується частина в межах 30 % нарахованої зарплати працівника або винагороди гіг-спеціаліста.";

/// Form `payroll.insured_register`.
pub struct InsuredRegister;

impl PrintForm for InsuredRegister {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new("payroll.insured_register", TITLE)
            .document(StaffInsurance::CODE)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let doc = expect_document(input, TITLE)?;
        let h = StaffInsuranceHeader::read_draft(&doc.header).strict()?;

        let mut d = OrderData::new(TITLE, false);
        d.head = false;
        let insurer = match h.counterparty {
            Some(c) => ctx.catalog_item(&c.id())?.name,
            None => String::new(),
        };
        d.line("Страховик", insurer, None);
        d.line("Договір страхування", h.policy.or_blank(), None);
        let day = |v: Option<Date>| v.map(format::date).or_blank();
        d.line(
            "Строк страхування",
            format!("з {} по {}", day(h.period_from), day(h.period_to)),
            None,
        );

        for row in doc.table_draft(INSURED).strict()? {
            let name = match row.employee {
                Some(e) => ctx.catalog_item(&e.id())?.name,
                None => String::new(),
            };
            d.line(&name, row.amount.map(format::amount).or_blank(), None);
        }
        d.line(
            "Разом страховий платіж, грн",
            h.amount.map(format::amount).or_blank(),
            Some(NOTE),
        );
        d.words = h.amount.map(words::words_uah).or_blank();
        d.words_label = "Страховий платіж";
        d.build(ctx, doc)
    }
}
