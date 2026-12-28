//! Where the module appears in the client's sections: its documents and its report in «Склад»,
//! after the warehouse documents and reports (the numbers set the order inside a group).

use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::{ModuleBuilder, Placement};

use crate::documents::codes::{
    AgentStockWriteoff, CommittentReport, ConsignmentReport, ConsignmentReturn,
    ConsignmentTransfer, GoodsReceipt, GoodsReturn, GoodsSale, ProcessingReceipt, ProcessingReturn,
    ProcessingTransfer, TollingReceipt, TollingReport,
};
use crate::model::SECTION;
use crate::reports::agent_stock_balance::AgentStockBalance;

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    let doc = |o: u32| Placement::new(SECTION, "documents", o);
    for (item, placement) in [
        (ItemRef::of::<ConsignmentTransfer>(), doc(60)),
        (ItemRef::of::<ConsignmentReport>(), doc(61)),
        (ItemRef::of::<ConsignmentReturn>(), doc(62)),
        (ItemRef::of::<ProcessingTransfer>(), doc(63)),
        (ItemRef::of::<ProcessingReceipt>(), doc(64)),
        (ItemRef::of::<ProcessingReturn>(), doc(65)),
        (ItemRef::of::<AgentStockWriteoff>(), doc(66)),
        (ItemRef::of::<TollingReceipt>(), doc(67)),
        (ItemRef::of::<TollingReport>(), doc(68)),
        (ItemRef::of::<GoodsReceipt>(), doc(69)),
        (ItemRef::of::<GoodsSale>(), doc(70)),
        (ItemRef::of::<CommittentReport>(), doc(71)),
        (ItemRef::of::<GoodsReturn>(), doc(72)),
        (
            ItemRef::report(AgentStockBalance::CODE),
            Placement::new(SECTION, "reports", 40),
        ),
    ] {
        m.menu(Menu::place(item, placement));
    }
}

#[cfg(test)]
mod tests {
    use crate::ConsignmentModule;

    #[test]
    fn every_type_of_the_module_has_a_place_in_the_menu() {
        let app = module_sdk_ledger::testing::TestApp::builder()
            .module(ConsignmentModule)
            .configure(|m| {
                // Stubs the valuation provider that the module requires, because the module is here
                // alone.
                m.contribute::<dyn module_sdk_ledger::stock::CostingProvider>(NoCosting);
            })
            .build();
        assert!(
            app.app.unplaced_types().is_empty(),
            "{:?}",
            app.app.unplaced_types()
        );
    }

    struct NoCosting;

    impl module_sdk_ledger::stock::CostingProvider for NoCosting {
        fn preview_issues(
            &self,
            _ctx: &dyn module_sdk_ledger::BoundedReads,
            _org: &module_sdk_ledger::kernel::Id,
            _at: module_sdk_ledger::kernel::Moment,
            lines: &[(
                module_sdk_ledger::stock::StockKey,
                module_sdk_ledger::kernel::Qty,
            )],
            _exclude: Option<&module_sdk_ledger::typed::AnyDocRef>,
        ) -> module_sdk_ledger::Result<Vec<module_sdk_ledger::kernel::Amount>> {
            Ok(vec![module_sdk_ledger::kernel::Amount::ZERO; lines.len()])
        }
    }
}
