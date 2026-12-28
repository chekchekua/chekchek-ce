//! 4ДФ графи 3, 4, 5: what a month's payments paid of the accrual documents, that is, the income,
//! the PDFO and the military levy by person and income code ([`paid_columns`]).
//! [`super::transferred`] computes графи 4, 5 from the actual transfer to the budget.
//! [`super::tax_calc::TaxCalc::build`] builds the 4ДФ rows. The average pay of Дія Сіті by payments
//! (`diia::compliance`) ties payments to accrual documents the same way ([`spread_payments`]).

mod returned;
mod spread;

pub(super) use returned::returned_columns;
pub(crate) use spread::spread_payments;

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, TypedRow};

use crate::hr::Employee;
use crate::payroll::calc::taxes::{PartRates, row_term};
use crate::payroll::calc::{ACCRUAL_DOC, AccrualRow, T_TAXES, accrual_rows, doc_period};
use crate::payroll::documents::gph_act::GphActHeader;
use crate::payroll::documents::gph_act::advance::is_of_licence;
use crate::payroll::documents::interim::INTERIM_TYPES;
use crate::payroll::documents::payroll_accrual::model::TaxLine;
use crate::payroll::documents::salary_payment::{PAYMENT_DOC, T_PAYMENTS};
use crate::payroll::model::catalogs::accrual_kind::Kinds;
use crate::payroll::model::income_feature::IncomeFeature;
use crate::payroll::regforms::tax_calc::{DfRow, amount_of, df_parts, posted};
use crate::payroll::rules::notices::PayrollFormNotice;

/// Whether `paid_on` pays the salary of month `m` within the term set for the next month: КЗпП ч. 1
/// ст. 115 says «не пізніше семи днів після закінчення періоду, за який здійснюється виплата» (a
/// collective agreement may set an earlier day, not a later one). The number of days is the norm
/// `payroll.salary_term_days` in force on the last day of the month; before the law that set the
/// term there was none, so no payment is within it.
pub fn paid_in_term(ctx: &dyn PostingReads, m: Period, paid_on: NaiveDate) -> Result<bool> {
    if Period::of(paid_on) != m.next() {
        return Ok(false);
    }
    let end = m.last_day();
    Ok(crate::payroll::model::norms::SALARY_TERM_DAYS
        .on(ctx, end)?
        .is_some_and(|days| paid_on <= dates::add_days(end, days.get())))
}

/// The month whose 4ДФ shows a payment. Порядок заповнення (наказ МФУ № 4 у ред. № 243), 4ДФ графа
/// 3: «Заробітну плату, що виплачується у встановлені терміни в наступному місяці, має бути
/// відображено в додатку 4ДФ за той період, у який входить попередній місяць, за який заробітну
/// плату було нараховано». The salary of month M's monthly payroll paid in M+1 within the term of
/// ст. 115 КЗпП goes to M's 4ДФ; any other payment goes to the month of the payment.
pub fn df_payment_month(
    ctx: &dyn PostingReads,
    source: &Document,
    source_month: Period,
    paid_on: NaiveDate,
) -> Result<Period> {
    Ok(
        if source.doc_type == ACCRUAL_DOC && paid_in_term(ctx, source_month, paid_on)? {
            source_month
        } else {
            Period::of(paid_on)
        },
    )
}

/// The share of `emp`'s accruals in a source document that a payment of `net` covers: `net / toPay`
/// from the employee's row of the taxes table (at most 1), returned with that row. `None` if the
/// employee has no row or nothing to pay.
fn paid_share(src: &Document, emp: Id, net: Amount) -> Result<Option<(&Row, Decimal)>> {
    let Some(t) = act_row(src, emp)? else {
        return Ok(None);
    };
    let due = amount_of(t, TaxLine::F.to_pay)?;
    if !due.is_positive() {
        return Ok(None);
    }
    Ok(Some((t, (net.decimal() / due.decimal()).min(Decimal::ONE))))
}

/// The row of `emp` in the taxes table of an accrual document (of an act: its performer).
fn act_row(src: &Document, emp: Id) -> Result<Option<&Row>> {
    for t in src.rows(T_TAXES) {
        if t.read(TaxLine::F.employee)?.map(|e| e.id()) == Some(emp) {
            return Ok(Some(t));
        }
    }
    Ok(None)
}

/// Posted salary payments dated in a month.
pub(crate) fn month_payments(ctx: &ReadCtx<'_>, org: &Id, p: Period) -> Result<Vec<Document>> {
    posted(ctx, org, &[PAYMENT_DOC], p)
}

/// A part of an accrual document that an employee is paid from: one settlement account (661 / 663)
/// of the employee in the document, its net to pay and, by income code, the income and the PDFO and
/// military levy withheld from it. `left` is the share of the part not yet paid (1 → 0).
#[derive(Debug, Clone)]
pub(crate) struct SourcePart {
    /// The index of the document in [`PaidSources::docs`].
    doc: usize,
    pub(crate) employee: Id,
    account: String,
    net: Amount,
    /// Income code → (income, PDFO, military levy).
    pub(crate) codes: BTreeMap<IncomeFeature, (Amount, Amount, Amount)>,
    /// The accrual rows of the part: the employee's rows credited to its account, or for an act all
    /// the employee's rows. They show what the part pays by kind (for the preferential pay of Дія
    /// Сіті).
    pub(crate) rows: Vec<AccrualRow>,
    left: Decimal,
}

impl SourcePart {
    /// The net a share `share` of the part pays.
    pub(crate) fn net_paid(&self, share: Decimal) -> Decimal {
        self.net.decimal() * share
    }
}

/// The accrual documents that the months' payments pay: a month's monthly payroll (by its header
/// `period`) and the separate accruals dated in the month (first half, vacation, dismissal), the
/// same documents that «Заповнити» of a payment for the month pays
/// (`payroll.salary_payment::fill`).
#[derive(Default)]
struct PaidSources {
    docs: Vec<(Document, Period)>,
    parts: Vec<SourcePart>,
    /// The months loaded, with whether they have any accrual document.
    months: BTreeMap<Period, bool>,
}

impl PaidSources {
    fn load_month(&mut self, ctx: &ReadCtx<'_>, org: &Id, kinds: &Kinds, m: Period) -> Result<()> {
        if self.months.contains_key(&m) {
            return Ok(());
        }
        let mut filter = DocFilter {
            org: Some(*org),
            types: Some(vec![ACCRUAL_DOC.into()]),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        };
        filter.where_.push(
            crate::payroll::documents::payroll_accrual::model::PayrollAccrualHeader::K
                .period
                .eq(&m),
        );
        let mut docs = ctx.all_documents(&filter)?;
        docs.extend(posted(ctx, org, INTERIM_TYPES, m)?);
        self.months.insert(m, !docs.is_empty());
        for d in docs {
            self.add_doc(ctx, kinds, d, m)?;
        }
        Ok(())
    }

    /// The index of a loaded document.
    fn doc_index(&self, id: &Id) -> Option<usize> {
        self.docs.iter().position(|(d, _)| d.id == *id)
    }

    /// Adds the parts of an accrual document of month `m`, one per employee of its taxes table and
    /// settlement account. Each has the payable income, the PDFO and the military levy of the
    /// account ([`crate::payroll::calc::taxes::settlement_split`], the same split as the net a
    /// payment fills) less the deductions on 661. The income by code comes from the 4ДФ rows of the
    /// account's kinds ([`df_parts`]; non-cash income is not paid), the taxes by code from their
    /// taxable feature at its own base and rate ([`tax_parts`]).
    fn add_doc(&mut self, ctx: &ReadCtx<'_>, kinds: &Kinds, d: Document, m: Period) -> Result<()> {
        if self.doc_index(&d.id).is_some() {
            return Ok(());
        }
        let i = self.docs.len();
        let rows = accrual_rows(&d, m)?;
        let rates = crate::payroll::model::rates::StaffRates::of_month(ctx, &d.org, m)?;
        // The tax parts that the document posted, by income feature.
        let posted =
            crate::payroll::registers::payroll_taxes::posted_parts(ctx, &d.org, AnyDocRef(d.id))?;
        for t in d.rows(T_TAXES) {
            let tf = TaxLine::F;
            let Some(emp) = t.read(tf.employee)?.map(|e| e.id()) else {
                continue;
            };
            let (pdfo, ml) = (amount_of(t, tf.pdfo)?, amount_of(t, tf.military_levy)?);
            let mut deductions = amount_of(t, tf.deductions)?;
            let emp_v = Employee::load(ctx, &emp)?;
            let rates = rates.of(&emp_v)?;
            let diia = crate::payroll::calc::taxes::diia_split_rates(&rates, &emp_v);
            let part_rates = PartRates::of(&rates, &emp_v);
            let parts = posted
                .get(&emp)
                .cloned()
                .unwrap_or_else(|| crate::payroll::domain::rules::pdfo_by_code(&[], pdfo, ml));
            let split =
                crate::payroll::calc::taxes::settlement_split(kinds, &rows, &emp, pdfo, ml, diia)?;
            let accounts: Vec<String> = split.iter().map(|(a, ..)| a.clone()).collect();
            let by_account = account_parts(kinds, &part_rates, &rows, &emp, &accounts, &parts)?;
            for (account, gross, pdfo, ml) in split {
                let withheld = if account == module_sdk_ledger::acc::WAGES.code() {
                    std::mem::replace(&mut deductions, Amount::ZERO)
                } else {
                    Amount::ZERO
                };
                let of_account: Vec<AccrualRow> = rows
                    .iter()
                    .filter(|a| {
                        a.employee == emp
                            && kinds
                                .get(&a.kind)
                                .is_some_and(|k| k.credit_account == account)
                    })
                    .cloned()
                    .collect();
                let mut codes: BTreeMap<IncomeFeature, (Amount, Amount, Amount)> = BTreeMap::new();
                for a in &of_account {
                    let k = kinds.require(&a.kind)?;
                    if !k.tax_only {
                        for (code, amount) in df_parts(k, a) {
                            codes.entry(code).or_default().0 += amount;
                        }
                    }
                }
                for (code, (p, m)) in by_account.get(&account).into_iter().flatten() {
                    let e = codes.entry(*code).or_default();
                    e.1 += *p;
                    e.2 += *m;
                }
                codes.retain(|_, (g, p, m)| !(g.is_zero() && p.is_zero() && m.is_zero()));
                self.parts.push(SourcePart {
                    doc: i,
                    employee: emp,
                    account,
                    net: gross - pdfo - ml - withheld,
                    codes,
                    rows: of_account,
                    left: Decimal::ONE,
                });
            }
        }
        self.docs.push((d, m));
        Ok(())
    }
}

/// The PDFO and the military levy of an employee by settlement account and income feature.
type AccountParts = BTreeMap<String, BTreeMap<IncomeFeature, (Amount, Amount)>>;

/// Splits an employee's posted tax parts (`parts`) between a document's settlement accounts
/// (`accounts`, in the order of [`crate::payroll::calc::taxes::settlement_split`]). A feature goes
/// to the accounts of its rows in proportion to their tax ([`row_term`]: base × rate; for the levy,
/// its base), with the rounding kopecks going to the largest. A feature without rows (a correction)
/// goes to 661, or else to the first account.
fn account_parts(
    kinds: &Kinds,
    rates: &PartRates,
    rows: &[AccrualRow],
    emp: &Id,
    accounts: &[String],
    parts: &crate::payroll::domain::rules::PdfoByFeature,
) -> Result<AccountParts> {
    let mut out: AccountParts = BTreeMap::new();
    if accounts.is_empty() {
        return Ok(out);
    }
    for (f, part) in parts.iter() {
        let mut pw = vec![Amount::ZERO; accounts.len()];
        let mut mw = vec![Amount::ZERO; accounts.len()];
        for r in rows.iter().filter(|r| &r.employee == emp) {
            let k = kinds.require(&r.kind)?;
            if k.income_feature != f {
                continue;
            }
            let Some(i) = accounts.iter().position(|a| *a == k.credit_account) else {
                continue;
            };
            let term = row_term(k, r, rates);
            pw[i] += term.pdfo_base.mul_dec(term.pdfo_rate.fraction());
            mw[i] += term.ml_base;
        }
        let fallback = |w: &mut Vec<Amount>| {
            if w.iter().all(|x| x.is_zero()) {
                let i = accounts
                    .iter()
                    .position(|a| module_sdk_ledger::acc::WAGES.is(a))
                    // saturate: the part goes to 661, or to the employee's first account if the
                    // employee has none on 661 (`accounts` is not empty)
                    .unwrap_or(0);
                w[i] = Amount::from_int(1);
            }
        };
        fallback(&mut pw);
        fallback(&mut mw);
        let ps = crate::payroll::domain::rules::split_by_weights(part.pdfo, &pw);
        let ms = crate::payroll::domain::rules::split_by_weights(part.military_levy, &mw);
        for (i, a) in accounts.iter().enumerate() {
            let e = out.entry(a.clone()).or_default().entry(f).or_default();
            e.0 += ps[i];
            e.1 += ms[i];
        }
    }
    Ok(out)
}

/// What the payments give the 4ДФ of a month besides its rows: the warnings of «Перевірити».
#[derive(Debug, Default)]
pub(super) struct PaidOutcome {
    pub(super) warnings: Vec<Notice>,
}

/// Unrounded paid income, PDFO and military levy of a 4ДФ row.
type PaidAcc = BTreeMap<(Id, IncomeFeature), (Decimal, Decimal, Decimal)>;

/// Adds a share `f` of a part to the paid sums of its employee.
fn add_share(acc: &mut PaidAcc, part: &SourcePart, f: Decimal) {
    for (code, (g, p, m)) in &part.codes {
        let e = acc.entry((part.employee, *code)).or_insert((
            Decimal::ZERO,
            Decimal::ZERO,
            Decimal::ZERO,
        ));
        e.0 += g.decimal() * f;
        e.1 += p.decimal() * f;
        e.2 += m.decimal() * f;
    }
}

/// 4ДФ columns 3, 4, 5: the income paid and the PDFO and military levy withheld from it (ПКУ
/// пп. 168.1.2: the tax goes to the budget when the income is paid; Порядок № 4 у ред. № 243,
/// розд. II, підрозд. 2, п. 4: графа 3 is «сума фактично виплаченого доходу», графи 4, 5 «фактична
/// сума перерахованого податку / збору до бюджету у звітному періоді»).
///
/// A payment pays the net of every accrual document of its month, not only of the monthly payroll:
/// «Заповнити» of a payment for month M pays M's monthly payroll and the separate accruals dated in
/// M (the first half, the vacation pay, the compensation on dismissal) in one row per employee and
/// settlement account. So every payment row is spread over the parts of the documents it pays
/// ([`SourcePart`]). A payment entered «на підставі» a document pays that document only. A payment
/// for a month pays the unpaid parts of all documents of the month by the same share (the net paid
/// / the net still due), after the month's earlier payments have taken theirs (in the order of the
/// documents). Each part gives its income, PDFO and military levy by income code in that share. So
/// a full payment gives графа 3 = 3а, 4 = 4а, 5 = 5а to the kopeck, a part of the month storned by
/// a later document (the first half of an employee who went on maternity leave) nets out, and a
/// partial payment gives that share of the income (for the flat rates, the gross whose net after
/// the taxes is the sum paid). An act row (civil-law, gig) pays the act. Each part has its own
/// month ([`df_payment_month`]): the monthly payroll's salary paid in term in the next month
/// belongs to the accrual month, a separate accrual paid with it to the month of the payment.
///
/// A sum paid beyond what the documents of its month still owe the employee is not income of any
/// accrual: графа 3 leaves it out, and the outcome warns about the difference.
pub(super) fn paid_columns(
    ctx: &ReadCtx<'_>,
    org: &Id,
    p: Period,
    kinds: &Kinds,
    df: &mut BTreeMap<(Id, IncomeFeature), DfRow>,
) -> Result<PaidOutcome> {
    let mut out = PaidOutcome::default();
    // The payments that can reach the 4ДФ of `p`: dated in `p`, and dated in the next month for the
    // month `p` (the salary paid in term).
    let mut candidates: Vec<Document> = month_payments(ctx, org, p)?;
    for d in month_payments(ctx, org, p.next())? {
        if d.based_on.is_some() || doc_period(&d)? == Some(p) {
            candidates.push(d);
        }
    }
    let first = first_paid_month(ctx, &candidates, p)?;
    let mut paid = Collected::new(p);
    spread_payments(ctx, org, kinds, first, p.next(), &mut |piece| {
        paid.take(ctx, piece)
    })?;
    let Collected {
        acc,
        unsourced,
        opening_fees,
        excess,
        fees,
        ..
    } = paid;
    for ((emp, code), (paid, pdfo, ml)) in acc {
        let (paid, pdfo, ml) = (Amount::new(paid), Amount::new(pdfo), Amount::new(ml));
        if paid.is_zero() && pdfo.is_zero() && ml.is_zero() {
            continue;
        }
        let e = df
            .entry((emp, code))
            .or_insert_with(|| DfRow::new(emp, "", code));
        if e.rnokpp.is_empty() {
            e.rnokpp = Employee::load(ctx, &emp)?.rnokpp;
            e.person.clone_from(&e.rnokpp);
        }
        e.paid += paid;
        e.pdfo_paid += pdfo;
        e.ml_paid += ml;
    }
    if unsourced.is_positive() {
        out.warnings.push(Notice::new(PayrollFormNotice::OpeningWagesPaid, format!(
            "4ДФ, графи 3, 4, 5: за {} виплачено {} грн (до видачі) за вступними залишками розрахунків з оплати праці (рахунок 661) — без документа нарахування в програмі. Суми доходу до утримання податків і утриманих ПДФО та військового збору програма не знає, тому цих виплат у графах 3, 4, 5 немає. Зарплату, виплачену в строк (до 7-го числа наступного місяця), показує 4ДФ місяця нарахування (Порядок № 4, розд. II, підрозд. 2, п. 4); виплачену пізніше доповніть у графах 3, 4, 5 вручну за даними попередньої програми",
            p.label_ua(),
            module_sdk_ledger::kernel::format_amount_ua(unsourced)
        )));
    }
    out.warnings
        .extend(opening_fees_notice(ctx, p, &opening_fees)?);
    out.warnings.extend(excess);
    out.warnings.extend(fees);
    Ok(out)
}

/// The warning of 4ДФ about the fees of the opening balances paid in the month: the previous
/// program accrued them, so the income before the taxes is not known here.
fn opening_fees_notice(
    ctx: &ReadCtx<'_>,
    p: Period,
    fees: &BTreeMap<Id, Amount>,
) -> Result<Option<Notice>> {
    if fees.is_empty() {
        return Ok(None);
    }
    let mut named = Vec::with_capacity(fees.len());
    for (employee, amount) in fees {
        named.push(format!(
            "{} — {}",
            Employee::load(ctx, employee)?.name,
            module_sdk_ledger::kernel::format_amount_ua(*amount)
        ));
    }
    named.sort();
    Ok(Some(Notice::new(
        PayrollFormNotice::OpeningFeesPaid,
        format!(
            "4ДФ, графи 3, 4, 5: за {} виплачено {} грн (на руки) винагороди виконавцям за вступними залишками розрахунків (рахунок 663 чи 685) — без акта в програмі: {}. Суми доходу до утримання податків програма не знає, тому цих виплат у графах 3, 4, 5 немає. Винагороду показує 4ДФ місяця виплати, хоч би за який місяць її нараховано: доповніть рядки цих осіб (ознака {FEE_CODE}) за даними попередньої програми — графа 3 — дохід до утримання податків, графи 4 і 5 — перераховані з нього ПДФО і військовий збір",
            p.label_ua(),
            module_sdk_ledger::kernel::format_amount_ua(fees.values().copied().sum()),
            named.join("; "),
        ),
    )))
}

/// Whether a payment without a document of accrual is wages of `month` paid in term.
///
/// No month and no document means the salary of an opening balance; a month with no accrual
/// document, the salary of a month before the start of accounting. If paid in term in the next
/// month (ст. 115 КЗпП), it belongs to the 4ДФ of its month, which the previous program filed. If
/// paid later, it belongs to the month of the payment, but the database does not have its income
/// before taxes.
fn opening_in_term(ctx: &ReadCtx<'_>, month: Option<Period>, date: Date) -> Result<bool> {
    match month {
        Some(m) => paid_in_term(ctx, m, date),
        None => Ok(false),
    }
}

/// What the payments give the 4ДФ of the month `p`.
struct Collected {
    p: Period,
    acc: PaidAcc,
    /// Opening-balance salary paid this month, after its term.
    unsourced: Amount,
    /// What the opening balances of 663 / 685 paid this month, by performer.
    opening_fees: BTreeMap<Id, Amount>,
    excess: Vec<Notice>,
    fees: Vec<Notice>,
    advances: crate::payroll::documents::gph_act::advance::Allocations,
}

impl Collected {
    fn new(p: Period) -> Self {
        Collected {
            p,
            acc: BTreeMap::new(),
            unsourced: Amount::ZERO,
            opening_fees: BTreeMap::new(),
            excess: Vec::new(),
            fees: Vec::new(),
            advances: crate::payroll::documents::gph_act::advance::Allocations::default(),
        }
    }

    /// Takes a piece of a payment into the month it belongs to.
    fn take(&mut self, ctx: &ReadCtx<'_>, piece: PaidPiece<'_>) -> Result<()> {
        match piece {
            PaidPiece::Part {
                pay,
                part,
                src,
                src_month,
                share,
                ..
            } => {
                let dest = df_payment_month(ctx, src, src_month, pay.date)?;
                if dest == self.p {
                    add_share(&mut self.acc, part, share);
                }
            }
            PaidPiece::Unsourced {
                pay,
                employee,
                amount,
                account,
                ..
            } if account != module_sdk_ledger::acc::WAGES.code() => {
                // The term of ст. 115 КЗпП is of wages; a fee belongs to the month it is paid in.
                if Period::of(pay.date) == self.p {
                    *self.opening_fees.entry(employee).or_default() += amount;
                }
            }
            PaidPiece::Unsourced {
                pay, amount, month, ..
            } => {
                if Period::of(pay.date) == self.p && !opening_in_term(ctx, month, pay.date)? {
                    self.unsourced += amount;
                }
            }
            PaidPiece::Fee {
                pay,
                row,
                employee,
                amount,
                pdfo,
                ml,
                account,
                foreign_act,
            } => {
                if Period::of(pay.date) == self.p {
                    let feature = fee_feature(ctx, pay, row)?;
                    let e = self.acc.entry((employee, feature)).or_insert((
                        Decimal::ZERO,
                        Decimal::ZERO,
                        Decimal::ZERO,
                    ));
                    e.0 += (amount + pdfo + ml).decimal();
                    e.1 += pdfo.decimal();
                    e.2 += ml.decimal();
                    let taken = foreign_act.is_none() && self.taken(ctx, pay, employee, row)?;
                    if taken {
                        return Ok(());
                    }
                    self.fees.push(fee_warning(
                        ctx,
                        self.p,
                        pay,
                        feature,
                        employee,
                        amount,
                        pdfo,
                        ml,
                        account,
                        foreign_act,
                    )?);
                }
            }
            PaidPiece::BankRest { .. } => {}
            PaidPiece::Excess {
                pay,
                employee,
                amount,
                account,
                month,
                due,
                rest,
            } => {
                if Period::of(pay.date) == self.p {
                    let name = Employee::load(ctx, &employee)?.name;
                    self.excess.push(Notice::new(PayrollFormNotice::DfPaymentUnlinked, format!(
                        "4ДФ за {}: {name} {} виплачено {} грн ({} {}, рахунок {account}, за {}), а до виплати за нарахуваннями лишалося {} грн — {} грн не пов'язано з жодним нарахуванням, тож у графі 3 (виплачений дохід) і в графах 4, 5 їх немає. Перевірте суму виплати (переплата — борг працівника, ст. 127 КЗпП) або проведіть нарахування",
                        self.p.label_ua(),
                        module_sdk_ledger::kernel::format_date_ua(pay.date),
                        module_sdk_ledger::kernel::format_amount_ua(amount),
                        pay.number,
                        module_sdk_ledger::kernel::format_date_ua(pay.date),
                        month.label_ua(),
                        module_sdk_ledger::kernel::format_amount_ua(due),
                        module_sdk_ledger::kernel::format_amount_ua(rest),
                    )));
                }
            }
        }
        Ok(())
    }

    /// An advance paid before the act and taken by an act of the person is income paid before it is
    /// accrued, not a fee without an act; nor is a debt of the opening balances whose taxes the
    /// payment withheld.
    fn taken(
        &mut self,
        ctx: &ReadCtx<'_>,
        pay: &Document,
        employee: Id,
        row: usize,
    ) -> Result<bool> {
        Ok(self
            .advances
            .of(ctx, &pay.org, Ref::new(employee))?
            .rows
            .get(&(pay.id, row))
            .copied()
            .is_some_and(|b| b))
    }
}

/// Ознака доходу 102 — the fee under a civil-law contract (дод. 2 Порядку № 4; the kinds of the
/// civil-law and gig acts): the code of a fee paid with its taxes withheld but without an act of
/// the person ([`PaidPiece::Fee`]).
pub const FEE_CODE: IncomeFeature = IncomeFeature::CIVIL_FEE;

/// The income feature of the fee the row `row` of `pay` paid without an act of the person: 103 for
/// an advance of a licence contract, otherwise [`FEE_CODE`]. An advance of a mixed author's contract
/// goes with 102, because the parts are known only from the act.
pub fn fee_feature(ctx: &ReadCtx<'_>, pay: &Document, row: usize) -> Result<IncomeFeature> {
    let licence = match pay.rows(T_PAYMENTS).get(row) {
        Some(row) => is_of_licence(ctx, row)?,
        None => false,
    };
    Ok(if licence {
        IncomeFeature::ROYALTY
    } else {
        FEE_CODE
    })
}

/// The warning of 4ДФ about a fee paid without an act of the person ([`PaidPiece::Fee`]).
#[expect(
    clippy::too_many_arguments,
    reason = "the separate inputs of one step, kept from before X1; grouping them is a separate refactor"
)]
fn fee_warning(
    ctx: &ReadCtx<'_>,
    p: Period,
    pay: &Document,
    feature: IncomeFeature,
    employee: Id,
    amount: Amount,
    pdfo: Amount,
    ml: Amount,
    account: &str,
    foreign_act: Option<&Document>,
) -> Result<Notice> {
    let name = Employee::load(ctx, &employee)?.name;
    let act = match foreign_act {
        Some(a) => {
            let performer = match act_performer(a)? {
                Some(e) => Employee::load(ctx, &e)?.name,
                None => String::new(),
            };
            format!(
                ": виплату введено за актом {} від {} (виконавець — {performer}), і цей акт нею не виплачено",
                a.number,
                module_sdk_ledger::kernel::format_date_ua(a.date)
            )
        }
        None => String::new(),
    };
    Ok(Notice::new(
        PayrollFormNotice::DfFeeWithoutAct,
        format!(
            "4ДФ за {}: {} {name} виплачено {} грн ({}) з утриманням ПДФО {} грн і військового збору {} грн, але акта, складеного з цією особою, немає{act}. Розрахунки за виплатою проведено з цією особою (Дт {account}), тож у 4ДФ виплачений дохід {} грн (графа 3, ознака {feature}) і утримані податки показано за нею, а нарахованого доходу (графа 3а) немає. Якщо виплату записано не тому працівникові, скасуйте її проведення і введіть виплату виконавцю акта; винагороду без акта оформіть актом",
            p.label_ua(),
            module_sdk_ledger::kernel::format_date_ua(pay.date),
            module_sdk_ledger::kernel::format_amount_ua(amount),
            pay.number,
            module_sdk_ledger::kernel::format_amount_ua(pdfo),
            module_sdk_ledger::kernel::format_amount_ua(ml),
            module_sdk_ledger::kernel::format_amount_ua(amount + pdfo + ml),
        ),
    ))
}

/// The performer of an act (its header).
fn act_performer(act: &Document) -> Result<Option<Id>> {
    Ok(act.header.read(GphActHeader::F.employee)?.map(|e| e.id()))
}

/// What a row of a salary payment paid, as [`spread_payments`] hands it over.
pub(crate) enum PaidPiece<'a> {
    /// The share `share` of a part of an accrual document (for an act, the whole act) that a row of
    /// `pay` pays. `src` is the part's document, `src_month` its month.
    Part {
        pay: &'a Document,
        employee: Id,
        part: &'a SourcePart,
        src: &'a Document,
        src_month: Period,
        share: Decimal,
    },
    /// A row without an accrual document: it has no month and no document «на підставі» (the salary
    /// or the fee of an opening balance), or its month `month` has no accrual document at all (a month before
    /// the start of accounting).
    Unsourced {
        pay: &'a Document,
        employee: Id,
        amount: Amount,
        account: &'a str,
        month: Option<Period>,
    },
    /// A row that itself withheld the PDFO `pdfo` and the military levy `ml` (a civil-law or gig
    /// fee, 663 / 685) without an act of its employee: there is no act at all, or `foreign_act` is
    /// the other performer's act that the row was entered on. The income paid and the taxes
    /// withheld are the employee's (ПКУ пп. 168.1.2; п. 176.2 «б»), with no accrual.
    Fee {
        pay: &'a Document,
        /// The row of `pay`.
        row: usize,
        employee: Id,
        amount: Amount,
        pdfo: Amount,
        ml: Amount,
        account: &'a str,
        foreign_act: Option<&'a Document>,
    },
    /// What a bank or cash salary payment without «Виплата зарплати» paid beyond the debt of the
    /// months it pays (the salary of the opening balances, an advance). It is not reported.
    BankRest {
        pay: &'a Document,
        employee: Id,
        amount: Amount,
    },
    /// A row paid `rest` beyond `due`, what the documents of its month still owed the employee
    /// on its account: not income of any accrual.
    Excess {
        pay: &'a Document,
        employee: Id,
        amount: Amount,
        account: &'a str,
        month: Period,
        due: Amount,
        rest: Amount,
    },
}

/// The first month whose accrual documents the payments `candidates` (or the month `p`) pay: the
/// month of the document a payment was entered «на підставі», otherwise its header month.
/// [`spread_payments`] starts from it, so that what earlier payments paid is no longer due (a
/// vacation paid on its basis before the month's payment).
pub(crate) fn first_paid_month(
    ctx: &ReadCtx<'_>,
    candidates: &[Document],
    p: Period,
) -> Result<Period> {
    let mut first = p;
    for pay in candidates {
        let m = match pay.based_on {
            Some(id) => match ctx.document_opt(&id)? {
                Some(src) => Some(doc_period(&src)?.unwrap_or_else(|| Period::of(src.date))),
                None => None,
            },
            None => doc_period(pay)?,
        };
        if let Some(m) = m
            && m < first
        {
            first = m;
        }
    }
    Ok(first)
}

/// The salary payments to employees by the bank and cash documents other than «Виплата зарплати»
/// dated from `from` to `to`: Дт 661 (subconto «Працівник») Кт 30, 31, 33, by document and employee.
fn bank_salary_payments(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Period,
    to: Period,
) -> Result<Vec<(Document, Id, Amount)>> {
    let chart = ctx.chart()?;
    let mut sums: BTreeMap<(Id, Id), Amount> = BTreeMap::new();
    for e in ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(from.first_day()),
        to: Some(to.last_day()),
        dr: Some(module_sdk_ledger::acc::WAGES.code().into()),
        ..Default::default()
    })? {
        let g = &e.entry;
        if !module_sdk_ledger::acc::MONEY
            .members()
            .iter()
            .any(|m| chart.is_under(&g.cr, m.code()))
        {
            continue;
        }
        let Some(emp) = chart
            .get(&g.dr)
            .and_then(|a| a.subconto_index("employee"))
            .and_then(|i| g.dr_sub[i].clone())
            // A subconto that is not an id means a damaged database; the error names it by its
            // analytics, so a payment never silently drops out of 4ДФ.
            .map(|s| {
                module_sdk_ledger::stored_subconto(ctx.app(), "employee", Some(&g.dr), Some(&s))
            })
            .transpose()?
            .flatten()
        else {
            continue;
        };
        *sums.entry((e.recorder_id, emp)).or_insert(Amount::ZERO) += g.amount;
    }
    let mut out = Vec::new();
    let mut docs: BTreeMap<Id, Option<Document>> = BTreeMap::new();
    for ((rec, emp), amount) in sums {
        if !amount.is_positive() {
            continue;
        }
        let doc = match docs.get(&rec) {
            Some(d) => d.clone(),
            None => {
                let d = ctx.document_opt(&rec)?;
                docs.insert(rec, d.clone());
                d
            }
        };
        if let Some(d) = doc
            && d.doc_type != PAYMENT_DOC
            && d.status == DocStatus::Posted
        {
            out.push((d, emp, amount));
        }
    }
    Ok(out)
}

/// The part of a civil-law or gig act an employee is paid from (one account, the whole act):
/// the income by code and the PDFO and military levy of the act's taxes row.
fn act_part(
    kinds: &Kinds,
    parts: &crate::payroll::domain::rules::PdfoByFeature,
    rows: &[AccrualRow],
    emp: Id,
    t: &Row,
) -> Result<SourcePart> {
    let mut codes: BTreeMap<IncomeFeature, (Amount, Amount, Amount)> = BTreeMap::new();
    for a in rows.iter().filter(|a| a.employee == emp) {
        let k = kinds.require(&a.kind)?;
        if !k.tax_only {
            for (code, amount) in df_parts(k, a) {
                codes.entry(code).or_default().0 += amount;
            }
        }
    }
    // The parts the act posted by income feature.
    for (code, part) in parts.iter() {
        let e = codes.entry(code).or_default();
        e.1 += part.pdfo;
        e.2 += part.military_levy;
    }
    Ok(SourcePart {
        doc: 0,
        employee: emp,
        account: String::new(),
        net: amount_of(t, TaxLine::F.to_pay)?,
        codes,
        rows: rows.iter().filter(|a| a.employee == emp).cloned().collect(),
        left: Decimal::ONE,
    })
}
