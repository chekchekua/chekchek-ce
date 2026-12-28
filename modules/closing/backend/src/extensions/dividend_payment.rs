//! The advance payment of the profit tax on a payment of dividends (ПКУ пп. 57.1-1.2–57.1-1.8): the
//! extension of every payment of dividends from a bank account and from the cash desk
//! (`ByCap<DividendPaymentBank>`, `ByCap<DividendPaymentCash>`).
//!
//! * The issuer — a payer of the profit tax that decides to pay dividends — «нараховує та вносить
//!   до бюджету авансовий внесок із податку на прибуток» before or with the payment (абз. 1, 3
//!   пп. 57.1-1.2). Not a payer of the single tax (абз. 7), not a resident of Дія Сіті on the
//!   special conditions (пп. 57.1-1.8); not from the dividends to individuals (пп. 57.1-1.3).
//! * The base: the excess of the dividends «що підлягають виплаті» over the object of the year
//!   whose profit is distributed, if the tax of that year is paid; the whole dividends otherwise
//!   (абз. 2) — within the dividends to the participants the advance is levied from (додаток АВ,
//!   рядки 4, 5). The rate — the base rate of ст. 136 (`closing.profit_tax_rate`; Закон № 3474-IX
//!   from 08.12.2023 changed only the words, 18 % for a non-financial company).
//! * A parent company does not pay the advance from the dividends within those it received
//!   (пп. 57.1-1.3 абз. 2): the base of the year is counted as the form does (рядок 5 = 1 − 1.1 − 2
//!   − 3, not above line 4), and the payment accrues what the earlier payments of the year have not.
//! * TEMPORARY: the excess is computed by the decision, and the whole advance of the decision falls
//!   on the first payment to a participant it is levied from — never later than the form.
//! * The dividends accrued before the start of the accounting have no decision in the base: the
//!   debt on 671 to the participants no posted decision names is the dividends «що підлягають
//!   виплаті» ([`Debt`]). When the books do not hold the amounts, nothing is guessed: the payment
//!   warns that the advance is not computed and says what to do ([`Unknown`]).
//! * The object of the year is the field of the payment (line 04 of the return of that year); the
//!   tax of the year is paid when the profit tax on 641 at the start of the day of the payment is
//!   not owed.
//! * The advance is the warning of the payment (the amount, how it is made of, the norm): an
//!   extension writes no computed field into a document (`fill` — cards only), and the payment
//!   itself is the document «Сплата податків і зборів» of the kind
//!   [`super::tax_payment::TaxPaymentKind::DividendAdvance`]. The posting of the payment of
//!   dividends records the advance accrued in the register `closing.dividend_advance` (the
//!   appendices АВ and ЗП of the return, the rule of the payment on time).

use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::ports::DividendDecisionRow;
use std::marker::PhantomData;

use crate::rules::notices::ClosingDocNotice;
use module_sdk_ledger::extension::{
    Anchor, Checks, Draft, Extension, Moves, Phase, Read, RegisterKey,
};
use module_sdk_ledger::kernel::{Percent, Rounding};
use module_sdk_ledger::kinds::Tax;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{DividendPaymentOp, DividendPaymentView};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    AnyDocRef, ByCap, CapKind, CapSource, DocFields, Kind, NoTables, RegisterRecord, TypedRow,
};

use crate::domain::format::money;
use crate::model::norms::PROFIT_TAX_RATE;
use crate::queries::dividends_received::dividend_offset;
use crate::registers::dividend_advance::{AdvanceOp, DividendAdvanceRecord, accrued_by_payments};

/// The extension on the payments of dividends of the capability `C` (a bank account, the cash
/// desk): its fields are [`DividendAdvanceFields`].
pub struct DividendAdvanceOnPayment<C>(PhantomData<fn() -> C>);

/// The module's fields on a payment of dividends.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DividendAdvanceFields {
    #[field(
        label = "Об'єкт оподаткування року прибутку",
        hint = "Рядок 04 декларації з податку на прибуток за рік, прибуток якого розподіляють (пп. 57.1-1.2 ПКУ)",
        visible_when(Condition::field_in(
            DividendPaymentView::F.operation,
            &[DividendPaymentOp::DividendPayment.code()]
        ))
    )]
    pub profit_tax_object: Option<Amount>,
}

/// The advance of a payment and how it is made up.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Advance {
    /// The dividends come from the debt on 671, not from a posted decision.
    from_debt: bool,
    /// The dividends of the decision.
    dividends: Amount,
    /// The part of them that goes to the participants on whose dividends the advance is levied.
    levied: Amount,
    object: Amount,
    paid: bool,
    rate: Percent,
    /// The excess of the decision's dividends over the object (all the dividends when the year's
    /// tax is not paid; line 4 АВ).
    excess: Amount,
    /// The dividends received by the parent company that lower the base (lines 2 and 3 АВ).
    received: Amount,
    /// The dividends the advance is levied from (line 5 АВ).
    base: Amount,
    /// The advance of the decision: the whole of it falls on this payment, the first one.
    amount: Amount,
}

/// Whether a counterparty is a natural person (a ФОП or an individual: пп. 57.1-1.3 «фізичним
/// особам»).
pub(crate) fn natural_person(r: &dyn module_sdk_ledger::BoundedReads, cp: &Id) -> Result<bool> {
    let Some(c) = r.catalog_item_opt(cp)? else {
        return Ok(false);
    };
    Ok(
        c.data_draft::<module_sdk_ledger::core_catalogs::CounterpartyData>()
            .strict()?
            .kind
            .is_some_and(|k| k.is_natural_person()),
    )
}

/// What the advance of a payment of dividends is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    /// Nothing to say: another operation, an exception, a later payment of the dividends whose
    /// first payment accrues the advance, the object of the year not entered (the warning of the
    /// form).
    NotAsked,
    /// The advance is computed (zero within the object).
    Computed(Advance),
    /// The advance of these dividends is not accrued: the reason and the amount of the payment.
    Unknown(Unknown, Amount),
}

/// Why the advance of dividends is not accrued.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unknown {
    /// The object of taxation of the year is not entered.
    NoObject,
    /// Individuals have dividends without a decision too: the books hold them without the taxes
    /// withheld, not the dividends of the decision.
    Individuals,
    /// The first payment of the same dividends, which the whole advance falls on, is posted without
    /// the object of the year (its title): the advance is not accrued by any payment yet.
    FirstWithoutObject(String),
}

impl Unknown {
    /// The reason and what to do.
    fn text(self) -> String {
        const BY_HAND: &str = "порахуйте внесок самі й сплатіть його до або одночасно з виплатою «Сплатою податків і зборів» видом «Авансовий внесок при виплаті дивідендів»";
        match self {
            Self::NoObject => format!(
                "проведеного рішення про ці дивіденди немає, а об'єкт оподаткування року прибутку не вказано. Вкажіть об'єкт (рядок 04 декларації за рік, прибуток якого виплачують) — програма порахує внесок від боргу на рахунку 671; або {BY_HAND}"
            ),
            Self::Individuals => format!(
                "проведеного рішення про ці дивіденди немає, а серед учасників з боргом на рахунку 671 є фізичні особи: їхній борг — без утриманих податків, тож суми дивідендів за рішенням програма не знає. За протоколом зборів {BY_HAND}"
            ),
            Self::FirstWithoutObject(first) => format!(
                "його нараховує перша виплата цих дивідендів, «{first}», а в ній не вказано об'єкт оподаткування року прибутку. Вкажіть об'єкт у тій виплаті й проведіть її знову (закритий місяць спершу відкрийте); або {BY_HAND}"
            ),
        }
    }
}

/// The dividends of the participants no posted decision names, before a payment of them.
struct Debt {
    /// To all of them (all are legal persons).
    dividends: Amount,
    /// The first of the earlier payments that settled the same debt.
    first: Option<Id>,
}

/// A payment of dividends whose decision is not in the books.
#[derive(Clone, Copy)]
pub(crate) struct Payment {
    pub id: Id,
    pub org: Id,
    pub date: Date,
    pub counterparty: Id,
}

/// Whether the payment `p` comes before the document `id` dated `date` in the books: the day, then
/// the sequence of the documents (a payment posted again reads the later ones of its day too).
fn paid_before(
    r: &dyn PostingReads,
    p: &module_sdk_ledger::ports::DividendPayment,
    id: &Id,
    date: Date,
) -> Result<bool> {
    if p.payment == *id || p.date != date {
        return Ok(p.payment != *id && p.date < date);
    }
    let seq = |id: &Id| -> Result<Option<i64>> { Ok(r.document_opt(id)?.map(|d| d.seq)) };
    Ok(match (seq(&p.payment)?, seq(id)?) {
        (Some(other), Some(own)) => other < own,
        // The document is posted for the first time: the others are in the books already.
        _ => true,
    })
}

/// The first of the payments in the order of the books ([`paid_before`]).
fn first_of<'a>(
    r: &dyn PostingReads,
    payments: impl IntoIterator<Item = &'a module_sdk_ledger::ports::DividendPayment>,
) -> Result<Option<Id>> {
    let mut first: Option<&module_sdk_ledger::ports::DividendPayment> = None;
    for p in payments {
        let sooner = match first {
            Some(f) => paid_before(r, p, &f.payment, f.date)?,
            None => true,
        };
        if sooner {
            first = Some(p);
        }
    }
    Ok(first.map(|p| p.payment))
}

/// The title of the payment `id` when it is posted without the object of the year of the profit (a
/// blank field, a manual operation).
fn without_object(r: &dyn PostingReads, id: &Id) -> Result<Option<String>> {
    let blank = match r.document_opt(id)? {
        Some(d) => d
            .header
            .read(DividendAdvanceFields::F.profit_tax_object)?
            .is_none(),
        None => false,
    };
    if !blank {
        return Ok(None);
    }
    // saturate: the text of a message: a payment without a title is named by nothing
    Ok(Some(r.document_title(id)?.unwrap_or_default()))
}

/// The dividends without a posted decision that the payment settles; the reason, when the books do
/// not hold them. `named` — the participants of the posted decisions.
fn debt_of(
    r: &dyn PostingReads,
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    named: &[Id],
    p: &Payment,
) -> Result<std::result::Result<Debt, Unknown>> {
    let mut payments = port.payments(r, &p.org, Date::MIN, p.date)?;
    payments.retain(|e| e.counterparty.is_some_and(|c| !named.contains(&c)));
    // The debt of a day before its payments: the dividends may be accrued on the day itself. The
    // cash module refuses a payment above the debt, so the debt covers the payment.
    let at = |date: Date| -> Result<Vec<(Id, Amount)>> {
        let mut out: Vec<(Id, Amount)> = payments
            .iter()
            .filter(|e| e.date == date)
            .filter_map(|e| Some((e.counterparty?, e.net)))
            .collect();
        for b in r.account_balance(
            &p.org,
            &AccountQuery::new(module_sdk_ledger::acc::DIVIDENDS_PAYABLE.code()).by_subconto(1),
            MomentBound::end_of_day(date),
        )? {
            let debt = -b.net();
            if let Some(cp) =
                module_sdk_ledger::stored_id(b.sub[0].as_deref(), "учасник на рахунку 671")?
                && debt.is_positive()
                && !named.contains(&cp)
            {
                out.push((cp, debt));
            }
        }
        Ok(out)
    };
    let sum = |rows: &[(Id, Amount)]| -> Amount { rows.iter().map(|(_, a)| *a).sum() };
    let debts = at(p.date)?;
    let mut paid = Vec::new();
    for e in &payments {
        if paid_before(r, e, &p.id, p.date)? {
            paid.push(e);
        }
    }
    // The payments of the same debt: nothing accrued on 671 since the day of the payment.
    let mut same = Vec::new();
    for e in &paid {
        let since: Amount = paid
            .iter()
            .filter(|x| x.date >= e.date && x.date < p.date)
            .map(|x| x.net)
            .sum();
        if e.date == p.date || sum(&at(e.date)?) - since == sum(&debts) {
            same.push(*e);
        }
    }
    let mut people = debts.iter().map(|(cp, _)| *cp).collect::<Vec<_>>();
    people.extend(same.iter().filter_map(|e| e.counterparty));
    for cp in people {
        if natural_person(r, &cp)? {
            return Ok(Err(Unknown::Individuals));
        }
    }
    Ok(Ok(Debt {
        dividends: sum(&debts),
        first: first_of(r, same)?,
    }))
}

/// Why the advance of a payment to a legal person is not computed though its object of the year is
/// entered: no posted decision names the participant and the books do not hold the dividends;
/// `None`: it is computed.
pub(crate) fn not_computed(r: &dyn PostingReads, p: &Payment) -> Result<Option<Unknown>> {
    let Some(port) = r.port::<dyn module_sdk_ledger::ports::DividendPayments>() else {
        return Ok(None);
    };
    let named = named(port, r, &p.org, p.date)?;
    if named.contains(&p.counterparty) {
        return Ok(None);
    }
    Ok(debt_of(r, port, &named, p)?.err())
}

/// The participants of the posted decisions dated up to `date`.
fn named(
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    r: &dyn PostingReads,
    org: &Id,
    date: Date,
) -> Result<Vec<Id>> {
    Ok(port
        .decisions(r, org, date)?
        .into_iter()
        .map(|d| d.counterparty)
        .collect())
}

/// The dividends that the advance of a payment is counted from.
struct Dividends {
    all: Amount,
    /// The part of the participants the advance is levied from (пп. 57.1-1.3: not from the
    /// dividends to individuals).
    levied: Amount,
    /// The first of the earlier payments of the same dividends.
    first: Option<Id>,
    /// The dividends are the debt on 671: no posted decision names the participant.
    from_debt: bool,
}

/// The dividends of a decision with the rows `shares`; `None` when the advance is not levied from
/// those of the participant paid.
fn of_decision(
    r: &dyn PostingReads,
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    shares: &[&DividendDecisionRow],
    decided: Date,
    p: &Payment,
) -> Result<Option<Dividends>> {
    let mut all = Amount::ZERO;
    let mut levied = Amount::ZERO;
    let mut legal: Vec<Id> = Vec::new();
    for d in shares {
        all += d.amount;
        if !natural_person(r, &d.counterparty)? {
            levied += d.amount;
            legal.push(d.counterparty);
        }
    }
    if !legal.contains(&p.counterparty) {
        return Ok(None);
    }

    let mut earlier = Vec::new();
    for e in port.payments(r, &p.org, decided, p.date)? {
        if e.counterparty.is_some_and(|c| legal.contains(&c)) && paid_before(r, &e, &p.id, p.date)?
        {
            earlier.push(e);
        }
    }
    Ok(Some(Dividends {
        all,
        levied,
        first: first_of(r, &earlier)?,
        from_debt: false,
    }))
}

/// The dividends of a payment: of the latest posted decision that names the participant, or, without
/// one, the debt on 671. `Err` is the answer when they give no advance; `object` is the object of
/// the year as it is entered.
fn dividends_of(
    r: &dyn PostingReads,
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    p: &Payment,
    object: Option<Amount>,
) -> Result<std::result::Result<Dividends, Option<Unknown>>> {
    let rows = port.decisions(r, &p.org, p.date)?;
    let decision = rows
        .iter()
        .filter(|d| d.counterparty == p.counterparty)
        .max_by_key(|d| d.date);
    if let Some(decision) = decision {
        let shares: Vec<_> = rows
            .iter()
            .filter(|d| d.decision == decision.decision)
            .collect();
        return Ok(of_decision(r, port, &shares, decision.date, p)?.ok_or(None));
    }

    if natural_person(r, &p.counterparty)? {
        return Ok(Err(None));
    }
    let named: Vec<Id> = rows.iter().map(|d| d.counterparty).collect();
    Ok(match debt_of(r, port, &named, p)? {
        Ok(debt) if debt.first.is_none() && object.is_none() => Err(Some(Unknown::NoObject)),
        Ok(debt) => Ok(Dividends {
            all: debt.dividends,
            levied: debt.dividends,
            first: debt.first,
            from_debt: true,
        }),
        Err(why) => Err(Some(why)),
    })
}

/// Whether the profit tax owed on 641 at the start of the day is paid.
fn tax_paid(r: &dyn PostingReads, org: &Id, date: Date) -> Result<bool> {
    let tax = r.require_catalog_by_code(Tax::CODE, Tax::PROFIT_TAX.code())?;
    let owed = -r.account_net(
        org,
        &AccountQuery::new(module_sdk_ledger::acc::TAXES.code()).sub(0, tax.id),
        MomentBound::start_of_day(date),
    )?;
    Ok(!owed.is_positive())
}

/// The dividends of the year `year` that the payment `earlier` of `gross` to a legal person counted:
/// the first payment of a decision counts all of them, the next ones of the same year nothing more.
fn levied_by(
    r: &dyn PostingReads,
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    earlier: &Payment,
    gross: Amount,
    year: Date,
) -> Result<Amount> {
    // Without a decision in the books the payment itself is all that is known.
    let Ok(of) = dividends_of(r, port, earlier, None)? else {
        return Ok(gross);
    };
    let Some(first) = of.first else {
        return Ok(of.levied);
    };
    let of_year = r.document_opt(&first)?.is_some_and(|d| d.date >= year);
    Ok(if of_year { Amount::ZERO } else { gross })
}

/// The base of the advance of a payment of a parent company: line 5 АВ of the year with this
/// payment (the dividends paid to the participants the advance is levied from, above the received
/// ones, not above the excess) less the base of the earlier payments of the year.
fn base_above_received(
    r: &dyn PostingReads,
    port: &dyn module_sdk_ledger::ports::DividendPayments,
    p: &Payment,
    dividends: &Dividends,
    excess: Amount,
    received: Amount,
) -> Result<Amount> {
    let year = Period::of(p.date).year_start().first_day();
    let mut levied = dividends.levied;
    for e in port.payments(r, &p.org, year, p.date)? {
        if let Some(cp) = e.counterparty
            && paid_before(r, &e, &p.id, p.date)?
            && !natural_person(r, &cp)?
        {
            let earlier = Payment {
                id: e.payment,
                org: p.org,
                date: e.date,
                counterparty: cp,
            };
            levied += levied_by(r, port, &earlier, e.gross, year)?;
        }
    }
    let (_, earlier_excess, earlier_base) =
        accrued_by_payments(r, &p.org, year, p.date, Some(AnyDocRef(p.id)))?;
    let of_year = (levied - received)
        .max_of(Amount::ZERO)
        .min_of(earlier_excess + excess);
    Ok((of_year - earlier_base).max_of(Amount::ZERO))
}

/// The advance of the payment.
fn advance(
    r: &dyn PostingReads,
    on: &CapSource<DividendPaymentView>,
    object: Option<Amount>,
) -> Result<Answer> {
    if on.view.operation != Some(DividendPaymentOp::DividendPayment) {
        return Ok(Answer::NotAsked);
    }
    // A payment without them is refused by its own checks.
    let (Some(cp), Some(amount)) = (on.view.counterparty, on.view.amount) else {
        return Ok(Answer::NotAsked);
    };
    let (org, date) = (on.doc.org, on.doc.date);
    let profile = r.tax_profile(&org, date)?;
    // абз. 7 пп. 57.1-1.2: not a payer of the single tax; пп. 57.1-1.8: Дія Сіті special
    if !profile.tax_system.is_general() || profile.regime.special_resident() {
        return Ok(Answer::NotAsked);
    }
    let Some(port) = r.port::<dyn module_sdk_ledger::ports::DividendPayments>() else {
        return Ok(Answer::NotAsked);
    };
    let payment = Payment {
        id: on.doc.id,
        org,
        date,
        counterparty: cp.id(),
    };
    let dividends = match dividends_of(r, port, &payment, object)? {
        Ok(dividends) => dividends,
        Err(None) => return Ok(Answer::NotAsked),
        Err(Some(why)) => return Ok(Answer::Unknown(why, amount)),
    };
    // TEMPORARY: the whole advance on the first payment to a participant it is levied from
    if let Some(first) = dividends.first {
        // Accrued by the first payment; until it is, every later payment says so.
        return Ok(match without_object(r, &first)? {
            Some(title) => Answer::Unknown(Unknown::FirstWithoutObject(title), amount),
            None => Answer::NotAsked,
        });
    }
    let Some(object) = object else {
        return Ok(Answer::NotAsked);
    };

    let paid = tax_paid(r, &org, date)?;
    let excess = if paid {
        (dividends.all - object).max_of(Amount::ZERO)
    } else {
        dividends.all
    };
    let rate = PROFIT_TAX_RATE.on(r, date)?;
    let received = dividend_offset(r, &org, date)?.total();
    let base = if received.is_positive() {
        base_above_received(r, port, &payment, &dividends, excess, received)?
    } else {
        excess.min_of(dividends.levied)
    };
    Ok(Answer::Computed(Advance {
        from_debt: dividends.from_debt,
        dividends: dividends.all,
        levied: dividends.levied,
        object,
        paid,
        rate,
        excess,
        received,
        base,
        amount: base.percent(rate, Rounding::Kopeck),
    }))
}

impl<C: CapKind<View = DividendPaymentView>> Extension for DividendAdvanceOnPayment<C> {
    type On = ByCap<C>;
    type Fields = DividendAdvanceFields;
    type Tables = NoTables;
    const ANCHOR: Anchor = Anchor::After(DividendPaymentView::F.amount.name());
    const MOVES: &'static [RegisterKey] = &[RegisterKey::of::<DividendAdvanceRecord>()];

    /// The warning of the object not entered (the payment and the card of its counterparty
    /// alone): it reads no decision and no balance.
    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Edit || on.view.operation != Some(DividendPaymentOp::DividendPayment) {
            return Ok(());
        }
        let f = DividendAdvanceFields::F;
        if ext.profit_tax_object.is_none()
            && let Some(cp) = on.view.counterparty
            && !natural_person(r, &cp.id())?
        {
            let profile = r.tax_profile(&on.doc.org, on.doc.date)?;
            if profile.tax_system.is_general() && !profile.regime.special_resident() {
                out.notice(Notice::new(
                    ClosingDocNotice::DividendProfitObjectMissing,
                    "Вкажіть об'єкт оподаткування року, прибуток якого розподіляють (рядок 04 декларації): з перевищення над ним рахують авансовий внесок з податку на прибуток (пп. 57.1-1.2 ПКУ)",
                ).at(f.profit_tax_object.name()));
            }
        }
        Ok(())
    }

    /// Warns that the advance is due. It reads the decisions and the earlier payments of the
    /// dividends (other documents), so the warning appears on posting, not in the form.
    fn check_books(
        r: &dyn PostingReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Commit || on.view.operation != Some(DividendPaymentOp::DividendPayment) {
            return Ok(());
        }
        let f = DividendAdvanceFields::F;
        let a = match advance(r, on, ext.profit_tax_object)? {
            Answer::NotAsked => return Ok(()),
            Answer::Computed(a) => a,
            Answer::Unknown(why, amount) => {
                let title = match r.document_title(&on.doc.id)? {
                    Some(t) => format!("«{t}»"),
                    // The document is not stored yet.
                    None => format!(
                        "Виплата від {}",
                        module_sdk_ledger::kernel::format_date_ua(on.doc.date)
                    ),
                };
                out.notice(Notice::new(
                    ClosingDocNotice::DividendAdvanceNotComputed,
                    format!(
                        "{title}, {}: авансовий внесок з податку на прибуток (пп. 57.1-1.2 ПКУ) не пораховано — {}",
                        money(amount),
                        why.text()
                    ),
                ).at(f.profit_tax_object.name()));
                return Ok(());
            }
        };
        if a.amount.is_positive() {
            let base = if a.paid {
                format!(
                    "(дивіденди {} − об'єкт оподаткування року {})",
                    money(a.dividends),
                    money(a.object)
                )
            } else {
                format!(
                    "(податок за рік не сплачено — уся сума дивідендів {})",
                    money(a.dividends)
                )
            };
            let debt = if a.from_debt {
                " Проведеного рішення немає, тож дивіденди взято з боргу на рахунку 671; якщо рішенням нараховано більше (частину виплачено до початку обліку), порахуйте внесок з усієї суми рішення"
            } else {
                ""
            };
            let received = if a.received.is_positive() {
                format!(
                    " за вирахуванням дивідендів, отриманих підприємством, {} — внесок з {} (пп. 57.1-1.3 ПКУ)",
                    money(a.received),
                    money(a.base)
                )
            } else {
                String::new()
            };
            out.notice(Notice::new(
                ClosingDocNotice::DividendAdvanceDue,
                format!(
                    "Авансовий внесок з податку на прибуток при виплаті дивідендів — {}: {base} × {}, у межах дивідендів юридичним особам {}{received}. Сплатіть до або одночасно з виплатою (пп. 57.1-1.2 ПКУ).{debt}",
                    money(a.amount),
                    a.rate.format_ua(),
                    money(a.levied)
                ),
            ).at(f.profit_tax_object.name()));
        }
        Ok(())
    }

    /// Posting: records in the register the advance accrued by this payment (the appendix АВ, the
    /// rule of the payment on time).
    fn contribute(
        r: &PostingCtx<'_>,
        on: &Read<Self>,
        ext: &Draft<Self>,
        out: &mut Moves<Self>,
    ) -> Result<()> {
        if let Answer::Computed(a) = advance(r, on, ext.profit_tax_object)?
            // the excess is line 4 АВ also when the received dividends leave no advance
            && (a.amount.is_positive() || (a.received.is_positive() && a.excess.is_positive()))
        {
            out.movement(
                DividendAdvanceRecord {
                    operation: AdvanceOp::Accrued,
                    amount: a.amount,
                    excess: a.excess,
                    base: a.base,
                }
                .receipt(),
            )?;
        }
        Ok(())
    }
}
