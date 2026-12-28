//! Calculators of the module: `fop.income` keeps the income book, `fop.commission_income` tells it
//! the income from a commission agent that no movement of money shows, `fop.agent_money` tells it
//! whose the money of the buyers of an agent is, `fop.tax_transition` tells it what the debts and the
//! advances from before the single tax change, `fop.supplier_expense` books the payments to suppliers of an entrepreneur on the general system; `fop.goods_cost` follows the
//! goods paid for, sold and used, and `fop.goods_expense` books them.

pub mod agent_money;
pub mod commission_income;
pub mod fop_income;
pub mod goods_cost;
pub mod goods_expense;
pub mod supplier_expense;
pub mod tax_transition;

use module_sdk_ledger::extension::RegisterKey;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::register::StockRecord;

use crate::registers::fop_expense::ExpenseRecord;
use crate::registers::fop_income::IncomeRecord;
use crate::registers::fop_income_src::IncomeSrcRecord;
use crate::registers::goods_cost::GoodsCostRecord;

/// Registers the calculators and the registers they write on behalf of the documents of other
/// modules. The income book and the paid expenses are on every document that moves money, that is,
/// the recorders of the core register `money_nature`, which the calculator follows (money
/// documents, a Z-report, a manual operation, a salary payout …).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.calculator(commission_income::CommissionIncomeCalculator);
    m.calculator(agent_money::AgentMoneyCalculator);
    m.calculator(tax_transition::TaxTransitionCalculator);
    m.calculator(fop_income::IncomeCalculator);
    m.calculator(supplier_expense::SupplierExpenseCalculator);
    m.calculator(goods_cost::GoodsCostCalculator);
    m.calculator(goods_expense::GoodsExpenseCalculator);
    m.moves_with(
        RegisterKey::of::<module_sdk_ledger::cash::NatureRecord>(),
        &[
            RegisterKey::of::<IncomeRecord>(),
            RegisterKey::of::<ExpenseRecord>(),
        ],
    );
    // The income from a commission agent — on the documents that settle its debt; an expense paid
    // in advance — on the receipt of the goods.
    m.moves_with(
        RegisterKey::of::<module_sdk_ledger::settlements::SettlementRecord>(),
        &[
            RegisterKey::of::<IncomeSrcRecord>(),
            RegisterKey::of::<IncomeRecord>(),
            RegisterKey::of::<ExpenseRecord>(),
            RegisterKey::of::<GoodsCostRecord>(),
        ],
    );
    // The goods sold or used without a debt of a buyer.
    m.moves_with(
        RegisterKey::of::<StockRecord>(),
        &[
            RegisterKey::of::<ExpenseRecord>(),
            RegisterKey::of::<GoodsCostRecord>(),
        ],
    );
}
