//! What «Авансовий звіт» posts: the expenses as Дт рахунок рядка Кт 372 on the amount without VAT;
//! a payment to a supplier split by the `settlements` balance (Дт 631 / 371); the input VAT (Дт 644
//! Кт 372 and a `vat_events` event); the stock received on 281 / 20x; the per diem; and the expense
//! of the report total in the `accountable` register.

use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::kernel;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use chrono::Datelike;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, LineRef};
use module_sdk_ledger::core_catalogs::TaxSettlement;
use module_sdk_ledger::kernel::{CurAmount, FxRate, Valued};
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem, Item, Tax, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventKind;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::stock::StockMove;
use module_sdk_ledger::typed::{Currencies, FieldSet, Kind, Ref};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::{VatEvent, VatRates};
use module_sdk_ledger::{settlements, settlements::Side};

use super::model::{AdvanceReportHeader, AdvanceReportTables, ExpenseLine, VatCreditDocument};
use super::per_diem::{PerDiem, per_diem};
use super::{currency, is_supplier_settlement};
use crate::documents::common::seeded_ref;
use crate::documents::currency_exchange::ChartSides;
use crate::model::changed_rules::SUPPLIER_PAYMENT_WITHOUT_VAT;

/// The entries and the movements of the report.
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let mut report = ReportPosting::load(ctx, doc)?;
    for (index, line) in super::currency::lines(ctx, doc)?.iter().enumerate() {
        report.expense(index, line)?;
    }
    report.per_diem()?;
    report.settle_accountable()?;
    report.reverse_former_differences();
    Ok(report.set)
}

/// The posting of one report: what every row reads, and what the rows posted so far have used up.
struct ReportPosting<'a> {
    ctx: &'a PostingCtx<'a>,
    doc: &'a Document,
    header: AdvanceReportHeader,
    per_diem: PerDiem,
    /// The hryvnias of a report in the currency of the advance.
    in_currency: Option<currency::Report>,
    chart: Chart,
    /// The credit side of every entry: 372 of the accountable person.
    accountable: acc::Side,
    vat_payer: bool,
    rates: VatRates,
    /// VAT and its settlement account come from the tax card (the ПДВ card holds 641).
    vat_tax: TaxSettlement,
    supplier_debts: SupplierDebts,
    /// The cash receipts of a day give the credit without a tax invoice up to the daily limit.
    receipts: DailyReceipts,
    set: MovementSet,
    /// What the report settles so far.
    total: Amount,
    /// The per diem above the tax-free norm.
    excess_per_diem: Amount,
}

/// The supplier debt still open before this report, per contract, less what earlier rows of the
/// report have covered: the balance before the report and the part of its debt that earlier rows
/// covered.
type SupplierDebts = BTreeMap<(Ref<Counterparty>, Ref<Contract>), (settlements::Balance, Amount)>;

/// A row of the report with its amount split into the expense and the tax credit.
struct Expense<'r> {
    index: usize,
    line: &'r ExpenseLine,
    /// The date of the row's document; the date of the report if the row has none.
    day: Date,
    /// The tax credit; the VAT that gives no credit stays in [`Expense::net`].
    vat: Amount,
    net: Amount,
    /// The value of the row in the currency of the advance.
    value: Option<currency::Value>,
}

impl Expense<'_> {
    /// The credits of 372 for [`Expense::net`].
    fn credits(&self) -> currency::Credits {
        match &self.value {
            Some(value) => value.credits(),
            None => currency::Credits::uah(self.net),
        }
    }
}

impl<'a> ReportPosting<'a> {
    fn load(ctx: &'a PostingCtx<'a>, doc: &'a Document) -> Result<ReportPosting<'a>> {
        let chart = ctx.chart()?;
        let header = AdvanceReportHeader::read_in(&doc.header, &Currencies::of(ctx))?;
        let mut per_diem = per_diem(ctx, doc)?;
        let at = MomentBound::Before(doc.moment());
        let in_currency = currency::Report::read(ctx, doc, &per_diem, at)?;
        if let Some(report) = &in_currency {
            report.value_per_diem(&mut per_diem);
        }
        Ok(ReportPosting {
            chart,
            accountable: acc::ACCOUNTABLE_PERSONS.with(header.employee),
            header,
            per_diem,
            in_currency,
            vat_payer: ctx.is_vat_payer(&doc.org, doc.date)?,
            rates: VatRates::on(ctx, doc.date)?,
            supplier_debts: SupplierDebts::new(),
            receipts: DailyReceipts::load(ctx, doc)?,
            vat_tax: module_sdk_ledger::core_catalogs::require_tax_settlement(
                ctx,
                Tax::VAT.code(),
            )?,
            set: MovementSet::new(),
            total: Amount::ZERO,
            excess_per_diem: Amount::ZERO,
            ctx,
            doc,
        })
    }

    /// Posts a row: the settlement with the supplier or the expense, the stock received and the
    /// tax credit.
    fn expense(&mut self, index: usize, line: &ExpenseLine) -> Result<()> {
        let day = match line.doc_date {
            Some(day) => day,
            None => self.doc.date,
        };
        let value = self
            .in_currency
            .as_ref()
            .and_then(|r| r.rows.get(index))
            .copied();
        let amount = match value {
            Some(value) => value.uah(),
            None => line.amount,
        };

        // Only a VAT payer has the tax credit (п. 198.1 ПКУ); for a non-payer the VAT paid to the
        // supplier is not recoverable and stays in the expense or in the cost of the inventories
        // (П(С)БО 9 п. 9). A seller who is not a VAT payer on the date of its document gives no
        // credit either (ст. 180, п. 201.1, 198.6 ПКУ): the «VAT» on its bill is no tax, and a
        // payment to a supplier is no event of the credit ([`credit_vat`]).
        let vat = if self.vat_payer {
            credit_vat(
                self.ctx,
                self.doc,
                Some(line.expense.account.code()),
                line.counterparty.map(|r| r.id()),
                day,
                line.vat_amount,
            )?
        } else {
            Amount::ZERO
        };
        let row = Expense {
            index,
            line,
            day,
            vat,
            net: amount - vat,
            value,
        };
        self.total += amount;

        match (line.counterparty, line.contract) {
            (Some(party), Some(contract))
                if is_supplier_settlement(line.expense.account.code()) =>
            {
                self.supplier_settlement(&row, party, contract)?;
            }
            _ => self.expense_entry(&row)?,
        }
        self.stock_receipt(&row)?;
        self.tax_credit(&row)
    }

    /// A payment to a supplier: Дт 631 / 632 up to the open debt, Дт 371 for the rest.
    fn supplier_settlement(
        &mut self,
        row: &Expense<'_>,
        party: Ref<Counterparty>,
        contract: Ref<Contract>,
    ) -> Result<()> {
        let (balance, covered_before) = match self.supplier_debts.entry((party, contract)) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert((
                settlements::balance(self.ctx, party, contract, Side::Supplier)?,
                Amount::ZERO,
            )),
        };
        // The debt on 631 / 632 in the ledger: an overpayment entered on debit 631 is no debt to
        // settle.
        let (debt, _) = balance.ledger_split_uah();
        let open = (debt.max_of(Amount::ZERO) - *covered_before).max_of(Amount::ZERO);
        let split = settlements::split_valued(
            Valued::in_uah(row.net),
            CurAmount::uah(open),
            &FxRate::uah(),
        )?;
        // A payment takes out the VAT inside the debt it settles, in proportion, because the VAT
        // inside a debt does not outlive the debt. The rows of one report share the debt without
        // kopecks drifting.
        let settled_vat = balance.debt_vat_share(*covered_before + split.covered.uah())
            - balance.debt_vat_share(*covered_before);
        *covered_before += split.covered.uah();

        // The debt of a nonresident supplier is on 632, whichever of 631 / 632 the row names.
        let foreign = settlements::foreign_accounts(self.ctx, &party.id())?;
        let mut credits = row.credits();
        for (account, part) in [
            (Side::Supplier.debt_account(foreign), split.covered.uah()),
            (Side::Supplier.advance_account(), split.rest.uah()),
        ] {
            for (uah, cur) in credits.take(part) {
                let entry = GlEntry::debit_only(account, uah)
                    .dr_subs([party.to_string(), contract.to_string()])
                    .cr_side(&self.accountable)
                    .content(row.line.description.clone());
                self.set.entry(in_currency(entry, cur));
            }
        }
        self.set.movement(
            settlements::SettlementMove::new(Side::Supplier, party.id(), contract.id())
                .sign(-1)
                .valued(Valued::in_uah(row.net))
                .vat(settled_vat)
                // A payment through the accountable person records no first event.
                .settles(Amount::ZERO)
                .movement(),
        );
        Ok(())
    }

    /// Дт the account of the row Кт 372 on the amount without the tax credit.
    ///
    /// The accountant chooses the account. The item, warehouse, supplier and contract of the row
    /// fill the slots of a stock or settlement account; the cost address of the row gives the item
    /// of expenses and the organization's types.
    fn expense_entry(&mut self, row: &Expense<'_>) -> Result<()> {
        let line = row.line;
        let account = line.expense.account.code();
        let subs = resolve::slots_of(
            &self.chart,
            account,
            &[
                (Item::CODE, line.item.map(|r| r.id())),
                (Warehouse::CODE, line.warehouse.map(|r| r.id())),
                (Counterparty::CODE, line.counterparty.map(|r| r.id())),
                (Contract::CODE, line.contract.map(|r| r.id())),
            ],
        )
        .map(Option::unwrap_or_default);
        // The quantity goes with the first entry of the row.
        let mut qty = match self.chart.get(account) {
            Some(a) if a.quantitative => Some(received_qty(row)?),
            _ => None,
        };
        for (uah, cur) in row.credits().take(row.net) {
            let mut entry = GlEntry::debit_only(account, uah)
                .dr_subs(subs.clone())
                .dr_analytics(&self.chart, &line.expense.analytics)
                .from_line(LineRef::new(
                    AdvanceReportTables::F.expenses.name(),
                    row.index,
                ))
                .cr_side(&self.accountable)
                .content(line.description.clone());
            if let Some(qty) = qty.take() {
                entry = entry.dr_qty(qty);
            }
            self.set.entry(in_currency(entry, cur));
        }
        Ok(())
    }

    /// Stock bought by the accountable person is received into the `stock` register on its
    /// warehouse whatever the stock account (281 goods, 20x materials, such as fuel into a
    /// vehicle's tank on 203; 22, 25, 26): the cost of goods calculation issues it later. Goods of
    /// a shop at sale prices (282) are kept by `mod-retail`.
    fn stock_receipt(&mut self, row: &Expense<'_>) -> Result<()> {
        let account = row.line.expense.account.code();
        let is_stock = self.chart.get(account).is_some_and(|a| {
            a.quantitative
                && a.subconto_index(Item::CODE).is_some()
                && a.subconto_index(Warehouse::CODE).is_some()
        });
        if !is_stock || account.starts_with(acc::GOODS_IN_RETAIL.code()) {
            return Ok(());
        }
        let (Some(item), Some(warehouse)) = (row.line.item, row.line.warehouse) else {
            return Ok(());
        };
        self.set.movement(
            StockMove::receipt(warehouse.id(), item.id())
                .batch(self.doc.id)
                .qty(received_qty(row)?)
                .amount(row.net)
                .movement(),
        );
        Ok(())
    }

    /// The tax credit of a row: by its document without a tax invoice, or awaiting the invoice.
    fn tax_credit(&mut self, row: &Expense<'_>) -> Result<()> {
        if !row.vat.is_positive() {
            return Ok(());
        }
        let document = row
            .line
            .vat_document
            .filter(|kind| kind.without_invoice())
            .filter(|kind| self.receipts.credits(*kind, row.day, row.net));
        let party = row
            .line
            .counterparty
            .ok_or_else(|| Error::validation("Не вказано постачальника для ПДВ"))?;
        match document {
            Some(kind) => self.credit_by_document(row, party, kind),
            None => self.credit_awaiting_invoice(row, party),
        }
    }

    /// п. 201.11 ПКУ: the document itself is the basis of the tax credit, so Дт 641 on the date of
    /// the report and no tax invoice is waited for (a provisional decision: the date of the credit
    /// is the date of the advance report).
    fn credit_by_document(
        &mut self,
        row: &Expense<'_>,
        party: Ref<Counterparty>,
        kind: VatCreditDocument,
    ) -> Result<()> {
        let (line, vat) = (row.line, row.vat);
        self.set.entry(
            acc::entry(self.vat_tax.side(), self.accountable.clone(), vat).content(format!(
                "Податковий кредит без ПН (п. 201.11 ПКУ): {}",
                line.description
            )),
        );

        // A positive VAT always has a nearest rate of the list (E8d6: no bare «0»).
        let code = self.rates.infer_code(line.amount, vat)?.ok_or_else(|| {
            Error::internal(format!("ставка ПДВ {vat} на {} не визначена", row.net))
        })?;
        let fiscal_number = line.fiscal_number.as_deref().map(str::trim);
        // The VAT return and the daily limit of receipts read these attributes. The fiscal number
        // of a cash receipt (пп. «б» п. 201.11 ПКУ) goes to the register of п. 201.11-1 and is
        // absent when not entered.
        let attrs = VatEventAttrs {
            vat_rate: VatEventAttrs::rate_of(code)?,
            base: Some(row.net),
            doc_type: Some(self.doc.doc_type.clone()),
            vat_document: Some(kind.code().to_string()),
            doc_number: line.doc_number.clone(),
            doc_date: Some(row.day),
            description: Some(line.description.clone()),
            fiscal_number: fiscal_number.filter(|n| !n.is_empty()).map(str::to_string),
            ..Default::default()
        };
        self.set.movement(
            VatEvent::credit(VatEventKind::DocumentCredit.code())
                .party(party.id(), line.contract.map(|r| r.id()))
                .amounts(line.amount, vat)
                .rate(&self.rates, code)
                .attrs(attrs)
                .movement(),
        );
        Ok(())
    }

    /// The credit of a tax invoice not registered yet: Дт 644 Кт 372.
    fn credit_awaiting_invoice(
        &mut self,
        row: &Expense<'_>,
        party: Ref<Counterparty>,
    ) -> Result<()> {
        let line = row.line;
        self.set.entry(
            acc::entry(
                acc::TAX_CREDIT.with((Some(party), line.contract)),
                self.accountable.clone(),
                row.vat,
            )
            .content(format!("Податковий кредит: {}", line.description)),
        );
        self.set.movement(
            VatEvent::credit("SHIPMENT")
                .party(party.id(), line.contract.map(|r| r.id()))
                .amounts(line.amount, row.vat)
                .rate_bp(infer_rate_bp(&self.rates, row.net, row.vat)?)
                .movement(),
        );
        Ok(())
    }

    /// The per diem of the trip: Дт the account of the per diem Кт 372.
    fn per_diem(&mut self) -> Result<()> {
        let amount = self.per_diem.amount;
        if amount.is_positive() {
            let (account, analytics) = self.per_diem_address()?;
            let content = per_diem_text(&self.header, &self.per_diem);
            let of_advance = self.in_currency.as_ref().map(|r| r.per_diem.credits());
            let mut credits = of_advance
                .filter(|c| !c.is_empty())
                .unwrap_or_else(|| currency::Credits::uah(amount));
            for (uah, cur) in credits.take(amount) {
                let entry = GlEntry::debit_only(&account, uah)
                    .dr_analytics(&self.chart, &analytics)
                    .cr_side(&self.accountable)
                    .content(content.clone());
                self.set.entry(in_currency(entry, cur));
            }
            self.total += amount;
        }
        self.excess_per_diem = self.per_diem.excess;
        Ok(())
    }

    /// The cost address of the per diem is the accountant's: 92 and «Добові» by default.
    fn per_diem_address(&self) -> Result<(String, Analytics)> {
        let (account, analytics) = match &self.header.per_diem_expense {
            Some(a) => (a.account.code().to_string(), a.analytics.clone()),
            None => (
                acc::ADMINISTRATIVE_EXPENSES.code().to_string(),
                Analytics::new(),
            ),
        };
        if analytics.get(ExpenseItem::CODE).is_some() {
            return Ok((account, analytics));
        }
        let seeded = seeded_ref::<ExpenseItem>(self.ctx, ExpenseItem::PER_DIEM.code())?;
        Ok(match seeded {
            Some(item) => (
                account,
                Analytics::of([(ExpenseItem::CODE, item.id())])?.over(&analytics),
            ),
            None => (account, analytics),
        })
    }

    /// The part of the advance spent was revalued by the closing before the rule of the rate of the
    /// issue acted: the difference is reversed in the month of the report, the closed months stay.
    fn reverse_former_differences(&mut self) {
        let Some(report) = &self.in_currency else {
            return;
        };
        for d in report.reversals(self.doc.date) {
            self.set.entry(d.storno(format!(
                "Сторно курсової різниці за {}: до зміни правила аванс переоцінювали, а витрати оцінюються за курсом дня видачі (НП(С)БО 21 п. 6)",
                Period::of(d.date).label_ua()
            )));
            let (sign, uah) = if d.uah.is_negative() {
                (1, -d.uah)
            } else {
                (-1, d.uah)
            };
            self.set.movement(module_sdk_ledger::accountable::movement(
                sign,
                self.header.employee.id(),
                uah,
            ));
        }
    }

    /// The expense of the report total in the `accountable` register.
    fn settle_accountable(&mut self) -> Result<()> {
        if !self.total.is_positive() {
            return Ok(());
        }
        let attrs = AccountableAttrs {
            excess_per_diem: self.excess_per_diem,
            period: format!("{}-{:02}", self.doc.date.year(), self.doc.date.month()),
        };
        self.set.movement(
            module_sdk_ledger::accountable::movement(-1, self.header.employee.id(), self.total)
                .attrs(attrs_json(&attrs)?),
        );
        Ok(())
    }
}

/// An entry with the credit of 372 in the currency of the advance.
fn in_currency(entry: GlEntry, cur: Option<CurAmount>) -> GlEntry {
    match cur {
        Some(cur) => entry.cr_cur(cur),
        None => entry,
    }
}

/// The quantity a stock account receives. The check of the row (validate.rs) refuses one that is
/// not positive before the posting.
fn received_qty(row: &Expense<'_>) -> Result<Qty> {
    row.line.qty.ok_or_else(|| {
        Error::validation(super::row_msg(
            row.index,
            "кількість має бути більшою за нуль",
        ))
    })
}

/// The text of the entry of the per diem: the days, the rate of a day and the dates of the trip.
fn per_diem_text(header: &AdvanceReportHeader, per_diem: &PerDiem) -> String {
    let trip = match (header.trip_from, header.trip_to) {
        (Some(from), Some(to)) => format!(
            " ({}–{})",
            kernel::format_date_ua(from),
            kernel::format_date_ua(to)
        ),
        _ => String::new(),
    };
    let rate = match &per_diem.abroad {
        Some(abroad) => format!(
            "{} {} ({} грн)",
            ::module_sdk_ledger::print::format::amount(abroad.rate_cur.amount()),
            abroad.currency,
            ::module_sdk_ledger::print::format::amount(per_diem.rate)
        ),
        None => ::module_sdk_ledger::print::format::amount(per_diem.rate),
    };
    format!("Добові: {} дн. × {rate}{trip}", per_diem.days.get())
}

/// The seller of a row who is not a VAT payer on `day`, the date of the row's document (axis (а) of
/// `module_sdk_ledger::vat::vat_treatment`, [`module_sdk_ledger::vat::counterparty_vat_payer_on`]:
/// a nonresident is never a payer); `None` if the seller is a payer or none is chosen.
pub(super) fn non_payer_seller(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    counterparty: Option<Id>,
    day: chrono::NaiveDate,
) -> Result<Option<CatalogItem>> {
    let Some(cp) = counterparty else {
        return Ok(None);
    };
    match ctx
        .catalog_item_opt(&cp)?
        .filter(|c| c.catalog_type == Counterparty::CODE)
    {
        Some(c) if !module_sdk_ledger::vat::counterparty_vat_payer_on(&c.data, day)? => Ok(Some(c)),
        Some(_) | None => Ok(None),
    }
}

/// Whether a row of the report `doc` on `account` pays a supplier (631 / 632 / 371) with its whole
/// amount, whatever VAT it names.
///
/// A payment to a supplier through the accountable person is no first event of the buyer: the events
/// are the money written off an account in a bank and the receipt of the goods or services (п. 198.2
/// ПКУ). The document that receives them records the VAT. The reports of the days before
/// [`SUPPLIER_PAYMENT_WITHOUT_VAT`] keep the entries they were posted with.
pub(super) fn pays_supplier(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    account: Option<&str>,
) -> Result<bool> {
    Ok(account.is_some_and(is_supplier_settlement)
        && acts_on(ctx, &doc.org, &SUPPLIER_PAYMENT_WITHOUT_VAT, doc.date)?)
}

/// The part of a row's VAT that is a tax credit of the organization (a VAT payer): the VAT of the
/// row, or none if the row on `account` pays a supplier ([`pays_supplier`]) or the seller is not a
/// VAT payer on `day`. A seller not registered as a payer charges no VAT and draws up no tax
/// documents (ст. 180, п. 201.1 ПКУ), and its bill is no basis of the credit (п. 198.6, пп. «а»
/// п. 201.11 ПКУ); the whole amount of the row is the expense.
pub(super) fn credit_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    account: Option<&str>,
    counterparty: Option<Id>,
    day: chrono::NaiveDate,
    vat: Option<Amount>,
) -> Result<Amount> {
    // saturate: a blank VAT on a row means no VAT (the seller is not a payer)
    let vat = vat.unwrap_or(Amount::ZERO);
    if vat.is_zero()
        || pays_supplier(ctx, doc, account)?
        || non_payer_seller(ctx, counterparty, day)?.is_some()
    {
        return Ok(Amount::ZERO);
    }
    Ok(vat)
}

/// The attributes of the report's movement in the `accountable` register: the per diem above the
/// tax-free norm and the month of the report.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountableAttrs {
    excess_per_diem: Amount,
    period: String,
}

/// The attributes of a movement as JSON.
fn attrs_json(a: &impl serde::Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(a).map_err(|e| {
        Error::internal(format!(
            "атрибути руху авансового звіту не записуються ({e})"
        ))
    })
}

/// The organization's cash receipts by the day they are dated. Cash receipts give a tax credit
/// without a tax invoice for at most `limit` a day without VAT (пп. «б» п. 201.11 ПКУ, the norm
/// [`crate::setup::norms::RECEIPT_CREDIT_DAILY_LIMIT`]). Тимчасово: the limit applies to the
/// organization per calendar day. The receipts of the organization's earlier documents count first,
/// then the rows of the report in their order; a receipt that would take the day above the limit
/// gives no credit at all and waits for a tax invoice.
pub(super) struct DailyReceipts {
    /// The limit on the report date, or `None` if the report has no cash receipt with VAT that
    /// could take the credit (the norm is not read then).
    limit: Option<Amount>,
    /// The amount without VAT already credited by cash receipts, per day.
    used: BTreeMap<chrono::NaiveDate, Amount>,
}

impl DailyReceipts {
    pub(super) fn load(ctx: &dyn PostingReads, doc: &Document) -> Result<Self> {
        // The norm is read only when a row is a cash receipt with VAT: a version must exist then.
        let receipts = super::currency::lines(ctx, doc)?.iter().any(|r| {
            r.vat_document == Some(VatCreditDocument::CashReceipt)
                && r.vat_amount.is_some_and(|v| v.is_positive())
        });
        let mut used = BTreeMap::new();
        if !receipts {
            return Ok(DailyReceipts { limit: None, used });
        }
        let limit = Some(crate::setup::norms::RECEIPT_CREDIT_DAILY_LIMIT.on(ctx, doc.date)?);
        for m in ctx.movements(
            &MovementQuery::new(module_sdk_ledger::vat::VAT_EVENTS, doc.org)
                .filter(
                    DimFilter::new()
                        .eq("direction", module_sdk_ledger::vat::IN)
                        .eq("event", VatEventKind::DocumentCredit.code()),
                )
                .through(MomentBound::end_of_day(doc.date))
                .exclude_recorder(doc.id),
        )? {
            let a = m.attrs_as::<VatEventAttrs>()?;
            if a.vat_document.as_deref() != Some(VatCreditDocument::CashReceipt.code()) {
                continue;
            }
            // The event of this calculator always carries the day and the base.
            if let (Some(day), Some(base)) = (a.doc_date, a.base) {
                let e: &mut Amount = used.entry(day).or_insert(Amount::ZERO);
                *e += if m.sign < 0 { -base } else { base };
            }
        }
        Ok(DailyReceipts { limit, used })
    }

    /// Whether a row of `kind` dated `day` with `net` without VAT gives the credit without a tax
    /// invoice. A cash receipt does while the day stays within the limit, and is then counted.
    pub(super) fn credits(
        &mut self,
        kind: VatCreditDocument,
        day: chrono::NaiveDate,
        net: Amount,
    ) -> bool {
        if kind != VatCreditDocument::CashReceipt {
            return true;
        }
        let Some(limit) = self.limit else {
            return false;
        };
        let used = self.used.entry(day).or_insert(Amount::ZERO);
        if *used + net > limit {
            return false;
        }
        *used += net;
        true
    }

    /// The amount without VAT the receipts of `day` already took.
    pub(super) fn used(&self, day: chrono::NaiveDate) -> Amount {
        match self.used.get(&day) {
            Some(a) => *a,
            None => Amount::ZERO,
        }
    }

    pub(super) fn limit(&self) -> Option<Amount> {
        self.limit
    }
}

/// The VAT rate in basis points that best matches `vat` charged on `net`: the nearest of the rates
/// in force on the report date ([`module_sdk_ledger::vat::VatRates::infer_code`]).
fn infer_rate_bp(rates: &VatRates, net: Amount, vat: Amount) -> Result<i64> {
    if !net.is_positive() || !vat.is_positive() {
        return Ok(0);
    }
    // A positive VAT over a positive net always has a nearest rate of the list.
    let code = rates
        .infer_code(net + vat, vat)?
        .ok_or_else(|| Error::internal(format!("ставка ПДВ {vat} на {net} не визначена")))?;
    Ok(rates.bp_of(code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_vat_rate() {
        let a = |s: &str| s.parse::<Amount>().unwrap();
        let r = module_sdk_ledger::testing::vat_rates_on(kernel::date!(2026, 1, 1));
        let infer_rate_bp = |net, vat| super::infer_rate_bp(&r, net, vat).unwrap();
        // 100.00 net, 20.00 VAT → 20%
        assert_eq!(infer_rate_bp(a("100.00"), a("20.00")), 2000);
        // 100.00 net, 7.00 VAT → 7%
        assert_eq!(infer_rate_bp(a("100.00"), a("7.00")), 700);
        // 100.00 net, 13.90 → closest is 14%
        assert_eq!(infer_rate_bp(a("100.00"), a("13.90")), 1400);
        assert_eq!(infer_rate_bp(a("100.00"), Amount::ZERO), 0);
    }
}
