//! The metadata of «Авансовий звіт»: the type, its rules and the fields of its structures
//! ([`super::model`]: the accountable person, the trip and its per diem, the table of the
//! expenses).

use crate::documents::{BANK_PAYMENT, CASH_EXPENSE};
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::kinds::{Division, ExpenseItem, Item};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind;

use super::model::{AdvanceReportHeader, AdvanceReportKind, AdvanceReportTables};

/// The fields and the table of the report.
pub(super) fn meta() -> DocumentTypeMeta {
    DocumentTypeMeta::of(AdvanceReportKind::CODE, "Авансовий звіт", "Авансові звіти")
.total_labels(&[("expenses", "Витрати"), total_labels::VAT, ("perDiem", "Добові"), ("excessPerDiem", "Добові понад норму"), total_labels::TOTAL, ("issued", "Видано під звіт"), ("remainder", "Залишок до повернення"), ("overspent", "Перевитрата")]).moves(&["stock", "settlements", "vat_events", "accountable"])
        // The report of an advance in a currency counts the expenses in it, but its totals are the
        // hryvnias of the form (Наказ № 841) and of the entries.
        .hryvnia_only()
        .capability(Cap::AdvanceReport)
        .number_prefix("АЗ-")
        .based_on(&[CASH_EXPENSE.code, BANK_PAYMENT.code])
        // The issue of money only fills in the accountable person.
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        // The issue only fills in the employee. Account 372 is kept per employee and by date, so a
        // report before the issue is an overspending that the issue reimburses (Положення № 148
        // розд. II).
        .base_date(BaseDate::may_precede("the issue of money only fills the accountable person: the settlement of 372 is kept by the employee on dates, a report before the issue is an overspending the issue reimburses"))
        // The issue only fills in the accountable person. The settlement of 372 is tracked by the
        // report's employee and its own rows, and the issue is not read.
        .base_side_none("the issue of money only fills the accountable person; the settlement of 372 is booked by the employee of the report and its rows, nothing reads the issue")
        .printable()
        .header_of::<AdvanceReportHeader>()
        .tables_of::<AdvanceReportTables>()
}

/// «Адреса витрат» of a row of «Витрати»: the account (a leaf), the item of expenses and the
/// division. The product of 23 is the item of the row («Номенклатура»), as for a stock account.
pub(super) fn expense_address(f: FieldMeta) -> FieldMeta {
    address(f, "рахунок {value} має субрахунки — оберіть субрахунок")
}

/// «Адреса витрат» of the per diem: the account (a leaf; 92 by default), the item of expenses
/// («Добові» by default), the division and the product.
pub(super) fn per_diem_address(f: FieldMeta) -> FieldMeta {
    address(f, "Рахунок {value} має субрахунки — оберіть субрахунок")
        .derived_part(
            super::PER_DIEM_ITEM_RULE,
            &format!("analytics.{}", ExpenseItem::CODE),
            &["perDiemExpense"],
        )
        .address_part::<Item>("Продукція", |p| p)
}

fn address(f: FieldMeta, not_leaf: &str) -> FieldMeta {
    f.address_account(|a| {
        a.choice(
            ChoiceParam::value(module_sdk_ledger::meta::LEAF_PARAM, json!(true)).message(not_leaf),
        )
    })
    .address_part::<ExpenseItem>("Стаття витрат", |p| p)
    .address_part::<Division>("Підрозділ", |p| {
        p.hint("Лише для рахунків, що ведуть підрозділ: 23, 24, 91")
    })
}
