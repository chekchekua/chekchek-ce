//! «Продаж валюти» (`cash.currency_sale`).
//!
//! The currency leaves the currency account at its book value (the НБУ rate on the document
//! date) and the bank credits hryvnias at its commercial rate. Only the difference between the
//! two is income or an expense (the same rule as the purchase,
//! [`crate::documents::currency_exchange::ExchangeResult`]): НП(С)БО 15 п. 6.8 and НП(С)БО 16 п. 9.6 — the book value of currency is
//! neither income nor an expense; Інструкція № 291, субрахунки 711 і 942 — «додатна (від'ємна)
//! різниця між ціною купівлі-продажу іноземної валюти та її балансовою вартістю»:
//! * Дт 334 Кт 312 — currency transferred for sale (currency amount × НБУ rate, the book value);
//! * Дт 311 Кт 334 — hryvnias credited by the bank (currency amount × commercial rate);
//! * the result closes 334: a gain Дт 334 Кт 711, a loss Дт 942 Кт 334 — never both;
//! * bank commission — Дт 92 Кт 311 (НП(С)БО 16 п. 18: «витрати, пов'язані з купівлею-продажем
//!   валюти» are administrative).
//!
//! The bank may credit the hryvnias on a later day (`settlementDate`; the mark `inTransit` until it
//! does): the currency waits on 334, a monetary item in the currency (НП(С)БО 21 п. 4), so on the
//! day the exchange is completed it is brought to the НБУ rate of that day — Дт 334 Кт 714 /
//! Дт 945 Кт 334 (п. 8) — and the result of the sale is counted from this book value. A balance
//! sheet date between the two days revalues 334 with the other monetary items (`fx_revaluation`),
//! so the document books the change after the last of them (`posting::transit_difference`). The
//! commission withheld out of the proceeds — Дт 92 Кт 334 on the day the bank withheld it
//! (`commissionChargeDate`).
//!
//! Before it leaves, the sold currency is brought from its book value (the share of the hryvnia
//! balance of the account) to the НБУ rate of the sale date — the exchange difference of a
//! monetary item on the date of the operation, Дт 312 Кт 714 / Дт 945 Кт 312 (НП(С)БО 21 п. 8),
//! written by the calculator `fx_money` (`engine::fx::money`) by the final
//! chronology of the account; the month-end revaluation `fx_revaluation` then revalues only the
//! change of the rate after the sale.

pub mod model;
mod posting;

use module_sdk_ledger::core_catalogs::IncomeItem;
use module_sdk_ledger::kinds::ExpenseItem;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, DocInvariants, TypedRow};

use crate::documents::common::{seeded_ref, show_currency};
use crate::documents::currency_exchange::{DateWords, Entered, Exchange};
use crate::documents::currency_purchase::{
    check_rate, clear_bank_dates, current_accounts, load_account, write_figures,
};
use model::CurrencySaleHeader;
use module_sdk_ledger::cash::HolderKind;

/// Seeded expense item of the negative difference of a sale of currency (Дт 942).
pub const COST_ITEM: &str = "currency_sale_cost";

/// Продаж валюти.
pub struct CurrencySale;

impl DocumentType for CurrencySale {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of("cash.currency_sale", "Продаж валюти", "Продаж валюти")
            .total_labels(&[
                ("currencyAmount", "Сума у валюті"),
                ("nbuAmount", "За курсом НБУ"),
                ("difference", "Результат від продажу (плюс — дохід)"),
                total_labels::TOTAL,
            ])
            .moves(&["cash"])
            .capability(Cap::CurrencyExchange)
            .number_prefix("ПРВ-")
            .printable()
            .header_of::<CurrencySaleHeader>()
    }

    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        let (uah_account, cur_account) = current_accounts(ctx, &doc.org, doc.date)?;
        let h = CurrencySaleHeader::F;
        if let Some(a) = cur_account {
            doc.header.write(h.currency_account, a);
        }
        if let Some(a) = uah_account {
            doc.header.write(h.bank_account, a);
        }
        if let Some(i) = seeded_ref::<IncomeItem>(ctx, "currency_sale")? {
            doc.header.write(h.income_item, i);
        }
        if let Some(i) = seeded_ref::<ExpenseItem>(ctx, COST_ITEM)? {
            doc.header.write(h.expense_item, i);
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
        clear_bank_dates(doc);
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        write_figures(ctx, doc, false)
    }

    fn view(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        out: &mut DocView,
    ) -> Result<()> {
        let account = CurrencySaleHeader::F.currency_account;
        let holder = doc.header.read(account)?.map(|a| a.id());
        show_currency(ctx, account.name(), HolderKind::Bank, holder, out)
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Invariants of «Продаж валюти» on its structure read as a draft (the pipeline runs them on
/// posting along with the generic checks): the accounts of the exchange, the rate of the date, the
/// amount, the bank's rate and the commission. The entered amounts are read by the same code that
/// the calculations and posting use ([`Entered`]).
impl DocInvariants for model::CurrencySale {
    type Reading = DocDraft<model::CurrencySale>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let doc = &draft.doc;
        let e = Entered::of(ctx, doc)?;
        let h = CurrencySaleHeader::F;
        let source = load_account(
            ctx,
            doc,
            e.currency_account,
            h.currency_account.name(),
            errors,
        )?;
        let target = load_account(ctx, doc, e.bank_account, h.bank_account.name(), errors)?;
        if let Some(s) = &source {
            if !s.is_foreign() {
                errors.push(FieldError::new(
                    h.currency_account.name(),
                    format!("Рахунок «{}» гривневий; оберіть валютний рахунок", s.name),
                ));
            } else {
                check_rate(ctx, &e, Exchange::Sale, &s.currency, errors)?;
            }
        }
        e.check_dates(
            &DateWords {
                credited: "гривню",
                debited_of: "валюти",
            },
            errors,
        );
        if let Some(t) = &target
            && (t.is_foreign() || t.is_vat_account())
        {
            errors.push(FieldError::new(
                h.bank_account.name(),
                format!("Рахунок «{}» не є поточним гривневим рахунком", t.name),
            ));
        }
        if !e.currency_amount().is_positive() {
            errors.push(FieldError::new(
                h.currency_amount.name(),
                "Сума валюти має бути більшою за нуль",
            ));
        }
        if !e.rate.is_positive() {
            errors.push(FieldError::new(
                h.commercial_rate.name(),
                "Курс продажу має бути більшим за нуль",
            ));
        }
        let commission = e.commission;
        if commission.is_negative() {
            errors.push(FieldError::new(
                h.commission.name(),
                "Комісія не може бути від'ємною",
            ));
        } else {
            let uah = e.uah;
            if uah.is_positive() && commission > uah {
                errors.push(FieldError::new(
                    h.commission.name(),
                    format!("Комісія {commission} перевищує суму зарахування {uah}"),
                ));
            }
        }
        Ok(())
    }
}
