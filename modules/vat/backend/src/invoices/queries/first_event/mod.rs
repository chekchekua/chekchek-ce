//! First event rule (ПКУ п. 187.1): VAT liabilities (and the right to tax credit) arise on the
//! earlier of shipment and payment, per contract.
//!
//! The rule is evaluated on the timeline of `vat_events` of a contract by the cover of the core,
//! [`module_sdk_ledger::vat::cover::Cover`]: with shipments `S` (shipments minus returns) and
//! payments for goods `P`, the base covered by the first event at any moment is `max(0, S, P)`.
//! Every document that raises the cover needs a tax invoice for the increase; a document that
//! lowers it needs an adjustment decreasing liabilities:
//!
//! * prepayment 1200, then shipment 1200 → invoice 1200 on the payment date, nothing on shipment;
//! * shipment 1200, then payment → invoice 1200 on the shipment date;
//! * prepayment 500, then shipment 1200 → invoices 500 (payment) and 700 (shipment);
//! * shipment 1200 (invoice), return 200 → adjustment −200 on the date of the return, **paid or
//!   not** (п. 192.1 ПКУ: a return is a recalculation of the consideration). The money paid for the
//!   returned goods is the seller's debt. If it is refunded, nothing more happens. If it is
//!   credited as payment for future supplies (the return is marked `creditAsAdvance`), a second
//!   step of the same document, [`EventKind::Offset`], raises the cover: a tax invoice on the
//!   advance on the date of the return (п. 187.1 «а»). If it is settled by the next shipment, that
//!   shipment is the first event of its whole amount. For a buyer who is not a VAT payer the cover
//!   falls on the refund (п. 192.2 ПКУ).
//!
//! Conventions for producers of `vat_events` (trade, cash): resources are positive; `SHIPMENT` and
//! `PAYMENT` are receipts (`sign = +1`), and their reversal (refund of a payment, reversed
//! shipment) is an expense (`sign = −1`); a `RETURN` always reduces shipments by its amount
//! whatever its sign; `rateBp` is the VAT rate × 100 (20% → 2000). The rate code is taken from
//! `attrs.vatRate` when present (it tells `0_export` / `0_domestic` from `exempt`; every event
//! without VAT has it: `module_sdk_ledger::vat::VatEvent::rate`), otherwise from `rateBp`, and when
//! that is zero it is inferred from `vatAmount`; no VAT means a supply without VAT
//! (`module_sdk_ledger::vat::VatRates::undeclared_code`). `attrs.saleDate` of a return (retail)
//! names the day of the original sale: the adjustment goes to the tax invoice of that day. An event
//! `PRICE_INCREASE` (a later increase of the price of a sale, `attrs.sale`) raises the shipments
//! like a shipment; on the date the difference is paid it goes before the payment
//! ([`price_increase`]).
//!
//! **Export** (п. 187.1 ПКУ, абзац про вивезення товарів): for a contract with `vatMode = EXPORT`
//! the date of the liabilities is the date of the customs declaration, and a prepayment is not a
//! first event (п. 187.11). Payments are left out of the timeline of such contracts. A shipment is
//! dated with the customs declaration of its document (`header.customsDeclarationDate`, else the
//! document date) and valued at the NBU rate of that date (the date the liabilities arise; an
//! advance of an export creates none, п. 187.11 ПКУ): the volume of the document in the contract
//! currency × the rate. A nonresident buyer under a contract of an ordinary mode is no export: its
//! prepayment is a first event, as a resident's is.
//!
//! Events of other kinds (`MIN_BASE`: п. 188.1, `CONDITIONAL`: п. 198.5) are not part of the first
//! event; [`load_special`] reads them for the generator.

use module_sdk_ledger::vat::attrs::{AdjustmentReason, VatEventAttrs};
use std::collections::BTreeMap;

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{
    VatEventKind, VatEventRecord, VatEventRecordFields,
};

/// The dimensions and resources of the register `vat_events` of the core.
const E: VatEventRecordFields = VatEventRecord::F;

use crate::model::rates::RATE_CODES;
use module_sdk_ledger::kernel::{GrossAmount, Percent, Rounding};
use module_sdk_ledger::vat::{VatRateHistory, VatRates};

pub const EVENTS: &str = "vat_events";

/// Kind of a VAT event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventKind {
    Shipment,
    Payment,
    Return,
    /// Money paid for returned goods and credited as payment for future supplies (an advance,
    /// п. 187.1 «а» ПКУ). It is the second step that [`walk`] makes of a return marked
    /// `creditAsAdvance`, or the movements `PAYMENT` with this mark, by which a return moves the
    /// money to another deal (`module_sdk_ledger::settlements::credited_to`).
    Offset,
    /// A debt settled by a netting (a document of [`Cap::DebtOffset`], Дт 631 Кт 361): the buyer's
    /// debt for the liabilities, our debt to the supplier for the tax credit. It is not a movement
    /// of `vat_events`: [`load`] reads it from `settlements`
    /// (`module_sdk_ledger::vat::cover::nettings`). It settles what was shipped and never raises
    /// the cover itself (`module_sdk_ledger::vat::cover::Cover::settle`: a netting is no first
    /// event, п. 187.1 «а», 198.2 ПКУ). But the next money is an advance for the cover, as it is
    /// for the settlements: the first event. A netting completes the settlement at the new price of
    /// a held decrease like a payment does.
    Netting,
    /// A netting of our debt against a future supply. What it settles above the unpaid shipments is
    /// an advance of the settlements without a first event: the seller's debt to the buyer
    /// (`module_sdk_ledger::vat::cover::Cover::settle_into_advance`). The next shipment is the
    /// first event of its whole amount, and a refund of it is no tax document.
    NettingAdvance,
    /// A balance moved to or from the contract by a replacement of a party of the obligation (a
    /// document of [`Cap::PartyChange`]: відступлення права вимоги, переведення боргу,
    /// правонаступництво, ЦКУ ст. 104, 512, 520). It is not a movement of `vat_events`: [`load`]
    /// reads it from `settlements` (`module_sdk_ledger::vat::cover::nettings`), with `gross` signed
    /// as the register moves it. The balance carries its first event along
    /// (`module_sdk_ledger::vat::cover::Cover::transfer`): the contract that gives it away keeps
    /// its cover, and the contract that takes it over gets the cover without a tax document of its
    /// own, because the tax documents of the supply stay with the original party (пп. «д» п. 201.1
    /// ПКУ). Its step changes no tax document ([`Step::shift`]).
    Transfer,
    /// Buyer's money that a payment agent of the seller received and has not yet credited to the
    /// seller's account (`AGENT_HELD`). It is no payment of the first event
    /// (`module_sdk_ledger::vat::cover::Cover::hold`); a shipment settles its goods with it.
    Held,
    /// Buyer's money that the payment agent credited to the seller's account (`AGENT_CREDIT`). What
    /// was held and no shipment settled becomes a payment: the first event on the date of the
    /// crediting, of the whole contract value (`module_sdk_ledger::vat::cover::Cover::credit`; п.
    /// 187.1 «а», 188.1 ПКУ).
    Credit,
}

impl EventKind {
    /// The first-event kind of a `vat_events` event; `None` for a special event (the minimum base,
    /// a conditional supply, a supply that is not an object, the uses of a purchase). An increase
    /// of the price of a supply already made (п. 192.1 ПКУ) is a shipment of the increase.
    pub fn of(event: VatEventKind) -> Option<EventKind> {
        match event {
            VatEventKind::Shipment | VatEventKind::PriceIncrease => Some(EventKind::Shipment),
            VatEventKind::Payment => Some(EventKind::Payment),
            VatEventKind::Return => Some(EventKind::Return),
            VatEventKind::AgentHeld => Some(EventKind::Held),
            VatEventKind::AgentCredit => Some(EventKind::Credit),
            VatEventKind::MinBase
            | VatEventKind::Conditional
            | VatEventKind::NotObject
            | VatEventKind::NotObjectUse
            | VatEventKind::PartialUse
            | VatEventKind::ExemptUse
            | VatEventKind::AssetLiquidation
            | VatEventKind::PayableWriteOff
            | VatEventKind::DocumentCredit => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            EventKind::Shipment => "Відвантаження",
            EventKind::Payment => "Оплата",
            EventKind::Return => "Повернення",
            EventKind::Offset => "Зарахування оплати повернутого товару в аванс",
            EventKind::Netting => "Взаємозалік",
            EventKind::NettingAdvance => "Взаємозалік у рахунок майбутньої поставки",
            EventKind::Transfer => "Заміна сторони зобов'язання",
            EventKind::Held => "Оплата платіжному агенту",
            EventKind::Credit => "Зарахування коштів від платіжного агента",
        }
    }
}

/// Direction of events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Sales: VAT liabilities.
    Out,
    /// Purchases: tax credit.
    In,
}

impl Direction {
    pub fn code(self) -> &'static str {
        match self {
            Direction::Out => "OUT",
            Direction::In => "IN",
        }
    }
}

/// Contract key of the first event register: (counterparty, contract).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContractKey {
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
}

impl ContractKey {
    /// The key (counterparty, contract) from stored dimensions of a register or a subconto of the
    /// books. Blank means none (no counterparty / no contract). A text that is not an id is a
    /// damaged database and an error ([`module_sdk_ledger::stored_id`]), not the key «без
    /// договору».
    pub fn stored(counterparty: Option<&str>, contract: Option<&str>) -> Result<Self> {
        Ok(Self {
            counterparty: module_sdk_ledger::stored_id(counterparty, "вимір «Контрагент»")?,
            contract: module_sdk_ledger::stored_id(contract, "вимір «Договір»")?,
        })
    }

    /// The rows of `vat_events` or `vat.invoices` of this very key: a purchase without a contract
    /// (an advance report) is a deal of its own beside the contracts of the same counterparty.
    pub fn rows(&self) -> DimFilter {
        let of = |filter: DimFilter, dim: &str, id: Option<Id>| match id {
            Some(id) => filter.eq(dim, id),
            None => filter.is_null(dim),
        };
        let filter = of(DimFilter::new(), E.counterparty.name(), self.counterparty);
        of(filter, E.contract.name(), self.contract)
    }
}

/// One VAT event (one movement of `vat_events`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub recorder: Id,
    pub moment: Moment,
    pub kind: EventKind,
    /// Signed change of shipments (shipment +, return −) or payments (payment +, refund −).
    pub gross: Amount,
    /// VAT of the event, signed like `gross`.
    pub vat: Amount,
    /// VAT rate code (`20`, `7`, `14`, `0_export`, `0_domestic`, `EXEMPT`, `NOT_OBJECT`).
    pub rate: &'static str,
    /// The percent of the rate in the list of rates on the date of the event (`None` for a rate
    /// without VAT). The VAT of a part of the event is split from its gross at this percent.
    pub percent: Option<Percent>,
    /// Day of the original sale of a return (`attrs.saleDate`).
    pub sale_date: Option<Date>,
    /// The sale whose price an event `PRICE_INCREASE` raises (`attrs.sale`). The increase is a
    /// shipment on the timeline, and its tax document is an increasing adjustment of that sale's
    /// tax invoice (п. 192.1 ПКУ).
    pub adjusts: Option<Id>,
    /// What a decrease after the supply changed (`attrs.adjustmentReason` of a «Коригування
    /// реалізації»): `PRICE` is the price (код причини 101), `QTY` the volume of services (102).
    /// `None` for a return of goods and for every other event.
    pub adjustment_reason: Option<&'static str>,
    /// A return whose money is credited as payment for future supplies (`attrs.creditAsAdvance`,
    /// `engine::vat::cover::CREDIT_AS_ADVANCE`).
    pub credit_as_advance: bool,
    /// A return to a buyer who is not a VAT payer on its date: the cover falls only with the
    /// refund of the money (п. 192.2 ПКУ).
    pub refund_first: bool,
    /// The adjustment date of a decrease after the supply: its own, or held until the settlement at
    /// the new price ([`DecreaseDate`]).
    pub decrease_date: DecreaseDate,
    /// The invoice for payment the event belongs to, from the dimension `invoice` of `vat_events`:
    /// the first event goes by the invoice a payment or a supply refers to (`None` means by the
    /// contract). Each key has its own cover in [`walk`].
    pub invoice: Option<Id>,
}

/// The adjustment date of a decrease of the price (or of the volume of services) after the supply.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DecreaseDate {
    /// The date of its own document (every event but the two below).
    #[default]
    Own,
    /// A price decrease dated by its own document and never held for a settlement: the sale by an
    /// agent below the price of the transfer (`attrs.priceDecrease` of «Звіт комісіонера»). The tax
    /// invoice of the transfer is adjusted on the date of the report.
    AgentPrice,
    /// A decrease whose adjustment waits for the settlement at the new price (the policy
    /// `vat.priceDecreaseAdjustmentDate = settlement`): see [`walk`].
    UntilSettled,
}

/// The VAT included in `gross` at `percent` («у т. ч. ПДВ», to the kopeck, half away from zero);
/// none without a percent. Same arithmetic as [`module_sdk_ledger::vat::VatRates::in_gross`].
fn vat_of(gross: Amount, percent: Option<Percent>) -> Amount {
    match percent {
        Some(p) => GrossAmount::from_amount(gross)
            .split_vat(p, Rounding::Kopeck)
            .vat(),
        None => Amount::ZERO,
    }
}

/// Events of one document at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub recorder: Id,
    pub moment: Moment,
    pub events: Vec<Event>,
}

impl Group {
    pub fn has(&self, kind: EventKind) -> bool {
        self.events.iter().any(|e| e.kind == kind)
    }
}

/// One step of the timeline of a contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub group: Group,
    /// Cumulative shipments and payments after the group.
    pub shipments: Amount,
    pub payments: Amount,
    /// First-event cover before and after the group.
    pub before: Amount,
    pub after: Amount,
    /// The change of the cover that no tax document makes: a balance taken over by a replacement of
    /// a party ([`EventKind::Transfer`]), whose first event was the original party's. The step
    /// keeps `before == after` (no tax invoice, no adjustment), and the cover moves by `shift`.
    pub shift: Amount,
    /// The step releases decreases that were held until the overpayment they made was settled
    /// ([`DecreaseDate::UntilSettled`]). Its events are copies of those in their own document's
    /// step, which already counted them as shipments. A reader that sums the events of the steps
    /// skips them here; otherwise the VAT of a discount is counted twice and «Контроль ПДВ» waits
    /// for an «advance» on 643.
    pub released: bool,
    /// The change of the advance by rate that the money of the step made ([`walk`]): the payments of
    /// a rate above its shipments. Empty for a step of anything but payments, and when the rates of
    /// the contract do not tell it.
    pub advances: Vec<(&'static str, Amount)>,
}

impl Step {
    /// Change of the cover: positive → tax invoice, negative → adjustment decreasing liabilities.
    pub fn delta(&self) -> Amount {
        self.after - self.before
    }

    /// The side that raised the cover: payment when payments lead after the step.
    pub fn basis(&self) -> EventKind {
        if self.payments > self.shipments {
            EventKind::Payment
        } else {
            EventKind::Shipment
        }
    }

    /// The VAT of `|delta|`. When the delta equals the gross of the group's events that moved the
    /// cover (the whole document is covered), it is the producers' own VAT of those events, so the
    /// tax invoice matches the VAT posted by the source document to the kopeck. Otherwise it is
    /// split from the gross amount by rate.
    pub fn delta_vat(&self) -> Amount {
        let delta = self.delta();
        if delta.is_zero() {
            return Amount::ZERO;
        }
        let same: Vec<&Event> = self
            .vat_events()
            .into_iter()
            .filter(|e| e.gross.is_positive() == delta.is_positive() && !e.gross.is_zero())
            .collect();
        let gross: Amount = same.iter().map(|e| e.gross.abs()).sum();
        if gross == delta.abs() {
            same.iter().map(|e| e.vat.abs()).sum()
        } else if let Some(nets) = self.net_by_rate() {
            nets.iter().map(|(_, _, v)| *v).sum()
        } else {
            self.delta_by_rate().iter().map(|(_, _, v)| *v).sum()
        }
    }

    /// The events of the group whose VAT the step takes. A document that writes a supply and its
    /// payment at one moment (a Z-report: the sales of the day and their cash, RETURN of the same
    /// day) moves the cover by the supply, so the VAT is that of the supply: the fiscal VAT of the
    /// ПРРО (1 938,33 − 43,17 = 1 895,16), never the gross recomputed at the rate (11 371,00 / 6 =
    /// 1 895,17). A group of payments alone keeps them.
    fn vat_events(&self) -> Vec<&Event> {
        let supply = self
            .group
            .events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Shipment | EventKind::Return));
        self.group
            .events
            .iter()
            .filter(|e| !(supply && e.kind == EventKind::Payment))
            .collect()
    }

    /// The group's events netted by rate, `(rate, |gross|, |vat|)` with the producers' own VAT,
    /// when together they moved the cover by exactly `delta` and every rate moved it the same way
    /// (e.g. a Z-report with sales and returns of the same day at several rates). `None` otherwise.
    fn net_by_rate(&self) -> Option<Vec<(&'static str, Amount, Amount)>> {
        let delta = self.delta();
        let events = self.vat_events();
        let total: Amount = events.iter().map(|e| e.gross).sum();
        if delta.is_zero() || total != delta {
            return None;
        }
        let mut nets: BTreeMap<&'static str, (Amount, Amount)> = BTreeMap::new();
        for e in events {
            let n = nets.entry(e.rate).or_default();
            n.0 += e.gross;
            n.1 += e.vat;
        }
        nets.retain(|_, (g, _)| !g.is_zero());
        if nets
            .values()
            .any(|(g, _)| g.is_positive() != delta.is_positive())
        {
            return None;
        }
        Some(
            nets.into_iter()
                .map(|(rate, (g, v))| (rate, g.abs(), v.abs()))
                .collect(),
        )
    }

    /// The part of a payment above the debt it settles, by rate: `(rate, |gross|, |vat|)`. A payment
    /// of 96 000,00 for an exempt debt of 60 000,00 and an advance of 36 000,00 at 20 % moves the
    /// cover by the advance alone, at its own rate, not by shares of both parts (п. 187.1 «а», 193.1
    /// ПКУ). The posting of the payment accrues the same VAT. `None` when the rates do not add up to
    /// the change of the cover.
    fn advances_by_rate(&self) -> Option<Vec<(&'static str, Amount, Amount)>> {
        let delta = self.delta();
        let total: Amount = self.advances.iter().map(|(_, gross)| *gross).sum();
        if self.advances.is_empty()
            || total != delta
            || self
                .advances
                .iter()
                .any(|(_, gross)| gross.is_positive() != delta.is_positive())
        {
            return None;
        }

        let part = |(rate, gross): &(&'static str, Amount)| {
            let of_rate = || self.group.events.iter().filter(|e| e.rate == *rate);
            let paid: Amount = of_rate().map(|e| e.gross).sum();
            let vat = if paid == *gross {
                of_rate().map(|e| e.vat).sum::<Amount>().abs()
            } else {
                vat_of(gross.abs(), of_rate().find_map(|e| e.percent))
            };
            (*rate, gross.abs(), vat)
        };
        Some(self.advances.iter().map(part).collect())
    }

    /// Splits `|delta|` by VAT rate into `(rate, gross, vat)`, weighted by the group's events that
    /// moved the cover in the same direction.
    pub fn delta_by_rate(&self) -> Vec<(&'static str, Amount, Amount)> {
        let delta = self.delta();
        if delta.is_zero() {
            return Vec::new();
        }
        // The whole group moved the cover, so every rate takes its own net (sales of a rate less
        // the same-day returns of that rate), not a share of the gross of all sales.
        if let Some(nets) = self.net_by_rate() {
            return nets;
        }
        if let Some(advances) = self.advances_by_rate() {
            return advances;
        }
        // Rate → (weight, percent of the rate on the date of the group).
        let mut weights: BTreeMap<&'static str, (Amount, Option<Percent>)> = BTreeMap::new();
        for e in self.vat_events() {
            if (e.gross.is_positive() && delta.is_positive())
                || (e.gross.is_negative() && delta.is_negative())
            {
                let w = weights.entry(e.rate).or_insert((Amount::ZERO, e.percent));
                w.0 += e.gross.abs();
            }
        }
        if weights.is_empty() {
            for e in &self.group.events {
                let w = weights.entry(e.rate).or_insert((Amount::ZERO, e.percent));
                w.0 += e.gross.abs();
            }
        }
        let rates: Vec<(&'static str, Option<Percent>)> =
            weights.iter().map(|(r, (_, p))| (*r, *p)).collect();
        let w: Vec<Decimal> = weights.values().map(|(a, _)| a.decimal()).collect();
        let shares = Amount::allocate(delta.abs(), &w).unwrap_or_else(|_| vec![delta.abs()]);
        rates
            .into_iter()
            .zip(shares)
            .map(|((rate, percent), gross)| (rate, gross, vat_of(gross, percent)))
            .collect()
    }
}

/// What the document `source` adds to the first event: the rises of the cover in its steps. Its tax
/// invoice is drawn up on this amount (п. 187.1, 201.1 ПКУ). A payment that a sale of an earlier
/// date turned into the settlement of a debt adds nothing.
pub fn rise_of(steps: &[Step], source: &Id) -> Amount {
    steps
        .iter()
        .filter(|s| s.group.recorder == *source)
        .map(|s| s.delta().max_of(Amount::ZERO))
        .sum()
}

/// First-event cover after the last step (zero when there are no events).
pub fn final_cover(steps: &[Step]) -> Amount {
    // saturate: no events: zero cover (the doc above)
    steps.last().map(|s| s.after).unwrap_or(Amount::ZERO)
}

/// The document type of the opening balances («Введення залишків»).
pub const OPENING_BALANCE: &str = "opening_balance";

/// Whether a step of the timeline belongs to the opening balances. Its first event (the shipment of
/// a debt, the payment of an advance) took place before the books of the program, and its tax
/// invoice was drawn up and registered in the previous program (ПКУ п. 187.1, 198.2, 198.6), so it
/// needs no tax invoice of the program, on the sales side and on the purchases side alike. This is
/// the one rule of every coverage control: the tax invoices of the sales
/// (`vat.invoices_cover_first_event`), «Податковий кредит під ризиком» and the complaint
/// candidates.
pub fn is_opening(ctx: &dyn module_sdk_ledger::BoundedReads, step: &Step) -> Result<bool> {
    is_opening_recorder(ctx, &step.group.recorder)
}

/// [`is_opening`] for the document that wrote an event.
pub fn is_opening_recorder(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    recorder: &Id,
) -> Result<bool> {
    Ok(ctx
        .document_opt(recorder)?
        .is_some_and(|d| recorded_by_opening(&d)))
}

/// [`is_opening`] for a step whose recorder is already read: if the document records the opening
/// balances, the first event of its steps needs no tax invoice of the program. The generator of the
/// tax invoices asks this same rule too (no second tax invoice of an opening advance in the month
/// of the opening date).
pub fn recorded_by_opening(recorder: &Document) -> bool {
    opening_type(&recorder.doc_type)
}

/// [`recorded_by_opening`] for a movement of `vat_events` read without its recorder: a movement
/// carries the type of its document (`attrs.docType`). The credit taken before the books
/// (`input_credit::schedule`) and the expected 644 of the control use the same rule.
pub fn moved_by_opening(m: &StoredMovement) -> Result<bool> {
    Ok(m.attrs_as::<VatEventAttrs>()?
        .doc_type
        .as_deref()
        .is_some_and(opening_type))
}

/// The rule behind [`recorded_by_opening`] and [`moved_by_opening`]: a document of this type
/// records the opening balances.
fn opening_type(doc_type: &str) -> bool {
    doc_type == OPENING_BALANCE
}

/// The sum of the rises of the cover that the opening balances entered among `steps`, only for the
/// steps dated within `period` when it is given (see [`is_opening`]).
pub fn opening_rises(ctx: &ReadCtx<'_>, steps: &[Step], period: Option<Period>) -> Result<Amount> {
    let mut out = Amount::ZERO;
    for step in steps {
        if period.is_some_and(|p| !p.contains(step.group.moment.date))
            || !step.delta().is_positive()
        {
            continue;
        }
        if is_opening(ctx, step)? {
            out += step.delta();
        }
    }
    Ok(out)
}

/// Whether the sales under a contract key are exports: the contract has `vatMode = EXPORT`
/// (п. 187.1, 187.11 ПКУ: the goods that are exported). The mode of the contract decides, not the
/// residence of the buyer: a nonresident under a contract of an ordinary mode buys goods handed
/// over in Ukraine or services supplied in Ukraine, and its tax invoice is of type 02 or 21
/// ([`nonresident_reason`](crate::invoices::documents::generator::nonresident_reason)).
pub fn is_export(ctx: &dyn module_sdk_ledger::BoundedReads, key: ContractKey) -> Result<bool> {
    let Some(c) = key.contract else {
        return Ok(false);
    };
    module_sdk_ledger::core_catalogs::is_export_contract(ctx, &c)
}

/// The supply of a document in hryvnias, used as the base of the supplier's tax invoice or of the
/// adjustment calculation drawn up from it: `(gross with VAT, VAT)` in magnitude.
///
/// The totals of a document under a foreign-currency contract are in that currency (a resident VAT
/// payer under a contract in USD), but the tax invoice is in hryvnias. The foreign-currency base is
/// converted at the NBU rate of the date of the first event (ПКУ п. 188.1 абз. 3; п. 201.1 «є»,
/// «ж»; Порядок № 1307 п. 16 — графи у гривнях з копійками) (unverified). Such a document, if
/// posted, gives its own supply events of `direction` (`SHIPMENT` of a purchase, `RETURN` of a
/// return: what its first event and the tax credit were built from, in hryvnias). If not posted, it
/// gives its totals at the NBU rate of its date, the rate its posting takes (П(С)БО 21 п. 5). A
/// hryvnia document gives its totals `gross`, `vat` (1 000 + 200 USD at 41,00 are 41 000 / 8 200
/// «грн», not 1 000 / 200).
pub fn supply_in_uah(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    direction: Direction,
) -> Result<(Amount, Amount)> {
    let (gross, vat) = supply_totals(ctx, doc)?;
    let currency = gross.currency();
    if currency.is_uah() {
        return Ok((gross.amount(), vat.amount()));
    }
    let key = crate::invoices::documents::deal_key(ctx.app(), doc)?;
    if doc.is_posted() {
        // The events of the document itself in its key: the movements of its recorder.
        let mine: Vec<StoredMovement> = ctx
            .recorder_movements(&doc.id)?
            .into_iter()
            .filter(|m| {
                m.register == EVENTS && m.row.dim(E.direction.name()) == Some(direction.code())
            })
            .collect();
        let own: Vec<Event> = events_of(ctx, mine)?
            .remove(&key)
            // saturate: a contract with no events of the document: none
            .unwrap_or_default()
            .into_iter()
            .filter(|e| {
                e.recorder == doc.id && matches!(e.kind, EventKind::Shipment | EventKind::Return)
            })
            .collect();
        if !own.is_empty() {
            return Ok((
                own.iter().map(|e| e.gross.abs()).sum(),
                own.iter().map(|e| e.vat.abs()).sum(),
            ));
        }
    }
    let rate = crate::invoices::documents::common::fx_rate(ctx, currency, doc.date)?;
    let to_uah = |a| rate.convert(a).map_err(|e| Error::internal(e.to_string()));
    Ok((to_uah(gross)?, to_uah(vat)?))
}

/// The totals of a supply document of another module (a receipt, a return): the amount with VAT and
/// the VAT, in the currency of its contract. This is the view of the core
/// (`module_sdk_ledger::vat::supply::supply_totals`).
pub fn supply_totals(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<(CurAmount, CurAmount)> {
    let currency = crate::invoices::documents::common::contract_currency_of(ctx, doc)?;
    let t = module_sdk_ledger::vat::supply::supply_totals(doc, currency)?;
    Ok((t.total, t.vat))
}

/// Date of the customs declaration of an export document (`header.customsDeclarationDate`,
/// else the document date).
pub fn customs_date(doc: &Document) -> Result<Date> {
    let declared = doc.header.get_date("customsDeclarationDate")?;
    // saturate: an export without the date of its customs declaration is valued on the date of
    // the document (the doc above)
    Ok(declared.unwrap_or(doc.date))
}

/// The gross value of an export shipment for the base of the tax invoice: the volume of the
/// document in the contract currency × the NBU rate on the date of the customs declaration,
/// whatever advance was paid (п. 187.1 «б», п. 187.11 ПКУ). For UAH contracts it is the hryvnia
/// value of the event.
fn export_gross(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    key: ContractKey,
    doc: &Document,
    event: Amount,
) -> Result<Amount> {
    let currency = crate::invoices::documents::currency_of_contract(ctx, key.contract)?;
    if currency.is_uah() {
        return Ok(event);
    }
    // An export is taxed at the zero rate (пп. 195.1.1 ПКУ), so the whole consideration of the
    // document is the base, even if the document itself still shows VAT. Rows that are not an
    // object of VAT are left out (services supplied abroad, п. 186.3 ПКУ: line 5, no invoice). The
    // amounts of the document (of another module) are in the currency of its contract.
    let mut not_object = Amount::ZERO;
    for r in doc.tables.values().flatten() {
        if crate::invoices::queries::not_object::is_not_object_row(r)? {
            not_object += r.get_amount("total")?;
        }
    }
    let in_currency = |a| CurAmount::new(a, currency);
    let cur = module_sdk_ledger::vat::supply::supply_totals(doc, currency)?
        .total
        .checked_sub(in_currency(not_object))
        .map_err(|e| Error::internal(e.to_string()))?;
    if !cur.is_positive() {
        return Ok(event);
    }
    let rate = crate::invoices::documents::common::fx_rate(ctx, currency, customs_date(doc)?)?;
    let value = rate
        .convert(cur)
        .map_err(|e| Error::internal(e.to_string()))?;
    Ok(if event.is_negative() { -value } else { value })
}

/// Loads the events of a direction through a bound, grouped by contract (in moment order).
/// `only` restricts the result to one counterparty (and contract when given).
pub fn load(
    ctx: &dyn PostingReads,
    org: &Id,
    direction: Direction,
    through: MomentBound,
    only: Option<ContractKey>,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let out = load_raw(ctx, org, direction, through, only)?;
    let side = match direction {
        Direction::Out => module_sdk_ledger::settlements::Side::Customer,
        Direction::In => module_sdk_ledger::settlements::Side::Supplier,
    };
    let nets = module_sdk_ledger::vat::cover::nettings(
        ctx,
        org,
        side,
        through,
        only.and_then(|k| k.counterparty.map(|cp| (cp, k.contract))),
    )?;
    finish(ctx, org, direction, out, nets)
}

/// The events of one contract key of a direction up to a bound ([`load`] with `only`), read by the
/// key of the registers (the counterparty is the first dimension of `vat_events` and of the
/// settlements). This is what a hook of a draft reads: the first event of one purchase or sale. A
/// key without a counterparty has no bounded read and no events here (a document of the first event
/// always names its counterparty).
pub fn load_of_key(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    direction: Direction,
    through: MomentBound,
    key: ContractKey,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let Some(cp) = key.counterparty else {
        return Ok(BTreeMap::new());
    };
    let out = raw_of_key(ctx, org, direction, through, key)?;
    let side = match direction {
        Direction::Out => module_sdk_ledger::settlements::Side::Customer,
        Direction::In => module_sdk_ledger::settlements::Side::Supplier,
    };
    let nets = module_sdk_ledger::vat::cover::nettings_of_key(
        ctx,
        org,
        side,
        through,
        module_sdk_ledger::typed::Ref::new(cp),
        key.contract.map(module_sdk_ledger::typed::Ref::new),
    )?;
    finish(ctx, org, direction, out, nets)
}

/// The events of the contract keys of the document `doc` up to `through`, each read by its key
/// ([`load_of_key`]). The keys are those of the document's own movements of `vat_events` in
/// `direction`. This is what «на підставі» a document of the first event reads. A key without a
/// counterparty (a sale to an anonymous buyer) has no bounded read of its other documents, so its
/// events are those of `doc` alone: no advance and no netting is of an anonymous buyer.
pub fn load_of_document(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    direction: Direction,
    through: MomentBound,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let own: Vec<StoredMovement> = ctx
        .recorder_movements(&doc.id)?
        .into_iter()
        .filter(|m| {
            m.register == EVENTS
                && m.row.dim(E.direction.name()) == Some(direction.code())
                && through.includes(m.moment)
        })
        .collect();
    let mut out: BTreeMap<ContractKey, Vec<Event>> = BTreeMap::new();
    let mut anonymous: Vec<StoredMovement> = Vec::new();
    let mut keys: Vec<ContractKey> = Vec::new();
    for m in own {
        let key = ContractKey {
            counterparty: m.row.ref_id(E.counterparty)?,
            contract: m.row.ref_id(E.contract)?,
        };
        if key.counterparty.is_none() {
            anonymous.push(m);
        } else if !keys.contains(&key) {
            keys.push(key);
        }
    }
    for key in keys {
        out.extend(load_of_key(ctx, &doc.org, direction, through, key)?);
    }
    if !anonymous.is_empty() {
        let own = finish(
            ctx,
            &doc.org,
            direction,
            events_of(ctx, anonymous)?,
            Vec::new(),
        )?;
        out.extend(own);
    }
    Ok(out)
}

/// The register events of one contract key ([`load_raw`] with `only`, by the key of `vat_events`);
/// a key without a counterparty has none ([`load_of_key`]).
fn raw_of_key(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    direction: Direction,
    through: MomentBound,
    key: ContractKey,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let Some(cp) = key.counterparty else {
        return Ok(BTreeMap::new());
    };
    let movements = match preloaded(org, direction, through, Some(key)) {
        Some(m) => m,
        None => {
            let of_supplier = RegKey::of(cp).eq(E.direction.name(), direction.code());
            let k = match key.contract {
                Some(c) => of_supplier.eq(E.contract.name(), c),
                None => of_supplier.is_null(E.contract.name()),
            };
            ctx.key_movements(EVENTS, org, &k, None, Some(through))?
        }
    };
    events_of(ctx, movements)
}

fn load_raw(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    direction: Direction,
    through: MomentBound,
    only: Option<ContractKey>,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let movements = match preloaded(org, direction, through, only) {
        Some(m) => m,
        None => {
            let of = match only {
                Some(k) => k.rows(),
                None => DimFilter::new(),
            };
            ctx.movements(
                &MovementQuery::new(EVENTS, *org)
                    .filter(of.eq(E.direction.name(), direction.code()))
                    .through(through),
            )?
        }
    };
    events_of(ctx, movements)
}

/// Turns movements of `vat_events` into events of the first event, grouped by contract.
fn events_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    movements: Vec<StoredMovement>,
) -> Result<BTreeMap<ContractKey, Vec<Event>>> {
    let mut out: BTreeMap<ContractKey, Vec<Event>> = BTreeMap::new();
    let history = VatRateHistory::read(ctx)?;
    let mut rates_of: BTreeMap<Date, VatRates> = BTreeMap::new();
    for m in movements {
        // A movement with a code the core does not know is no event of the first event.
        let Some(event) = m.row.dim(E.event.name()).and_then(VatEventKind::parse) else {
            continue;
        };
        let Some(kind) = EventKind::of(event) else {
            continue;
        };
        let price_increase = event == VatEventKind::PriceIncrease;
        let attrs = m.attrs_as::<VatEventAttrs>()?;
        // The money of a return credited to another deal.
        let kind = if kind == EventKind::Payment && attrs.credit_as_advance == Some(true) {
            EventKind::Offset
        } else {
            kind
        };
        let adjusts = if price_increase { attrs.sale } else { None };
        let amount = m.row.amount(E.amount_with_vat.name())?;
        let vat = m.row.amount(E.vat_amount.name())?;
        let bp = m.row.int(E.rate_bp.name())?;
        // `attrs.vatRate` (written by trade) tells `0` from `exempt`
        let declared = attrs
            .vat_rate
            .and_then(|r| RATE_CODES.iter().copied().find(|c| *c == r.code()));
        let rates = match rates_of.get(&m.moment.date) {
            Some(r) => r.clone(),
            None => {
                let r = history.on(m.moment.date)?;
                rates_of.insert(m.moment.date, r.clone());
                r
            }
        };
        let rate = match declared {
            Some(code) => code,
            None => rates.undeclared_code(bp, amount, vat)?,
        };
        let percent = rates.percent_of(rate);
        let sign = if m.sign < 0 {
            -Amount::from_int(1)
        } else {
            Amount::from_int(1)
        };
        let (gross, vat) = match kind {
            EventKind::Return => (-amount.abs(), -vat.abs()),
            // A netting is not a movement of `vat_events` (`EventKind::of` does not give it).
            EventKind::Shipment
            | EventKind::Payment
            | EventKind::Offset
            | EventKind::Netting
            | EventKind::NettingAdvance
            | EventKind::Transfer
            | EventKind::Held
            | EventKind::Credit => (amount.mul_dec(sign.decimal()), vat.mul_dec(sign.decimal())),
        };
        let key = ContractKey {
            counterparty: m.row.ref_id(E.counterparty)?,
            contract: m.row.ref_id(E.contract)?,
        };
        let sale_date = attrs.sale_date;
        let adjustment_reason = attrs.adjustment_reason.map(|r| match r {
            AdjustmentReason::Price => "PRICE",
            AdjustmentReason::Qty => "QTY",
        });
        out.entry(key).or_default().push(Event {
            recorder: m.recorder_id,
            moment: m.moment,
            kind,
            gross,
            vat,
            rate,
            percent,
            sale_date,
            adjusts,
            adjustment_reason,
            credit_as_advance: kind == EventKind::Return && attrs.credit_as_advance == Some(true),
            refund_first: false,
            decrease_date: if attrs.price_decrease == Some(true) {
                DecreaseDate::AgentPrice
            } else {
                DecreaseDate::Own
            },
            invoice: m.row.ref_id(E.invoice)?,
        });
    }
    Ok(out)
}

/// First-event cover of one counterparty/contract through a bound. With `contract = None` all
/// contracts of the counterparty are summed.
pub fn cover_of(
    ctx: &ReadCtx<'_>,
    org: &Id,
    direction: Direction,
    key: ContractKey,
    through: MomentBound,
) -> Result<Amount> {
    let by_contract = load(ctx, org, direction, through, Some(key))?;
    Ok(by_contract
        .into_values()
        .map(|events| final_cover(&walk(events)))
        .sum())
}

/// The cover of a contract key up to a moment with its history, as `(cover, rises, falls)`. `rises`
/// is the sum of the increases of the cover (each needs a tax invoice) and `falls` the sum of its
/// decreases (each needs a decreasing adjustment). A return or a refund lowers the cover at once,
/// while the invoices issued against the earlier, higher cover stay valid until the adjustment is
/// registered (пп. 192.1.1 ПКУ, the last paragraph). `cover = rises − falls`.
pub fn cover_moves_of(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    direction: Direction,
    key: ContractKey,
    through: MomentBound,
) -> Result<(Amount, Amount, Amount)> {
    let mut out = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
    for events in load(ctx, org, direction, through, Some(key))?.into_values() {
        let steps = walk(events);
        out.0 += final_cover(&steps);
        for s in &steps {
            let d = s.delta();
            if d.is_positive() {
                out.1 += d;
            } else {
                out.2 -= d;
            }
        }
    }
    Ok(out)
}

mod apart;
mod finish;
mod misplaced;
mod preload;
mod price_increase;
mod special;
mod walk;

pub use apart::steps;
use finish::finish;
pub use misplaced::{MisplacedReturns, misplaced_returns};
pub(crate) use preload::Preload;
use preload::preloaded;
pub use special::{SpecialEvent, SpecialKind, load_special};
pub use walk::{group_events, walk};

#[cfg(test)]
mod tests;
