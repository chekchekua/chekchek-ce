//! Documents of the module: one folder per document type with its print forms.

pub mod fop_declaration;
pub mod fop_esv_base;
pub mod fop_goods_stock_sheet;
pub mod fop_income_entry;
pub mod fop_opening;
pub mod fop_tax_holiday;
pub mod fop_tax_status;

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::caps::refs;

use crate::extensions::hire::StaffLimitWarning;
use crate::extensions::money_receipts::{IncomeLimitWarning, OutsideRegisterWarning};
use crate::extensions::supplier_payment::PurposeOfSupplierPayment;
use crate::extensions::vat_payment::VatPaymentMonth;

pub use fop_declaration::{DeclarationDoc, fill_document};
pub use fop_esv_base::EsvBaseDoc;
pub use fop_income_entry::IncomeEntryDoc;
pub use fop_opening::OpeningDoc;
pub use fop_tax_holiday::TaxHolidayDoc;

use module_sdk_ledger::ports::{SupplierPaymentBank, SupplierPaymentCash};
use module_sdk_ledger::typed::Kind;

pub const TAX_STATUS: &str = fop_tax_status::TAX_STATUS;
pub const INCOME_ENTRY: &str = fop_income_entry::IncomeEntry::CODE;
/// «Вступні дані єдиного податку»: the income and the declared tax of the year before the start of
/// accounting in the program.
pub const OPENING: &str = fop_opening::Opening::CODE;
pub const TAX_HOLIDAY: &str = fop_tax_holiday::TaxHoliday::CODE;
pub const GOODS_STOCK_SHEET: &str = fop_goods_stock_sheet::GoodsStockSheet::CODE;
pub const ESV_BASE: &str = fop_esv_base::EsvBase::CODE;
/// «Декларація платника єдиного податку — ФОП» (F0103309 / F0103407).
pub const FOP_DECLARATION: &str = "fop.declaration";
/// «Декларація платника єдиного податку третьої групи (юридичної особи)» (J0103509): the same
/// document type as [`FOP_DECLARATION`] for a legal entity ([`DeclarationDoc`] `legal: true`).
pub const LEGAL_DECLARATION: &str = "fop.single_tax_legal_declaration";

/// The stored rows of a table part (empty if there are none) as rows, for code that rewrites some
/// of them and keeps the keys of other modules or old documents.
pub(crate) fn stored_rows<T>(
    doc: &module_sdk_ledger::Document,
    table: module_sdk_ledger::typed::TableId<T, impl Sized>,
) -> &[module_sdk_ledger::Row] {
    let name = table.name();
    // saturate: a draft without the table has no rows
    doc.tables.get(name).map_or(&[], Vec::as_slice)
}

/// Writes a flag even when it is `false`, as the stored document bodies have it (typed writing
/// omits a blank flag).
pub(crate) fn put_flag(
    row: &mut module_sdk_ledger::Row,
    field: module_sdk_ledger::typed::FieldId<bool, impl Sized>,
    v: bool,
) {
    row.insert(field.name().to_string(), serde_json::Value::Bool(v));
}

/// Registers the document types, each with its print forms, in the order of the menu.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    fop_income_entry::register(m);
    fop_opening::register(m);
    fop_tax_holiday::register(m);
    fop_esv_base::register(m);
    fop_declaration::register(m);
    fop_goods_stock_sheet::register(m);
    // A receipt of money that brings the income over the limit of the group, or close to it: the
    // warning shows with the receipt itself, not only on the panel.
    m.extend::<IncomeLimitWarning<refs::MoneyReceiptBank>>()
        .extend::<IncomeLimitWarning<refs::MoneyReceiptCash>>();
    // The income of a 3rd group FOP from an activity outside the register has its own rate, and the
    // transition is mandatory (пп. 7 пп. 298.2.3 ПКУ); a manual record of the book warns through
    // its own type (`fop.income_entry`).
    m.extend::<OutsideRegisterWarning<refs::MoneyReceiptBank>>()
        .extend::<OutsideRegisterWarning<refs::MoneyReceiptCash>>();
    m.extend::<StaffLimitWarning>();
    // Adds the single tax payer's part to the core's «Податковий статус».
    m.extend::<PurposeOfSupplierPayment<SupplierPaymentBank>>()
        .extend::<PurposeOfSupplierPayment<SupplierPaymentCash>>();
    m.extend::<VatPaymentMonth>();
    m.extend::<crate::extensions::tax_status::FopStatusPart>();
    m.extend::<crate::extensions::tax_card::FopTaxCard>();
}
