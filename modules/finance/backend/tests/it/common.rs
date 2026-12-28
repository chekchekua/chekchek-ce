//! The application of the tests: the finance module with stand-ins for its neighbours. The money
//! documents are the test types [`LOAN_IN`] and [`LOAN_OUT`]: they post what the port
//! `DebtSettlement` answers, with 401 in place of the money account.

use mod_finance::FinanceModule;
use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::{CurAmount, FxRate};
use module_sdk_ledger::ports::{
    AssetDisposalRequest, AssetDisposals, DebtSettlement, DisposedAsset, FinanceOperation,
    SettlementRequest,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::testing::{FnDocument, TestApp};

/// A receipt of a loan.
pub const LOAN_IN: &str = "test.loan_in";
/// A repayment of a loan received.
pub const LOAN_OUT: &str = "test.loan_out";

/// The provider the module requires; no test returns a leased object.
struct NoDisposals;

impl AssetDisposals for NoDisposals {
    fn in_use(
        &self,
        _: &dyn module_sdk_ledger::BoundedReads,
        _: &Id,
        _: module_sdk_ledger::typed::Ref<module_sdk_ledger::assets::FixedAsset>,
        _: MomentBound,
    ) -> Result<bool> {
        Ok(false)
    }

    fn dispose(
        &self,
        _: &PostingCtx<'_>,
        _: &Document,
        _: &mut MovementSet,
        _: &AssetDisposalRequest,
        _: &str,
    ) -> Result<DisposedAsset> {
        Err(Error::internal("the tests dispose of no assets"))
    }
}

/// A money document of the operation `op`.
fn payment(code: &'static str, op: FinanceOperation) -> FnDocument {
    let meta = DocumentTypeMeta::new(code, "Платіж", "Платежі", "test")
        .field(FieldMeta::reference("contract", "Договір", "contract").required())
        .field(FieldMeta::amount("amount", "Сума").required());
    FnDocument::new(meta, move |ctx, doc| settled(ctx, doc, op))
}

/// The entries and the movements of the payment as the port splits it.
fn settled(ctx: &PostingCtx<'_>, doc: &Document, op: FinanceOperation) -> Result<MovementSet> {
    let service = ctx
        .port::<dyn DebtSettlement>()
        .expect("the port of the finance module");
    let request = SettlementRequest {
        doc,
        bound: ctx.at(),
        operation: Some(op),
        contract: doc.header.req_id("contract", "Договір")?,
        amount: CurAmount::uah(doc.header.get_amount("amount")?),
        rate: FxRate::uah(),
        nature: module_sdk_ledger::cash::MoneyNature::Loan,
    };
    let settlement = service
        .settle(ctx, &request)?
        .expect("a contract with financial terms");

    let mut set = MovementSet::new();
    for entry in settlement.entries {
        set.entry(entry);
    }
    let money = acc::SHARE_CAPITAL.code();
    for leg in settlement.legs {
        let entry = if op == FinanceOperation::Loan {
            GlEntry::new(money, &leg.account, leg.money.uah()).cr_subs(leg.subs)
        } else {
            GlEntry::new(&leg.account, money, leg.money.uah()).dr_subs(leg.subs)
        };
        set.entry(entry);
    }
    for movement in settlement.movements {
        set.movement(movement);
    }
    Ok(set)
}

pub fn app() -> TestApp {
    TestApp::builder()
        .configure(|m| {
            m.contribute::<dyn AssetDisposals>(NoDisposals);
            m.document(payment(LOAN_IN, FinanceOperation::Loan));
            m.document(payment(LOAN_OUT, FinanceOperation::LoanRepayment));
        })
        .module(FinanceModule)
        .build()
}

/// The expected entries: (debit, credit, amount).
pub fn entries(rows: &[(&str, &str, &str)]) -> Vec<(String, String, Amount)> {
    rows.iter()
        .map(|(dr, cr, a)| {
            (
                dr.to_string(),
                cr.to_string(),
                module_sdk_ledger::testing::amount(a),
            )
        })
        .collect()
}
