//! The calculator `inventory.costing`. It watches `stock` and every valued register a module
//! declares (`module_sdk_ledger::stock::ValuedRegister`). It processes the costing requests of
//! documents in
//! `Moment` order per (org, place, item) by the method of the accounting policy (FIFO by batches or
//! the moving weighted average, НП(С)БО 9 п. 16), and writes the derived `stock` movements (−qty,
//! −amount) and the entries Dt `dr_account` Ct the stock account of the request. Transfers create
//! derived receipts on the target warehouse (propagation with early cutoff). A back-dated document
//! recalculates only the keys it touches: the calculator restores their state from monthly
//! checkpoints and rewrites only what changed.
//!
//! * `run.rs`: one costing run (the worklist of dirty keys, the replay, writing the diff);
//! * `recalculate.rs`: the full recalculation (`inventory.costing.recalculate`, closing step 30);
//! * `verify.rs`: checks the stored cost against a full recalculation (`inventory.costing.check`).
//!
//! The pure algorithm is [`crate::domain::costing`]. Storage access goes through the core's
//! valuation storage (`module_sdk_ledger::stock::store`) and the checkpoints
//! ([`crate::queries::costing_checkpoints`]).

mod recalculate;
mod run;
mod verify;

pub use recalculate::{RecalcSummary, recalculate};
pub use run::{CHECKPOINT_EVERY, CostingRun, KeyOrder, Mode};
pub use verify::{CostingDiff, QtyAmount, VerifyReport, verify, verify_in};

use std::sync::Arc;

use module_sdk_ledger::calc::{CalcDifference, KeptRows, verify_full};
use module_sdk_ledger::prelude::*;

use crate::domain::costing::rows::FormerRows;
use crate::domain::costing::{SOURCE, STOCK, StockKey};

/// A receipt that covers the negative stock of an earlier year corrects the cost where the issue
/// put it, Дт 902. Formerly the correction went to Дт 949 or Кт 719.
pub const EARLIER_YEAR_COVER: module_sdk_ledger::rule_start::ChangedRule =
    module_sdk_ledger::rule_start::ChangedRule {
        code: "inventory.earlier_year_cover",
        change: "собівартість товару, списаного понад залишок у минулому році, виправляє рахунок 902, а не 949 чи 719",
        given_in: &[module_sdk_ledger::rule_start::GivenIn::Result],
    };

/// The accounts of the former rule ([`EARLIER_YEAR_COVER`]) in the periods closed before the
/// update.
const FORMER_COVER_ACCOUNTS: &[&str] = &[
    module_sdk_ledger::acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
    module_sdk_ledger::acc::OTHER_OPERATING_INCOME_ITEMS.code(),
];

/// The `inventory.costing` calculator. Watches `stock`.
#[derive(Default)]
pub struct CostingCalculator {
    /// The stored rows whose form a check from scratch keeps ([`Calculator::verify`]).
    former: FormerRows,
}

impl Calculator for CostingCalculator {
    fn code(&self) -> &str {
        SOURCE
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[
                "accounting_policy",
                module_sdk_ledger::rule_start::RULE_START,
            ],
            // The warehouse and the item of a key of the stock.
            cards: &["item", "warehouse"],
            posted_cards: &["expense_item"],
            tables: &[],
            document_tables: &[],
        }
    }
    fn label(&self) -> Option<&str> {
        Some("Собівартість списання")
    }

    fn watches(&self) -> &[&str] {
        &[STOCK]
    }

    /// The valued `stock` movements and their entries on the accounts of the costing requests
    /// (stock, cost, write-down and transfer accounts chosen by the documents), and the accounts
    /// of the former cost correction of an earlier year.
    fn writes(&self) -> Writes {
        Writes {
            registers: &[STOCK],
            accounts: FORMER_COVER_ACCOUNTS,
            request_accounts: true,
            ..Writes::NOTHING
        }
    }

    /// Marks this calculator as the one that values the costing requests (FIFO / average).
    fn values_costing_requests(&self) -> bool {
        true
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        let keys: Vec<(DimKey, Moment)> = keys.iter().map(|k| (k.clone(), from)).collect();
        self.recalc_keys(tx, org, &keys)
    }

    /// The corrections of the document whose way an earlier version wrote in another form: posted
    /// again, it writes them as they were ([`CostingRun::keep_forms`]).
    fn before_repost(&self, ctx: &ReadCtx<'_>, recorder: &Id) -> Result<Option<KeptRows>> {
        let former = verify::former_rows_of(ctx, recorder)?;
        if former.is_empty() {
            return Ok(None);
        }
        let kept: KeptRows = Arc::new(former);
        Ok(Some(kept))
    }

    /// The rows are compared byte by byte ([`verify_full`]). If they differ and an earlier version
    /// wrote the way of some corrections in another form, the recalculation is made again and writes
    /// those ways as they are stored, so that only the form of a way is no difference.
    fn verify(&self, tx: &mut DerivedTx<'_, '_>, org: &Id) -> Result<Vec<CalcDifference>> {
        let found = verify_full(self, tx, org)?;
        if found.is_empty() {
            return Ok(found);
        }
        let former = verify::former_rows(&tx.read(), org)?;
        if former.is_empty() {
            return Ok(found);
        }
        verify_full(&CostingCalculator { former }, tx, org)
    }

    /// Every key is replayed from its own earliest changed moment.
    fn recalc_keys(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        keys: &[(DimKey, Moment)],
    ) -> Result<()> {
        let app = tx.app();
        let mut former = self.former.clone();
        for (line, rows) in tx.kept_before_repost::<FormerRows>().flatten() {
            former
                .entry(*line)
                .or_default()
                .extend(rows.iter().cloned());
        }
        let mut run = CostingRun::new(tx, *org, Mode::Incremental)?;
        run.keep_forms(former);
        for (key, from) in keys {
            if let Some(key) = StockKey::from_dims(app, key)? {
                run.enqueue(key, *from);
            }
        }
        run.run()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stock_key_from_dirty_dims() {
        let t = module_sdk_ledger::testing::TestApp::new();
        let app: &App = &t.app;
        let (w, i) = (Id::new(), Id::new());
        let key = DimKey {
            register: STOCK.into(),
            dims: vec![Some(w.to_string()), Some(i.to_string()), None],
        };
        assert_eq!(
            StockKey::from_dims(app, &key).unwrap(),
            Some(StockKey::new(
                module_sdk_ledger::typed::Ref::new(w),
                module_sdk_ledger::typed::Ref::new(i)
            ))
        );
        let other = DimKey {
            register: "cash".into(),
            dims: key.dims.clone(),
        };
        assert_eq!(StockKey::from_dims(app, &other).unwrap(), None);
        let partial = DimKey {
            register: STOCK.into(),
            dims: vec![Some(w.to_string()), None, None],
        };
        assert_eq!(StockKey::from_dims(app, &partial).unwrap(), None);
        let garbage = DimKey {
            register: STOCK.into(),
            dims: vec![Some("x".into()), Some("y".into())],
        };
        // An item that is not an id means a damaged database: the result is an error that names the
        // dimension, never «no key».
        let err = StockKey::from_dims(app, &garbage).unwrap_err();
        assert!(err.to_string().contains("Номенклатура"), "{err}");
    }
}
