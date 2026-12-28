//! Step 15 `fop.income_check` «Перевірка доходу для оподаткування»: checks the classification of
//! receipts (a receipt of the nature «Потребує класифікації» stops the closing), non-monetary
//! settlements (п. 291.6 ПКУ), receipts smaller than the sale and the consistency of the book with
//! the money.

use module_sdk_ledger::closing::accounting_start;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::InvoicePayments;
use module_sdk_ledger::prelude::*;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::{Gate, RuleScope};

use module_sdk_ledger::typed::{AnyDocRef, DocFields, DocTotals, FieldSet, TypedRow};

use super::active;
use module_sdk_ledger::cash::MoneyNature;

use crate::domain::calendar::roman;
use crate::domain::classify::{CashFact, Class};
use crate::model::rates::YearRates;
use crate::model::status::{FopStatus, RateClass, Timeline};
use crate::queries::{commission_twice, income, uncovered_correction};
use crate::registers::fop_income::{INCOME_BOOK_MATCHES_RECEIPTS, IncomeKind, NON_CASH_SETTLEMENT};

/// What the check reads of a money receipt of another module (`mod-cash`): the invoice it pays and
/// the amount in hryvnias, as a view by field names (the invoice is a document of any module).
#[derive(DocFields, Debug, Clone, PartialEq)]
struct ReceiptView {
    #[field(label = "Рахунок на оплату")]
    invoice: Option<AnyDocRef>,
    #[field(label = "Сума, грн")]
    amount_uah: Option<Amount>,
    #[field(label = "Сума")]
    amount: Option<Amount>,
    #[field(label = "Утримано посередником")]
    withheld_amount: Option<Amount>,
    /// The НБУ rate: only money in a foreign currency has one.
    #[field(label = "Курс НБУ")]
    rate: Option<Rate>,
}

/// What the card income date warning reads of an acquiring reimbursement of another module
/// (`mod-cash`): the days of the card operations it reimburses, that is, the days of their fiscal
/// checks.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct AcquiringView {
    #[field(label = "Операції з")]
    period_from: Option<Date>,
    #[field(label = "Операції по")]
    period_to: Option<Date>,
}

/// The total of the invoice of a receipt.
#[derive(DocTotals, Debug, Clone, PartialEq)]
struct InvoiceTotalsView {
    #[field(no_meta)]
    total: Option<Amount>,
}

pub struct IncomeCheck;

impl ClosingStep for IncomeCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        "fop.income_check"
    }
    fn label(&self) -> &str {
        // The step serves a FOP of any system and a legal entity on the single tax, which keeps no
        // book of income (абз. 5 п. 296.1 ПКУ): the label is the payer's of any kind.
        "Перевірка доходу для оподаткування"
    }
    fn order(&self) -> u32 {
        15
    }
    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let ctx = cx.read();
        let t = Timeline::load(&ctx, org)?;
        if !active(&t, period) {
            return Ok(StepOutcome::skipped());
        }

        let (from, to) = (period.first_day(), period.last_day());
        let classified = income::classified_movements(&ctx, org, from, to)?;
        let mut notices = Vec::new();
        for (f, class) in &classified {
            if t.on(f.moment.date).is_some() {
                notices.extend(classification(&ctx, org, f, class, to)?);
                notices.extend(refund_of_no_income(&ctx, org, f, class)?);
            }
        }
        for (f, class) in &classified {
            notices.extend(credited_in_another_quarter(&ctx, &t, f, class)?);
            notices.extend(credited_without_checks(&ctx, org, f, class)?);
        }
        for (f, class) in &classified {
            notices.extend(less_than_the_invoice(&ctx, f, class)?);
            notices.extend(withheld_abroad(&ctx, f, class)?);
        }
        // A record made by hand before the program booked the sales of a commission agent itself.
        notices.extend(commission_twice::notices(&ctx, org, from, to)?);
        notices.extend(uncovered_correction::notices(&ctx, org, &t, (from, to))?);

        notices.extend(super::tax_payments::of_closed_book(&ctx, org, &t, period)?);
        notices.extend(super::tax_transition::notices(&ctx, org, &t, period)?);
        notices.extend(super::registration_month::notice(&ctx, org, &t, period)?);

        let mut out = StepOutcome::default();
        out.diagnostics.extend(notices.into_iter().map(Into::into));
        // The book = the money (п. 292.1, 296.1 ПКУ) and the settlements only in money (п. 291.6
        // ПКУ): the rules of the registry `fop.income_book_matches_receipts`,
        // `fop.non_cash_settlement` (one check).
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[INCOME_BOOK_MATCHES_RECEIPTS, NON_CASH_SETTLEMENT]),
            Gate::Close,
        )?);
        Ok(out)
    }
}

/// A receipt of an unknown nature does not silently become «Інший дохід»: the month does not close
/// until the accountant classifies it. A receipt counted as other income without a decision of the
/// accountant is a warning. A receipt given back in full by the end of the month asks for no
/// decision: whatever it was, nothing of it is left in the income.
fn classification(
    ctx: &ReadCtx<'_>,
    org: &Id,
    f: &CashFact,
    class: &Class,
    to: Date,
) -> Result<Option<Notice>> {
    let needs_decision = *class == Class::NeedsDecision;
    let undecided_other = *class == Class::Income(IncomeKind::Other)
        && crate::model::overrides::get(ctx, &f.recorder)?.is_none();
    if !needs_decision && !undecided_other {
        return Ok(None);
    }
    if needs_decision && income::given_back(ctx, org, AnyDocRef(f.recorder), to)? >= f.amount {
        return Ok(None);
    }

    // saturate: a document without a title (deleted) shows blank
    let title = ctx.document_title(&f.recorder)?.unwrap_or_default();
    let amount = format::amount(f.amount);
    let notice = if needs_decision {
        Notice::new(
            FopNotice::ReceiptNeedsDecision,
            format!("Надходження {amount} грн («{title}») потребує класифікації: невідомо, чи є воно доходом"),
        )
        .cause("Проводка надходження не каже, що це за кошти: рахунок другого боку не має ролі для книги доходів (п. 292.1 ПКУ — доходом є лише кошти від діяльності; переказ між своїми рахунками, позика, власні кошти доходом не є)")
    } else {
        Notice::new(
            FopNotice::IncomeOther,
            format!("Надходження {amount} грн («{title}») включено до доходу як «інший дохід»"),
        )
        .cause("Вид операції не визначає, чи є надходження доходом (п. 292.1 ПКУ)")
    };
    Ok(Some(notice.link(Link::Document { id: f.recorder })))
}

/// A refund to a buyer made «на підставі» a receipt that is no income (a mistaken payment kept on
/// 685): the book takes out of the income a sum that never was in it.
fn refund_of_no_income(
    ctx: &ReadCtx<'_>,
    org: &Id,
    f: &CashFact,
    class: &Class,
) -> Result<Option<Notice>> {
    if *class != Class::Refund || f.nature != MoneyNature::Sale {
        return Ok(None);
    }
    let kind = crate::model::status::org_kind(ctx, org)?;
    let receipt = income::returned_receipt(ctx, org, kind, f)?;
    let of_income = |class: &Class| matches!(class, Class::Income(_));
    if receipt.is_empty() || receipt.iter().any(|(_, class)| of_income(class)) {
        return Ok(None);
    }
    // saturate: a document without a title (deleted) shows blank
    let title = ctx.document_title(&f.recorder)?.unwrap_or_default();
    let notice = Notice::new(
        FopNotice::RefundOfNoIncome,
        format!(
            "Повернення {} грн («{title}») зменшило дохід, хоча надходження, на підставі якого його введено, доходом не є",
            format::amount(f.amount)
        ),
    )
    .cause("Вид операції «Повернення коштів покупцю» зменшує дохід, а гроші надійшли не від продажу (п. 292.1, пп. 5 п. 292.11 ПКУ)")
    .link(Link::Document { id: f.recorder });
    Ok(Some(notice))
}

/// `ACCOUNT_CREDIT_DATE`: card sales are income on the date the acquirer credits them. When the
/// checks are of another quarter, the ДПС puts the income into the quarter of the checks (ЗІР
/// 107.01.03 № 44181), so the warning names the risk and its tax.
fn credited_in_another_quarter(
    ctx: &ReadCtx<'_>,
    t: &Timeline,
    f: &CashFact,
    class: &Class,
) -> Result<Option<Notice>> {
    if f.nature != MoneyNature::AcquirerCredit || !matches!(class, Class::Income(_)) {
        return Ok(None);
    }
    let Some(doc) = ctx.document_opt(&f.recorder)? else {
        return Ok(None);
    };
    let view = AcquiringView::read_draft(&doc.header).strict()?;
    let Some(check) = view.period_to.or(view.period_from) else {
        return Ok(None);
    };
    let quarter = Period::of(check).quarter_start();
    if quarter == Period::of(f.moment.date).quarter_start() {
        return Ok(None);
    }

    let rates = YearRates::load(ctx, Year::of(check))?;
    let class_on_check = t
        .on(check)
        .map(OnDate::into_value)
        .map(FopStatus::normal_class);
    let rate = match class_on_check {
        Some(RateClass::R3) => Some(rates.rate_vat),
        Some(RateClass::R5) => Some(rates.rate_novat),
        Some(
            RateClass::Fixed
            | RateClass::R15
            | RateClass::Double3
            | RateClass::Double5
            | RateClass::General
            | RateClass::Mobilized
            | RateClass::R2,
        )
        | None => None,
    };
    let (number, year) = (roman(quarter.quarter()), quarter.year());
    let what = match rate {
        Some(rate) => format!(
            "єдиний податок {number} кварталу {year} року {} і військовий збір {} можуть донарахувати зі штрафом 10 % (п. 123.1 ПКУ) і пенею",
            format::amount(YearRates::tax(f.amount, rate)),
            // The levy of the 3rd group is a share of the same income (пп. 2 пп. 1.3, пп. 1.11
            // п. 16¹ підрозд. 10 розд. XX ПКУ).
            format::amount(YearRates::tax(f.amount, rates.military_levy_rate))
        ),
        None => format!(
            "дохід {} можуть віднести до {number} кварталу {year} року",
            format::amount(f.amount)
        ),
    };
    let notice = Notice::new(
        FopNotice::CardIncomeCreditDate,
        format!("ДПС вважає датою доходу дату чека (ЗІР 107.01.03 № 44181): {what}"),
    )
    .cause("За обліковою політикою дохід від продажу з оплатою карткою визнано датою зарахування коштів від еквайра (буква п. 292.6 ПКУ), а фіскальні чеки — іншого кварталу")
    .link(Link::Document { id: f.recorder });
    Ok(Some(notice))
}

/// A commission a platform withheld from a payment in a foreign currency: the program taxes it as
/// the rest of the income, and the rate for a platform of another country is being clarified.
fn withheld_abroad(ctx: &ReadCtx<'_>, f: &CashFact, class: &Class) -> Result<Option<Notice>> {
    if !matches!(class, Class::Income(_)) || !f.withheld.is_positive() {
        return Ok(None);
    }
    let Some(doc) = ctx.document_opt(&f.recorder)? else {
        return Ok(None);
    };
    if ReceiptView::read_draft(&doc.header)
        .strict()?
        .rate
        .is_none()
    {
        return Ok(None);
    }
    let notice = Notice::new(
        FopNotice::WithheldAbroad,
        format!(
            "Посередник утримав з оплати покупця {} грн: їх включено до доходу за звичайною ставкою",
            format::amount(f.withheld)
        ),
    )
    .cause("Покупець сплатив усю суму грошима, тому дохід — уся оплата, а комісія — витрата. ДПС у листі від 26.02.2026 № 209/2/99-00-21-01-01-02 (відомий нам лише в переказі) назвала автоматичне утримання комісії платформою розрахунком не в грошовій формі: це 15 % і втрата спрощеної системи. Правило уточнюється")
    .link(Link::Document { id: f.recorder });
    Ok(Some(notice))
}

/// `CHECK_DATE`: the income is the fiscal checks, so the crediting of the acquirer for days whose
/// card sales are not in the books in full leaves the rest out of the income.
fn credited_without_checks(
    ctx: &ReadCtx<'_>,
    org: &Id,
    f: &CashFact,
    class: &Class,
) -> Result<Option<Notice>> {
    if f.nature != MoneyNature::AcquirerCredit || !matches!(class, Class::NotIncome(_)) {
        return Ok(None);
    }
    let Some(doc) = ctx.document_opt(&f.recorder)? else {
        return Ok(None);
    };
    let view = AcquiringView::read_draft(&doc.header).strict()?;
    let Some(from) = view.period_from.or(view.period_to) else {
        return Ok(None);
    };
    let to = match view.period_to {
        Some(to) if to > from => to,
        Some(_) | None => from,
    };
    // The sales of the days before the books are in the opening data.
    if accounting_start(ctx, org)?.is_some_and(|start| from < start) {
        return Ok(None);
    }

    let sold: Amount = income::classified_movements(ctx, org, from, to)?
        .iter()
        .filter(|(sale, _)| sale.nature == MoneyNature::CardSale)
        .map(|(sale, _)| {
            if sale.sign > 0 {
                sale.amount
            } else {
                -sale.amount
            }
        })
        .sum();
    if sold >= f.amount {
        return Ok(None);
    }

    let days = if from == to {
        super::date(from)
    } else {
        format!("{} – {}", super::date(from), super::date(to))
    };
    let notice = Notice::new(
        FopNotice::CreditWithoutChecks,
        format!(
            "Еквайр відшкодував {} грн за {days}, а продажів з оплатою карткою за ці дні в програмі — {} грн: у дохід єдиного податку не потрапило {} грн",
            format::amount(f.amount),
            format::amount(sold),
            format::amount(f.amount - sold)
        ),
    )
    .cause("Дохід від оплати карткою — датою фіскального чека (п. 292.6 ПКУ, ЗІР 107.01.03 № 44181), тож відшкодування еквайра доходом не стає")
    .link(Link::Document { id: f.recorder });
    Ok(Some(notice))
}

/// A receipt for an invoice smaller than the invoice: a commission may be withheld.
fn less_than_the_invoice(ctx: &ReadCtx<'_>, f: &CashFact, class: &Class) -> Result<Option<Notice>> {
    if *class != Class::Income(IncomeKind::Sale) {
        return Ok(None);
    }
    let Some(doc) = ctx.document_opt(&f.recorder)? else {
        return Ok(None);
    };
    // Reads a field of another module's money document (a view by names). Without an invoice there
    // is nothing to compare with; a damaged one is the error of its field.
    let Some(invoice) = doc.header.read(ReceiptView::F.invoice)? else {
        return Ok(None);
    };
    let Some(invoice) = ctx.document_opt(&invoice.id())? else {
        return Ok(None);
    };

    let total: Amount = invoice.totals.read_or_default(InvoiceTotalsView::F.total)?;
    // An invoice that several receipts paid in full had no commission withheld from it.
    if let Some(payments) = ctx.port::<dyn InvoicePayments>()
        && payments.paid_for(ctx, &invoice)? >= total
    {
        return Ok(None);
    }

    let view = ReceiptView::read_draft(&doc.header).strict()?;
    // A receipt in hryvnias has a blank amount in the other field.
    let credited = match (view.amount_uah, view.amount) {
        (Some(uah), Some(amount)) => uah.max_of(amount),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => Amount::ZERO,
    };
    // The buyer paid the commission of the intermediary too.
    let paid = credited + f.withheld;
    if !total.is_positive() || paid >= total || paid.is_zero() {
        return Ok(None);
    }
    let notice = Notice::new(
        FopNotice::NetSettlement,
        format!(
            "Сума надходження {} грн менша за суму продажу {} грн за рахунком {}",
            format::amount(paid),
            format::amount(total),
            invoice.number
        ),
    )
    .cause("Платіжний агент чи маркетплейс міг утримати комісію; доходом є вся сума, яку сплатив покупець (ЗІР 107.01)")
    .link(Link::Document { id: f.recorder });
    Ok(Some(notice))
}
