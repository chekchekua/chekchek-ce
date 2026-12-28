//! «Купівля валюти» (`cash.currency_purchase`).
//!
//! The bank debits hryvnias at its commercial rate and credits the currency account; the
//! currency is recorded at the official (НБУ) rate:
//! * Дт 333 Кт 311 — hryvnias transferred for the purchase (currency amount × commercial rate);
//! * Дт 312 Кт 333 — currency credited at the НБУ rate on the document date;
//! * difference: commercial > НБУ — Дт 942 Кт 333 (loss: Інструкція № 291, субрахунок 942
//!   «зокрема від'ємна різниця між ціною купівлі-продажу іноземної валюти та її балансовою
//!   вартістю»; a stored 949 of `cash.currencyPurchaseLossAccount` reads as 942 since
//!   11.12.2026), commercial < НБУ — Дт 333 Кт 711 (gain), so that 333 is closed;
//! * bank commission — Дт 92 Кт 311.
//!
//! The bank may credit the currency on a later day (`settlementDate`; the mark `inTransit` until it
//! does): the hryvnias wait on 333 (line 1165 of the balance sheet), the currency and the result
//! are booked on the day of the credit at its НБУ rate (НП(С)БО 21 п. 5) — no exchange difference
//! between the two days, for hryvnias are in transit. The commission is an expense of the day the
//! bank withheld it by its document (`commissionChargeDate`): the day of the debit — Дт 92 Кт 311, a later
//! day — out of the money in transit, Дт 333 Кт 311 with it and Дт 92 Кт 333 on that day.
//!
//! The difference between the purchase rate and the НБУ rate is not an exchange difference of
//! П(С)БО 21 (that is a recalculation of one monetary item at different rates): Інструкція до
//! Плану рахунків (наказ Мінфіну № 291) keeps «Дохід від купівлі-продажу іноземної валюти» on
//! 711; 714 is reserved for the operating exchange differences. The entries on 333
//! carry the cash-flow item `currency_exchange`: the parts between money accounts
//! are internal movements of the cash flow statement, the difference is a real flow (3095 /
//! 3190).

pub mod model;
mod posting;

pub mod print {
    pub mod currency_application;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::HolderRef;
use module_sdk_ledger::cash::{BankAccountKind, Holder, HolderKind, main_holder};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{Currency, Date};
use module_sdk_ledger::kinds::{BankAccount, CashFlowItem, ExpenseItem};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, Kind, Ref, TypedRow};

use crate::documents::common::{
    clear_statement_line_fields, holder_subs, seeded_ref, show_currency,
};
use crate::documents::currency_exchange::{
    ChartSides, CommissionDay, DateWords, Entered, Exchange, Settlement, day_moment, figures,
};
use model::CurrencyPurchaseHeader;

/// Купівля валюти.
pub struct CurrencyPurchase;

/// The main account in hryvnias and the only one in a foreign currency (`None` if there is none to
/// take).
pub(crate) type CurrentAccounts = (Option<Ref<BankAccount>>, Option<Ref<BankAccount>>);

/// The organization's bank accounts for a new exchange: the main hryvnia one and the only current one
/// in a foreign currency. With several the currency is the choice of the accountant: an account
/// filled in would sell euros instead of dollars.
pub(crate) fn current_accounts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<CurrentAccounts> {
    let mut foreign = Vec::new();
    for item in ctx.catalog_items_page(BankAccount::CODE, Some(org))? {
        let account = Holder::from_item(ctx, HolderKind::Bank, &item)?;
        if account.is_foreign()
            && account.bank_kind == BankAccountKind::Current.code()
            && account.inactive_on(date).is_none()
        {
            foreign.push(Ref::new(account.id));
        }
    }
    let currency = match foreign.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    let main = main_holder(ctx, HolderKind::Bank, org, date, Some(Currency::UAH))?;
    Ok((main.map(Ref::new), currency))
}

/// The bank account of the field `field` of an exchange, with the errors of its organization and
/// of its activity on the date in `errors`.
pub(crate) fn load_account(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    account: Option<Ref<BankAccount>>,
    field: &str,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Holder>> {
    let Some(account) = account else {
        return Ok(None);
    };
    match Holder::load(
        ctx,
        HolderKind::Bank,
        &doc.org,
        HolderRef::new(account.id()),
    ) {
        Ok(h) => {
            if let Some(msg) = h.inactive_on(doc.date) {
                errors.push(FieldError::new(field, msg));
            }
            Ok(Some(h))
        }
        Err(Error::Validation { messages }) => {
            errors.extend(
                messages
                    .into_iter()
                    .map(|m| FieldError::new(field, m.message)),
            );
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// The error of a day without the НБУ rate the exchange needs: the day it is completed (the
/// field of the date of the credit when it is a later day), and the day of the debit unless
/// `exchange` is a purchase completed later (hryvnias in transit need no rate).
pub(crate) fn check_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    e: &Entered,
    exchange: Exchange,
    currency: &str,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let settled = match e.settlement() {
        Settlement::On(d) => Some((CurrencyPurchaseHeader::F.settlement_date.name(), d)),
        Settlement::SameDay | Settlement::InTransit => None,
    };
    let debit = (exchange == Exchange::Sale || settled.is_none()).then_some(("date", e.date));
    for (field, day) in debit.into_iter().chain(settled) {
        if ctx.rate_opt(currency, day)?.is_none() {
            errors.push(FieldError::new(
                field,
                format!(
                    "Курс НБУ {currency} на {} не встановлено; задайте курс у розділі «Курси валют»",
                    kernel::format_date_ua(day)
                ),
            ));
        }
    }
    Ok(())
}

/// Writes the calculated amounts of an exchange to its header and totals (both types). `total` is
/// what leaves the hryvnia account of a purchase or arrives on that of a sale; `with_commission`
/// adds the commission to it.
pub(crate) fn write_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    with_commission: bool,
) -> Result<()> {
    let e = Entered::of(ctx, doc)?;
    let cur = e.currency_amount();
    // Both types use the same keys (`currency_sale::model::CurrencySaleHeader`).
    let h = CurrencyPurchaseHeader::F;
    if cur.is_positive() {
        doc.header.write_cur(h.currency_amount, cur);
    }
    if cur.is_positive() && e.rate.is_positive() {
        doc.header.write(h.uah_amount, e.uah_amount(cur)?);
    }
    doc.totals = Row::new();
    // A purchase whose currency is not credited yet has no НБУ value and no result, a sale in
    // transit — no result (its currency left the account at the rate of the debit).
    let in_transit = e.settlement() == Settlement::InTransit;
    let is_sale = doc.doc_type == crate::documents::currency_sale::model::CurrencySale::CODE;
    match figures(ctx, doc)?.filter(|_| is_sale || !in_transit) {
        Some(f) => {
            doc.header.write(h.nbu_rate, f.nbu_rate.rate());
            doc.header.write(h.nbu_amount, f.nbu_amount);
            let t = ExchangeTotals::F;
            doc.totals
                .write(t.currency_amount, f.currency_amount.amount());
            doc.totals.write(t.nbu_amount, f.nbu_amount);
            if in_transit {
                doc.header.unset(h.difference);
            } else {
                doc.header.write(h.difference, f.difference);
                doc.totals.write(t.difference, f.difference);
            }
            let commission = if with_commission {
                f.commission
            } else {
                Amount::ZERO
            };
            doc.totals.write(t.total, f.uah_amount + commission);
        }
        None => {
            doc.header.unset(h.nbu_rate);
            doc.header.unset(h.nbu_amount);
            doc.header.unset(h.difference);
            let e = Entered::of(ctx, doc)?;
            let commission = if with_commission {
                e.commission
            } else {
                Amount::ZERO
            };
            doc.totals
                .write(ExchangeTotals::F.total, e.uah + commission);
        }
    }
    Ok(())
}

/// A copy of an exchange is a new operation: the dates of the bank of the source are not its.
pub(crate) fn clear_bank_dates(doc: &mut Document) {
    // The same keys of the two types.
    let h = CurrencyPurchaseHeader::F;
    doc.header.unset(h.settlement_date);
    doc.header.unset(h.in_transit);
    doc.header.unset(h.commission_charge_date);
}

/// The totals of an exchange (both types).
#[derive(module_sdk_ledger::typed::DocTotals, Debug, Clone, PartialEq)]
pub(crate) struct ExchangeTotals {
    /// In the currency of the currency account.
    #[field(no_meta)]
    pub currency_amount: Option<Amount>,
    #[field(no_meta)]
    pub nbu_amount: Option<Amount>,
    #[field(no_meta)]
    pub difference: Option<Amount>,
    /// In hryvnias.
    #[field(no_meta, default)]
    pub total: Amount,
}

/// The account the money of an exchange waits on between the two days of the bank.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Transit {
    /// 333 — a purchase.
    Hryvnias,
    /// 334 — a sale of this currency.
    Currency(kernel::Currency),
    /// 334 in hryvnias, apart from the currency: the bank withheld the commission of a sale in a
    /// month before that of the credit. A month end passes between, and the closing revalues the
    /// currency on 334 to its rate; hryvnias mixed with it would come out as an exchange
    /// difference the rate never made (НП(С)БО 21 п. 4).
    Apart,
}

/// The commission of the bank for an exchange ([`commission_entry`]).
pub(crate) struct Commission<'a> {
    pub amount: Amount,
    pub day: CommissionDay,
    /// The expense item chosen (blank — «Банківські послуги»).
    pub item: Option<Ref<ExpenseItem>>,
    /// The hryvnia account of the exchange.
    pub account: &'a Holder,
    pub transit: Transit,
    pub content: &'static str,
}

/// The entry of the commission of an exchange (both types; НП(С)БО 16 п. 18 — an administrative
/// expense): from the hryvnia account on the day of the debit, out of the money in transit on the
/// later day the bank withheld it; nothing while that day is not known.
pub(crate) fn commission_entry(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    set: &mut MovementSet,
    c: Commission<'_>,
) -> Result<()> {
    let item = match c.item {
        Some(i) => Some(i),
        None => seeded_ref::<ExpenseItem>(ctx, "bank_fees")?,
    };
    let fee_cfi = seeded_ref::<CashFlowItem>(ctx, "bank_fees")?;
    let expense = acc::ADMINISTRATIVE_EXPENSES.with(item);
    match c.day {
        CommissionDay::Debit => {
            set.entry(
                GlEntry::credit_only(&c.account.gl, c.amount)
                    .dr_side(&expense)
                    .cr_subs(holder_subs(c.account, fee_cfi))
                    .content(c.content),
            );
        }
        CommissionDay::Transit(day) => {
            let entry = match c.transit {
                Transit::Apart => acc::entry(
                    expense,
                    acc::CASH_IN_TRANSIT_FOREIGN.with(fee_cfi),
                    c.amount,
                ),
                Transit::Hryvnias => {
                    acc::entry(expense, acc::CASH_IN_TRANSIT_UAH.with(fee_cfi), c.amount)
                }
                // 334 keeps the currency amount: the commission is hryvnias only in it
                Transit::Currency(currency) => acc::entry(
                    expense,
                    acc::CASH_IN_TRANSIT_FOREIGN.with(fee_cfi),
                    c.amount,
                )
                .cr_cur(kernel::CurAmount::zero(currency)),
            };
            set.entry(entry.at(day_moment(doc, day)).content(c.content));
        }
        CommissionDay::Unknown => {}
    }
    Ok(())
}

impl DocumentType for CurrencyPurchase {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of("cash.currency_purchase", "Купівля валюти", "Купівля валюти")
            .total_labels(&[
                ("currencyAmount", "Сума у валюті"),
                ("nbuAmount", "За курсом НБУ"),
                ("difference", "Різниця від купівлі (плюс — витрати)"),
                ("total", "Сума, грн"),
            ])
            .moves(&["cash"])
            .capability(Cap::CurrencyExchange)
            .number_prefix("КВ-")
            .printable()
            .header_of::<CurrencyPurchaseHeader>()
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        let (uah_account, cur_account) = current_accounts(ctx, &doc.org, doc.date)?;
        let h = CurrencyPurchaseHeader::F;
        if let Some(a) = uah_account {
            doc.header.write(h.bank_account, a);
        }
        if let Some(a) = cur_account {
            doc.header.write(h.currency_account, a);
        }
        if let Some(i) = seeded_ref::<ExpenseItem>(ctx, "currency_purchase")? {
            doc.header.write(h.expense_item, i);
        }
        if let Some(i) = seeded_ref(ctx, "currency_sale")? {
            doc.header.write(h.income_item, i);
        }
        if let Some(i) = seeded_ref::<ExpenseItem>(ctx, "bank_fees")? {
            doc.header.write(h.fee_expense_item, i);
        }
        Ok(())
    }

    fn on_copy(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _source: &Document,
    ) -> Result<()> {
        clear_statement_line_fields(doc);
        clear_bank_dates(doc);
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        write_figures(ctx, doc, true)
    }

    fn view(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        let account = CurrencyPurchaseHeader::F.currency_account;
        let holder = doc.header.read(account)?.map(|a| a.id());
        show_currency(ctx, account.name(), HolderKind::Bank, holder, out)
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Invariants of «Купівля валюти» on its structure read as a draft (the pipeline runs them on
/// posting along with the generic checks): the accounts of the exchange, the rate of the date, the
/// amount, the bank's rate and the commission. The entered amounts are read by the same code that
/// the calculations and posting use ([`Entered`]).
impl DocInvariants for model::CurrencyPurchase {
    type Reading = DocDraft<model::CurrencyPurchase>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let doc = &draft.doc;
        let e = Entered::of(ctx, doc)?;
        let h = CurrencyPurchaseHeader::F;
        let source = load_account(ctx, doc, e.bank_account, h.bank_account.name(), errors)?;
        let target = load_account(
            ctx,
            doc,
            e.currency_account,
            h.currency_account.name(),
            errors,
        )?;
        if let Some(s) = &source
            && (s.is_foreign() || s.is_vat_account())
        {
            errors.push(FieldError::new(
                h.bank_account.name(),
                format!("Рахунок «{}» не є поточним гривневим рахунком", s.name),
            ));
        }
        if let Some(t) = &target {
            if !t.is_foreign() {
                errors.push(FieldError::new(
                    h.currency_account.name(),
                    format!("Рахунок «{}» гривневий; оберіть валютний рахунок", t.name),
                ));
            } else {
                check_rate(ctx, &e, Exchange::Purchase, &t.currency, errors)?;
            }
        }
        e.check_dates(
            &DateWords {
                credited: "валюту",
                debited_of: "гривні",
            },
            errors,
        );
        if !e.currency_amount().is_positive() {
            errors.push(FieldError::new(
                h.currency_amount.name(),
                "Сума валюти має бути більшою за нуль",
            ));
        }
        if !e.rate.is_positive() {
            errors.push(FieldError::new(
                h.commercial_rate.name(),
                "Курс купівлі має бути більшим за нуль",
            ));
        }
        if e.commission.is_negative() {
            errors.push(FieldError::new(
                h.commission.name(),
                "Комісія не може бути від'ємною",
            ));
        }
        Ok(())
    }
}
