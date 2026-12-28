//! Metadata of «Звіт виробництва»: the structures of [`super::model`], the fill command, the
//! sum of the lines, the basis.

use module_sdk_ledger::prelude::*;

use super::model::{
    BackflushLine, ProductLine, ProductionOutputHeader, ProductionOutputTables,
    ProductionOutputTotals,
};
use super::{MATERIALS, PRODUCTION_OUTPUT, PRODUCTS};
use crate::documents::production_order::ProductionOrder;
use crate::registers::{IssueRecord, OutputRecord};

/// The metadata of the document type (`DocumentType::meta`).
pub(super) fn meta() -> DocumentTypeMeta {
    DocumentTypeMeta::of(
        PRODUCTION_OUTPUT,
        "Звіт виробництва (випуск продукції)",
        "Звіти виробництва",
)
.total_labels(&[module_sdk_ledger::meta::total_labels::TOTAL]).moves(&[module_sdk_ledger::stock::STOCK, OutputRecord::CODE, IssueRecord::CODE, module_sdk_ledger::vat::VAT_EVENTS])
    .number_prefix("ВП-")
    // The planned value of the output is the sum of its lines
    // (`engine.document_lines_equal_totals`).
    .lines_total(
        ProductionOutputTotals::F.total.name(),
        PRODUCTS.name(),
        ProductLine::F.planned_amount.name(),
    )
    // The materials written off by the norms of a posted report cost what their entries say; the
    // report total is its output, so the column has no total.
    .cost_column_untotalled(
        MATERIALS.name(),
        BackflushLine::F.amount_estimate.name(),
        module_sdk_ledger::stock::COSTING,
    )
    .based_on_type::<ProductionOrder>()
    // A production order is a plan and accrues nothing that the output would spend.
    .base_date(BaseDate::may_precede("a production order is a plan and accrues nothing: the output is booked by the division and the products on its own date, the order is its analytics"))
    // The order only fills the field «Виробниче замовлення» (`order`), the division and the
    // products; the posting reads that field.
    .base_side_none("the production order only fills the field «Виробниче замовлення», the division and the products; the posting reads that field")
    // The production order names no deal.
    .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
    .command(
        DocumentCommand::new(crate::usecases::FILL_BY_SPEC, "Заповнити матеріали за нормами")
            .hint("Таблиця «Списано матеріалів за нормами» = норми специфікацій × випуск (для списання матеріалів у цьому ж документі)")
            .needs(&[ProductionOutputHeader::F.division.name()]),
    )
    // BAS «Заповнити → Зворотні відходи за специфікаціями»: only the waste, without the backflush
    .command(
        DocumentCommand::new(crate::usecases::FILL_WASTE, "Заповнити відходи за специфікаціями")
            .hint("Таблиця «Зворотні відходи» = норми відходів специфікацій × випуск, за ціною можливого використання; списання матеріалів не змінюється"),
    )
    // Semantic groups: the division, the warehouse and the shift have no group (the generic print
    // form follows the order of the fields, so they keep it)
    .header_of::<ProductionOutputHeader>()
    .tables_of::<ProductionOutputTables>()
}
