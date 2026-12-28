//! 4ДФ графи 4, 5 by the actual transfer to the budget: salary follows the special rule below, the
//! other cases the literal rule «за фактом перерахування».
//!
//! Порядок № 4 (наказ Мінфіну від 13.01.2015 № 4 у ред. № 243), розд. II, підрозд. 2, п. 4, пп. 2:
//! графа 4 is «фактична сума перерахованого податку на доходи фізичних осіб до бюджету у звітному
//! періоді», графа 5 «фактична сума перерахованого збору до бюджету»; графа 3: «Заробітну плату, що
//! виплачується у встановлені терміни в наступному місяці, має бути відображено в додатку 4ДФ за
//! той період, у який входить попередній місяць» (the special rule; its tax is in the 4ДФ of the
//! accrual month).
//!
//! The budget gets one tax payment for many persons, so a person's columns are built in two steps,
//! month by month from the first month with taxes in the books:
//!
//! 1. **The tax withheld from the income paid** in the month by «Виплата зарплати» (ПКУ
//!    пп. 168.1.2: the tax goes to the budget when the income is paid); a salary paid in term in
//!    the next month counts in the accrual month ([`super::paid::df_payment_month`]).
//! 2. **The difference with the budget.** The taxes that bank and cash documents paid in the month
//!    (Дт 641 / 642 «ПДФО» / «Військовий збір» Кт 30, 31, 33, less the refunds), less the taxes of
//!    the previous month's salary paid in term in this one (shown in its month) and the tax owed by
//!    the opening balances (filed by the previous program), plus the taxes of this month's salary
//!    paid in term in the next one, are compared with step 1. Of the taxes of a salary paid in term
//!    only what was transferred by that term counts for its month ([`transferred_in_term`]); the
//!    Порядок names the term for графа 3, the same term for графи 4 and 5 is derived from it:
//!    * if more was paid, it goes first to the persons whose accrued tax (графа 4а, the surcharge
//!      of Дія Сіті included) is not yet shown in графа 4 of any month (the tax paid before the
//!      income, case 2; the surcharge paid later, case 4), in proportion to it; the rest is an
//!      overpayment, split between the persons in proportion to графа 4а of the month (case 3);
//!    * if less was paid, the shortfall comes first from the persons whose графа 4 of earlier
//!      months already showed the tax of the income paid now (case 2, the month the income is
//!      paid), in proportion to it; the rest is an underpayment. When it is exactly the tax of the
//!      payroll, or of the income outside it, that tax was not transferred at all and the
//!      underpayment is its own; otherwise it is taken from step 1 in proportion.
//!
//! The income outside the payroll (dividends, a purchase from an individual, the interest of a
//! lender) takes part in both steps as a person of the payroll.
//!
//! This module decides what the Порядок does not define: how one payment is split between persons
//! (above), an overpayment that belongs to no person (a warning), графа 3 (unchanged: the income
//! paid) and the term «у строк» (ст. 115 КЗпП, seven days).

use module_sdk_ledger::kernel::{Exact, Rounding};
use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use crate::hr::Employee;
use crate::payroll::calc::{AccrualRow, T_TAXES, accrual_rows, doc_period};
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::regforms::paid::{
    PaidPiece, df_payment_month, first_paid_month, spread_payments,
};
use crate::payroll::regforms::tax_calc::{DfRow, OtherIncome, month_documents, other_income_rows};
use crate::payroll::rules::notices::PayrollFormNotice;

/// A (PDFO, military levy) pair.
type Pair = (Amount, Amount);

/// A (PDFO, military levy) pair before the rounding.
type ExactPair = (Exact, Exact);

/// The record and the income code of a 4ДФ row.
type Key = (Id, IncomeFeature);

/// What the books give a month of the simulation.
#[derive(Debug, Default, Clone)]
struct MonthData {
    /// Step 1: the taxes withheld from the income paid that belong to the 4ДФ of the month.
    withheld: BTreeMap<Key, ExactPair>,
    /// The taxes of the salary of the previous month paid in term in this month.
    before: ExactPair,
    /// The taxes of the salary of this month paid in term in the next one.
    after: ExactPair,
    /// Графа 4а / 5а by record and code (the surcharge of Дія Сіті included).
    accrued: BTreeMap<Key, Pair>,
    /// The Дія Сіті PDFO surcharge in the month's графа 4а: the PDFO withheld at 5 % on the rows
    /// that carry it, and the surcharge.
    diia_surcharge: Option<Surcharge4a>,
    /// Paid to the budget: Дт 641 / 642 Кт 30, 31, 33 less the refunds.
    to_budget: Pair,
    /// The salary of the month is paid in term in the next one (`after` before
    /// [`transferred_in_term`]).
    paid_next: bool,
}

impl MonthData {
    /// Adds the 4ДФ income outside the payroll: the taxes due with the income paid, and the taxes
    /// withheld. A row without taxes takes no part in the transfer.
    fn add_other(&mut self, other: OtherIncome, outside: &mut BTreeMap<Key, String>) {
        for r in other.rows {
            let key = (r.employee, r.income_code);
            let taxes = [r.pdfo_paid, r.ml_paid, r.pdfo_accrued, r.ml_accrued];
            if taxes.iter().all(|tax| tax.is_zero()) {
                continue;
            }
            let withheld = self.withheld.entry(key).or_default();
            withheld.0 += r.pdfo_paid.exact();
            withheld.1 += r.ml_paid.exact();
            let accrued = self.accrued.entry(key).or_default();
            accrued.0 += r.pdfo_accrued;
            accrued.1 += r.ml_accrued;
            outside.insert(key, r.rnokpp);
        }
    }
}

/// The графа 4а of a Дія Сіті month that does not comply with п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX.
/// The program shows the PDFO surcharge in it next to the withheld 5 %, while ЗІР № 44759
/// (категорія 103.25) names only the PDFO «нарахованого та утриманого за ставкою 5 відс.», so the
/// warning names both sums.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Surcharge4a {
    /// The PDFO accrued and withheld on the rows of the persons with the surcharge (5 % of the
    /// preferential income, with the tax of their other income of the same code).
    withheld: Amount,
    /// The surcharge of пп. 170.14¹.5 ПКУ (18 % − 5 %).
    added: Amount,
}

impl Surcharge4a {
    /// The notice of «Перевірити» for month `p` (the position of the ДПС).
    fn notice(self, p: Period) -> Notice {
        Notice::new(
            PayrollFormNotice::DfDiiaSurchargeColumn4a,
            format!(
                "4ДФ за {}, графа 4а (ознаки 101, 102): за місяць невідповідності вимогам п. 2, 3 ч. 1 ст. 5 Закону № 1667-IX програма показує ПДФО {} грн — нарахований і утриманий {} грн і донарахований за рахунок резидента {} грн (пп. 170.14¹.5 ПКУ). Позиція ДПС (ЗІР, категорія 103.25, № 44759): у графі 4а — лише податок, нарахований і утриманий за ставкою 5 %, тобто {} грн; де показати донарахування, вона не каже. Перевірте перед поданням, якої позиції дотримуєтеся",
                p.label_ua(),
                module_sdk_ledger::kernel::format_amount_ua(self.withheld + self.added),
                module_sdk_ledger::kernel::format_amount_ua(self.withheld),
                module_sdk_ledger::kernel::format_amount_ua(self.added),
                module_sdk_ledger::kernel::format_amount_ua(self.withheld),
            ),
        )
    }
}

/// Графи 4, 5 of month `p` by record and income code, and the warnings of «Перевірити».
#[derive(Debug, Default)]
pub(super) struct Transferred {
    pub(super) columns: BTreeMap<Key, Pair>,
    /// The columns of the rows outside the payroll, with the РНОКПП of the person.
    pub(super) outside: BTreeMap<Key, (String, Pair)>,
    pub(super) warnings: Vec<Notice>,
}

/// The opening liability of the taxes (Кт 641 / 642 of «Введення залишків»): the tax of the
/// salary before the start of accounting, reported by the previous program.
#[derive(Debug, Default, Clone, Copy)]
struct Opening {
    left: ExactPair,
}

/// Графи 4, 5 of 4ДФ of month `p` (see the module).
pub(super) fn transferred_columns(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
    kinds: &Kinds,
) -> Result<Transferred> {
    // The РНОКПП of the persons outside the payroll whose taxes go by the transfer.
    let mut outside: BTreeMap<Key, String> = BTreeMap::new();
    let (months, mut opening) = months_and_opening(ctx, org, p, kinds, &mut outside)?;
    // The cumulative графа 4 / 5 shown and графа 4а / 5а accrued by record and code.
    let mut shown: BTreeMap<Key, ExactPair> = BTreeMap::new();
    let mut accrued: BTreeMap<Key, ExactPair> = BTreeMap::new();
    let mut out = Transferred::default();
    for (m, data) in &months {
        for (k, (a, b)) in &data.accrued {
            let e = accrued.entry(*k).or_default();
            e.0 += a.exact();
            e.1 += b.exact();
        }
        let mut month_cols: BTreeMap<Key, (Amount, Amount)> = BTreeMap::new();
        let mut notes: Vec<String> = Vec::new();
        for tax in [Tax::Pdfo, Tax::MilitaryLevy] {
            let from_opening = opening.pay(tax, data);
            let month = MonthTax::of(tax, (*m, data), from_opening, (&shown, &accrued), &outside);
            let keys = &month.keys;
            let mut cols = month.base.clone();
            let diff = month.budget - month.sum_base;
            if diff.is_positive() {
                month.paid_more(diff, &mut cols, &mut notes);
            } else if diff.is_negative() {
                month.paid_less(-diff, &mut cols, &mut notes);
            }
            for (i, k) in keys.iter().enumerate() {
                let e = month_cols.entry(*k).or_default();
                match tax {
                    Tax::Pdfo => e.0 = cols[i],
                    Tax::MilitaryLevy => e.1 = cols[i],
                }
                let s = shown.entry(*k).or_default();
                match tax {
                    Tax::Pdfo => s.0 += cols[i].exact(),
                    Tax::MilitaryLevy => s.1 += cols[i].exact(),
                }
            }
        }
        if *m == p {
            month_cols.retain(|_, (a, b)| !a.is_zero() || !b.is_zero());
            for (key, columns) in month_cols {
                match outside.get(&key) {
                    Some(rnokpp) => {
                        out.outside.insert(key, (rnokpp.clone(), columns));
                    }
                    None => {
                        out.columns.insert(key, columns);
                    }
                }
            }
            out.warnings = notes
                .into_iter()
                .map(|n| {
                    Notice::new(
                        PayrollFormNotice::DfTaxTransferMismatch,
                        format!("4ДФ за {}, графи 4, 5: {n}", p.label_ua()),
                    )
                })
                .collect();
            // Warns with the ДПС position on графа 4а of a month that does not comply.
            if let Some(s) = data.diia_surcharge {
                out.warnings.push(s.notice(p));
            }
        }
    }
    Ok(out)
}

/// What the books give of the months from the first with the taxes to `p`, and the opening liability
/// of the taxes.
fn months_and_opening(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
    kinds: &Kinds,
    outside: &mut BTreeMap<Key, String>,
) -> Result<(BTreeMap<Period, MonthData>, Opening)> {
    let (budget, opening, start) = budget_by_month(ctx, org, p.next())?;
    // From the first month with the taxes in the books or with an accrual document (a civil-law act
    // withholds its tax only on the payment).
    let start = match (start, first_accrual_month(ctx, org, p)?) {
        (Some(a), Some(b)) => a.min(b),
        // saturate: a document that names no period of its own applies to the month of the form or
        // of the document (the register's rule)
        (a, b) => a.or(b).unwrap_or(p),
    }
    .min(p);
    let mut months: BTreeMap<Period, MonthData> = start
        .through(p)
        .map(|m| (m, MonthData::default()))
        .collect();
    for (m, data) in months.iter_mut() {
        // saturate: the books have nothing for this key, so its cell in the form is 0
        data.to_budget = budget.get(m).copied().unwrap_or_default().paid;
        (data.accrued, data.diia_surcharge) = accrued_taxes(ctx, org, *m, kinds)?;
        data.add_other(other_income_rows(ctx, org, *m)?, outside);
    }
    withheld_by_month(ctx, org, start, p, kinds, &mut months)?;
    transferred_in_term(&mut months, &budget);

    let opening = Opening {
        left: (opening.0.exact(), opening.1.exact()),
    };
    Ok((months, opening))
}

/// Leaves in `before` and `after` only the taxes transferred by the term of the salary: графа 4 is
/// «фактична сума перерахованого податку», and the special rule gives the accrual month what is paid
/// with the salary, by the same term as графа 3 ([`super::paid::paid_in_term`]). A tax transferred
/// later is shown in the month of its transfer.
fn transferred_in_term(
    months: &mut BTreeMap<Period, MonthData>,
    budget: &BTreeMap<Period, ToBudget>,
) {
    let within = |due: ExactPair, month: &Period| -> ExactPair {
        let Some((pdfo, ml)) = budget.get(month).map(|b| b.in_term) else {
            return ExactPair::default();
        };
        let cap = |due: Exact, paid: Amount| due.min(paid.max_of(Amount::ZERO).exact());
        (cap(due.0, pdfo), cap(due.1, ml))
    };
    for (m, data) in months.iter_mut() {
        data.paid_next = data.after != ExactPair::default();
        data.after = within(data.after, &m.next());
        data.before = within(data.before, m);
    }
}

impl Opening {
    /// Takes off the liability what the month `data` paid beyond the taxes of the salary of the month
    /// before, and returns it.
    fn pay(&mut self, tax: Tax, data: &MonthData) -> Exact {
        let paid = tax.of(data.to_budget).exact();
        let before = tax.of(data.before);
        let left = self.left_of(tax);
        let from_opening = (*left).min((paid - before).max(Exact::ZERO));
        *left -= from_opening;
        from_opening
    }

    fn left_of(&mut self, tax: Tax) -> &mut Exact {
        match tax {
            Tax::Pdfo => &mut self.left.0,
            Tax::MilitaryLevy => &mut self.left.1,
        }
    }
}

/// One tax of a month of the simulation, by the rows `keys`.
struct MonthTax<'a> {
    tax: Tax,
    month: Period,
    data: &'a MonthData,
    keys: Vec<Key>,
    /// Step 1: the tax withheld from the income paid.
    base: Vec<Amount>,
    sum_base: Amount,
    /// The cumulative графа 4 / 5 shown before the month, and графа 4а / 5а accrued to its end.
    shown: Vec<Amount>,
    accrued: Vec<Amount>,
    /// The month's budget side for the rows.
    budget: Amount,
    /// Which of the rows are outside the payroll.
    outside: Vec<bool>,
}

impl<'a> MonthTax<'a> {
    fn of(
        tax: Tax,
        (month, data): (Period, &'a MonthData),
        from_opening: Exact,
        (shown, accrued): (&BTreeMap<Key, ExactPair>, &BTreeMap<Key, ExactPair>),
        outside: &BTreeMap<Key, String>,
    ) -> Self {
        let paid = tax.of(data.to_budget).exact();
        let budget = (paid - tax.of(data.before) - from_opening + tax.of(data.after))
            .round(Rounding::Kopeck);
        let keys: BTreeSet<Key> = data
            .withheld
            .keys()
            .chain(data.accrued.keys())
            .chain(shown.keys())
            .cloned()
            .collect();
        let keys: Vec<Key> = keys.into_iter().collect();
        let column = |of: &BTreeMap<Key, ExactPair>| -> Vec<Amount> {
            keys.iter()
                // saturate: the books have nothing for this key, so its cell in the form is 0
                .map(|k| of.get(k).map(|x| tax.of(*x)).unwrap_or_default())
                .map(|sum| sum.round(Rounding::Kopeck))
                .collect()
        };
        let base = column(&data.withheld);
        MonthTax {
            tax,
            month,
            data,
            sum_base: base.iter().copied().sum(),
            base,
            shown: column(shown),
            accrued: column(accrued),
            budget,
            outside: keys.iter().map(|k| outside.contains_key(k)).collect(),
            keys,
        }
    }

    /// Графа 4а / 5а of the month in row `i`.
    fn accrued_in_month(&self, i: usize) -> Amount {
        self.data
            .accrued
            .get(&self.keys[i])
            .map(|x| self.tax.of(*x))
            // saturate: the books have nothing for this key, so its cell in the form is 0
            .unwrap_or_default()
    }

    /// The month paid `diff` more than it withheld.
    fn paid_more(&self, diff: Amount, cols: &mut [Amount], notes: &mut Vec<String>) {
        let label = self.tax.label();
        // The tax accrued and not shown yet: paid before the income or a surcharge.
        let outstanding: Vec<Amount> = (0..self.keys.len())
            .map(|i| (self.accrued[i] - self.shown[i] - self.base[i]).max_of(Amount::ZERO))
            .collect();
        let first = diff.min_of(outstanding.iter().copied().sum());
        add(cols, &split(first, &outstanding));
        let rest = diff - first;

        if rest.is_positive() {
            // An overpayment: by графа 4а of the month, else by step 1.
            let month_accrued: Vec<Amount> = (0..self.keys.len())
                .map(|i| self.accrued_in_month(i))
                .collect();
            let weights = if month_accrued.iter().any(|w| w.is_positive()) {
                month_accrued
            } else {
                self.base.clone()
            };
            if weights.iter().any(|w| w.is_positive()) {
                add(cols, &split(rest, &weights));
                notes.push(format!(
                            "до бюджету перераховано {label} на {} грн більше, ніж утримано з виплаченого доходу й нараховано до сплати (переплата) — за Порядком № 4 графа {} показує фактично перераховане, тож ця сума розподілена між особами пропорційно графі {}а. Якщо це помилка платежу, поверніть або зарахуйте переплату — наступний розрахунок покаже менше",
                            module_sdk_ledger::kernel::format_amount_ua(rest),
                            self.tax.column(),
                            self.tax.column()
                        ));
            } else {
                notes.push(format!(
                            "до бюджету перераховано {label} {} грн, а осіб з нарахованим чи утриманим податком за місяць немає — у графі {} цієї суми немає. Перевірте платіж (податок за інший місяць, штраф чи пеня на тій самій аналітиці)",
                            module_sdk_ledger::kernel::format_amount_ua(rest),
                            self.tax.column()
                        ));
            }
        }
    }

    /// The month paid `want` less than it withheld.
    fn paid_less(&self, want: Amount, cols: &mut [Amount], notes: &mut Vec<String>) {
        // Shown ahead: графа 4 of earlier months already had the tax of the income paid now.
        let ahead: Vec<Amount> = (0..self.keys.len())
            .map(|i| {
                (self.shown[i] + self.base[i] - self.accrued[i])
                    .max_of(Amount::ZERO)
                    .min_of(self.base[i])
            })
            .collect();
        let first = want.min_of(ahead.iter().copied().sum());
        sub(cols, &split(first, &ahead));

        let rest = want - first;
        let from = self.not_transferred(rest, cols);
        let take = rest.min_of(from.iter().copied().sum());
        sub(cols, &split(take, &from));

        let amount = module_sdk_ledger::kernel::format_amount_ua;
        let (label, column, month) = (self.tax.label(), self.tax.column(), self.month.label_ua());
        let in_term = if self.data.paid_next {
            " і в строк виплати його зарплати в наступному місяці"
        } else {
            ""
        };
        if take.is_positive() {
            notes.push(format!(
                "з виплаченого доходу утримано {label} {} грн, а до бюджету перераховано {} грн (Дт {} з рахунків у банку і каси за {month}{in_term}) — за Порядком № 4 графа {column} показує фактично перераховане, тож у ній на {} грн менше утриманого. Перерахуйте податок до бюджету або введіть платіж, якщо його сплачено",
                amount(self.sum_base),
                amount(self.budget.max_of(Amount::ZERO)),
                self.tax.account(),
                amount(take),
            ));
        }

        let over = rest - take;
        if over.is_positive() {
            notes.push(format!(
                "повернення {label} з бюджету на {} грн більше, ніж показано в графі {column} за місяць, — їх у розрахунку немає. Перевірте платежі",
                amount(over),
            ));
        }
    }

    /// Whose tax the underpayment `rest` is: of the payroll or of the income outside it when it is
    /// exactly that tax, else of everyone. One payment to the budget does not name the income, and
    /// the two are withheld by different documents and paid apart.
    fn not_transferred(&self, rest: Amount, cols: &[Amount]) -> Vec<Amount> {
        let left: Vec<Amount> = cols.iter().map(|c| c.max_of(Amount::ZERO)).collect();
        for outside in [true, false] {
            let own: Vec<Amount> = left
                .iter()
                .zip(&self.outside)
                .map(|(sum, of)| if *of == outside { *sum } else { Amount::ZERO })
                .collect();
            if own.iter().copied().sum::<Amount>() == rest {
                return own;
            }
        }
        left
    }
}

#[derive(Debug, Clone, Copy)]
enum Tax {
    Pdfo,
    MilitaryLevy,
}

impl Tax {
    /// The part of the tax in a (PDFO, military levy) pair.
    fn of<T>(self, x: (T, T)) -> T {
        match self {
            Tax::Pdfo => x.0,
            Tax::MilitaryLevy => x.1,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tax::Pdfo => "ПДФО",
            Tax::MilitaryLevy => "військового збору",
        }
    }

    fn column(self) -> &'static str {
        match self {
            Tax::Pdfo => "4",
            Tax::MilitaryLevy => "5",
        }
    }

    fn account(self) -> &'static str {
        match self {
            Tax::Pdfo => "641 «ПДФО»",
            Tax::MilitaryLevy => "642 «Військовий збір»",
        }
    }
}

fn split(total: Amount, weights: &[Amount]) -> Vec<Amount> {
    if total.is_zero() || !weights.iter().any(|w| w.is_positive()) {
        return vec![Amount::ZERO; weights.len()];
    }
    crate::payroll::domain::rules::split_by_weights(total, weights)
}

fn add(cols: &mut [Amount], parts: &[Amount]) {
    for (c, x) in cols.iter_mut().zip(parts) {
        *c += *x;
    }
}

fn sub(cols: &mut [Amount], parts: &[Amount]) {
    for (c, x) in cols.iter_mut().zip(parts) {
        *c -= *x;
    }
}

/// Step 1 for every month from `start` to `p`: the taxes of the accrual document parts that the
/// payments paid, by their 4ДФ month ([`df_payment_month`]), and the taxes of the salary paid in
/// term in the next month (`before` of the payment month, `after` of the accrual month), spread the
/// same way as графа 3 ([`super::paid::paid_columns`]).
fn withheld_by_month(
    ctx: &ReadCtx<'_>,
    org: &Id,
    start: Period,
    p: Period,
    kinds: &Kinds,
    months: &mut BTreeMap<Period, MonthData>,
) -> Result<()> {
    let mut candidates = Vec::new();
    for m in start.through(p.next()) {
        candidates.extend(super::paid::month_payments(ctx, org, m)?);
    }
    let first = first_paid_month(ctx, &candidates, start)?;

    spread_payments(ctx, org, kinds, first, p.next(), &mut |piece| {
        // A fee whose taxes the payment withheld without an act of the person: they count for the
        // person in the month of the payment.
        if let PaidPiece::Fee {
            pay,
            row,
            employee,
            pdfo,
            ml,
            ..
        } = &piece
        {
            if let Some(data) = months.get_mut(&Period::of(pay.date)) {
                let feature = super::paid::fee_feature(ctx, pay, *row)?;
                let e = data.withheld.entry((*employee, feature)).or_default();
                e.0 += pdfo.exact();
                e.1 += ml.exact();
            }
            return Ok(());
        }

        if let PaidPiece::Part {
            pay,
            part,
            src,
            src_month,
            share,
            ..
        } = piece
        {
            let pay_month = Period::of(pay.date);
            let dest = df_payment_month(ctx, src, src_month, pay.date)?;
            let share = Exact::new(share);
            let (mut pdfo, mut ml) = (Exact::ZERO, Exact::ZERO);
            if let Some(data) = months.get_mut(&dest) {
                for (code, (_, tp, tm)) in &part.codes {
                    let e = data.withheld.entry((part.employee, *code)).or_default();
                    e.0 += tp.exact() * share;
                    e.1 += tm.exact() * share;
                    pdfo += tp.exact() * share;
                    ml += tm.exact() * share;
                }
                if pay_month != dest {
                    data.after.0 += pdfo;
                    data.after.1 += ml;
                }
            } else {
                for (_, tp, tm) in part.codes.values() {
                    pdfo += tp.exact() * share;
                    ml += tm.exact() * share;
                }
            }
            if pay_month != dest
                && let Some(data) = months.get_mut(&pay_month)
            {
                data.before.0 += pdfo;
                data.before.1 += ml;
            }
        }
        Ok(())
    })?;

    // The withheld taxes are rounded by row, as графа 3.
    for data in months.values_mut() {
        for v in data.withheld.values_mut() {
            *v = (
                v.0.round(Rounding::Kopeck).exact(),
                v.1.round(Rounding::Kopeck).exact(),
            );
        }
    }
    Ok(())
}

/// Графа 4а / 5а of month `m` by record and income code: the taxes of the month's accrual documents
/// spread over the income codes (as [`super::tax_calc::TaxCalc::build`] does) plus the PDFO
/// surcharge of a Дія Сіті month that does not comply (пп. 170.14¹.5 ПКУ), by the preferential
/// income of the person's codes. Also returns the two графа 4а sums of the surcharge
/// ([`Surcharge4a`]) if the month has one.
fn accrued_taxes(
    ctx: &ReadCtx<'_>,
    org: &Id,
    m: Period,
    kinds: &Kinds,
) -> Result<(BTreeMap<Key, Pair>, Option<Surcharge4a>)> {
    let mut out: BTreeMap<Key, Pair> = BTreeMap::new();
    let mut employees: BTreeMap<Id, Employee> = BTreeMap::new();
    let mut pref: BTreeMap<(String, Id, IncomeFeature), Amount> = BTreeMap::new();
    for d in month_documents(ctx, org, m)? {
        // saturate: a document that names no period of its own applies to the month of the form or
        // of the document (the register's rule)
        let month = doc_period(&d)?.unwrap_or(m);
        let rows: Vec<AccrualRow> = accrual_rows(&d, month)?;
        for r in &rows {
            let k = kinds.require(&r.kind)?;
            if !k.diia_preferential || !(k.pdfo || k.military_levy) {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(e) = employees.entry(r.employee) {
                e.insert(Employee::load(ctx, &r.employee)?);
            }
            let emp = &employees[&r.employee];
            if crate::payroll::queries::diia::is_specialist(emp) {
                *pref
                    .entry((emp.person_key(), r.employee, k.income_feature))
                    .or_insert(Amount::ZERO) += r.amount;
            }
        }
        let posted =
            crate::payroll::registers::payroll_taxes::posted_parts(ctx, org, AnyDocRef(d.id))?;
        for t in d.rows(T_TAXES) {
            let Some(emp) = t.get_id("employee")? else {
                continue;
            };
            // Reads the taxes of a stored payroll document (blank is zero). A damaged amount is an
            // error that names it, so a tax never drops out of the form.
            let pdfo = t.get_amount("pdfo")?;
            let ml = t.get_amount("militaryLevy")?;
            // The parts the document posted by income feature.
            let parts = posted
                .get(&emp)
                .cloned()
                .unwrap_or_else(|| crate::payroll::domain::rules::pdfo_by_code(&[], pdfo, ml));
            for (code, part) in parts.iter() {
                let e = out.entry((emp, code)).or_default();
                e.0 += part.pdfo;
                e.1 += part.military_levy;
            }
        }
    }
    let mut surcharge: Option<Surcharge4a> = None;
    for (person, surcharges) in
        crate::payroll::queries::diia::compliance::month_surcharges(ctx, org, m)?
    {
        let pdfo_add = surcharges.pdfo;
        if !pdfo_add.is_positive() {
            continue;
        }
        let parts: Vec<(&(String, Id, IncomeFeature), &Amount)> =
            pref.iter().filter(|((k, _, _), _)| *k == person).collect();
        if parts.is_empty() {
            continue;
        }
        let shares = split(
            pdfo_add,
            &parts.iter().map(|(_, a)| **a).collect::<Vec<_>>(),
        );
        let s = surcharge.get_or_insert_with(Surcharge4a::default);
        for (((_, emp, code), _), x) in parts.iter().zip(shares) {
            let e = out.entry((*emp, *code)).or_default();
            // The withheld 5 % of the row, before the surcharge joins it.
            s.withheld += e.0;
            s.added += x;
            e.0 += x;
        }
    }
    Ok((out, surcharge))
}

/// What a month paid to the budget, less the refunds.
#[derive(Default, Clone, Copy)]
struct ToBudget {
    paid: Pair,
    /// The part paid by the term of the previous month's salary.
    in_term: Pair,
}

/// Adds `sum` to the PDFO or to the military levy of `pair`.
fn add_to(pair: &mut Pair, pdfo: bool, sum: Amount) {
    if pdfo {
        pair.0 += sum;
    } else {
        pair.1 += sum;
    }
}

/// The PDFO and the military levy paid to the budget by month up to `p` (Дт the accounts on their
/// cards, 641 / 642 as seeded, subconto «Податок» = ПДФО / військовий збір, Кт 30, 31, 33, less a
/// refund Дт 30 / 31 / 33 Кт 641 / 642), the tax owed by the opening balances (Кт 641 / 642 of
/// «Введення залишків») and the first month with any tax entry.
fn budget_by_month(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
) -> Result<(BTreeMap<Period, ToBudget>, Pair, Option<Period>)> {
    use crate::payroll::registers::payroll_taxes::tax;
    let chart = ctx.chart()?;
    let money = module_sdk_ledger::acc::MONEY.members();
    let mut by_month: BTreeMap<Period, ToBudget> = BTreeMap::new();
    let mut opening: Pair = (Amount::ZERO, Amount::ZERO);
    let mut start: Option<Period> = None;
    let mut types: BTreeMap<Id, String> = BTreeMap::new();
    for code in [tax::PDFO_ITEM, tax::MILITARY_LEVY_ITEM] {
        // The tax and the account of its settlements from its card.
        let Some(settlement) = module_sdk_ledger::core_catalogs::tax_settlement(ctx, code)? else {
            continue;
        };
        let pdfo = code == tax::PDFO_ITEM;
        let account = settlement.account();
        let item = settlement.id().to_string();
        for e in ctx.gl_entries(&EntryQuery {
            org: Some(*org),
            to: Some(p.last_day()),
            account: Some(account.into()),
            ..Default::default()
        })? {
            let month = Period::of(e.moment.date);
            let g = &e.entry;
            let of = |acc: &str, subs: &[Option<String>; 3]| {
                chart
                    .get(acc)
                    .and_then(|a| a.subconto_index("tax"))
                    .and_then(|i| subs[i].clone())
            };
            let dr_tax = chart.is_under(&g.dr, account)
                && of(&g.dr, &g.dr_sub).as_deref() == Some(item.as_str());
            let cr_tax = chart.is_under(&g.cr, account)
                && of(&g.cr, &g.cr_sub).as_deref() == Some(item.as_str());
            if !dr_tax && !cr_tax {
                continue;
            }
            // saturate: a document that names no period of its own applies to the month of the form or
            // of the document (the register's rule)
            start = Some(start.map_or(month, |s: Period| s.min(month)));
            let signed = if dr_tax && money.iter().any(|m| chart.is_under(&g.cr, m.code())) {
                g.amount
            } else if cr_tax && money.iter().any(|m| chart.is_under(&g.dr, m.code())) {
                -g.amount
            } else {
                Amount::ZERO
            };
            if !signed.is_zero() {
                let x = by_month.entry(month).or_default();
                add_to(&mut x.paid, pdfo, signed);
                if super::paid::paid_in_term(ctx, month.prev(), e.moment.date)? {
                    add_to(&mut x.in_term, pdfo, signed);
                }
            }
            if cr_tax {
                let t = match types.get(&e.recorder_id) {
                    Some(t) => t.clone(),
                    None => {
                        let t = ctx
                            .document_opt(&e.recorder_id)?
                            .map(|d| d.doc_type)
                            // saturate: the books have nothing for this key, so its cell in the form is 0
                            .unwrap_or_default();
                        types.insert(e.recorder_id, t.clone());
                        t
                    }
                };
                if t.starts_with("opening") {
                    add_to(&mut opening, pdfo, g.amount);
                }
            }
        }
    }
    Ok((by_month, opening, start))
}

/// The month of the first posted accrual document up to `p` (the monthly payroll, a separate
/// accrual, a civil-law or gig act).
fn first_accrual_month(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Option<Period>> {
    let mut types: Vec<String> = vec![
        crate::payroll::calc::ACCRUAL_DOC.to_string(),
        crate::payroll::documents::gph_act::GPH_ACT.to_string(),
    ];
    types.extend(
        crate::payroll::documents::interim::INTERIM_TYPES
            .iter()
            .map(|t| t.to_string()),
    );
    types.retain(|t| ctx.app().document_meta(t).is_some());
    let first = ctx.first_document(&DocFilter {
        org: Some(*org),
        types: Some(types),
        to: Some(p.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let Some(d) = first else {
        return Ok(None);
    };
    Ok(Some(
        doc_period(&d)?
            .unwrap_or_else(|| Period::of(d.date))
            .min(Period::of(d.date)),
    ))
}

/// Puts графи 4, 5 of month `p` into its 4ДФ rows. A person with transferred tax but no row for the
/// month gets a row with only графи 2, 4, 5 (Порядок № 4 requires only графу 2; in XSD J0510411
/// every sum column is optional).
pub(super) fn apply(
    ctx: &ReadCtx<'_>,
    df: &mut BTreeMap<Key, DfRow>,
    t: &Transferred,
) -> Result<()> {
    for r in df.values_mut() {
        r.pdfo_paid = Amount::ZERO;
        r.ml_paid = Amount::ZERO;
    }
    for ((emp, code), (pdfo, ml)) in &t.columns {
        let e = df
            .entry((*emp, *code))
            .or_insert_with(|| DfRow::new(*emp, "", *code));
        if e.rnokpp.is_empty() {
            e.rnokpp = Employee::load(ctx, emp)?.rnokpp;
            e.person.clone_from(&e.rnokpp);
        }
        e.pdfo_paid = *pdfo;
        e.ml_paid = *ml;
    }
    Ok(())
}

/// Puts графи 4, 5 of the month into its 4ДФ rows outside the payroll. A tax transferred in a month without income of the person gives a row with only графи 2,
/// 4, 5, as in [`apply`].
pub(super) fn apply_to_other(other: &mut OtherIncome, t: &Transferred) {
    for r in &mut other.rows {
        r.pdfo_paid = Amount::ZERO;
        r.ml_paid = Amount::ZERO;
    }
    for ((person, code), (rnokpp, (pdfo, ml))) in &t.outside {
        let known = other
            .rows
            .iter_mut()
            .find(|r| r.employee == *person && r.income_code == *code);
        match known {
            Some(r) => {
                r.pdfo_paid = *pdfo;
                r.ml_paid = *ml;
            }
            None => other.rows.push(DfRow {
                pdfo_paid: *pdfo,
                ml_paid: *ml,
                ..DfRow::new(*person, rnokpp, *code)
            }),
        }
    }
}
