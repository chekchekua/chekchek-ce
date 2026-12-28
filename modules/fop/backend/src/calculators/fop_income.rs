//! The calculator `fop.income` that keeps the income book:
//! follows the register of the core `money_nature` (the nature of every movement of money its
//! module declared — the money of `cash` and the card sales of the fiscal checks
//! waiting on 333), the manual records and the status changes, and writes the registers
//! `fop.income` and `fop.expense`.
//!
//! * Дохід — кошти, отримані в грошовій формі; дата доходу — дата надходження (п. 292.1,
//!   п. 292.6 ПКУ: касовий метод). Валюта — за курсом НБУ на дату надходження (п. 292.5): рух
//!   регістру `cash` уже містить гривневу суму на дату документа.
//! * Не є доходом: позики, повернення від постачальника, власні кошти, внутрішні переміщення,
//!   обмін валюти; пасивні доходи ФОП (п. 292.1, абзаци про ФОП; п. 292.11 ПКУ).
//! * Платник ПДВ (3 %) — дохід без ПДВ (п. 292.1 ПКУ).
//! * Повернення передоплати покупцю (пп. 5 п. 292.11 ПКУ) зменшує дохід того податкового
//!   періоду, у якому аванс включено до доходу (ЗІР
//!   107.01.07 № 42109): повернення зіставляється з останніми надходженнями від того самого
//!   покупця (LIFO); частина, що припадає на надходження попереднього податкового періоду
//!   (квартал 3 групи і юрособи, рік 1–2 груп — п. 294.1 ПКУ), отримує дату того надходження
//!   (`incomeDate`) і йде в декларацію того періоду — уточнюючою; решта зменшує дохід періоду
//!   повернення.
//! * ФОП-комісіонер — лише винагорода (п. 292.4 ПКУ): кошти комітента в оплаті покупця віднімаються,
//!   а документ, який пізніше показав, за чий товар заплачено, уточнює дохід дня оплати — записами
//!   `fop.agent_money`.
//! * Продаж через комісіонера — уся виручка: утримана винагорода й зараховане взаємозаліком —
//!   записами `fop.commission_income`.
//! * Юрособа після переходу на єдиний податок — оплата проданого до переходу не дохід (пп. 6, 7
//!   п. 292.11 ПКУ), а продане за авансом, одержаним до переходу, — дохід дня продажу (абз. 4
//!   п. 292.3 ПКУ): записами `fop.tax_transition`.
//! * Оплата постачальнику за договором у ФОП на загальній системі — витрата за тим, за що
//!   сплачено (пп. 177.4.5 ПКУ): її записує `fop.supplier_expense`.
//! * Сплачений податок у ФОП на загальній системі — витрата, крім винятків пп. 177.4.3 ПКУ (ПДВ
//!   платника ПДВ, акцизний податок, податок на житлову нерухомість, власний ПДФО).
//! * Перевищення ліміту — частина понад ліміт за ставкою 15 % (п. 293.4 ПКУ). У ліміт входить і
//!   дохід року до початку обліку (`queries::opening`).

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, btree_map};

use chrono::Datelike;
use module_sdk_ledger::cash::{MoneyNature, NatureRecord};
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::OnDate;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::{Counterparty, Kved};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, Ref, RegisterRecord};
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::advance_lots::vat_in_gross;

use crate::calculators::agent_money::{self, CommittentsMoney, CorrectedPayment};
use crate::calculators::supplier_expense::former_rule_through;
use crate::calculators::tax_transition::EarlierAdvance;
use crate::domain::agent_income::{AgentPayments, Committents, Payment};
use crate::domain::classify::{CashFact, Class};
use crate::domain::income_split::{
    Flow, IncomePart, SplitRules, YearState, income_parts, vat_part,
};
use crate::domain::lots::{Lot, Taken, put, take, take_corrected};
use crate::domain::tax_expense::Standing;
use crate::model::changed_rules::{ENTREPRENEUR_EXPENSES, OPENING_INCOME, TAX_PAYMENTS};
use crate::model::overrides;
use crate::model::rates::YearRates;
use crate::model::status::{FopStatus, Group, RateClass, Timeline};
use crate::queries::income::{class_of, fact, money_of};
use crate::queries::limit::group_limit;
use crate::queries::opening;
use crate::queries::paid_taxes::{PaidTaxes, Verdict};
use crate::queries::supplier_deals::deals_of;
use crate::queries::tax_transition::{decided_by_hand, not_income};
use crate::registers::fop_expense::{ExpenseKind, ExpenseRecord};
use crate::registers::fop_income::{IncomeKind, IncomeRecord};
use crate::registers::fop_income_src::IncomeSrcRecord;
use crate::registers::fop_opening_income::OpeningIncomeRecord;
use crate::registers::fop_status_marks::StatusMarkRecord;
use crate::registers::{EXPENSE, INCOME, INCOME_SRC};

/// Code (and `source`) of the calculator.
pub const CALC: &str = "fop.income";

/// A source of the income book in time order.
enum Source {
    Cash(StoredMovement),
    Manual(StoredMovement),
}

impl Source {
    fn key(&self) -> (Moment, Id, i64) {
        match self {
            Source::Cash(m) | Source::Manual(m) => (m.moment, m.recorder_id, m.line_no),
        }
    }

    /// The recorder of the source at its moment: the book rows it produces are booked on its
    /// document.
    fn recorder(&self) -> Recorder {
        match self {
            Source::Cash(m) | Source::Manual(m) => m.recorder(),
        }
    }
}

/// The calculator of the income book: follows the register of the core `money_nature`,
/// manual records and status changes.
pub struct IncomeCalculator;

fn year_start(year: Year) -> Moment {
    Moment::start_of(year.first_day())
}

/// State of the year before a moment, from the stored income book.
fn state_before(ctx: &ReadCtx<'_>, org: &Id, from: Moment) -> Result<YearState> {
    let year = from.date.year();
    let mut st = YearState {
        year,
        ..Default::default()
    };
    let q = MovementQuery::new(INCOME, *org)
        .after(MomentBound::Before(year_start(Year::of(from.date))))
        .through(MomentBound::Before(from))
        .source(CALC);
    for m in ctx.movements(&q)? {
        let r = IncomeRecord::from_reg_row(&m.row)?;
        // пп. 9-1.4.1 п. 9-1 підрозд. 8 розд. XX ПКУ: the income of the 2 % regime does not count
        // toward the limit (the full recalculation leaves it out the same way, `income_parts`).
        if r.rate_class == Some(RateClass::R2) {
            continue;
        }
        if r.kind == IncomeKind::Refund {
            // A refund of an advance of an earlier year does not reduce this year.
            if r.income_date.is_none_or(|d| d.year() == year) {
                st.cum -= r.amount;
            }
        } else if r.kind == IncomeKind::Correction {
            if r.income_date.is_none_or(|d| d.year() == year) {
                st.cum += r.amount;
            }
        } else if r.kind.is_income() {
            st.cum += r.amount;
            st.last_class = r.rate_class;
        }
    }
    Ok(st)
}

/// Receipts from buyers not yet refunded, by buyer: loaded from the stored book before the
/// recalculation and updated as the sources are processed. A refund takes the latest receipts first
/// (LIFO: an advance not yet shipped is the latest one).
struct Lots {
    from: Moment,
    by_buyer: HashMap<Ref<Counterparty>, Vec<Lot>>,
}

impl Lots {
    fn new(from: Moment) -> Self {
        Lots {
            from,
            by_buyer: HashMap::new(),
        }
    }

    fn of(
        &mut self,
        ctx: &ReadCtx<'_>,
        org: &Id,
        buyer: Ref<Counterparty>,
    ) -> Result<&mut Vec<Lot>> {
        let entry = match self.by_buyer.entry(buyer) {
            Entry::Occupied(e) => return Ok(e.into_mut()),
            Entry::Vacant(e) => e,
        };
        let mut lots = Vec::new();
        let q = MovementQuery::new(INCOME, *org)
            .filter(DimFilter::new().dim(IncomeRecord::F.counterparty, &buyer))
            .through(MomentBound::Before(self.from))
            .source(CALC);
        for m in ctx.movements(&q)? {
            let r = IncomeRecord::from_reg_row(&m.row)?;
            if r.kind == IncomeKind::Refund {
                // Replays a stored refund: its parts were booked when it was recalculated, so here
                // it only takes its receipts out of the lots.
                let _taken = take(&mut lots, r.amount);
            } else if r.kind == IncomeKind::Correction {
                if let Some(of) = m.attr::<CorrectedPayment>()? {
                    correct(&mut lots, &of, &r);
                }
            } else if r.kind.is_income() {
                lots.push(Lot {
                    document: m.recorder_id,
                    date: m.moment.date,
                    amount: r.amount,
                    class: r.rate_class,
                });
            }
        }
        Ok(entry.insert(lots))
    }
}

/// Replays a stored correction of the income of a payment.
fn correct(lots: &mut Vec<Lot>, of: &CorrectedPayment, r: &IncomeRecord) {
    if r.amount.is_negative() {
        let _taken = take_corrected(lots, (of.payment, of.paid), -r.amount);
    } else {
        put(
            lots,
            Lot {
                document: of.payment,
                date: of.paid,
                amount: r.amount,
                class: r.rate_class,
            },
        );
    }
}

/// Whether the receipt is in an earlier single tax period than the refund: a quarter for the 3rd
/// group or a legal entity, a year for groups 1–2 (п. 294.1 ПКУ).
fn earlier_period(timeline: &Timeline, receipt: Date, refund: Date) -> bool {
    let Some(s) = timeline.on(receipt).map(OnDate::into_value) else {
        return false;
    };
    if !s.is_single() {
        return false;
    }
    if s.group.is_some_and(crate::model::status::Group::is_fixed) {
        receipt.year() != refund.year()
    } else {
        (receipt.year(), receipt.month0() / 3) != (refund.year(), refund.month0() / 3)
    }
}

/// Splits a refund to a buyer. A part that falls on receipts of an earlier tax period keeps the
/// class and date of that receipt (`incomeDate`) and does not reduce this year's limit when the
/// receipt is of another year. The rest reduces the income of the refund's period (`income_parts`).
/// `refund` is the whole refund (the net amount, VAT, the buyer and the activity).
fn refund_parts(
    state: &mut YearState,
    taken: Taken,
    timeline: &Timeline,
    refund_date: Date,
    rules: SplitRules,
    refund: Flow,
) -> Vec<(IncomePart, Option<Date>)> {
    let class = rules.class;
    let Flow {
        net,
        vat,
        counterparty,
        kved,
        ..
    } = refund;
    let mut current = taken.uncovered;
    let mut prior = Vec::new();
    for lot in taken.parts {
        if earlier_period(timeline, lot.date, refund_date) {
            prior.push(lot);
        } else {
            current += lot.amount;
        }
    }
    let mut out = Vec::new();
    let mut vat_left = vat;
    for (i, lot) in prior.iter().enumerate() {
        let last = i + 1 == prior.len() && current.is_zero();
        let lot_vat = if last {
            vat_left
        } else {
            vat_part(vat, lot.amount, net)
        };
        vat_left -= lot_vat;
        if lot.date.year() == state.year {
            state.cum -= lot.amount;
        }
        out.push((
            IncomePart {
                kind: IncomeKind::Refund,
                class: lot.class.or(Some(class)),
                sign: -1,
                amount: lot.amount,
                gross: lot.amount + lot_vat,
                vat: lot_vat,
                counterparty,
                kved,
            },
            Some(lot.date),
        ));
    }
    if !current.is_zero() || out.is_empty() {
        for p in income_parts(
            state,
            rules,
            Flow {
                kind: IncomeKind::Refund,
                refund: true,
                net: current,
                vat: vat_left,
                counterparty,
                kved,
            },
        ) {
            out.push((p, None));
        }
    }
    out
}

impl Calculator for IncomeCalculator {
    fn code(&self) -> &str {
        CALC
    }

    /// What it reads besides the books (`Calculator::reads`): the classes that its runs read; every
    /// run is checked against them.
    fn reads(&self) -> module_sdk_ledger::Reads {
        module_sdk_ledger::Reads {
            info: &[
                "accounting_policy",
                "fop.tax_status",
                OpeningIncomeRecord::CODE,
                module_sdk_ledger::rule_start::RULE_START,
            ],
            // The contract and the item: whether a receipt is the fee of a committent.
            cards: &["contract", "item", "organization", "tax"],
            posted_cards: &["currency"],
            tables: &[],
            // The manual classification of a receipt (`fop.receipt.classify`), read at the step of
            // the receipt (its movement of `money_nature`).
            document_tables: const { &[overrides::RECEIPT_OVERRIDES.name()] },
        }
    }
    fn label(&self) -> Option<&str> {
        Some("Дохід ФОП")
    }

    fn watches(&self) -> &[&str] {
        &[
            NatureRecord::CODE,
            IncomeSrcRecord::CODE,
            StatusMarkRecord::CODE,
        ]
    }

    // It reads primary data — `money_nature`, manual records, status marks — and the records of
    // `fop.commission_income`, `fop.agent_money` and `fop.tax_transition` of the same round; the split 36x ↔ 68x / 63x ↔ 37x that
    // `settlement_split` may rebuild does not change the classification of a receipt.
    fn after(&self) -> &[&'static str] {
        &[
            super::commission_income::CALC,
            agent_money::CALC,
            super::tax_transition::CALC,
        ]
    }

    /// The income book and the paid expenses. The organization card (`taxSystem` / `vatPayer` on
    /// today) is not written here, so a recalculation does not depend on the day it runs
    /// (`engine.calculator_reads_no_today`).
    fn writes(&self) -> Writes {
        Writes {
            registers: &[IncomeRecord::CODE, ExpenseRecord::CODE],
            ..Writes::NOTHING
        }
    }

    fn recalc(
        &self,
        tx: &mut DerivedTx<'_, '_>,
        org: &Id,
        _keys: &[DimKey],
        from: Moment,
    ) -> Result<()> {
        delete_own_rows(tx, org, from)?;
        let timeline = Timeline::load(&tx.read(), org)?;
        if timeline.is_empty() {
            return Ok(());
        }

        let sources = sources_after(tx, org, from)?;
        let mut book = Book::open(&tx.read(), *org, timeline, from)?;
        book.agent = money_of_committents(&sources)?;
        book.earlier = money_of_other_taxes(&sources)?;
        let mut writes: Vec<(Recorder, RegMovement)> = Vec::new();
        for source in &sources {
            for row in book.rows_of(&tx.read(), source)? {
                writes.push((source.recorder(), row));
            }
        }

        let mut lines: HashMap<Id, i64> = HashMap::new();
        for (recorder, row) in writes {
            let line = lines.entry(recorder.id()).or_insert(0);
            *line += 1;
            tx.insert_movement(&recorder, &row.line(*line))?;
        }
        Ok(())
    }
}

/// Removes the calculator's own rows from the moment on.
fn delete_own_rows(tx: &mut DerivedTx<'_, '_>, org: &Id, from: Moment) -> Result<()> {
    let after = MomentBound::Before(from);
    let mut recorders: Vec<Id> = Vec::new();
    for reg in [INCOME, EXPENSE] {
        for m in tx.movements(&MovementQuery::new(reg, *org).after(after).source(CALC))? {
            if !recorders.contains(&m.recorder_id) {
                recorders.push(m.recorder_id);
            }
        }
    }
    for r in &recorders {
        tx.delete_movements(r, None)?;
    }
    Ok(())
}

/// The money and the manual records from the moment on, in time order.
fn sources_after(tx: &DerivedTx<'_, '_>, org: &Id, from: Moment) -> Result<Vec<Source>> {
    let after = MomentBound::Before(from);
    let mut sources: Vec<Source> = tx
        .movements(&MovementQuery::new(NatureRecord::CODE, *org).after(after))?
        .into_iter()
        .map(Source::Cash)
        .collect();
    sources.extend(
        tx.movements(&MovementQuery::new(INCOME_SRC, *org).after(after))?
            .into_iter()
            .map(Source::Manual),
    );
    sources.sort_by_key(Source::key);
    Ok(sources)
}

/// The money of committents in the payments, from the records of `fop.agent_money`.
fn money_of_committents(sources: &[Source]) -> Result<AgentPayments> {
    let mut out = AgentPayments::default();
    for source in sources {
        let Source::Manual(m) = source else {
            continue;
        };
        let Some(money) = m.attr::<CommittentsMoney>()? else {
            continue;
        };
        if let Some(buyer) = IncomeSrcRecord::from_reg_row(&m.row)?.counterparty {
            let payment = Payment {
                document: m.recorder_id,
                buyer,
            };
            let CommittentsMoney { amount, fee } = money;
            out.insert(payment, Committents { amount, fee });
        }
    }
    Ok(out)
}

/// The money of the settlements from before the single tax in the payments and refunds, from the
/// records of `fop.tax_transition`.
fn money_of_other_taxes(sources: &[Source]) -> Result<AgentPayments> {
    let mut sums: BTreeMap<Payment, Amount> = BTreeMap::new();
    for source in sources {
        let Source::Manual(m) = source else {
            continue;
        };
        if m.source != super::tax_transition::CALC {
            continue;
        }
        let r = IncomeSrcRecord::from_reg_row(&m.row)?;
        if let (IncomeKind::OtherTaxes, Some(buyer)) = (r.kind, r.counterparty) {
            let payment = Payment {
                document: m.recorder_id,
                buyer,
            };
            *sums.entry(payment).or_insert(Amount::ZERO) += r.amount;
        }
    }
    let mut out = AgentPayments::default();
    for (payment, amount) in sums {
        out.insert(payment, not_income(amount));
    }
    Ok(out)
}

/// The income book of an organization while it is recalculated, source by source.
struct Book {
    org: Id,
    kind: OrgKind,
    timeline: Timeline,
    state: YearState,
    /// The income of the year of `state` before the start of accounting, until it is counted in it.
    before_start: Amount,
    /// The last day on which the limit does not know the income before the start
    /// ([`OPENING_INCOME`]).
    former_limit: Option<Date>,
    rates: BTreeMap<i32, YearRates>,
    /// The income limit of a year and a group (proportional in 2023, пп. 9-1.4.3).
    limits: BTreeMap<(i32, u8), Option<Amount>>,
    /// The tax codes of budget payments, read once.
    taxes: HashMap<Id, String>,
    paid_taxes: PaidTaxes,
    /// The last day through which every paid tax but the own ones is an expense ([`TAX_PAYMENTS`]).
    former_taxes: Option<Date>,
    /// The last day whose expenses are booked for a legal entity too ([`ENTREPRENEUR_EXPENSES`]).
    former_expenses: Option<Date>,
    /// The last day of the former rule of the payments to suppliers.
    former_payments: Option<Date>,
    lots: Lots,
    /// The money of committents in the payments not booked yet.
    agent: AgentPayments,
    /// The money of a legal entity in them that is not income of the single tax: of the settlements
    /// from before the transition to it.
    earlier: AgentPayments,
}

/// How the payer is taxed on the date of a source.
struct Terms {
    date: Date,
    status: FopStatus,
    /// The month of service (п. 25 підрозд. 10 розд. XX ПКУ).
    mobilized: bool,
    /// The day is taxed by the general system.
    general: bool,
    rules: SplitRules,
    /// The VAT of a payment to a supplier is no part of the expense.
    expense_without_vat: bool,
}

impl Terms {
    /// The rules for an income that breaks the terms of the single tax (`violation`): ФОП — 15 %
    /// (п. 293.4 ПКУ); юрособа — подвійна ставка (п. 293.5). The income of the months of service is
    /// not charged at all.
    fn rules_for(&self, violation: bool) -> SplitRules {
        // The general system of the month of the registration has no terms to break.
        let registration = self.general && self.status.is_single();
        if violation && !self.mobilized && !registration {
            SplitRules {
                class: self.rules.class.excess_for(self.rules.legal),
                ..self.rules
            }
        } else {
            self.rules
        }
    }

    /// пп. 2 п. 293.4 ПКУ: 15 % ФОП 1–2 груп — і за вид діяльності, не зазначений у реєстрі
    /// платників ЄП; 3 групі — її ставка; п. 293.5 (юрособа) незареєстрованого виду діяльності не
    /// називає, тож юрособі він окремої ставки не дає.
    fn unregistered(&self, kved: Option<Ref<Kved>>) -> bool {
        !self.rules.legal && self.status.outside_register_at_15(kved)
    }

    /// The VAT of the payer within a sum (п. 292.1 ПКУ: a VAT payer keeps the income without VAT).
    fn vat(&self, vat: Amount) -> Amount {
        if self.status.vat_payer {
            vat
        } else {
            Amount::ZERO
        }
    }
}

impl Book {
    fn open(ctx: &ReadCtx<'_>, org: Id, timeline: Timeline, from: Moment) -> Result<Self> {
        let state = state_before(ctx, &org, from)?;
        Ok(Book {
            org,
            kind: crate::model::status::org_kind(ctx, &org)?,
            timeline,
            before_start: opening::income_of_year(ctx, &org, Year::of(from.date))?,
            state,
            former_limit: module_sdk_ledger::rule_start::fixed_through(ctx, &org, &OPENING_INCOME)?,
            rates: BTreeMap::new(),
            limits: BTreeMap::new(),
            taxes: HashMap::new(),
            paid_taxes: PaidTaxes::default(),
            former_taxes: module_sdk_ledger::rule_start::fixed_through(ctx, &org, &TAX_PAYMENTS)?,
            former_expenses: module_sdk_ledger::rule_start::fixed_through(
                ctx,
                &org,
                &ENTREPRENEUR_EXPENSES,
            )?,
            former_payments: former_rule_through(ctx, &org)?,
            lots: Lots::new(from),
            agent: AgentPayments::default(),
            earlier: AgentPayments::default(),
        })
    }

    /// The rows of the book that the source gives; none on a date without a status.
    fn rows_of(&mut self, ctx: &ReadCtx<'_>, source: &Source) -> Result<Vec<RegMovement>> {
        let date = source.key().0.date;
        if date.year() != self.state.year {
            self.state = YearState {
                year: date.year(),
                ..Default::default()
            };
            self.before_start = opening::income_of_year(ctx, &self.org, Year::of(date))?;
        }
        if self.former_limit.is_none_or(|last| date > last) {
            self.state.cum += std::mem::take(&mut self.before_start);
        }
        let Some(terms) = self.terms_on(ctx, date)? else {
            return Ok(Vec::new());
        };
        match source {
            Source::Cash(m) => self.money(ctx, m, &terms),
            Source::Manual(m) => self.manual(ctx, m, &terms),
        }
    }

    fn terms_on(&mut self, ctx: &ReadCtx<'_>, date: Date) -> Result<Option<Terms>> {
        let Some(status) = self.timeline.on(date).map(OnDate::into_value).cloned() else {
            return Ok(None);
        };
        // п. 25 підрозд. 10 розд. XX ПКУ: the income of the months of service is not charged
        // (and not split at the limit for the 15 % either). It still counts toward the annual
        // limit of п. 291.4, because the exemption is from charging and paying the tax, not
        // from the status of a single tax payer (LAW; ДПС, ЗІР № 44389, вимагає 15 % із суми
        // перевищення — про це кажуть повідомлення про перевищення, `queries::limit`).
        let mobilized = status.mobilized_month(date);
        let general = self.timeline.general_on(date);
        let (class, limit) = if mobilized {
            (RateClass::Mobilized, None)
        } else if general {
            (RateClass::General, None)
        } else {
            let limit = match status.group.filter(|_| status.is_single()) {
                Some(group) => self.limit_of(ctx, group, date)?,
                None => None,
            };
            (status.normal_class(), limit)
        };
        // п. 177.3 ПКУ: the expenses are without VAT only for one registered as a VAT payer. The
        // former rule took it out of the expenses of the general system always.
        let by_former_rule = self.former_payments.is_some_and(|last| date <= last);
        let expense_without_vat = status.vat_payer || (by_former_rule && !status.is_single());
        Ok(Some(Terms {
            date,
            status,
            mobilized,
            general,
            expense_without_vat,
            rules: SplitRules {
                class,
                limit,
                legal: self.kind == OrgKind::Legal,
            },
        }))
    }

    /// The income limit of the group in the year of the date; in 2023, after the 2 % regime, it is
    /// proportional (пп. 9-1.4.3 п. 9-1 підрозд. 8 розд. XX ПКУ).
    fn limit_of(&mut self, ctx: &ReadCtx<'_>, group: Group, date: Date) -> Result<Option<Amount>> {
        let key = (date.year(), group.number());
        if let Some(limit) = self.limits.get(&key) {
            return Ok(*limit);
        }
        let year = Year::of(date);
        let rates = match self.rates.entry(date.year()) {
            btree_map::Entry::Occupied(o) => o.into_mut(),
            btree_map::Entry::Vacant(v) => v.insert(YearRates::load(ctx, year)?),
        };
        let limit = group_limit(ctx, &self.org, &self.timeline, rates, group, year)?;
        self.limits.insert(key, limit);
        Ok(limit)
    }

    /// A movement of money.
    fn money(
        &mut self,
        ctx: &ReadCtx<'_>,
        m: &StoredMovement,
        terms: &Terms,
    ) -> Result<Vec<RegMovement>> {
        let f = fact(ctx, &mut self.taxes, m)?;
        let class = class_of(ctx, &self.org, self.kind, &f)?;
        let commission = self.withheld_commission(ctx, &f, &class, terms)?;
        let mut rows = self.classified(ctx, m, terms, f, class)?;
        rows.extend(commission);
        if !self.books_expenses(terms.date) {
            rows.retain(|row| row.register != EXPENSE);
        }
        Ok(rows)
    }

    /// Whether the expenses paid on the date are booked: for an entrepreneur always.
    fn books_expenses(&self, date: Date) -> bool {
        self.kind != OrgKind::Legal || self.former_expenses.is_some_and(|last| date <= last)
    }

    /// The commission an acquirer or another intermediary kept of a sale it credits: the sale is in
    /// the income whole, so the commission is an expense on the date of the crediting (пп. 177.4.4
    /// ПКУ). Through the last day of the former rule it was none.
    fn withheld_commission(
        &self,
        ctx: &ReadCtx<'_>,
        credited: &CashFact,
        class: &Class,
        terms: &Terms,
    ) -> Result<Option<RegMovement>> {
        let of_sale =
            matches!(class, Class::Income(_)) || credited.nature == MoneyNature::AcquirerCredit;
        if !of_sale || !credited.withheld.is_positive() {
            return Ok(None);
        }
        let former = former_rule_through(ctx, &self.org)?;
        if former.is_some_and(|last| terms.date <= last) {
            return Ok(None);
        }

        let commission = CashFact {
            amount: credited.withheld,
            vat: Amount::ZERO,
            ..credited.clone()
        };
        Ok(Some(paid_expense(&commission, ExpenseKind::Fees, terms)))
    }

    /// The rows of a movement of money of the class `class`.
    fn classified(
        &mut self,
        ctx: &ReadCtx<'_>,
        m: &StoredMovement,
        terms: &Terms,
        f: CashFact,
        class: Class,
    ) -> Result<Vec<RegMovement>> {
        // The VAT the money contains by its document.
        let vat = terms.vat(f.vat.min_of(f.amount));
        let (net, vat) = match (&class, f.counterparty) {
            (Class::Income(_) | Class::Refund, Some(buyer))
                if terms.status.commission_income(self.kind) =>
            {
                let others = self.agent.take(f.recorder, buyer, f.amount);
                let (net, vat) = own_part(ctx, terms, (f.amount, vat), others)?;
                if others.amount.is_positive() && net.is_zero() {
                    // All of it is the money of a committent that pays the fee apart.
                    return Ok(Vec::new());
                }
                (net, vat)
            }
            // What the accountant decided on the payment stands.
            (Class::Income(_) | Class::Refund, Some(buyer))
                if self.kind == OrgKind::Legal && !decided_by_hand(ctx, &f.recorder)? =>
            {
                let earlier = self.earlier.take(f.recorder, buyer, f.amount);
                if earlier.amount.is_positive() && earlier.amount == f.amount {
                    return Ok(Vec::new());
                }
                own_part(ctx, terms, (f.amount, vat), earlier)?
            }
            _ => (f.amount - vat, vat),
        };
        match class {
            Class::Income(kind) => {
                let violation = kind == IncomeKind::Violation || terms.unregistered(f.kved);
                let flow = Flow {
                    kind,
                    refund: false,
                    net,
                    vat,
                    counterparty: f.counterparty,
                    // A receipt without an activity is counted under the main activity of the
                    // status on its date, not of the status at the end of the declaration period.
                    kved: f.kved.or(terms.status.main_kved()),
                };
                self.income(
                    ctx,
                    (f.recorder, terms.date),
                    terms.rules_for(violation),
                    flow,
                )
            }
            Class::Refund => {
                let flow = Flow {
                    kind: IncomeKind::Refund,
                    refund: true,
                    net,
                    vat,
                    counterparty: f.counterparty,
                    kved: None,
                };
                let taken = self.take_receipts(ctx, &flow)?;
                Ok(self.refund(terms.date, terms.rules, taken, flow))
            }
            Class::Passive => Ok(vec![movement(
                &IncomePart {
                    kind: IncomeKind::Passive,
                    class: None,
                    sign: 1,
                    amount: f.amount,
                    gross: f.amount,
                    vat: Amount::ZERO,
                    counterparty: f.counterparty,
                    kved: None,
                },
                None,
            )]),
            Class::Expense(ExpenseKind::Goods)
                if terms.general
                    && self.kind != OrgKind::Legal
                    && super::supplier_expense::books_payment(ctx, &self.org, m)? =>
            {
                Ok(Vec::new())
            }
            Class::Expense(ExpenseKind::Taxes)
                if self.kind != OrgKind::Legal
                    && self.former_taxes.is_none_or(|last| terms.date > last) =>
            {
                let expense = self.expense_tax(ctx, f, terms.general)?;
                Ok(expense
                    .iter()
                    .map(|f| paid_expense(f, ExpenseKind::Taxes, terms))
                    .collect())
            }
            // Money the budget gave back is less of the expense only for the taxes that were one.
            Class::ExpenseBack(ExpenseKind::Taxes, _) => {
                if self.kind == OrgKind::Legal
                    || self.former_taxes.is_some_and(|last| terms.date <= last)
                {
                    return Ok(Vec::new());
                }
                let expense = self.expense_tax(ctx, f, terms.general)?;
                Ok(expense.iter().map(tax_back).collect())
            }
            Class::Expense(kind) => Ok(vec![paid_expense(&f, kind, terms)]),
            Class::ExpenseBack(kind, _) => self.expense_back(ctx, m, kind, &f, terms),
            // An unclassified receipt is no income until the accountant decides (the closing step
            // `fop.income_check` does not pass it).
            Class::NotIncome(_) | Class::Ignore | Class::NeedsDecision => Ok(Vec::new()),
        }
    }

    /// Money of an expense given back: the expense is less by it on its date. The money back under a
    /// contract of an entrepreneur on the general system is matched with what was paid for
    /// (`fop.supplier_expense`). Through the last day of the former rule it reduced nothing.
    fn expense_back(
        &self,
        ctx: &ReadCtx<'_>,
        m: &StoredMovement,
        kind: ExpenseKind,
        back: &CashFact,
        terms: &Terms,
    ) -> Result<Vec<RegMovement>> {
        let supplier_deal = terms.general
            && self.kind != OrgKind::Legal
            && kind == ExpenseKind::Goods
            && !deals_of(ctx, &m.recorder_id)?.is_empty();
        let former = former_rule_through(ctx, &self.org)?;
        if supplier_deal || former.is_some_and(|last| m.moment.date <= last) {
            return Ok(Vec::new());
        }
        let vat = expense_vat(back, kind, terms);
        Ok(vec![
            ExpenseRecord {
                kind,
                counterparty: back.counterparty,
                employee: back.employee,
                tax: None,
                amount: vat - back.amount,
                gross: -back.amount,
                vat: -vat,
                asset: None,
            }
            .receipt(),
        ])
    }

    /// The payment of a tax, or its return, that the expenses of an entrepreneur hold: on the general
    /// system but for the exceptions of пп. 177.4.3 ПКУ; on the single tax all but ПДВ, which is in
    /// neither part of the book (наказ Мінфіну № 405, розд. I п. 10).
    fn expense_tax(
        &mut self,
        ctx: &ReadCtx<'_>,
        paid: CashFact,
        general: bool,
    ) -> Result<Option<CashFact>> {
        let tax = self.paid_taxes.of(ctx, &paid)?;
        if !general {
            let vat = match tax {
                Some(tax) => self.paid_taxes.standing(ctx, tax)? == Standing::Vat,
                None => false,
            };
            return Ok((!vat).then_some(paid));
        }
        if let Some(tax) = tax
            && self.paid_taxes.verdict(ctx, &self.timeline, &paid, tax)? != Verdict::Expense
        {
            return Ok(None);
        }
        Ok(Some(CashFact { tax, ..paid }))
    }

    /// A manual record, and the withheld fee and the offset of a commission agent.
    fn manual(
        &mut self,
        ctx: &ReadCtx<'_>,
        m: &StoredMovement,
        terms: &Terms,
    ) -> Result<Vec<RegMovement>> {
        let src = IncomeSrcRecord::from_reg_row(&m.row)?;
        if m.source == agent_money::CALC {
            // The money of committents is taken out of the payment itself (`classified`).
            return match (m.attr::<CorrectedPayment>()?, src.counterparty) {
                (Some(of), Some(buyer)) => self.correction(ctx, terms.date, &of, buyer),
                _ => Ok(Vec::new()),
            };
        }
        if m.source == super::tax_transition::CALC {
            return self.earlier_advance(ctx, m, terms, &src);
        }
        let by_agent = m.source == super::commission_income::CALC;
        // The withheld fee and the offset of a commission agent: the answer is about an
        // entrepreneur on the single tax.
        if by_agent && !terms.status.commission_income(self.kind) {
            return Ok(Vec::new());
        }

        let kved = src.kved.or(terms.status.main_kved());
        let violation = src.violation.is_some() || terms.unregistered(kved);
        let rules = terms.rules_for(violation);
        let vat = terms.vat(src.vat);
        // The report was made by a VAT payer, the income falls on a date when it is one no more:
        // the whole sum, like the money of the same sale on that date (unverified: пп. 1 п. 292.11
        // ПКУ names no such change of the status).
        let net = if by_agent {
            src.amount + src.vat - vat
        } else {
            src.amount
        };
        let refund = m.sign < 0;
        // юрособа: порушення умов, крім негрошової форми (ряд. 03 J0103509), — дохід від видів
        // діяльності, що не дають права на спрощену систему (ряд. 04, п. 293.5 ПКУ)
        let kind = if refund {
            IncomeKind::Refund
        } else if terms.rules.legal && violation && manual_kind(src.kind) != IncomeKind::NonMonetary
        {
            IncomeKind::Violation
        } else {
            manual_kind(src.kind)
        };
        let flow = Flow {
            kind,
            refund,
            net,
            vat,
            counterparty: src.counterparty,
            kved,
        };

        if !refund || src.counterparty.is_none() {
            return self.income(ctx, (m.recorder_id, terms.date), rules, flow);
        }
        let taken = self.take_receipts(ctx, &flow)?;
        // A refund entered by hand takes receipts like a bank refund does; a negative correction
        // fixes a book error in its own period.
        let taken = if src.kind == IncomeKind::Refund {
            taken
        } else {
            Taken::nothing(net)
        };
        Ok(self.refund(terms.date, rules, taken, flow))
    }

    /// The income of a sale for an advance received before the single tax (абз. 4 п. 292.3 ПКУ):
    /// without the VAT of the advance, whoever pays it on the day of the sale (пп. 1 п. 292.11).
    /// The money that is no income is taken out of the payment itself (`classified`).
    fn earlier_advance(
        &mut self,
        ctx: &ReadCtx<'_>,
        m: &StoredMovement,
        terms: &Terms,
        src: &IncomeSrcRecord,
    ) -> Result<Vec<RegMovement>> {
        if m.attr::<EarlierAdvance>()?.is_none() || !terms.status.is_single() {
            return Ok(Vec::new());
        }
        let flow = Flow {
            kind: IncomeKind::EarlierAdvance,
            refund: false,
            net: src.amount,
            vat: terms.vat(src.vat),
            counterparty: src.counterparty,
            kved: terms.status.main_kved(),
        };
        self.income(ctx, (m.recorder_id, terms.date), terms.rules, flow)
    }

    /// The correction of the income of an earlier payment: a row of the day of the document that
    /// showed whose the money was, with the class of the income of the payment. A payment that the
    /// accountant took out of the income, or that was before the single tax, has nothing to correct.
    fn correction(
        &mut self,
        ctx: &ReadCtx<'_>,
        date: Date,
        of: &CorrectedPayment,
        buyer: Ref<Counterparty>,
    ) -> Result<Vec<RegMovement>> {
        let Some(terms) = self.terms_on(ctx, of.paid)? else {
            return Ok(Vec::new());
        };
        let money = money_of(ctx, &self.org, self.kind, AnyDocRef(of.payment))?;
        let paid = money
            .into_iter()
            .find(|(f, class)| matches!(class, Class::Income(_)) && f.counterparty == Some(buyer));
        let Some((paid, _)) = paid.filter(|_| terms.status.commission_income(self.kind)) else {
            return Ok(Vec::new());
        };

        let goods_vat = vat_part(
            terms.vat(paid.vat.min_of(paid.amount)),
            of.goods,
            paid.amount,
        );
        let vat = goods_vat + fee_vat(ctx, &terms, of.fee)?;
        let net = of.goods + of.fee - vat;
        if net.is_zero() {
            return Ok(Vec::new());
        }
        let income_date = earlier_period(&self.timeline, of.paid, date).then_some(of.paid);
        let this_year = of.paid.year() == self.state.year;
        let flow = Flow {
            kind: IncomeKind::Correction,
            refund: false,
            net,
            vat,
            counterparty: Some(buyer),
            kved: paid.kved.or(terms.status.main_kved()),
        };

        let parts = if net.is_negative() {
            let lots = self.lots.of(ctx, &self.org, buyer)?;
            let taken = take_corrected(lots, (of.payment, of.paid), -net);
            reduced(taken, &flow)
        } else if this_year {
            let rules = terms.rules_for(terms.unregistered(flow.kved));
            income_parts(&mut self.state, rules, flow)
        } else {
            // The limit of a past year is not split again.
            vec![signed_part(&flow, Some(terms.rules.class), net, vat)]
        };
        for part in &parts {
            if part.amount.is_negative() {
                if this_year {
                    self.state.cum += part.amount;
                }
                continue;
            }
            let lots = self.lots.of(ctx, &self.org, buyer)?;
            put(
                lots,
                Lot {
                    document: of.payment,
                    date: of.paid,
                    amount: part.amount,
                    class: part.class,
                },
            );
        }
        Ok(parts
            .iter()
            .map(|part| movement(part, income_date).with(of))
            .collect())
    }

    /// The parts of the income within and over the limit; a later refund can take the receipts of
    /// a buyer.
    fn income(
        &mut self,
        ctx: &ReadCtx<'_>,
        (document, date): (Id, Date),
        rules: SplitRules,
        flow: Flow,
    ) -> Result<Vec<RegMovement>> {
        let mut rows = Vec::new();
        for part in income_parts(&mut self.state, rules, flow) {
            rows.push(movement(&part, None));
            if part.sign > 0
                && part.kind.is_income()
                && let Some(buyer) = part.counterparty
            {
                self.lots.of(ctx, &self.org, buyer)?.push(Lot {
                    document,
                    date,
                    amount: part.amount,
                    class: part.class,
                });
            }
        }
        Ok(rows)
    }

    /// The receipts of the buyer that a refund takes; without a buyer it takes none.
    fn take_receipts(&mut self, ctx: &ReadCtx<'_>, refund: &Flow) -> Result<Taken> {
        Ok(match refund.counterparty {
            Some(buyer) => take(self.lots.of(ctx, &self.org, buyer)?, refund.net),
            None => Taken::nothing(refund.net),
        })
    }

    /// The rows of a refund: the part that falls on receipts of an earlier tax period reduces the
    /// income of that period.
    fn refund(
        &mut self,
        date: Date,
        rules: SplitRules,
        taken: Taken,
        flow: Flow,
    ) -> Vec<RegMovement> {
        refund_parts(&mut self.state, taken, &self.timeline, date, rules, flow)
            .iter()
            .map(|(part, income_date)| movement(part, *income_date))
            .collect()
    }
}

/// The income in the money of a buyer of a commission agent, without VAT, and its VAT: the goods of
/// our own and the fee in the money of committents (п. 292.4 ПКУ).
fn own_part(
    ctx: &ReadCtx<'_>,
    terms: &Terms,
    (amount, vat): (Amount, Amount),
    others: Committents,
) -> Result<(Amount, Amount)> {
    if others.amount.is_zero() {
        return Ok((amount - vat, vat));
    }
    let own = amount - others.amount;
    let own_vat = vat_part(vat, own, amount) + fee_vat(ctx, terms, others.fee)?;
    Ok((own + others.fee - own_vat, own_vat))
}

/// The VAT of the fee of a commission agent that pays VAT: the services of the agent at the basic
/// rate (п. 189.4, пп. «а» п. 193.1 ПКУ).
fn fee_vat(ctx: &ReadCtx<'_>, terms: &Terms, fee: Amount) -> Result<Amount> {
    if !terms.status.vat_payer || fee.is_zero() {
        return Ok(Amount::ZERO);
    }
    let rates = VatRates::on(ctx, terms.date)?;
    vat_in_gross(&rates, fee, rates.standard()?)
}

/// The parts of a reduction by the receipts it takes, the latest first, with their share of the VAT.
/// The last part of a reduction that the receipts cover takes the rest of the VAT.
fn reduced(taken: Taken, flow: &Flow) -> Vec<IncomePart> {
    let covered = taken.uncovered.is_zero();
    let count = taken.parts.len();
    let mut vat_left = flow.vat;
    let mut out = Vec::new();
    for (i, lot) in taken.parts.into_iter().enumerate() {
        let vat = if covered && i + 1 == count {
            vat_left
        } else {
            vat_part(flow.vat, -lot.amount, flow.net)
        };
        vat_left -= vat;
        out.push(signed_part(flow, lot.class, -lot.amount, vat));
    }
    out
}

/// A part of a correction; a reduction is negative.
fn signed_part(flow: &Flow, class: Option<RateClass>, amount: Amount, vat: Amount) -> IncomePart {
    IncomePart {
        kind: flow.kind,
        class,
        sign: 1,
        amount,
        gross: amount + vat,
        vat,
        counterparty: flow.counterparty,
        kved: flow.kved,
    }
}

/// The row of a paid expense. ПДВ є лише в оплаті постачальнику (операція з контрагентом, де
/// документ показує ставку); у зарплаті, податках, комісії банку й інших видатках ставки ПДВ
/// документ не має — типове «20 %» прихованого поля не означає ПДВ (наказ № 405, розд. I п. 10:
/// витрати без ПДВ — лише там, де ПДВ є).
fn paid_expense(f: &CashFact, kind: ExpenseKind, terms: &Terms) -> RegMovement {
    let vat = expense_vat(f, kind, terms);
    ExpenseRecord {
        kind,
        counterparty: f.counterparty,
        // The employee paid wages (the payee that is no counterparty).
        employee: f.employee,
        // The tax of a budget payment determines its column in the form of наказ Мінфіну № 405.
        tax: f.tax.filter(|_| kind == ExpenseKind::Taxes),
        amount: f.amount - vat,
        gross: f.amount,
        vat,
        asset: None,
    }
    .receipt()
}

/// The row of a tax the budget gave back.
fn tax_back(f: &CashFact) -> RegMovement {
    ExpenseRecord {
        kind: ExpenseKind::Taxes,
        counterparty: f.counterparty,
        employee: None,
        tax: f.tax,
        amount: -f.amount,
        gross: -f.amount,
        vat: Amount::ZERO,
        asset: None,
    }
    .receipt()
}

/// The VAT within an expense, paid or given back.
fn expense_vat(f: &CashFact, kind: ExpenseKind, terms: &Terms) -> Amount {
    if terms.expense_without_vat && kind == ExpenseKind::Goods {
        f.vat.min_of(f.amount)
    } else {
        Amount::ZERO
    }
}

/// The kind of a manual record in the book: free goods and a non-monetary income keep theirs,
/// the rest is a manual record.
fn manual_kind(k: IncomeKind) -> IncomeKind {
    match k {
        IncomeKind::FreeGoods => IncomeKind::FreeGoods,
        IncomeKind::NonMonetary => IncomeKind::NonMonetary,
        IncomeKind::AgentFee => IncomeKind::AgentFee,
        IncomeKind::Sale
        | IncomeKind::Other
        | IncomeKind::Manual
        | IncomeKind::Violation
        | IncomeKind::Refund
        | IncomeKind::Passive
        | IncomeKind::Correction
        | IncomeKind::Committent
        | IncomeKind::EarlierAdvance
        | IncomeKind::OtherTaxes => IncomeKind::Manual,
    }
}

/// The row of a part; `income_date` is the receipt of an earlier tax period whose income a refund or
/// a correction changes.
fn movement(p: &IncomePart, income_date: Option<Date>) -> RegMovement {
    let record = IncomeRecord {
        kind: p.kind,
        rate_class: p.class,
        counterparty: p.counterparty,
        kved: p.kved,
        income_date,
        amount: p.amount,
        gross: p.gross,
        vat: p.vat,
    };
    if p.sign < 0 {
        record.expense()
    } else {
        record.receipt()
    }
}
