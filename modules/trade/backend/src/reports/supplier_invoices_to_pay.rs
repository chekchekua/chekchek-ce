//! «Рахунки постачальників до оплати» (`trade.supplier_invoices_to_pay`): the invoices of the
//! suppliers with an amount left to pay, the earliest «Оплатити до» first. The read model is
//! [`crate::queries::supplier_invoices`]. It is a management report: the books keep the settlements
//! by the contract, whose balance stands beside the rest of the invoice.

use chrono::NaiveDate;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::params_object;
use module_sdk_ledger::typed::{
    FieldSet, Ref, ReportParams, ReportRow, ReportRowValues, ReportTotals,
};

use crate::queries::supplier_invoices::{InvoiceToPay, invoices_to_pay};

/// Report code.
pub const SUPPLIER_INVOICES_TO_PAY: &str = "trade.supplier_invoices_to_pay";

/// The title of the report and of the signal.
pub const TITLE: &str = "Рахунки постачальників до оплати";

pub struct SupplierInvoicesToPayReport;

/// The parameters: the organization and the date.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct ToPayParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: Date,
    #[field(
        label = "Лише ті, строк оплати яких настав",
        hint = "«Оплатити до» — дата звіту або раніше"
    )]
    pub due_only: bool,
}

/// The parameter of [`ToPayParams::due_only`].
pub const DUE_ONLY: &str = ToPayParams::F.due_only.name();

/// A row for one invoice. The amounts of a hryvnia invoice fill the hryvnia columns, and those of a
/// foreign currency invoice the «у валюті» columns after «Валюта».
#[derive(ReportRow, Debug, Default, Clone)]
struct ToPayRow {
    #[column(label = "Постачальник")]
    counterparty: String,
    #[column(label = "Договір")]
    contract: String,
    #[column(label = "Рахунок")]
    title: String,
    /// «Оплатити до» of the invoice, otherwise by the contract, otherwise the date of the invoice.
    #[column(label = "Оплатити до")]
    due: Option<NaiveDate>,
    #[column(label = "Днів після строку")]
    days_overdue: Option<i64>,
    #[column(label = "Валюта")]
    currency: String,
    #[column(label = "Сума рахунку у валюті", currency_of = Self::F.currency)]
    cur_total: Option<CurAmount>,
    #[column(label = "Оплачено за рахунком у валюті", currency_of = Self::F.currency)]
    cur_paid: Option<CurAmount>,
    #[column(label = "Повернення і знижки у валюті", currency_of = Self::F.currency)]
    cur_returned: Option<CurAmount>,
    #[column(label = "Отримано на підставі у валюті", currency_of = Self::F.currency)]
    cur_received: Option<CurAmount>,
    #[column(label = "Залишок до оплати у валюті", state, currency_of = Self::F.currency)]
    cur_rest: Option<CurAmount>,
    #[column(label = "Борг за договором у валюті (мінус — аванс)", state, currency_of = Self::F.currency)]
    cur_balance: Option<CurAmount>,
    #[column(label = "Сума рахунку")]
    total: Option<Amount>,
    #[column(label = "Оплачено за рахунком")]
    paid: Option<Amount>,
    /// The returns to the supplier and the price decreases of the goods of the invoice.
    #[column(label = "Повернення і знижки")]
    returned: Option<Amount>,
    #[column(label = "Отримано на підставі")]
    received: Option<Amount>,
    #[column(label = "Залишок до оплати", state)]
    rest: Option<Amount>,
    #[column(label = "Борг за договором (мінус — аванс)", state)]
    balance: Option<Amount>,
}

/// The totals: the rest of the invoices in hryvnias (amounts in different currencies are not added
/// up).
#[derive(ReportTotals, Debug, Default, Clone)]
#[totals(of = ToPayRow)]
struct ToPayTotals {
    rest: Option<Amount>,
}

impl Report for SupplierInvoicesToPayReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(SUPPLIER_INVOICES_TO_PAY, TITLE)
            .keywords(&[
                "рахунок постачальника",
                "оплата постачальнику",
                "сплатити до",
            ])
            .params(ToPayParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = ToPayParams::read(&params_object(params)?)?;
        let (org, at) = (p.org.id(), p.date);
        let names = ctx.names();
        let name = |id: Option<Id>| -> String {
            match id {
                Some(id) => names.get(&id.to_string()),
                None => String::new(),
            }
        };
        let mut result = ReportResult::new(
            TITLE,
            format!("на {}", format::date(at)),
            ToPayRow::columns(),
        );
        let mut uah = Amount::ZERO;
        for i in invoices_to_pay(ctx, &org, at, p.due_only)? {
            if i.currency.is_uah() {
                uah += i.rest;
            }
            let row = ToPayRow {
                counterparty: name(i.counterparty),
                contract: name(i.contract),
                ..row_of(&i, at)
            };
            result.rows.push(
                ReportRow::of(0, &row)
                    .cell("document", i.id)
                    .drill(ToPayRow::F.title.name(), Drill::document(i.id)),
            );
        }
        result.set_totals(&ToPayTotals { rest: Some(uah) });
        Ok(result)
    }
}

/// The row of an invoice without the names of its parties: a zero stays blank, except in the total
/// and the rest.
fn row_of(i: &InvoiceToPay, at: Date) -> ToPayRow {
    let uah = i.currency.is_uah();
    let shown = |a: Amount| (!a.is_zero()).then_some(a);
    let grn = |a: Option<Amount>| a.filter(|_| uah);
    let cur = |a: Option<Amount>| a.filter(|_| !uah).map(|a| CurAmount::new(a, i.currency));
    let overdue = (at - i.due).num_days();
    ToPayRow {
        title: format!("Рахунок № {} від {}", i.number, format::date(i.date)),
        due: Some(i.due),
        days_overdue: (overdue > 0).then_some(overdue),
        currency: i.currency.as_str().to_string(),
        cur_total: cur(Some(i.total)),
        cur_paid: cur(shown(i.paid)),
        cur_returned: cur(shown(i.returned)),
        cur_received: cur(shown(i.received)),
        cur_rest: cur(Some(i.rest)),
        cur_balance: cur(shown(i.contract_balance)),
        total: grn(Some(i.total)),
        paid: grn(shown(i.paid)),
        returned: grn(shown(i.returned)),
        received: grn(shown(i.received)),
        rest: grn(Some(i.rest)),
        balance: grn(shown(i.contract_balance)),
        ..ToPayRow::default()
    }
}
