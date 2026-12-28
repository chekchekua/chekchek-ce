//! «Авансовий звіт» (`cash.advance_report`): the expenses of an accountable person.
//!
//! * expenses: Дт рахунок рядка (92, 93, 281, …) Кт 372 on the amount without VAT;
//! * input VAT of a row with a supplier: Дт 644 Кт 372 and a `vat_events` (in, shipment) event; the
//!   tax credit waits for the supplier's tax invoice (п. 198.6 ПКУ). A row whose «Документ для
//!   податкового кредиту» is a ticket, a hotel bill, a bill for communications or metered services
//!   (пп. «а» п. 201.11 ПКУ), or a cash receipt within the daily limit without VAT (пп. «б»,
//!   `cash.receipt_vat_credit_daily_limit`), is itself the basis of the credit: Дт 641 Кт 372 and
//!   the event `CREDIT_DOCUMENT`, which the VAT return puts on line 10. A receipt above the limit
//!   waits for a tax invoice (Дт 644), with a warning. A non-payer of VAT has no tax credit
//!   (п. 198.1 ПКУ): its VAT stays in the expense or cost. A seller who is not a VAT payer on the
//!   date of the row's document gives no credit either (ст. 180, п. 198.6, 201.1 ПКУ): the whole
//!   row is the expense, with a warning;
//! * goods on 281: also a `stock` receipt (batch = this report);
//! * per diem: Дт 92 (стаття «Відрядження») Кт 372; the part above the tax-free norm is stored in
//!   `excessPerDiem` for payroll (additional benefit, ПКУ пп. 164.2.11, 170.9.1). The norm
//!   (пп. 170.9.1 ПКУ) is 0,1 of the minimum wage on 1 January for trips within Ukraine
//!   (`cash.per_diem_ua`) and 80 euro a day for trips abroad (`cash.per_diem_abroad_eur`) at the
//!   НБУ rate. Per diem abroad is entered in the currency paid and converted at the НБУ rate on the
//!   rate date (the trip start unless entered);
//! * a row the accountable person paid to a supplier in cash counts toward the cash settlement
//!   limit of the day (п. 6 розд. II Положення НБУ № 148, [`crate::domain::limits`]) unless marked
//!   «Оплачено карткою»;
//! * a row on the supplier settlement accounts (631 / 371) with a supplier and a purchase contract
//!   is a payment to that supplier by the accountable person. Like «Списання з банківського
//!   рахунку», it closes the debt of the contract first (Дт 631), and the rest is an advance issued
//!   (Дт 371), according to the `settlements` balance before the report; the `settlements` register
//!   moves (−). The row pays its whole amount and gives no VAT: the first event of the buyer is the
//!   receipt of the goods or services (п. 198.2 ПКУ), so VAT entered in the row has a warning;
//! * register `accountable`: an expense (−) of the report total.

pub mod card_terms;
pub mod currency;
mod meta;
pub mod model;
mod per_diem;
mod posting;
mod validate;

pub mod print {
    pub mod advance_report;
}

pub use model::{AdvanceReportKind, AdvanceReportTotals};
use module_sdk_ledger::analytics::DraftAddress;
use module_sdk_ledger::document::party;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel;
use module_sdk_ledger::meta::PartyRole;
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::registers::Exclude;
use module_sdk_ledger::registers::RegKey;
use module_sdk_ledger::typed::FieldValue;
pub use per_diem::{
    Abroad, AbroadDay, AbroadNorm, PER_DIEM_ABROAD_NORM, PerDiem, is_abroad, per_diem,
};

use crate::rules::notices::CashNotice;
use chrono::Datelike;
use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format::amount as amount_text;
use module_sdk_ledger::settlements::Side;

use module_sdk_ledger::accountable::AccountableRecord;
use module_sdk_ledger::cash::Holder;
use module_sdk_ledger::kinds::{Currency, ExpenseItem};
use module_sdk_ledger::typed::{
    DocDraft, FieldSet, FromBasis, Kind, Ref, Remainder, Taken, TypedRow,
};

use crate::documents::bank_payment::model::BankPayment;
use crate::documents::cash_expense::model::CashExpense;
use crate::documents::money_common::MoneyDocSpec;
use crate::documents::money_common::shared::MoneyShared;
use crate::documents::{BANK_PAYMENT, CASH_EXPENSE};

use crate::documents::common::{preview_bound, seeded_ref};
use model::{AdvanceReportHeader, ExpenseLine};
use per_diem::NORM_CURRENCY;
pub(crate) use per_diem::times;

/// Whether a row on `account` is a payment to a supplier, that is, on a supplier settlement
/// account: the debt 631 and 632 (a foreign supplier) or the advance issued 371 (Інструкція до
/// Плану рахунків, наказ № 291).
pub(crate) fn is_supplier_settlement(account: &str) -> bool {
    account == Side::Supplier.debt_account(false)
        || account == Side::Supplier.debt_account(true)
        || account == Side::Supplier.advance_account()
}

/// Авансовий звіт.
pub struct AdvanceReport;

/// The expense table ([`model::AdvanceReportTables`]).
const TABLE: &str = model::AdvanceReportTables::F.expenses.name();
const TABLE_LABEL: &str = "Витрати";

fn row_path(i: usize, field: &str) -> String {
    format!("{TABLE}[{i}].{field}")
}

fn row_msg(i: usize, text: &str) -> String {
    format!("{TABLE_LABEL}, рядок {}: {text}", i + 1)
}

impl AdvanceReport {
    /// The employee is the first dimension of the register: one key, a bounded read.
    fn employee_balance(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        employee: Id,
    ) -> Result<Amount> {
        let r = AccountableRecord::F;
        ctx.key_balance_total_excluding(
            module_sdk_ledger::accountable::REGISTER,
            &doc.org,
            preview_bound(doc),
            &RegKey::of(employee),
            &Exclude::recorder(doc.id),
        )?
        .amount(r.amount.name())
    }
}

impl DocumentType for AdvanceReport {
    fn meta(&self) -> DocumentTypeMeta {
        meta::meta()
    }

    /// The report accounts for money issued under report, so «на підставі» offers it only for an
    /// issue of money to the accountable person: the operation of such an issue gives the role
    /// «Підзвітна особа» (`module_sdk_ledger::document::party::header_roles`). A payment of
    /// dividends, of a tax, of a salary or to a supplier does not offer it at all.
    fn based_on_check(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        let roles = party::header_roles(ctx, src)?;
        Ok(
            if roles
                .iter()
                .any(|r| r.code == PartyRole::ACCOUNTABLE_PERSON.code)
            {
                BasedOnCheck::available()
            } else {
                BasedOnCheck::not_applicable(
                    "Авансовий звіт складають на підставі видачі коштів під звіт (вид операції «Видача під звіт»)",
                )
            },
        )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // В7: the card terms only for a trip ended before 01.04.2023
        card_terms::clear_unused(ctx, doc)?;
        let mut pd = per_diem(ctx, doc)?;
        let reversed = currency::fill(ctx, doc, &mut pd)?;
        let h = AdvanceReportHeader::F;
        let line = ExpenseLine::F;
        let mut expenses = Amount::ZERO;
        let mut vat = Amount::ZERO;
        for row in doc.rows(TABLE) {
            // saturate: a blank field of a draft counts as zero, as in the form and in the
            // recalculation
            expenses += row.read(line.amount)?.unwrap_or(Amount::ZERO);
            // The report's VAT is the tax credit: none from a payment to a supplier or from a
            // seller who is not a VAT payer on the date of its document
            // ([`posting::credit_vat`]).
            // saturate: a row without a document date counts as dated the day of the report
            let day = row.read(line.doc_date)?.unwrap_or(doc.date);
            let seller = row.read(line.counterparty)?.map(|r| r.id());
            let account = row.address_account(line.expense);
            vat += posting::credit_vat(ctx, doc, account, seller, day, row.read(line.vat_amount)?)?;
        }
        // «Валюта добових» and «Днів добових» are derived ([`derive_per_diem_currency`],
        // [`derive_per_diem_days`])
        if !is_abroad(doc)? {
            doc.header.unset(h.per_diem_rate_cur);
            doc.header.unset(h.per_diem_rate_date);
            doc.header.unset(h.per_diem_fx_rate);
            doc.header.unset(h.per_diem_norm_cur);
        }
        if let Some(a) = &pd.abroad {
            doc.header.write(h.per_diem_rate, pd.rate);
            // The per diem of a report in the currency of the advance takes the rate of the issue.
            let rate = match currency::of_report(ctx, doc)? {
                Some(_) => None,
                None => a.fx_rate.map(|r| r.rate()),
            };
            doc.header.write_opt(h.per_diem_fx_rate, rate);
            // The norm is in euro from 01.01.2017; before that it is in hryvnias, so the euro norm
            // field stays blank and the norm for all the days shows it.
            match a.norm.eur() {
                Some(eur) => doc.header.write_cur(h.per_diem_norm_cur, eur),
                None => doc.header.unset(h.per_diem_norm_cur),
            }
        }
        doc.header.write(h.per_diem_norm, pd.norm);
        doc.header.write(h.per_diem_amount, pd.amount);
        doc.header.write(h.excess_per_diem, pd.excess);
        let total = expenses + pd.amount;
        let mut totals = AdvanceReportTotals {
            expenses: Some(expenses),
            vat: Some(vat),
            per_diem: Some(pd.amount),
            excess_per_diem: Some(pd.excess),
            total: Some(total),
            issued: None,
            remainder: None,
            overspent: None,
        };
        if let Some(employee) = doc.header.read(h.employee)?
            && let Some(issued) =
                module_sdk_ledger::unless_refused(Self::employee_balance(ctx, doc, employee.id()))?
        {
            // The advance at the rate of its issue: the report reverses the rest of the balance.
            let issued = issued - reversed;
            let diff = issued - total;
            totals.issued = Some(issued);
            totals.remainder = Some(diff.max_of(Amount::ZERO));
            totals.overspent = Some((-diff).max_of(Amount::ZERO));
        }
        doc.totals = Row::new();
        totals.write(&mut doc.totals);
        Ok(())
    }

    /// Cash that the accountable person pays to suppliers counts toward the cash settlement limit
    /// of the day (п. 6 розд. II Положення НБУ № 148). The report records a payment that has
    /// already happened, so the excess is a warning whatever the policy mode (unless `off`). A trip
    /// abroad without its dates values the norm of every day at the rates of one date, whereas
    /// пп. 170.9.1 ПКУ takes the rate of each day. These are warnings ([`Phase::Edit`]); the rules
    /// of posting are the invariants of the structure, so there is nothing to withdraw.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        if doc.deletion_mark {
            return Ok(());
        }
        if is_abroad(doc)? {
            let pd = per_diem(ctx, doc)?;
            if let Some(a) = &pd.abroad
                && a.one_date
                && pd.amount.is_positive()
            {
                out.notice(
                    Notice::new(
                        CashNotice::PerDiemAbroadOneDate,
                        format!(
                            "Дати відрядження не вказано: норму 80 євро на день пораховано за курсом НБУ на {} для всіх днів, а пп. 170.9.1 ПКУ бере курс кожного дня відрядження — вкажіть дати відрядження",
                            kernel::format_date_ua(a.rate_date)
                        ),
                    )
                    .at(AdvanceReportHeader::F.trip_from.name()),
                );
            }
        }
        // A trip without the per diem filled in: the enterprise's order sets the norm.
        if let Some((field, text)) = per_diem::missing_rate(ctx, doc)? {
            out.notice(Notice::new(CashNotice::PerDiemNotSet, text).at(field));
        }
        Ok(())
    }

    /// The warnings that read other documents of the day (the receipts in the tax credit and the
    /// cash settlement limit) are shown when the document is posted, not in its form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() || doc.deletion_mark {
            return Ok(());
        }
        vat_credit_warnings(ctx, doc, out)?;

        if let Some(currency) = currency::left_in_hryvnias(ctx, doc)? {
            out.notice(
                Notice::new(
                    CashNotice::CurrencyAdvanceInHryvnias,
                    format!(
                        "Працівник має підзвітну суму в {currency}, а звіт — у гривні: {currency} за ним лишиться на рахунку 372. Вкажіть «Валюту» й суми витрат у {currency} — витрати буде оцінено за курсом дня видачі (НП(С)БО 21 п. 6)"
                    ),
                )
                .at(AdvanceReportHeader::F.currency.name()),
            );
        }

        for d in currency::of_earlier_years(ctx, doc)? {
            let year = d.date.year();
            let sum = kernel::format_amount_ua(d.uah.abs());
            let entry = if d.uah.is_negative() {
                "Дт 372 Кт 441"
            } else {
                "Дт 441 Кт 372"
            };
            out.notice(
                Notice::new(
                    CashNotice::CurrencyAdvanceRevaluedEarlier,
                    format!(
                        "Витрачену частину авансу переоцінено у {year} році за попереднім правилом: на рахунку 372 лишилося {sum} грн курсової різниці. Це виправлення минулого року: внесіть «Ручну операцію» {entry} на {sum} (НП(С)БО 6 п. 4)"
                    ),
                )
                .at(AdvanceReportHeader::F.currency.name()),
            );
        }

        let policy = crate::model::policy::CashPolicy::for_org(ctx, &doc.org, doc.date);
        let Some(policy) = module_sdk_ledger::unless_refused(policy)? else {
            return Ok(());
        };
        if policy.cash_limit_control == crate::model::policy::Control::Off {
            return Ok(());
        }
        out.notices(
            crate::queries::limits::document_excesses(ctx, doc)?
                .into_iter()
                .map(|e| Notice::new(CashNotice::CashLimitExceeded, e.message()).at(TABLE)),
        );
        Ok(())
    }

    /// В7: the card terms of the report are shown only for a trip ended before 01.04.2023
    /// ([`card_terms::hide`]).
    fn view(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        // For a blank per diem, the message says what to enter and gives the tax-free limit.
        if let Some((field, text)) = per_diem::missing_rate(ctx, doc)? {
            out.state(field, FieldState::default().with_hint(text));
        }
        card_terms::hide(ctx, doc, out)
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Warnings about the tax credit without a tax invoice (п. 201.11 ПКУ): a cash receipt above the
/// daily limit gives no credit and waits for a tax invoice (counted the same way as in posting,
/// [`posting::DailyReceipts`]); if the seller's card has no tax number, the document must bear it
/// (пп. «а», «б»).
fn vat_credit_warnings(ctx: &dyn PostingReads, doc: &Document, out: &mut DocChecks) -> Result<()> {
    if !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(());
    }
    let rows = currency::lines(ctx, doc)?;
    let mut receipts = posting::DailyReceipts::load(ctx, doc)?;
    let mut over: std::collections::BTreeMap<Date, Amount> = Default::default();
    for (i, row) in rows.iter().enumerate() {
        let Some(vat) = row.vat_amount.filter(|v| v.is_positive()) else {
            continue;
        };
        // A row without a document date counts as dated the day of the report.
        let day = match row.doc_date {
            Some(d) => d,
            None => doc.date,
        };
        // A payment to a supplier gives no credit ([`posting::credit_vat`]), whatever its document.
        if posting::pays_supplier(ctx, doc, Some(row.expense.account.code()))? {
            out.notice(supplier_payment_vat(i, row.expense.account.code(), vat));
            continue;
        }
        // A document without a tax invoice gives the credit only if it bears the seller's tax
        // number (п. 201.11 ПКУ). This warning is shown for a seller without one, including a
        // seller who is not a VAT payer (its card has no ІПН), along with the non-payer warning
        // below.
        if row.vat_document.is_some_and(|k| k.without_invoice()) {
            let card = match row.counterparty {
                Some(cp) => ctx.catalog_item_opt(&cp.id())?,
                None => None,
            };
            if let Some(c) = card {
                let ipn = c
                    .data_draft::<module_sdk_ledger::core_catalogs::CounterpartyData>()
                    // saturate(input): `vat_credit_warnings` reads the input of a form, a card or a
                    // draft before it is saved; the generic check of the save names a malformed
                    // field
                    .value
                    .ipn;
                if ipn.as_deref().is_none_or(|n| n.trim().is_empty()) {
                    out.notice(Notice::on(
                        CashNotice::SellerIpnMissing,
                        FieldError::new(
                            row_path(i, ExpenseLine::F.counterparty.name()),
                            row_msg(
                                i,
                                &format!(
                                    "для податкового кредиту без податкової накладної документ має містити податковий номер продавця (п. 201.11 ПКУ): заповніть ІПН у картці контрагента «{}»",
                                    c.name
                                ),
                            ),
                        ),
                    ));
                }
            }
        }
        // A seller who is not a VAT payer gives no credit: the posting keeps the whole amount in
        // the expense ([`posting::credit_vat`]).
        if let Some(c) = posting::non_payer_seller(ctx, row.counterparty.map(|r| r.id()), day)? {
            out.notice(Notice::on(
                CashNotice::SellerNotVatPayer,
                FieldError::new(
                    row_path(i, ExpenseLine::F.vat_amount.name()),
                    row_msg(
                        i,
                        &format!(
                            "постачальник «{}» не є платником ПДВ на {} (картка контрагента): ПДВ {} грн — не податок, податкового кредиту немає (ст. 180, п. 198.6, 201.1 ПКУ), уся сума рядка — у витратах. Якщо продавець зареєстрований платником ПДВ, позначте це в картці контрагента",
                            c.name,
                            kernel::format_date_ua(day),
                            amount_text(vat),
                        ),
                    ),
                ),
            ));
            continue;
        }
        let Some(kind) = row.vat_document.filter(|k| k.without_invoice()) else {
            continue;
        };
        let net = row.amount - vat;
        if !receipts.credits(kind, day, net) {
            *over.entry(day).or_insert(receipts.used(day)) += net;
        }
    }
    let limit = receipts.limit().map_or_else(String::new, |l| {
        amount_text(l).trim_end_matches(",00").to_string()
    });
    for (day, net) in over {
        out.notice(receipts_over_limit(day, net, &limit));
    }
    Ok(())
}

/// The warning that the cash receipts dated `day`, `net` without VAT, are above the daily `limit`
/// of the credit without a tax invoice.
fn receipts_over_limit(day: Date, net: Amount, limit: &str) -> Notice {
    Notice::new(
        CashNotice::ReceiptsOverDailyLimit,
        format!(
            "Касові чеки за {} — {} грн без ПДВ, понад {limit} грн за день (пп. «б» п. 201.11 ПКУ): податковий кредит за чеком, що перевищує межу, — лише за податковою накладною (Дт 644)",
            kernel::format_date_ua(day),
            amount_text(net),
        ),
    )
    .at(TABLE)
}

/// The warning that the VAT entered in the row `index`, a payment to a supplier on `account`, gives
/// no tax credit.
fn supplier_payment_vat(index: usize, account: &str, vat: Amount) -> Notice {
    let text = format!(
        "ПДВ {} грн податкового кредиту не дає: рахунок {account} — це оплата постачальнику, вона гасить борг або стає авансом на повну суму. ПДВ враховує документ, яким оприбутковано товари чи послуги (п. 198.2 ПКУ). Якщо їх не оприбутковано окремим документом, вкажіть у рядку рахунок витрат або запасів",
        amount_text(vat),
    );
    Notice::on(
        CashNotice::SupplierPaymentVat,
        FieldError::new(
            row_path(index, ExpenseLine::F.vat_amount.name()),
            row_msg(index, &text),
        ),
    )
}

/// The rule code of the derived «Валюта добових» ([`derive_per_diem_currency`]).
pub(crate) const PER_DIEM_CURRENCY_RULE: &str = "cash.perDiemCurrency";

/// The rule code of the derived «Днів добових» ([`derive_per_diem_days`]).
pub(crate) const PER_DIEM_DAYS_RULE: &str = "cash.perDiemDays";

/// The derived «Валюта добових»: for a trip abroad it is «Валюта» of the report, or for a report in
/// hryvnias the euro, the currency of the norm of
/// пп. 170.9.1 ПКУ (80 євро), until the accountant chooses the currency paid. A trip within Ukraine
/// has none.
pub(crate) fn derive_per_diem_currency(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let h = AdvanceReportHeader::F;
    let abroad = scope
        .header
        .read(h.trip_kind)
        // saturate(input): a blank or malformed trip kind in a draft means a trip within Ukraine;
        // the header check reports a malformed one
        .ok()
        .flatten()
        == Some(model::TripKind::Abroad);
    if !abroad {
        return Ok(Some(Value::Null));
    }
    // The advance in a currency is what the per diem is paid from.
    if let Some(currency) = scope.value(h.currency).filter(|c| !derived::blank(c)) {
        return Ok(Some(currency.clone()));
    }
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    Ok(reads
        .catalog_by_code(Currency::CODE, NORM_CURRENCY.as_str())?
        .map(|eur| Value::String(eur.id.to_string())))
}

/// The derived «Днів добових»: the days of the trip, both ends included, until the
/// accountant enters others (the order of the trip may count fewer); none without the dates.
pub(crate) fn derive_per_diem_days(
    _ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let h = AdvanceReportHeader::F;
    let (from, to) = (
        // saturate(input): a malformed date of a draft is none; the check of the field reports it
        scope.header.read(h.trip_from).ok().flatten(),
        // saturate(input): a malformed date of a draft is none; the check of the field reports it
        scope.header.read(h.trip_to).ok().flatten(),
    );
    Ok(Some(match (from, to) {
        (Some(from), Some(to)) if to >= from => {
            FieldValue::write_value(&kernel::Days::between(from, to))
        }
        _ => Value::Null,
    }))
}

/// An «Авансовий звіт» created на підставі an issue of money to the accountable person takes the
/// employee from the issue, and the currency of a foreign currency desk or account.
fn from_issue(
    ctx: &dyn module_sdk_ledger::InteractiveReads,
    spec: &MoneyDocSpec,
    issue: &Document,
    doc: &mut Document,
) -> Result<()> {
    if let Some(employee) = MoneyShared::of(issue)?.employee {
        doc.header.write(AdvanceReportHeader::F.employee, employee);
    }
    let holder = Holder::of_doc(ctx, spec.holder, issue)?;
    if holder.is_foreign()
        && let Some(card) = ctx.catalog_by_code(Currency::CODE, &holder.currency)?
    {
        doc.header.write(
            AdvanceReportHeader::F.currency,
            Ref::<Currency>::new(card.id),
        );
    }
    Ok(())
}

/// «Авансовий звіт» на підставі «Видатковий касовий ордер» ([`from_issue`]).
impl FromBasis<CashExpense> for AdvanceReportKind {
    fn from_basis(
        basis: &DocDraft<CashExpense>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        from_issue(ctx, &CASH_EXPENSE, &basis.doc, doc)?;
        Ok(taken.whole())
    }
}

/// «Авансовий звіт» на підставі «Списання з банківського рахунку» ([`from_issue`]).
impl FromBasis<BankPayment> for AdvanceReportKind {
    fn from_basis(
        basis: &DocDraft<BankPayment>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        from_issue(ctx, &BANK_PAYMENT, &basis.doc, doc)?;
        Ok(taken.whole())
    }
}

/// The rule for the per diem's expense item (the part `analytics.expense_item` of «Рахунок витрат
/// на добові», whose account is typed, 92 by default). It gives «Добові» of the chart once the
/// address has its account.
pub const PER_DIEM_ITEM_RULE: &str = "cash.perDiemItem";

/// [`PER_DIEM_ITEM_RULE`].
pub(crate) fn derive_per_diem_item(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<serde_json::Value>> {
    // The item goes only into an address that has its account (92 by default, the default of the
    // field on `doc.new` and on save): an item alone would be an address without an account.
    let has_account = scope
        .value(AdvanceReportHeader::F.per_diem_expense)
        .and_then(|a| a.get(module_sdk_ledger::meta::ADDRESS_ACCOUNT))
        .is_some_and(|a| !derived::blank(a));
    if !has_account {
        return Ok(None);
    }
    Ok(
        seeded_ref::<ExpenseItem>(ctx, ExpenseItem::PER_DIEM.code())?
            .map(|item| serde_json::Value::String(item.id().to_string())),
    )
}
