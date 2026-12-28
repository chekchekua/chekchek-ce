//! The settlements of a Дія Сіті resident with single tax payers for a year, and the limit of 20 %
//! of the expenses «від будь-якої діяльності». One function serves both rules of the Tax Code that
//! measure them:
//! * пп. 140.5.17 ПКУ (a resident on the general conditions): «на суму вартості майна, робіт,
//!   послуг (крім роялті), придбаного (придбаних) … у платників єдиного податку протягом
//!   податкового (звітного) року, в розмірі, що перевищує 20 відсотків суми витрат від будь-якої
//!   діяльності, визначених за показниками Звіту про фінансові результати … за попередній річний
//!   звітний період»: the **purchases** ([`purchases`], РІ 3.1.15);
//! * пп. 141.9¹.2.12, 135.2.1.15 ПКУ (a resident on the special conditions): «коштів та/або
//!   вартості майна (крім податку на додану вартість, якщо він застосовується), виплачених
//!   (переданого) у зв'язку з придбанням майна, робіт, послуг (крім роялті) у платників єдиного
//!   податку протягом податкового (звітного) року в розмірі, що перевищує 20 відсотків суми витрат
//!   …»: the **payments** ([`payments_base`], рядок 33 додатка ДІЯ).
//!
//! The expenses «від будь-якої діяльності» are those of «операційною, фінансовою та інвестиційною
//! діяльністю» (абз. 1 of both): line 2285 of form 2-м without the profit tax 2300. They are the
//! previous year's figure from the single provider
//! ([`module_sdk_ledger::year_frame::prior_year::figure`]: the ledger, the comparatives of the
//! statements or a value entered, with its source). An unknown figure is never read as «zero, so a
//! new resident»: only a legal entity «зареєстровані протягом звітного (податкового) року
//! (новостворені)» (абз. 2 of both) takes the expenses of the current year, by the date of its
//! state registration on the organization card (`stateRegistrationDate`). A figure the program does
//! not know leaves the limit unknown and says so ([`ExpensesBasis::Unknown`]).

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyTaxSystem, OrganizationData};
use module_sdk_ledger::gl::{CorrDetailRow, CorrQuery};
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kernel::{PriorYearSource, Rounding, Share};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::MovementQuery;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{Kind, RegisterRecord as _, TypedRow};
use module_sdk_ledger::vat::payment::paid_base;
use module_sdk_ledger::year_frame::{PriorColumn, YearFrame, prior_year};
use serde::Serialize;

use crate::domain::format::money;
use crate::ports::income_statement;

/// Settlement accounts of the purchases from suppliers (Інструкція № 291: 63, 685).
const PURCHASE_ACCOUNTS: &[&str] = &[
    module_sdk_ledger::acc::SUPPLIERS_GROUP.code(),
    module_sdk_ledger::acc::OTHER_CREDITORS.code(),
];
/// Prepayments issued to a supplier (Інструкція № 291: 371) are payments too.
const PREPAYMENTS: &str = acc::ADVANCES_ISSUED.code();
/// Corresponding accounts of a credit of 63 / 685 that are not the value of a purchase: cash (a
/// refund from the supplier), the tax credit of VAT (641, 644: the value is taken without VAT (а)),
/// the settlements themselves and the opening balances (00: a debt of the previous year, not a
/// purchase of this one).
const NOT_PURCHASE_CORR: &[&str] = &[
    module_sdk_ledger::acc::OPENING_BALANCES.code(),
    module_sdk_ledger::acc::CASH.code(),
    module_sdk_ledger::acc::BANK_ACCOUNTS.code(),
    module_sdk_ledger::acc::OTHER_FUNDS.code(),
    module_sdk_ledger::acc::TAXES.code(),
    module_sdk_ledger::acc::TAX_CREDIT.code(),
    module_sdk_ledger::acc::SUPPLIERS_GROUP.code(),
    module_sdk_ledger::acc::OTHER_CREDITORS.code(),
    module_sdk_ledger::acc::OTHER_DEBTORS_GROUP.code(),
];
/// Corresponding accounts of a debit of 63 / 685 / 371 that pay the supplier: cash and the
/// bank (пп. 137.10.4.1 ПКУ).
const PAYMENT_CORR: &[&str] = &[
    module_sdk_ledger::acc::CASH.code(),
    module_sdk_ledger::acc::BANK_ACCOUNTS.code(),
    module_sdk_ledger::acc::OTHER_FUNDS.code(),
];
/// The tax credit of VAT among the purchases (641, 644): the VAT of a supplier on the single tax
/// who is a VAT payer.
const VAT_CORR: &[&str] = &[
    module_sdk_ledger::acc::TAXES.code(),
    module_sdk_ledger::acc::TAX_CREDIT.code(),
];

/// What the ledger says of one supplier for a period.
#[derive(Default)]
struct Party {
    /// The value of the purchases without VAT.
    purchases: Amount,
    /// The VAT of the purchases (Дт 641, 644).
    vat: Amount,
    /// The money paid less the money returned, by document.
    money: BTreeMap<Id, Amount>,
}

impl Party {
    /// Adds a turnover of `account` with the supplier.
    fn add(&mut self, account: &str, r: &CorrDetailRow) {
        let starts = |list: &[&str]| list.iter().any(|c| r.corr.starts_with(c));
        if let (true, Some(document)) = (starts(PAYMENT_CORR), r.recorder) {
            *self.money.entry(document).or_default() += r.dr - r.cr;
        }
        if account == PREPAYMENTS {
            return;
        }
        if starts(VAT_CORR) {
            self.vat += r.cr - r.dr;
        } else if !starts(NOT_PURCHASE_CORR) {
            self.purchases += r.cr - r.dr;
        }
    }
}

/// The turnovers of `org` with the counterparties whose card says «єдиний податок» (any group)
/// for `from..=to`. The program does not tell apart the status of the supplier on the date of a
/// prepayment (абз. 3) or the royalties (Обмеження).
fn parties(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<Id, Party>> {
    let mut suppliers = Suppliers {
        ctx,
        single: BTreeMap::new(),
    };
    let mut parties: BTreeMap<Id, Party> = BTreeMap::new();
    let accounts = PURCHASE_ACCOUNTS
        .iter()
        .chain(std::iter::once(&PREPAYMENTS));
    for account in accounts {
        if ctx.account(account)?.is_none() {
            continue;
        }
        let q = CorrQuery::new(account, from, to)
            .by_subconto(1)
            .by_recorder();
        for r in ctx.corr_turnovers_by_subconto(org, &q)? {
            if let Some(supplier) = suppliers.on_single_tax(&r)? {
                parties.entry(supplier).or_default().add(account, &r);
            }
        }
    }
    Ok(parties)
}

/// The counterparties of the settlement accounts and whether each pays the single tax.
struct Suppliers<'a> {
    ctx: &'a dyn PostingReads,
    single: BTreeMap<Id, bool>,
}

impl Suppliers<'_> {
    /// The supplier of the turnover, when it is a payer of the single tax.
    fn on_single_tax(&mut self, r: &CorrDetailRow) -> Result<Option<Id>> {
        let Some(cp) = r.sub[0].as_deref().filter(|_| !r.corr.is_empty()) else {
            return Ok(None);
        };
        // The subconto of 631 / 632 / 371 is a counterparty id (the chart): a damaged one is an
        // error of the books, as a failed read of the card.
        let id = Id::parse(cp).map_err(|e| {
            Error::internal(format!(
                "аналітика «Контрагенти» — «{cp}», а не код контрагента: {e}"
            ))
        })?;
        if let Some(single) = self.single.get(&id) {
            return Ok(single.then_some(id));
        }
        let single = match self.ctx.catalog_item_opt(&id)? {
            Some(card) => is_single_tax(&card)?,
            None => false,
        };
        self.single.insert(id, single);
        Ok(single.then_some(id))
    }
}

/// The value of the purchases of `org` from the payers of the single tax without VAT (Кт 63, 685
/// against anything but cash, VAT, the settlements and the opening balances), пп. 140.5.17.
pub fn purchases(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<Amount> {
    Ok(parties(ctx, org, from, to)?
        .values()
        .map(|p| p.purchases)
        .sum())
}

/// The money paid to one supplier who charges VAT: what the documents named by the payments say of
/// its VAT, and the rest.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct PaidMoney {
    /// Paid for the goods and services of a document the payment names.
    named: Amount,
    /// The VAT of those goods and services.
    named_vat: Amount,
    /// Paid under a contract, by a payment that names no document.
    other: Amount,
}

/// The VAT in the money paid to a supplier.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct VatOfMoney {
    /// By the documents paid.
    exact: Amount,
    /// An estimate for the payments that name no document.
    estimated: Amount,
}

impl PaidMoney {
    /// The VAT of the money, when the period's purchases from the supplier are `purchases` without
    /// VAT and `vat`. A payment for the goods of a document has the VAT of these goods. A payment
    /// that names no document pays, in the program's estimate, for what the documents leave
    /// unpaid, at the share of VAT in it, so that a supplier paid in full gives the VAT of its
    /// purchases. The law gives no rule for such a payment (a provisional decision).
    fn vat(self, purchases: Amount, vat: Amount) -> VatOfMoney {
        let all = purchases + vat;
        let left = all - self.named;
        let (part, whole) = if left > Amount::ZERO {
            ((vat - self.named_vat).max_of(Amount::ZERO), left)
        } else {
            (vat, all)
        };
        VatOfMoney {
            exact: self.named_vat,
            estimated: share_of(self.other, part, whole),
        }
    }
}

/// The part of `money` at the share `part` / `whole`. Nothing but VAT in `whole` (a payment of
/// another year took the rest) is no share of a supply, so the money has no VAT.
fn share_of(money: Amount, part: Amount, whole: Amount) -> Amount {
    if !part.is_positive() || whole <= part {
        return Amount::ZERO;
    }
    match Share::of(part.exact(), whole.exact()) {
        Some(Ok(share)) => money.part(share, Rounding::Kopeck),
        Some(Err(_)) | None => Amount::ZERO,
    }
}

/// The payments to the payers of the single tax for a period.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SingleTaxPayments {
    /// The payments without VAT (Дт 63, 685, 371 against cash).
    amount: Amount,
    vat: Amount,
    /// The part of `vat` that is an estimate ([`PaidMoney::vat`]).
    vat_estimated: Amount,
}

/// The payments of `org` to the payers of the single tax, without the VAT in them. The VAT is
/// taken out only here: «крім податку на додану вартість, якщо він застосовується» (пп.
/// 135.2.1.15) read as said of the money too (a provisional decision).
fn payments(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<SingleTaxPayments> {
    let parties = parties(ctx, org, from, to)?;
    let events = payment_vat(ctx, org, from, to)?;
    let mut out = SingleTaxPayments::default();
    for (supplier, p) in &parties {
        let money: Amount = p.money.values().copied().sum();
        let events = events.get(supplier);
        let vat = if p.vat.is_positive() || events.is_some() {
            paid_money(ctx, supplier, &p.money, events)?.vat(p.purchases, p.vat)
        } else {
            VatOfMoney::default()
        };
        let whole = vat.exact + vat.estimated;
        out.amount += money - whole;
        out.vat += whole;
        out.vat_estimated += vat.estimated;
    }
    Ok(out)
}

/// The VAT of payments by document.
type VatByDocument = BTreeMap<Id, Amount>;

/// The VAT of the payments to each supplier: the first events of the tax credit (п. 198.2
/// ПКУ), which the money documents compute at the rates of the goods paid for. A payment without
/// VAT writes no event.
fn payment_vat(
    ctx: &dyn PostingReads,
    org: &Id,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<BTreeMap<Id, VatByDocument>> {
    let event = VatEventRecord::F;
    let q = MovementQuery::new(VatEventRecord::CODE, *org)
        .after(MomentBound::start_of_day(from))
        .through(MomentBound::end_of_day(to))
        .filter(
            DimFilter::new()
                .eq(event.direction.name(), VatDirection::In.code())
                .eq(event.event.name(), VatEventKind::Payment.code()),
        );
    let mut out: BTreeMap<Id, VatByDocument> = BTreeMap::new();
    for m in ctx.movements(&q)? {
        let record = VatEventRecord::from_movement(&m)?;
        let Some(supplier) = record.counterparty else {
            continue;
        };
        let vat = record.vat_amount;
        let documents = out.entry(supplier.id()).or_default();
        *documents.entry(m.recorder_id).or_default() += if m.sign < 0 { -vat } else { vat };
    }
    Ok(out)
}

/// Splits the money of a supplier by whether its document names what it pays for (the supplier's
/// invoice or the receipt). Money returned has the VAT of its own event, at the rates of the
/// advance returned, when some of the payments name their documents.
fn paid_money(
    ctx: &dyn PostingReads,
    supplier: &Id,
    money: &BTreeMap<Id, Amount>,
    events: Option<&VatByDocument>,
) -> Result<PaidMoney> {
    let vat_of = |document: &Id| match events.and_then(|e| e.get(document)) {
        Some(vat) => *vat,
        None => Amount::ZERO,
    };
    let mut out = PaidMoney::default();
    let mut returned = Vec::new();
    for (document, amount) in money {
        if amount.is_negative() {
            returned.push((document, *amount));
            continue;
        }
        let payment = ctx.document(document)?;
        if paid_base(ctx, &payment, Side::Supplier, supplier)?.is_some() {
            out.named += *amount;
            out.named_vat += vat_of(document);
        } else {
            out.other += *amount;
        }
    }
    let named = !out.named.is_zero();
    for (document, amount) in returned {
        if named {
            out.named += amount;
            out.named_vat += vat_of(document);
        } else {
            out.other += amount;
        }
    }
    Ok(out)
}

/// The counterparty is a payer of the single tax by its card (any group).
fn is_single_tax(card: &CatalogItem) -> Result<bool> {
    Ok(
        match card.data_draft::<CounterpartyData>().strict()?.tax_system {
            Some(
                CounterpartyTaxSystem::Single1
                | CounterpartyTaxSystem::Single2
                | CounterpartyTaxSystem::Single3
                | CounterpartyTaxSystem::Single4,
            ) => true,
            Some(CounterpartyTaxSystem::Unknown | CounterpartyTaxSystem::General) | None => false,
        },
    )
}

/// Where the expenses the limit is measured against come from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[schemars(rename = "ClosingSingleTaxExpensesBasis")]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExpensesBasis {
    /// The expenses of the previous year from the ledger (the program has that year).
    Ledger,
    /// The expenses of the previous year from the comparatives of the statements.
    Comparatives,
    /// The expenses of the previous year entered over the ledger (the comparatives entered while
    /// the program has that year).
    Entered,
    /// A legal entity registered within the year (абз. 2): the expenses of the current year.
    CurrentYear,
    /// The program does not know the expenses of the previous year: the limit is unknown.
    #[default]
    Unknown,
}

impl ExpensesBasis {
    fn of(source: PriorYearSource) -> ExpensesBasis {
        match source {
            PriorYearSource::Ledger => ExpensesBasis::Ledger,
            PriorYearSource::Comparatives => ExpensesBasis::Comparatives,
            PriorYearSource::Entered => ExpensesBasis::Entered,
        }
    }

    /// The source after «від»: «витрат 2025 року з обліку», «витрат 2025 року з порівняльних
    /// показників звіту про фінансові результати».
    pub fn text(self, year: i32) -> String {
        let prev = year - 1;
        match self {
            ExpensesBasis::Ledger => format!("витрат {prev} року з обліку"),
            ExpensesBasis::Comparatives => format!(
                "витрат {prev} року з порівняльних показників звіту про фінансові результати"
            ),
            ExpensesBasis::Entered => format!(
                "витрат {prev} року з введених порівняльних показників звіту про фінансові результати"
            ),
            ExpensesBasis::CurrentYear => format!(
                "витрат {year} року: підприємство зареєстроване в {year} році (новостворене)"
            ),
            ExpensesBasis::Unknown => format!("витрат {prev} року, яких у програмі немає"),
        }
    }
}

/// The limit of 20 % for a year to date.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SingleTaxLimit {
    pub share: Share,
    /// The expenses «від будь-якої діяльності» (line 2285 of form 2-м); `None` if unknown.
    pub expenses: Option<Amount>,
    pub basis: ExpensesBasis,
    /// `expenses × share`, or `None` if unknown.
    pub limit: Option<Amount>,
}

impl SingleTaxLimit {
    /// The excess of `amount` over the limit. An unknown limit gives no excess (the step and the
    /// return report that the limit is unknown: [`SingleTaxLimit::unknown_text`]).
    pub fn excess(&self, amount: Amount) -> Amount {
        match self.limit {
            Some(l) => (amount - l).max_of(Amount::ZERO),
            // unknown: the step and the return warn ([`SingleTaxLimit::unknown_text`])
            None => Amount::ZERO,
        }
    }

    /// The text about an unknown limit; `None` if the limit is known.
    pub fn unknown_text(&self, year: i32, amount: Amount, what: &str) -> Option<String> {
        let prev = year - 1;
        (self.limit.is_none() && amount > Amount::ZERO).then(|| {
            format!(
                "Межу 20 % для {what} у платників єдиного податку ({}) не визначено: витрати {prev} року невідомі — облік у програмі за {prev} рік не ведеться, а у порівняльних показниках форми № 2 за {prev} рік немає жодного рядка витрат. Перевищення не враховано. Внесіть рядки витрат або підсумок «Разом витрати» («Фінансова звітність» → «Порівняльні показники»); якщо витрат не було, внесіть 0,00. Для підприємства, зареєстрованого в {year} році, вкажіть дату державної реєстрації в картці організації",
                money(amount),
            )
        })
    }
}

/// The limit for the year of `to` with `share`: the expenses of the previous year, or of the
/// year to `to` for a legal entity registered in that year (see the module).
pub fn limit(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    share: Share,
    from: NaiveDate,
    to: NaiveDate,
) -> Result<SingleTaxLimit> {
    let year = Year::of(to);
    // Only the date of the state registration is read: another field of the card is not judged.
    let registered = ctx
        .catalog_item_of(Organization::CODE, org)?
        .data
        .read(OrganizationData::F.state_registration_date)?;
    let (expenses, basis) = if registered.is_some_and(|d| d.year() == year.get()) {
        (
            Some(income_statement::totals(ctx, org, from, to)?.expenses),
            ExpensesBasis::CurrentYear,
        )
    } else {
        let frame = YearFrame::of(ctx, org, year)?;
        match prior_year::figure(
            ctx,
            &frame,
            "2-м",
            PriorColumn::PreviousYear,
            "2285",
            year.last_day(),
        )? {
            Some(f) => (Some(f.amount()), ExpensesBasis::of(f.source())),
            None => (None, ExpensesBasis::Unknown),
        }
    };
    Ok(SingleTaxLimit {
        share,
        expenses,
        basis,
        limit: expenses.map(|e| e.part(share, Rounding::Kopeck)),
    })
}

/// The base of пп. 141.9¹.2.12 ПКУ of a resident on the special conditions for its part of the year
/// up to `to` (рядок 33 додатка ДІЯ): the payments to single tax payers above the limit, and what
/// the «Операція з виведення капіталу» documents of that kind declared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SingleTaxPaymentsBase {
    /// The first day of the part of the year on the special conditions.
    pub from: NaiveDate,
    pub to: NaiveDate,
    /// The payments without VAT to the payers of the single tax.
    pub payments: Amount,
    /// The VAT taken out of the payments.
    pub payments_vat: Amount,
    /// The part of it that is an estimate: the payments that name no document.
    pub payments_vat_estimated: Amount,
    /// The day the books start when it is after `from` (the first day of the part of the year):
    /// payments before that day are not in the program.
    pub books_from: Option<NaiveDate>,
    pub limit: SingleTaxLimit,
    /// `max(0, payments − limit)`: the base the ledger gives (zero when the limit is unknown).
    pub excess: Amount,
    /// The base of the documents of the kind «Оплата платникам єдиного податку понад 20 %»
    /// for the same days.
    pub declared: Amount,
}

impl SingleTaxPaymentsBase {
    /// The base still to be declared: `excess − declared` (negative if more is declared than the
    /// ledger gives).
    pub fn remaining(&self) -> Amount {
        self.excess - self.declared
    }

    /// The VAT taken out of the payments, and how it is found.
    fn vat_text(&self) -> String {
        // «крім податку на додану вартість» (пп. 135.2.1.15): the VAT of the documents paid, and
        // an estimate for the payments that name none.
        if self.payments_vat.is_zero() {
            return String::new();
        }
        let how = if self.payments_vat_estimated.is_zero() {
            "за оплаченими документами".to_string()
        } else if self.payments_vat_estimated == self.payments_vat {
            "оцінка: частка ПДВ у придбаному в постачальника — платника ПДВ".to_string()
        } else {
            format!(
                "за оплаченими документами, з них {} — оцінка для оплат без документа: частка ПДВ у ще не оплаченому",
                money(self.payments_vat_estimated)
            )
        };
        format!(
            " (без ПДВ {} — {how}, тимчасове рішення, правило уточнюється; ДПС відносить «крім ПДВ» до вартості майна, а не до коштів (ЗІР, категорія 102.24, № 44208), — тоді база більша на цю суму)",
            money(self.payments_vat)
        )
    }

    /// The text of the computation (the step, the return).
    pub fn text(&self) -> String {
        let year = self.to.year();
        let limit = match (self.limit.limit, self.limit.expenses) {
            (Some(l), Some(e)) => format!(
                "межа {} від {} ({}) = {}",
                self.limit.share.format_ua(),
                self.limit.basis.text(year),
                money(e),
                money(l)
            ),
            _ => format!("межу не визначено: немає {}", self.limit.basis.text(year)),
        };
        let vat = self.vat_text();
        let start = match self.books_from {
            Some(d) => format!(
                "; облік у програмі ведеться з {}: оплати до цієї дати не враховано — база може бути заниженою",
                module_sdk_ledger::kernel::format_date_ua(d)
            ),
            None => String::new(),
        };
        format!(
            "Оплата платникам єдиного податку з {} по {}: {}{vat}; {limit}; перевищення (база рядка 33 додатка ДІЯ, пп. 141.9¹.2.12 ПКУ) — {}; задекларовано операціями з виведення капіталу — {}{start}",
            module_sdk_ledger::kernel::format_date_ua(self.from),
            module_sdk_ledger::kernel::format_date_ua(self.to),
            money(self.payments),
            money(self.excess),
            money(self.declared)
        )
    }

    /// A warning when the documents declare a base other than the ledger gives, or when the limit
    /// is unknown. `None` if they agree.
    pub fn warning(&self) -> Option<String> {
        if let Some(text) =
            self.limit
                .unknown_text(self.to.year(), self.payments, "оплат (пп. 141.9¹.2.12 ПКУ)")
        {
            return Some(text);
        }
        let rest = self.remaining();
        if rest.is_zero() {
            return None;
        }
        Some(if rest > Amount::ZERO {
            format!(
                "За обліком база пп. 141.9¹.2.12 ПКУ більша за задекларовану на {}: оформіть «Операцію з виведення капіталу (Дія Сіті)» виду «Оплата платникам єдиного податку понад 20 % витрат попереднього року» — порожню базу заповнить програма",
                money(rest)
            )
        } else {
            format!(
                "Операціями виду «Оплата платникам єдиного податку понад 20 % витрат попереднього року» задекларовано на {} більше, ніж дає облік: перевірте оплати й ознаку «єдиний податок» у картках контрагентів",
                money(rest.abs())
            )
        })
    }
}

/// The base of пп. 141.9¹.2.12 for the part of the year on the special conditions that contains
/// `to`, up to `to`. `None` if the organization is not a resident on the special conditions on
/// `to`, or the rule is not in force.
pub fn payments_base(
    ctx: &dyn PostingReads,
    org: &Id,
    to: NaiveDate,
) -> Result<Option<SingleTaxPaymentsBase>> {
    use crate::model::norms::SINGLE_TAX_PAYMENTS_SHARE;
    use crate::queries::capital_tax::{WithdrawalKind, kind_totals, regime_period_of};
    let Some((share, _)) = SINGLE_TAX_PAYMENTS_SHARE.version(ctx, to)? else {
        return Ok(None);
    };
    let part = regime_period_of(ctx, org, to)?;
    if !part.special || !ctx.tax_regime(org, to)?.special_conditions() {
        return Ok(None);
    }
    let from = part.from;
    let paid = payments(ctx, org, from, to)?;
    let limit = limit(ctx, org, share, from, to)?;
    let books_from = books_after(ctx, org, from)?;
    let excess = limit.excess(paid.amount);
    let declared = kind_totals(ctx, org, from, to)?
        .iter()
        .filter(|k| k.kind() == WithdrawalKind::SingleTaxPaymentsExcess)
        .map(|k| k.base)
        .sum();
    Ok(Some(SingleTaxPaymentsBase {
        from,
        to,
        payments: paid.amount,
        payments_vat: paid.vat,
        payments_vat_estimated: paid.vat_estimated,
        books_from,
        limit,
        excess,
        declared,
    }))
}

/// The first day of the books if it is after `from` in the same year, else `None`. Then the books
/// started mid-year: the purchases and payments before that day are not in the program, so РІ
/// 3.1.15 and рядок 33 may be understated.
pub fn books_after(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    from: NaiveDate,
) -> Result<Option<NaiveDate>> {
    let frame = YearFrame::of(ctx, org, Year::of(from))?;
    let books = frame.books_from();
    Ok((books > from).then_some(books))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paid(named: i64, named_vat: i64, other: i64) -> PaidMoney {
        PaidMoney {
            named: Amount::from_int(named),
            named_vat: Amount::from_int(named_vat),
            other: Amount::from_int(other),
        }
    }

    /// Bought: 100 000 exempt and 50 000 + 10 000 of VAT.
    fn vat(money: PaidMoney) -> (Amount, Amount) {
        let v = money.vat(Amount::from_int(150_000), Amount::from_int(10_000));
        (v.exact, v.estimated)
    }

    #[test]
    fn a_payment_has_the_vat_of_the_document_it_names() {
        let ten = Amount::from_int(10_000);
        assert_eq!(vat(paid(60_000, 10_000, 0)), (ten, Amount::ZERO));
        assert_eq!(vat(paid(100_000, 0, 0)), (Amount::ZERO, Amount::ZERO));
    }

    #[test]
    fn a_payment_that_names_no_document_has_the_share_of_what_is_left_unpaid() {
        let ten = Amount::from_int(10_000);
        // No documents named: 60 000 × 10 / 160.
        assert_eq!(
            vat(paid(0, 0, 60_000)),
            (Amount::ZERO, Amount::from_int(3_750))
        );
        // The exempt supply is paid by its document: the rest is the taxed one.
        assert_eq!(vat(paid(100_000, 0, 60_000)), (Amount::ZERO, ten));
        // The taxed supply is paid by its document: the rest has no VAT.
        assert_eq!(vat(paid(60_000, 10_000, 100_000)), (ten, Amount::ZERO));
    }

    #[test]
    fn money_above_the_purchases_takes_the_share_of_the_whole() {
        assert_eq!(
            vat(paid(160_000, 10_000, 16_000)),
            (Amount::from_int(10_000), Amount::from_int(1_000))
        );
    }
}
