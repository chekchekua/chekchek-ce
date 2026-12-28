//! Line 15 of the VAT return: the decrease of the tax credit of the buyer in the period of the
//! return of goods to the supplier, of the decrease of the price by the supplier or of the refund
//! of a prepayment by the supplier, while the supplier's decreasing adjustment is not registered
//! in ЄРПН.
//!
//! **Basis.** ПКУ пп. «б» пп. 192.1.1: «отримувач відповідно зменшує суму податкового кредиту за
//! результатами такого податкового періоду», that is, of the period «протягом якого був проведений
//! такий перерахунок»; the prohibition «лише після реєстрації» binds the supplier only. Порядок
//! № 21 розд. V п. 4 пп. 4: «у рядку 15 відображається коригування податкового кредиту згідно з
//! підпунктом 192.1.1 … у випадку повернення товару / послуги або суми попередньої оплати за
//! відсутності реєстрації розрахунку коригування в Єдиному реєстрі податкових накладних», with
//! table 2.2 of Д1 (графа 3.4 — the other document: the accountant's statement; ЗІР 101.13
//! № 43615 — about an adjustment on a decrease of the compensation whose registration is
//! suspended). Порядок № 21 names the returns and the refunds only; a decrease of the price goes
//! the same way (the month by пп. «б» пп. 192.1.1 — «наступний за
//! постачанням перегляд цін», п. 192.1 абз. 1).
//!
//! **Line 14 or line 15 — the day of the filing.** «За відсутності реєстрації розрахунку
//! коригування» is judged on the day the return is filed (Порядок № 21 розд. V п. 4 пп. 3, 4): an
//! adjustment of the supplier drawn up in the month of the decrease and registered after its end,
//! but by the filing of its return, is line 14 of that month with the adjustment in графа 3.3 of
//! table 2.2 of Д1 ([`ReturnCredit::registered`]); the return of the month of the registration
//! does not show it again. The day of the filing is a fact of the accountant or of the receipt
//! ([`Filing`]); an exported file says nothing of it.
//!
//! **After the registration**: the adjustment registered later is not shown again, neither in line
//! 14 nor in Д1: line 15 already reduced the credit once, and the return for the period of the
//! goods return needs no clarification.
//!
//! **How it is computed**, per contract of purchases with a supplier that is a VAT payer: the
//! registered tax credit above the first event at the end of a month (a return or a refund that the
//! supplier has not adjusted yet; the same excess as in `vat.credit_adjustment_expected`) is the
//! credit that must be reduced. When a supply or a prepayment of the contract has no registered tax
//! invoice, the excess is counted by the supplies that have one ([`supplies`]): goods without an
//! invoice bore no credit and make up for none. Of it, what an earlier line 15 has not reduced yet goes to line 15
//! of the month, at most the returns and refunds of the month; a decreasing adjustment registered
//! later first takes up the amount line 15 reduced — that part is left out of line 14 of the month
//! of its registration. The walk closes the month by its last day: the books reduce the credit on
//! it by the accountant's statement whatever is registered later (the calculator `vat.line15`), so
//! the ledger of a month does not depend on the day of the filing; the return then shows the
//! decrease in line 14 or 15 (above).
//!
//! **A refund of a prepayment past the term**: the part of a refund that falls on the supplier's
//! tax invoice on the advance whose adjustment can no longer be registered on the day of the refund
//! (п. 192.1 абз. 2 ПКУ) leaves line 15 under the policy option `vat.refundPastAdjustmentTerm` =
//! `SELF_INVOICE` (the default). It goes to the liabilities by the mechanism of п. 198.5 ПКУ
//! ([`SelfInvoiced`]): the buyer's consolidated «на себе» tax invoice of type 13 on the last day of
//! the month (the generator), line 4.1 of the return, and the entry Дт 644 Кт 641 of the
//! `vat.line15` calculator on the refund. The monthly walk is the same: it takes up what the part
//! reduces, so the part never waits for an adjustment.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::dates::OPEN_END;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::AnyDocRef;

use crate::domain::sign::Sign;
use crate::invoices::queries::first_event::{self, ContractKey, Direction};
use crate::registers::vat_invoices::REGISTER;

mod corrected;
mod former;
mod late;
mod months;
mod shares;
mod supplies;
mod terms;

use months::{Books, contract_credit, contract_months};
use shares::{Share, shares, shares_by};

pub use corrected::{CorrectedPart, corrected_invoices};
pub use former::{former_rule_in_closing, former_rule_notes};
pub use shares::Decrease;
pub use terms::{InvoiceTerm, invoice_terms, late_invoice_notes, outstanding_terms};

/// A contract's line 15 in a period, and the registered adjustments it leaves out of line 14.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReturnCredit {
    pub key: ContractKey,
    /// The decrease of the period's tax credit by line 15 (positive; the line shows it with «−»),
    /// base and VAT.
    pub base: Amount,
    pub vat: Amount,
    /// The day of the last return or refund the decrease covers (table 2.2 of Д1, графа 3.4).
    pub date: Option<Date>,
    /// The returns and refunds that the decrease covers, of the period and earlier ([`late`]); they
    /// determine which tax invoices it corrects ([`corrected_invoices`]).
    pub moves: Vec<Move>,
    /// The tax invoice whose registration alone made the decrease: a period without returns.
    pub invoice: Option<Id>,
    /// The part of the decrease the supplier's adjustments drawn up in the period and registered
    /// after it, but by the filing of its return, make: `(adjustment, base, vat)` positive — line
    /// 14 of the period, not line 15 ([`Self::line15`]). Only [`return_credit`] fills it.
    pub registered: Vec<(Id, Amount, Amount)>,
    /// What line 15 of earlier periods reduced and no registered adjustment has taken up yet
    /// (gross, by the period of that line 15, oldest first): the tax invoices it corrects have that
    /// much less left for this period.
    pub pending: Vec<(Period, Amount)>,
    /// The decreasing adjustments registered in the period whose decrease line 15 of an earlier
    /// period already made: `(adjustment, base, vat)` positive, left out of line 14.
    pub excluded: Vec<(Id, Amount, Amount)>,
    /// Of [`Self::excluded`], the ones line 14 of the return of the earlier period shows
    /// ([`Self::registered`] of that period).
    pub in_line14: Vec<Id>,
    /// The period of the line 15 that reduced the credit the excluded adjustments repeat.
    pub reduced_in: Option<Period>,
    /// The parts of the period's refunds whose credit is compensated by liabilities under the
    /// mechanism of п. 198.5 ПКУ instead of line 15 (`SELF_INVOICE`); the line's `base` and `vat`
    /// exclude them.
    pub self_invoice: Vec<SelfInvoiced>,
    /// The credit decreases from receipts that took an advance at a rate other than that of their
    /// goods, while the supplier's code 104 adjustment is not registered by the end of the month
    /// ([`super::nomenclature`]): line 15, column Б only, not included in [`Self::base`] and
    /// [`Self::vat`].
    pub nomenclature: Vec<super::nomenclature::NomenclatureDecrease>,
}

impl ReturnCredit {
    /// Line 15 of the return, `(base, VAT)` positive: the decrease of the period less the part
    /// line 14 shows ([`Self::registered`]).
    pub fn line15(&self) -> (Amount, Amount) {
        self.registered
            .iter()
            .fold((self.base, self.vat), |(base, vat), (_, b, v)| {
                (
                    (base - *b).max_of(Amount::ZERO),
                    (vat - *v).max_of(Amount::ZERO),
                )
            })
    }

    /// The number of the line of the earlier return that shows the decrease the adjustment `id`
    /// of [`Self::excluded`] repeats.
    pub fn line_of(&self, id: &Id) -> &'static str {
        if self.in_line14.contains(id) {
            "14"
        } else {
            "15"
        }
    }

    /// The VAT of [`Self::nomenclature`].
    pub fn nomenclature_vat(&self) -> Amount {
        self.nomenclature.iter().map(|d| d.vat).sum()
    }

    /// Merges month `m` of the walk over nomenclature changes into the line.
    fn merge(&mut self, m: super::nomenclature::NomenclatureMonth) {
        self.nomenclature.extend(m.decreases);
        self.excluded.extend(m.excluded);
        if self.reduced_in.is_none() {
            self.reduced_in = m.reduced_in;
        }
    }

    /// The decrease of the month with the parts of [`Self::self_invoice`]: what the walk reduced.
    fn full_gross(&self) -> Amount {
        self.base
            + self.vat
            + self
                .self_invoice
                .iter()
                .map(|p| p.base + p.vat)
                .sum::<Amount>()
    }

    /// The VAT of the parts of [`Self::self_invoice`].
    pub fn self_vat(&self) -> Amount {
        self.self_invoice.iter().map(|p| p.vat).sum()
    }
}

/// A part of a prepayment refund whose credit is compensated by liabilities under the mechanism of
/// п. 198.5 ПКУ: the refund falls on the supplier's tax invoice on the advance whose adjustment can
/// no longer be registered on the day of the refund (п. 192.1 абз. 2 ПКУ; ЗІР 101.15 № 41571:
/// «покупець зобов’язаний визначити податкові зобов’язання на суму податку, яка була включена до
/// податкового кредиту на підставі такої податкової накладної, з використанням механізму,
/// визначеного п. 198.5 ст. 198 ПКУ, та скласти і зареєструвати в ЄРПН відповідну податкову
/// накладну»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfInvoiced {
    /// The registration of the supplier's tax invoice on the advance.
    pub registration: Id,
    /// The refund (the document the part of the move stands for).
    pub recorder: Id,
    /// The day of the refund.
    pub on: Date,
    /// Positive: the base and the VAT of the liabilities.
    pub base: Amount,
    pub vat: Amount,
    /// Not a refund but a write-off of the payable of the purchase of the invoice
    /// ([`super::write_off`]).
    pub written_off: bool,
}

/// A return or a refund of a month that lowered the first event of the contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub recorder: Id,
    /// The day of the return or the refund.
    pub date: Date,
    /// The drop in the first event, with VAT, and its VAT; both positive.
    pub gross: Amount,
    pub vat: Amount,
    /// The returns of goods and the decreases of the price the fall stands for, `(document,
    /// gross)`: the document itself, or — for a refund of money — the returns and the decreases of
    /// the price of paid goods it pays back (their own step did not lower the first event: the
    /// payment still covered it). The rest of a refund is a refund of a prepayment. The money paid
    /// back for returned goods is the same recalculation of п. 192.1 ПКУ as the return, not a
    /// second ground: it corrects the tax invoices of the returned goods.
    pub returns: Vec<(Id, Amount)>,
}

impl Move {
    /// Whether no part of the fall is a refund of a prepayment.
    fn is_of_goods(&self) -> bool {
        self.returns.iter().map(|(_, gross)| *gross).sum::<Amount>() >= self.gross
    }
}

/// A registered movement of the tax credit of a contract (`vat.invoices`, `IN`).
struct Registered {
    date: Date,
    recorder: Id,
    /// Signed gross (base + VAT), base and VAT.
    gross: Amount,
    base: Amount,
    vat: Amount,
    decrease: bool,
    /// The month the supplier drew the decreasing adjustment up in, if it was registered in time
    /// for the return of that month ([`in_time`]): it takes up the decrease of its own month before
    /// the older ones.
    own_month: Option<Period>,
}

/// The contracts that line 15 concerns through `through`, read in one pass over the tax credit
/// events: `decreases` holds those with a decrease of the first event (a return to the supplier or
/// a refund of a prepayment); `advances`, those with a receipt that may change the nomenclature of
/// the tax invoice on an advance ([`super::nomenclature`]), with the months of those receipts.
pub(crate) struct Line15Contracts {
    pub decreases: BTreeSet<ContractKey>,
    pub advances: BTreeMap<ContractKey, BTreeSet<Period>>,
}

/// The rate of a `vat_events` event, as lots of advances carry it and receipts take it
/// (`module_sdk_ledger::vat::advance_lots::AdvanceRate::of_event`). A taxed rate is given by its
/// basis points (its code in `attrs.vatRate` is written only by some documents and names the same
/// rate); a rate without VAT by the code in `attrs.vatRate`. `None` means no rate is known: an
/// advance from the opening balances without one, whose lot changes no nomenclature.
pub(crate) type EventRate = (i64, Option<String>);

/// [`EventRate`] of a movement of `vat_events`.
pub(crate) fn event_rate(m: &StoredMovement) -> Result<EventRate> {
    use module_sdk_ledger::registers::vat_events::VatEventRecord;
    use module_sdk_ledger::typed::RegisterRecord;
    let bp = VatEventRecord::from_movement(m)?.rate_bp;
    if bp != 0 {
        return Ok((bp, None));
    }
    let code = m
        .attrs_as::<module_sdk_ledger::vat::attrs::VatEventAttrs>()?
        .vat_rate
        .map(|r| r.code().to_string());
    Ok((0, code))
}

/// Returns the [`Line15Contracts`] of the organization through `through`. A receipt takes the lots
/// of the advances paid before it (a netting creates no lot with a rate), so it can change the
/// nomenclature only if an earlier payment of the contract had a different rate from the receipt;
/// its month is then one of [`Line15Contracts::advances`]. A contract paid and supplied at one rate
/// changes nothing, so it needs no walk.
pub(crate) fn line15_contracts(
    ctx: &dyn PostingReads,
    org: &Id,
    through: MomentBound,
) -> Result<Line15Contracts> {
    use module_sdk_ledger::registers::vat_events::{VatEventKind, VatEventRecord};
    use module_sdk_ledger::typed::RegisterRecord;
    let mut decreases = BTreeSet::new();
    // The rates of each contract's payments so far.
    let mut paid: BTreeMap<ContractKey, BTreeSet<EventRate>> = BTreeMap::new();
    let mut advances: BTreeMap<ContractKey, BTreeSet<Period>> = BTreeMap::new();
    for m in ctx.movements(
        &MovementQuery::new(first_event::EVENTS, *org)
            .filter(DimFilter::new().eq("direction", Direction::In.code()))
            .through(through),
    )? {
        let rec = VatEventRecord::from_movement(&m)?;
        let key = ContractKey {
            counterparty: rec.counterparty.map(|c| c.id()),
            contract: rec.contract.map(|c| c.id()),
        };
        let payment = rec.event == VatEventKind::Payment;
        if rec.event == VatEventKind::Return || (payment && m.sign < 0) {
            decreases.insert(key);
        }
        // An increase of the price is a receipt of the increase (`first_event::EventKind::of`).
        let receipt = matches!(
            rec.event,
            VatEventKind::Shipment | VatEventKind::PriceIncrease
        );
        if m.sign < 0 || !(payment || receipt) {
            continue;
        }
        let rate = event_rate(&m)?;
        if payment {
            // An advance without a known rate creates a lot that changes nothing.
            if rate != (0, None) {
                paid.entry(key).or_default().insert(rate);
            }
        } else if paid.get(&key).is_some_and(|p| p.iter().any(|r| *r != rate)) {
            advances
                .entry(key)
                .or_default()
                .insert(Period::of(m.moment.date));
        }
    }
    Ok(Line15Contracts {
        decreases,
        advances,
    })
}

/// The contracts with an incoming adjustment registered in `period` (the month's movements of
/// `vat.invoices`). For a contract in [`Line15Contracts::advances`] with no receipt in the month,
/// such an adjustment, repeating a decrease of an earlier month, is the only thing line 15 of the
/// month can show ([`super::nomenclature::months`]).
fn adjusted_in(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<BTreeSet<ContractKey>> {
    use crate::registers::vat_invoices::{InvoiceDirection, InvoiceKind};
    ctx.movements(
        &MovementQuery::new(REGISTER, *org)
            .filter(
                DimFilter::new()
                    .eq("direction", InvoiceDirection::In.code())
                    .eq("kind", InvoiceKind::Adjustment.code()),
            )
            .after(MomentBound::start_of_day(period.first_day()))
            .through(MomentBound::end_of_day(period.last_day())),
    )?
    .iter()
    .map(|m| ContractKey::stored(m.row.dim("counterparty"), m.row.dim("contract")))
    .collect()
}

/// Whether the supplier of a contract is a VAT payer resident on `date`: its tax invoices give
/// the credit line 15 reduces (a nonresident's services are lines 13.x).
fn supplier_vat_payer(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: ContractKey,
    date: Date,
) -> Result<bool> {
    let Some(cp) = key.counterparty else {
        return Ok(false);
    };
    Ok(match ctx.catalog_item_opt(&cp)? {
        Some(c) => {
            !module_sdk_ledger::core_catalogs::CounterpartyKind::nonresident(&c)?
                && module_sdk_ledger::vat::counterparty_vat_payer_on(&c.data, date)?
        }
        None => false,
    })
}

/// Line 15 of `period` by contract (see the module documentation).
pub fn return_credit(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<ReturnCredit>> {
    credit_by(ctx, org, period, TakeUp::OwnMonthFirst, None)
}

/// [`return_credit`] by the order `take_up`. [`TakeUp::Oldest`] leaves out what depends on the day
/// the return was filed: the adjustments of line 14 ([`ReturnCredit::registered`],
/// [`ReturnCredit::in_line14`]). `only` — of this contract alone.
fn credit_by(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    take_up: TakeUp,
    only: Option<ContractKey>,
) -> Result<Vec<ReturnCredit>> {
    let end = MomentBound::end_of_day(period.last_day());
    let Line15Contracts {
        decreases: with_decreases,
        advances,
    } = line15_contracts(ctx, org, end)?;
    let mut keys = with_decreases.clone();
    // A change of the nomenclature goes to the line of the month of its receipt, an adjustment that
    // repeats it to the line of the month of its registration, so a contract of advances with
    // neither in the month is not walked.
    if !advances.is_empty() {
        let adjusted = adjusted_in(ctx, org, period)?;
        keys.extend(
            advances
                .into_iter()
                .filter(|(key, months)| months.contains(&period) || adjusted.contains(key))
                .map(|(key, _)| key),
        );
    }
    keys.retain(|key| only.is_none_or(|only| *key == only));
    let former = former_rule_through(ctx, org)?;
    let mut filings = Filings::default();
    let mut out = Vec::new();
    for key in keys {
        if !supplier_vat_payer(ctx, key, period.last_day())? {
            continue;
        }
        let Some(events) = first_event::load(ctx, org, Direction::In, end, Some(key))?.remove(&key)
        else {
            continue;
        };
        if events.iter().all(|e| e.vat.is_zero()) {
            continue;
        }
        let steps = first_event::walk(events);
        let mut credit = None;
        if with_decreases.contains(&key) {
            let registered = registered_of(ctx, org, key, end, take_up, former, &mut filings)?;
            let books = Books::load(ctx, org, key, &steps, &registered, former)?;
            if let Some(mut r) = contract_credit(&books, period).credit {
                split_self_invoice(ctx, org, &mut r, period.last_day(), take_up)?;
                let by_filing = take_up == TakeUp::OwnMonthFirst;
                if by_filing && (r.base + r.vat).is_positive() {
                    r.registered = registered_in_time(ctx, org, key, period, &mut filings)?;
                }
                if let Some(reduced_in) = r.reduced_in.filter(|_| by_filing) {
                    let by_former_rule = former.is_some_and(|last| reduced_in.last_day() <= last);
                    for (id, _, _) in &r.excluded {
                        let id_ref = AnyDocRef(*id);
                        if !by_former_rule && in_time(ctx, org, id_ref, reduced_in, &mut filings)? {
                            r.in_line14.push(*id);
                        }
                    }
                }
                credit = Some(r);
            }
        }
        // Adds the nomenclature changes of the contract's advances.
        let changes = super::nomenclature::months(ctx, org, key, &steps, period)?
            .into_iter()
            .find(|(p, _)| *p == period)
            .map(|(_, m)| m);
        if let Some(r) = with_nomenclature(key, credit, changes) {
            out.push(r);
        }
    }
    Ok(out)
}

/// Removes from a month's line 15 `r` the parts of refunds that liabilities under the mechanism of
/// п. 198.5 ПКУ compensate ([`ReturnCredit::self_invoice`]): under the option `SELF_INVOICE`, the
/// shares of prepayment refunds that fall on a tax invoice on the advance past the term
/// ([`shares`]). Their VAT comes from the same allocation of the line's VAT over the shares as in
/// table 2.2 of Д1.
fn split_self_invoice(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    r: &mut ReturnCredit,
    through: Date,
    take_up: TakeUp,
) -> Result<()> {
    if !r.self_invoice.is_empty() || !(r.base + r.vat).is_positive() {
        return Ok(());
    }
    // Goods returned are not compensated so, and the shares read every invoice of the contract.
    if r.moves.iter().all(Move::is_of_goods) {
        return Ok(());
    }
    let all = shares_by(ctx, org, r, through, take_up)?;
    if !all.iter().any(|s| s.self_invoice) {
        return Ok(());
    }
    let by: Vec<Amount> = all.iter().map(|s| s.gross).collect();
    let vats = crate::domain::sign::allocate(r.vat, &by)?;
    let mut parts: Vec<SelfInvoiced> = Vec::new();
    for (s, vat) in all.iter().zip(vats) {
        let (true, Some(registration)) = (s.self_invoice, s.invoice) else {
            continue;
        };
        match parts
            .iter_mut()
            .find(|p| p.registration == registration && p.recorder == s.recorder)
        {
            Some(p) => {
                p.base += s.gross - vat;
                p.vat += vat;
            }
            None => parts.push(SelfInvoiced {
                registration,
                recorder: s.recorder,
                on: s.on,
                base: s.gross - vat,
                vat,
                written_off: false,
            }),
        }
    }
    for p in &parts {
        r.base -= p.base;
        r.vat -= p.vat;
    }
    r.self_invoice = parts;
    Ok(())
}

/// The parts of the refunds and of the payables written off of `period` compensated by the
/// liabilities by the mechanism of п. 198.5 ПКУ, by contract ([`SelfInvoiced`]): what the
/// consolidated tax invoice of the buyer «на себе» of the month holds.
pub fn self_invoice_parts(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<(ContractKey, SelfInvoiced)>> {
    Ok(return_credit(ctx, org, period)?
        .into_iter()
        .flat_map(|r| {
            let key = r.key;
            r.self_invoice.into_iter().map(move |p| (key, p))
        })
        .chain(super::write_off::parts_under(
            ctx,
            org,
            period,
            crate::model::policy::PayableWriteOff::SelfInvoice,
        )?)
        .collect())
}

/// The amounts that line 15 of a contract has reduced through `period` (its own line included) and
/// that no registered adjustment has taken up yet, gross, by the period of the line 15, oldest
/// first. These decreases still await the supplier's adjustment (`vat.credit_adjustment_expected`).
pub fn outstanding(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    period: Period,
) -> Result<Vec<(Period, Amount)>> {
    let end = MomentBound::end_of_day(period.last_day());
    if !supplier_vat_payer(ctx, key, period.last_day())? {
        return Ok(Vec::new());
    }
    let Some(events) = first_event::load(ctx, org, Direction::In, end, Some(key))?.remove(&key)
    else {
        return Ok(Vec::new());
    };
    let steps = first_event::walk(events);
    let former = former_rule_through(ctx, org)?;
    let mut filings = Filings::default();
    let take_up = TakeUp::OwnMonthFirst;
    let registered = registered_of(ctx, org, key, end, take_up, former, &mut filings)?;
    let books = Books::load(ctx, org, key, &steps, &registered, former)?;
    Ok(contract_credit(&books, period).outstanding)
}

/// The filing of the return of a month, as line 14 or line 15 depends on it.
struct Filing {
    /// The last month of the return.
    month: Period,
    /// The last day of the filing (п. 203.1 ПКУ — 20 days after the month, пп. 49.18.2 — 40 after
    /// the quarter of a ФОП, moved from a day off by п. 49.20).
    deadline: Date,
    /// The day the receipt or the accountant's mark gives; `None` while nobody gave it.
    day: Option<Date>,
}

impl Filing {
    fn load(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id, period: Period) -> Result<Filing> {
        use crate::model::changed_rules::RETURN_FILING_DAY;
        use crate::vat_return::queries::filed::DECLARATION_FORMS;
        use module_sdk_ledger::tax_profile::{ReturnOfMonth, vat_return_of_month};
        use module_sdk_ledger::xml::filing;
        let (ReturnOfMonth::Return(span)
        | ReturnOfMonth::InsideOf(span)
        | ReturnOfMonth::TakenIn { by: span, .. }) = vat_return_of_month(ctx, org, period)?;
        let month = span.key_month();
        let calendar = module_sdk_ledger::calendar::NormCalendar::load(ctx)?;
        let deadline = span.filing_deadline(&calendar)?;

        let former = module_sdk_ledger::rule_start::fixed_through(ctx, org, &RETURN_FILING_DAY)?;
        let day = if !module_sdk_ledger::xml::in_app(ctx.app()) {
            None
        } else if former.is_some_and(|last| month.last_day() <= last) {
            let today = ctx.app().today();
            filing::drawn_up_as_filed(ctx, org, DECLARATION_FORMS, month, (deadline, today))?
        } else {
            filing::filed_day(ctx, org, DECLARATION_FORMS, month)?
        };
        Ok(Filing {
            month,
            deadline,
            day,
        })
    }

    /// The last day a registration of the supplier's adjustment counts on: the day of the filing,
    /// not later than the deadline. Without the day it is the deadline itself; a return filed late
    /// keeps line 15 of its deadline (unverified).
    fn through(&self) -> Date {
        match self.day {
            Some(day) => day.min(self.deadline),
            None => self.deadline,
        }
    }
}

/// [`Filing::through`] of the months one calculation asks about, each read once: every adjustment
/// of a contract asks about its month.
#[derive(Default)]
struct Filings(BTreeMap<Period, Date>);

impl Filings {
    fn through(
        &mut self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        period: Period,
    ) -> Result<Date> {
        if let Some(day) = self.0.get(&period) {
            return Ok(*day);
        }
        let day = Filing::load(ctx, org, period)?.through();
        self.0.insert(period, day);
        Ok(day)
    }
}

/// The remark of the return of `period` whose line 14 or line 15 the day of the filing may still
/// change ([`Filing`]): nobody gave the day, and an adjustment of the supplier is registered after
/// the period, or may yet be by the deadline. `credits` — [`return_credit`] of the period.
pub fn filing_day_note(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
    credits: &[ReturnCredit],
) -> Result<Option<module_sdk_ledger::notice::Notice>> {
    let filing = Filing::load(ctx, org, period)?;
    if filing.day.is_some() || !module_sdk_ledger::xml::in_app(ctx.app()) {
        return Ok(None);
    }
    let open = ctx.app().today() <= filing.deadline;
    let depends = credits
        .iter()
        .any(|r| !r.registered.is_empty() || (open && r.line15().1.is_positive()));
    Ok(depends.then(|| {
        module_sdk_ledger::notice::Notice::new(
            crate::rules::VatReturnNotice::FilingDayNotGiven,
            format!(
                "Рядки 14, 15: день подання декларації за {} не вказано — рядок 14 чи 15 може змінитися. РК постачальника, зареєстрований до дня подання, іде в рядок 14, пізніше — зменшення кредиту лишається в рядку 15. Коли подасте декларацію, натисніть «Позначити поданим» у «Регламентованій звітності» й вкажіть день; файл, вивантажений для перевірки, подання не означає",
                filing.month.label_ua()
            ),
        )
    }))
}

/// Whether the supplier's adjustment `id` was drawn up by the end of `period` and registered by
/// the filing of its return ([`Filing::through`]): its decrease is line 14 of that return.
fn in_time(
    ctx: &dyn PostingReads,
    org: &Id,
    adjustment: AnyDocRef,
    period: Period,
    filings: &mut Filings,
) -> Result<bool> {
    use crate::invoices::documents::incoming_tax_adjustment::registered_on;
    use crate::invoices::documents::incoming_tax_invoice::drawn_on;
    let Some(doc) = ctx.document_opt(&adjustment.id())? else {
        return Ok(false);
    };
    Ok(drawn_on(&doc)? <= period.last_day()
        && registered_on(&doc)? <= filings.through(ctx, org, period)?)
}

/// The part of the decrease of `period` of a contract its adjustments registered in time make
/// ([`ReturnCredit::registered`]): the walk goes on through their registrations, as they take up
/// the decreases of the earlier months.
fn registered_in_time(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    period: Period,
    filings: &mut Filings,
) -> Result<Vec<(Id, Amount, Amount)>> {
    let former = former_rule_through(ctx, org)?;
    if former.is_some_and(|last| period.last_day() <= last) {
        return Ok(Vec::new());
    }
    let end = MomentBound::end_of_day(OPEN_END);
    let take_up = TakeUp::OwnMonthFirst;
    let registered = registered_of(ctx, org, key, end, take_up, former, filings)?;
    let mut until = period;
    let mut candidates: Vec<Id> = Vec::new();
    for r in registered
        .iter()
        .filter(|r| r.decrease && r.date > period.last_day())
    {
        if !candidates.contains(&r.recorder)
            && in_time(ctx, org, AnyDocRef(r.recorder), period, filings)?
        {
            candidates.push(r.recorder);
            until = until.max(Period::of(r.date));
        }
    }
    let mut out: Vec<(Id, Amount, Amount)> = Vec::new();
    if candidates.is_empty() {
        return Ok(out);
    }
    let Some(events) = first_event::load(ctx, org, Direction::In, end, Some(key))?.remove(&key)
    else {
        return Ok(out);
    };
    let steps = first_event::walk(events);
    let books = Books::load(ctx, org, key, &steps, &registered, former)?;

    for (_, walk) in contract_months(&books, until) {
        for t in walk.taken {
            if t.period == period && candidates.contains(&t.adjustment) {
                out.push((t.adjustment, t.base, t.vat));
            }
        }
    }
    Ok(out)
}

/// [`Registered::own_month`] of the supplier's adjustment `id`; not in the months of the former
/// rule, whose returns are filed.
fn own_month(
    ctx: &dyn PostingReads,
    org: &Id,
    id: AnyDocRef,
    former: Option<Date>,
    filings: &mut Filings,
) -> Result<Option<Period>> {
    use crate::invoices::documents::incoming_tax_invoice::drawn_on;
    let Some(doc) = ctx.document_opt(&id.id())? else {
        return Ok(None);
    };
    let month = Period::of(drawn_on(&doc)?);
    if former.is_some_and(|last| month.last_day() <= last) {
        return Ok(None);
    }
    Ok(in_time(ctx, org, id, month, filings)?.then_some(month))
}

/// Which decrease a registered adjustment of the supplier takes up first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TakeUp {
    /// The oldest one: the calculator, which does not read the day the return was filed.
    Oldest,
    /// The one of its own month ([`Registered::own_month`]).
    OwnMonthFirst,
}

/// The registered movements of the tax credit of a contract through `through`; `former` — the last
/// day of the former rule ([`former_rule_through`]).
fn registered_of(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
    through: MomentBound,
    take_up: TakeUp,
    former: Option<Date>,
    filings: &mut Filings,
) -> Result<Vec<Registered>> {
    let mut own_months: Vec<(Id, Option<Period>)> = Vec::new();
    let mut out = Vec::new();
    for m in ctx.movements(
        &MovementQuery::new(REGISTER, *org)
            .filter(key.rows().eq("direction", "IN"))
            .through(through),
    )? {
        // Skips the tax invoices of type 14: they are the recipient's own (lines 13.x).
        if m.row.dim("basis") == Some("REVERSE_CHARGE") {
            continue;
        }
        let sign = Sign::of(m.sign >= 0);
        let decrease = m.sign < 0 && m.row.dim("kind") == Some("ADJUSTMENT");
        let own_month = if decrease && take_up == TakeUp::OwnMonthFirst {
            let known = own_months.iter().find(|(id, _)| *id == m.recorder_id);
            match known {
                Some((_, p)) => *p,
                None => {
                    let p = own_month(ctx, org, AnyDocRef(m.recorder_id), former, filings)?;
                    own_months.push((m.recorder_id, p));
                    p
                }
            }
        } else {
            None
        };
        let (base, vat) = (
            m.row.amount(
                crate::registers::vat_invoices::VatInvoiceRecord::F
                    .base
                    .name(),
            )?,
            m.row.amount(
                crate::registers::vat_invoices::VatInvoiceRecord::F
                    .vat
                    .name(),
            )?,
        );
        out.push(Registered {
            date: m.moment.date,
            recorder: m.recorder_id,
            gross: sign.apply(base + vat),
            base: sign.apply(base),
            vat: sign.apply(vat),
            decrease,
            own_month,
        });
    }
    Ok(out)
}

/// The last day through which the organization keeps the former rule of line 15: a database of an
/// earlier release, its months closed or filed before the update
/// ([`crate::model::changed_rules::PRICE_DECREASE_LINE_15`]).
fn former_rule_through(ctx: &dyn PostingReads, org: &Id) -> Result<Option<Date>> {
    module_sdk_ledger::rule_start::fixed_through(
        ctx,
        org,
        &crate::model::changed_rules::PRICE_DECREASE_LINE_15,
    )
}

/// The line 15 `credit` of a contract with the changes of the nomenclature of the month.
fn with_nomenclature(
    key: ContractKey,
    mut credit: Option<ReturnCredit>,
    month: Option<super::nomenclature::NomenclatureMonth>,
) -> Option<ReturnCredit> {
    if let Some(m) = month {
        credit
            .get_or_insert_with(|| ReturnCredit {
                key,
                ..Default::default()
            })
            .merge(m);
    }
    credit
}

/// Line 15 of every month of a contract with a decrease, through the contract's last movement,
/// leaving out months with neither line 15 nor excluded adjustments. This is what each month's
/// accountant's statement books ([`crate::calculators::vat_line15`]).
pub fn contract_lines(
    ctx: &dyn PostingReads,
    org: &Id,
    key: ContractKey,
) -> Result<Vec<(Period, ReturnCredit)>> {
    let through = MomentBound::end_of_day(OPEN_END);
    let Some(events) = first_event::load(ctx, org, Direction::In, through, Some(key))?.remove(&key)
    else {
        return Ok(Vec::new());
    };
    if events.iter().all(|e| e.vat.is_zero()) {
        return Ok(Vec::new());
    }
    let steps = first_event::walk(events);
    let former = former_rule_through(ctx, org)?;
    let mut filings = Filings::default();
    // The amounts of the line do not depend on which month an adjustment takes up.
    let registered = registered_of(ctx, org, key, through, TakeUp::Oldest, former, &mut filings)?;
    let Some(last) = steps
        .iter()
        .map(|s| s.group.moment.date)
        .chain(registered.iter().map(|r| r.date))
        .max()
    else {
        return Ok(Vec::new());
    };

    let mut out = Vec::new();
    let mut nomenclature = super::nomenclature::months(ctx, org, key, &steps, Period::of(last))?;
    let books = Books::load(ctx, org, key, &steps, &registered, former)?;
    for (period, walk) in contract_months(&books, Period::of(last)) {
        // Takes the month's nomenclature changes.
        let m = nomenclature
            .iter()
            .position(|(p, _)| *p == period)
            .map(|i| nomenclature.remove(i).1);
        let Some(mut r) = with_nomenclature(key, walk.credit, m) else {
            continue;
        };
        if !supplier_vat_payer(ctx, key, period.last_day())? {
            continue;
        }
        split_self_invoice(ctx, org, &mut r, period.last_day(), TakeUp::Oldest)?;
        out.push((period, r));
    }
    Ok(out)
}

/// The monthly change in the VAT that line 15 has reduced and no registered adjustment has taken up
/// yet, for each contract of the organization with a decrease: the month's line 15 minus the
/// month's adjustments that repeat an earlier line 15. This is the credit that the accountant's
/// statements took off 644 and that still awaits the supplier's adjustment
/// (`vat.unconfirmed_credit_matches_644`).
pub fn open_vat_by_month(
    ctx: &dyn PostingReads,
    org: &Id,
) -> Result<BTreeMap<ContractKey, Vec<(Period, Amount)>>> {
    let mut out = BTreeMap::new();
    let through = MomentBound::end_of_day(OPEN_END);
    let Line15Contracts {
        decreases: mut keys,
        advances,
    } = line15_contracts(ctx, org, through)?;
    // The statements for a change of the nomenclature close 644 in the same way.
    keys.extend(advances.into_keys());
    for key in keys {
        let months: Vec<(Period, Amount)> = contract_lines(ctx, org, key)?
            .into_iter()
            .map(|(p, r)| {
                (
                    p,
                    // The liabilities of п. 198.5 ПКУ of a refund past the term close 644 as the
                    // statement does (Дт 644 Кт 641 of the calculator).
                    r.vat + r.self_vat() + r.nomenclature_vat()
                        - r.excluded.iter().map(|(_, _, vat)| *vat).sum::<Amount>(),
                )
            })
            .collect();
        if !months.is_empty() {
            out.insert(key, months);
        }
    }
    Ok(out)
}

/// The name of the supplier of a contract for the notes of the return.
pub fn supplier_label(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: ContractKey,
) -> Result<String> {
    Ok(match key.counterparty {
        Some(cp) => ctx.repr(&cp.to_string())?.trim().to_string(),
        None => "без контрагента".to_string(),
    })
}
