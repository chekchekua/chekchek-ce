//! The provider of the port `module_sdk_ledger::ports::ServiceIncome`: the income of the service
//! rows (the module `rows`) and the services sold with the income on 713 «Дохід від операційної
//! оренди активів» or 719 «Інші доходи від операційної діяльності». The entries on these accounts
//! give the sales, and the account of every row is found as the posting finds it ([`Resolver`]).

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::gl::EntryQuery;
use module_sdk_ledger::ports::{CostObjectKey, ServiceIncome, ServiceIncomeRow};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Currencies, TypedRow, doc_in};

use crate::documents::codes::{SALES_ADJUSTMENT, SALES_INVOICE};
use crate::documents::common::{SERVICES, split_of};
use crate::documents::model::SaleServiceRow;
use crate::documents::sales_adjustment::model::AdjustmentServiceRow;
use crate::documents::sales_invoice::SalesInvoice;
use crate::model::items::Resolver;

mod rows;

/// [`ServiceIncome`] over «Реалізація товарів і послуг».
pub struct SoldServices;

impl ServiceIncome for SoldServices {
    fn on_other_income(&self, ctx: &dyn PostingReads, org: &Id, to: Date) -> Result<BTreeSet<Id>> {
        let mut sales = BTreeSet::new();
        for account in [
            acc::OPERATING_LEASE_INCOME,
            acc::OTHER_OPERATING_INCOME_ITEMS,
        ] {
            let entries = ctx.gl_entries(&EntryQuery {
                org: Some(*org),
                to: Some(to),
                dr: Some(acc::CUSTOMERS.to_string()),
                cr: Some(account.to_string()),
                ..Default::default()
            })?;
            sales.extend(entries.iter().map(|e| e.recorder_id));
        }

        let mut out = BTreeSet::new();
        for sale in sales {
            if let Some(doc) = ctx.document_opt(&sale)?
                && doc.doc_type == SALES_INVOICE
            {
                named(ctx, doc, &mut out)?;
            }
        }
        Ok(out)
    }

    fn rows(
        &self,
        ctx: &dyn PostingReads,
        org: &Id,
        from: Date,
        to: Date,
        only: Option<&BTreeSet<CostObjectKey>>,
    ) -> Result<Vec<ServiceIncomeRow>> {
        rows::rows(ctx, org, from, to, only)
    }

    fn names_account(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        document: &Id,
        account: &str,
    ) -> Result<bool> {
        let Some(doc) = ctx.document_opt(document)? else {
            return Ok(false);
        };
        let sale = doc.doc_type == SALES_INVOICE;
        if !sale && doc.doc_type != SALES_ADJUSTMENT {
            return Ok(false);
        }
        for row in doc.rows(SERVICES) {
            let named = if sale {
                row.read(SaleServiceRow::F.revenue_account)?
            } else {
                row.read(AdjustmentServiceRow::F.revenue_account)?
            };
            if named.is_some_and(|a| a.code() == account) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Adds what the service rows of the sale `doc` with the income outside 70 name.
fn named(ctx: &dyn PostingReads, doc: Document, out: &mut BTreeSet<Id>) -> Result<()> {
    let split = doc
        .rows(SERVICES)
        .iter()
        .map(split_of)
        .collect::<Result<Vec<_>>>()?;
    let policy = ctx.policy(&doc.org, doc.date)?;
    let sale = doc_in::<SalesInvoice>(doc, &Currencies::of(ctx))?;
    let contract = sale.header.contract.id();
    let accounts = Resolver::new(ctx, policy)?.under_contract(ctx, &contract, sale.doc.date)?;

    for (row, split) in sale.tables.services.iter().zip(&split) {
        let row: &SaleServiceRow = row;
        let item = row.item.id();
        let account = accounts
            .accounts(ctx, &item)?
            .with_revenue(row.revenue_account.as_ref());
        if account.sales_revenue() {
            continue;
        }

        out.insert(item);
        let parts = split
            .iter()
            .flat_map(|s| s.parts.iter().map(|p| p.place.analytics()));
        for values in row
            .analytics
            .iter()
            .chain(&sale.header.analytics)
            .chain(parts)
        {
            out.extend(values.iter().map(|(_, id)| *id));
        }
    }
    Ok(())
}

/// Provides the port.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<dyn ServiceIncome>(SoldServices);
}
