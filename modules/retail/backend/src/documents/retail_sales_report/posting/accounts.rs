//! The accounts and the parties of the entries of a Z-report. The accounts of the money and of the
//! revenue are data (the cash desk of the store, the policy of the module), so their subconto is
//! laid by kind.

use module_sdk_ledger::analytics::resolve::slots_of;
use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kinds::{
    CashDesk, CashFlowItem, Contract, Counterparty, ExpenseItem, Item, Tax,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind, Ref};
use module_sdk_ledger::vat::balance_kind::{kind_ref, tax_invoice_scheme_kind};
use module_sdk_ledger::vat::{Kind643, liability};
use module_sdk_ledger::{acc, acc::Side};

use super::Posting;
use crate::documents::common::store_field_name;
use crate::documents::retail_agent_payment::agent_side;
use crate::documents::retail_sales_report::cash_order::{desk_account, is_prro_cash};
use crate::documents::retail_sales_report::lines::ZLine;
use crate::documents::retail_sales_report::meta::{Pay, ZReportHeader, desk_of};
use crate::model::catalogs::Store;
use crate::model::excise;
use crate::model::items::{CASH_ROUNDING_ITEM, CUSTOMER_RECEIPTS};
use crate::model::nonpayer;

/// The accounts and the parties that every entry of the report takes, read once.
pub(super) struct Accounts {
    chart: Chart,
    pub desk: Ref<CashDesk>,
    /// The account of the cash desk (301 unless its card names another).
    desk_account: String,
    /// The account of the cash in the ПРРО: 308 (Інструкція № 291, рах. 30), that of the desk for a
    /// report booked before the rule (`checkedByStoreCard`).
    prro_account: String,
    receipts: Id,
    /// «Неплатник», the retail buyer that nobody identifies.
    pub nonpayer: Id,
    pub contract: Option<Id>,
    /// The agent of «Інша форма оплати» and the contract with it.
    agent: Option<(Ref<Counterparty>, Ref<Contract>)>,
    /// The subconto of 641 with the VAT; `None` when the base has no such tax.
    vat_tax: Option<String>,
    /// The side of 641 with the retail excise of the shop; `None` in a base without the tax.
    excise: Option<Side>,
    /// The side of 643 with the VAT of a return of goods sold earlier, which waits for its adjustment:
    /// «зменшення, що чекає реєстрації РК» (рядок 10 of the VAT return, including the write-off
    /// past the term).
    pending: Side,
    /// The side of 643 with the VAT of a sale before it goes to 641 ([`liability::direct`]).
    undefined: Side,
}

/// The contract of the sales of the report: its own, or «Роздріб» of the organization.
pub(in crate::documents::retail_sales_report) fn contract_of(
    ctx: &dyn PostingReads,
    doc: &Document,
    header: &ZReportHeader,
) -> Result<Option<Ref<Contract>>> {
    Ok(match header.contract {
        Some(contract) => Some(contract),
        None => nonpayer::retail_contract(ctx, &doc.org)?.map(Ref::new),
    })
}

impl Accounts {
    pub fn read(
        ctx: &PostingCtx<'_>,
        doc: &Document,
        header: &ZReportHeader,
        store: &Store,
    ) -> Result<Accounts> {
        let vat_tax = liability::vat_tax_id(ctx)?;
        let desk = desk_of(header.cash_desk, store).ok_or_else(|| {
            Error::field(
                store_field_name(),
                format!("У магазині «{}» не вказано касу", store.name),
            )
        })?;
        let desk_account = desk_account(ctx, desk)?;
        let chart = ctx.chart()?;
        let direct = !header.checked_by_store_card || is_prro_cash(&chart, &desk_account);
        let prro_account = if direct {
            desk_account.clone()
        } else {
            acc::CASH_UAH_RRO.code().to_string()
        };
        let receipts = ctx.require_catalog_by_code(CashFlowItem::CODE, CUSTOMER_RECEIPTS)?;
        let nonpayer = nonpayer::nonpayer_id(ctx)?.ok_or_else(|| {
            Error::business("Не знайдено контрагента «Неплатник»: перезапустіть програму, щоб створити довідкові дані модуля «Роздрібна торгівля»")
        })?;
        let contract = contract_of(ctx, doc, header)?.map(|contract| contract.id());

        let excise = ctx
            .catalog_by_code(Tax::CODE, excise::TAX.code())?
            .map(|tax| excise::side(&chart, Ref::new(tax.id), store.warehouse));

        // 643 of «Неплатник» and «Роздрібна торгівля» (the consolidated tax invoices).
        let side_643 = |kind| {
            acc::TAX_LIABILITIES.with((
                Some(Ref::<Counterparty>::new(nonpayer)),
                contract.map(Ref::<Contract>::new),
                kind,
            ))
        };
        let pending = side_643(kind_ref(ctx, Kind643::PendingAdjustment)?);
        let undefined = side_643(tax_invoice_scheme_kind(ctx)?);

        Ok(Accounts {
            chart,
            desk,
            desk_account,
            prro_account,
            receipts: receipts.id,
            nonpayer,
            contract,
            agent: header.agent.zip(header.agent_contract),
            vat_tax,
            excise,
            pending,
            undefined,
        })
    }

    /// The side of 641 with the retail excise of the shop.
    pub fn retail_excise(&self) -> Result<Side> {
        self.excise.clone().ok_or_else(|| {
            Error::business("Не знайдено податок «Акцизний податок з роздрібного продажу»: перезапустіть програму, щоб створити довідкові дані модуля «Роздрібна торгівля»")
        })
    }

    /// The side of 643 with the VAT that waits for the adjustment of the tax invoice.
    pub fn vat_pending(&self) -> Side {
        self.pending.clone()
    }

    /// The entry of the liability `vat` of a sale against its revenue `from`. A retail sale is the
    /// first event, so its liability goes to 641.
    pub fn vat_liability(&self, from: Ledger, vat: Amount) -> GlEntry {
        liability::direct(
            entry(from, self.undefined.clone(), vat),
            self.vat_tax.as_deref(),
        )
    }
}

impl Posting<'_, '_> {
    /// The side of the money of a form of payment.
    pub(super) fn money_side(&self, pay: Pay) -> Result<Ledger> {
        if let (Pay::Other, Some((agent, contract))) = (pay, self.accounts.agent) {
            let account = self.policy.payment_agent_account();
            return Ok(Ledger {
                account: Account::parse(account, &self.accounts.chart)?,
                subs: agent_side(self.ctx, account, agent, contract)?,
            });
        }
        let account = match pay {
            Pay::Cash => self.accounts.prro_account.as_str(),
            Pay::Card => self.policy.card_transit_account(),
            Pay::Other => self.policy.other_payment_account(),
        };
        self.money_account(account)
    }

    /// The side of the cash desk that receives the cash of the ПРРО; `None` when the desk of the
    /// store is the cash of the ПРРО itself (its cash is handed over by separate cash orders) or the
    /// report booked its cash on the desk.
    pub(super) fn desk_side(&self) -> Result<Option<Ledger>> {
        if self.accounts.desk_account == self.accounts.prro_account {
            return Ok(None);
        }
        self.money_account(&self.accounts.desk_account).map(Some)
    }

    fn money_account(&self, account: &str) -> Result<Ledger> {
        let chart = &self.accounts.chart;
        Ok(Ledger {
            account: Account::parse(account, chart)?,
            subs: slots_of(
                chart,
                account,
                &[
                    (CashDesk::CODE, self.accounts.desk.to_string()),
                    (CashFlowItem::CODE, self.accounts.receipts.to_string()),
                ],
            ),
        })
    }

    /// The side of the revenue of a line: of services, of an own product or of goods.
    pub(super) fn revenue_side(&self, line: &ZLine) -> Result<Ledger> {
        let account = if line.service {
            self.policy.services_revenue_account()
        } else if line.own_product {
            acc::REVENUE_FINISHED_GOODS.code()
        } else {
            self.policy.revenue_account()
        };
        let chart = &self.accounts.chart;
        Ok(Ledger {
            account: Account::parse(account, chart)?,
            subs: slots_of(
                chart,
                account,
                &[(
                    Item::CODE,
                    // saturate: a row without an item (a service by name) has no item subconto
                    line.item.map(|i| i.to_string()).unwrap_or_default(),
                )],
            ),
        })
    }

    /// 719, the rounding of the cash received over the checks or not paid out in full (Постанова
    /// НБУ № 25 п. 4, 4-1). The sub-accounts are the choice of the program: the Instruction № 291
    /// names none for it.
    pub(super) fn rounding_gain(&self) -> Result<Side> {
        let item = self
            .ctx
            .require_catalog_by_code(IncomeItem::CODE, CASH_ROUNDING_ITEM)?;
        Ok(acc::OTHER_OPERATING_INCOME_ITEMS.with(Some(Ref::<IncomeItem>::new(item.id))))
    }

    /// 949, the rounding of the cash not received in full or paid out over the checks (see
    /// [`Posting::rounding_gain`]).
    pub(super) fn rounding_loss(&self) -> Result<Side> {
        self.other_expenses(CASH_ROUNDING_ITEM)
    }

    /// 949 with the expense item `code`.
    pub(super) fn other_expenses(&self, code: &str) -> Result<Side> {
        let item = self.ctx.require_catalog_by_code(ExpenseItem::CODE, code)?;
        Ok(acc::OTHER_OPERATING_EXPENSE_ITEMS.with(Some(Ref::<ExpenseItem>::new(item.id))))
    }
}

/// A side of an entry: a chart account ([`Side`]) or one read from data, with its subconto by kind.
pub(super) struct Ledger {
    account: Account,
    subs: [Option<String>; 3],
}

impl From<Side> for Ledger {
    fn from(side: Side) -> Ledger {
        Ledger {
            account: side.account().clone(),
            subs: side.subs().clone(),
        }
    }
}

/// The entry Дт `dr` Кт `cr` of `amount`.
pub(super) fn entry(dr: impl Into<Ledger>, cr: impl Into<Ledger>, amount: Amount) -> GlEntry {
    let (dr, cr) = (dr.into(), cr.into());
    let mut entry = GlEntry::between(dr.account, cr.account, amount);
    entry.dr_sub = dr.subs;
    entry.cr_sub = cr.subs;
    entry
}
