//! The first-event cover of one contract (ПКУ п. 187.1, 192.1, 192.2). Every place that walks the
//! `vat_events` events of a contract shares this rule: the tax invoice generator and the controls
//! of `mod-vat`, and the VAT entries of the modules' supplies ([`super::liability`]).
//!
//! The cover is `max(0, S, P)`: `S` is the shipments less the returns, and `P` is the payments for
//! the goods (п. 187.1: the liability arises on the earlier of the shipment and the payment). A
//! return of goods is a recalculation of the consideration (п. 192.1 ПКУ, «перерахунок у випадках
//! повернення товарів»). It lowers the cover by its amount **regardless of what happens to the
//! money**, with an adjustment to the tax invoice of the supply on the date of the return. The
//! money paid for the returned goods stops being a payment for goods and becomes the seller's debt
//! to the buyer (`owed`) until one of three things happens:
//!
//! * it is credited by a document as the payment of the supplies to come ([`Cover::credit`], the
//!   return marked [`CREDIT_AS_ADVANCE`]): an advance, the first event of п. 187.1 «а», with a tax
//!   invoice on the advance dated with the crediting;
//! * it is refunded ([`Cover::pay`] with a negative amount): the refund of a debt, with no tax
//!   document (the adjustment was drawn up on the return);
//! * a later shipment is settled with it: the shipment is the first event of its whole amount
//!   (п. 187.1 «б»), and the debt becomes a payment for goods already shipped ([`Cover::ship`]).
//!
//! **Money held by a payment agent** (a payment aggregator, a delivery service collecting cash on
//! delivery) is held the same way ([`Cover::hold`]). The buyer has paid the agent (the advance on
//! 681), but the first event of п. 187.1 «а» is the crediting of the money to the seller's account.
//! The agent's transfer therefore credits what no shipment has settled ([`Cover::credit`]).
//!
//! **A buyer who is not a VAT payer** (п. 192.2 ПКУ, абз. 2: the liabilities on a supply to a
//! non-payer may be decreased «лише при поверненні раніше поставлених товарів … з наданням
//! отримувачу повної грошової компенсації їх вартості»): the payment stays a payment until it is
//! refunded, so the cover drops on the refund ([`Cover::give_back`] with `refund_first`).
//!
//! ```
//! # use engine::vat::cover::Cover;
//! # use kernel::Amount;
//! let a = |s: &str| s.parse::<Amount>().unwrap();
//! let mut c = Cover::default();
//! c.ship(a("1200"));
//! c.pay(a("1200"));
//! c.give_back(a("240"), false);
//! assert_eq!(c.value(), a("960")); // the adjustment −240 on the return
//! c.credit(a("240"));
//! assert_eq!(c.value(), a("1200")); // the tax invoice on the advance +240
//! ```
//!
//! The ДПС positions (ІПК від 02.12.2020 № 4951/ІПК/99-00-05-06-02-06, ЗІР 101.04, ІПК від
//! 29.05.2025 № 2938/ІПК/99-00-21-03-02, лист ДПСУ від 25.08.2025 № 916/2/99-00-21-03-02-02) agree:
//! an adjustment on the return of goods and a tax invoice on the amount credited as an advance
//! (secondary sources).

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use kernel::{Amount, Id, Moment, MomentBound};

use crate::PostingReads;
use crate::accounting::caps::Cap;
use crate::accounting::registers::vat_events::VatEventKind;
use crate::accounting::settlements::{DealKey, REGISTER as SETTLEMENTS, SettlementRecord, Side};
use crate::error::Result;
use crate::platform::document::{DocFilter, DocStatus};
use crate::posting::memo::replayed;
use crate::registers::{RegKey, StoredMovement};

/// `attrs.creditAsAdvance` of a `RETURN` event: the money paid for the returned goods is credited
/// as payment for future supplies under the contract (the `creditAsAdvance` header field of goods
/// returns).
pub const CREDIT_AS_ADVANCE: &str = "creditAsAdvance";

/// The state of the first event of one contract (amounts with VAT).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cover {
    /// Shipments less returns (`S`).
    pub shipped: Amount,
    /// Payments for goods (`P`): advances and the payments of shipped goods.
    pub paid: Amount,
    /// Money paid for returned goods that is not yet credited, refunded or settled (the seller's
    /// debt to the buyer, not a payment for goods), plus money that the seller's payment agent
    /// holds for the buyer ([`Cover::hold`]), which is not a payment for the first event until it
    /// is credited.
    pub owed: Amount,
}

impl Cover {
    /// The base covered by the first event: `max(0, S, P)`.
    pub fn value(&self) -> Amount {
        self.shipped.max_of(self.paid).max_of(Amount::ZERO)
    }

    /// The advance, that is, the payments ahead of the shipments, `max(0, P − S)`. Its VAT is the
    /// liability on the debit of 643.
    pub fn advance(&self) -> Amount {
        (self.paid - self.shipped).max_of(Amount::ZERO)
    }

    /// Records a shipment or an increase in the price of a supply (a negative amount reverses it).
    /// The seller's debt settles the part of the shipment not covered by the payments, as a payment
    /// for goods already shipped, not an advance.
    pub fn ship(&mut self, gross: Amount) {
        self.shipped += gross;
        if gross.is_positive() && self.owed.is_positive() {
            let settled = self
                .owed
                .min_of((self.shipped - self.paid).max_of(Amount::ZERO));
            self.owed -= settled;
            self.paid += settled;
        }
    }

    /// A payment (positive) or a refund (negative). A refund first returns the debt for
    /// returned goods, then the advance.
    pub fn pay(&mut self, signed: Amount) {
        if !signed.is_negative() {
            self.paid += signed;
            return;
        }
        let refund = -signed;
        let of_debt = refund.min_of(self.owed);
        self.owed -= of_debt;
        self.paid -= refund - of_debt;
    }

    /// Records a return of goods worth `gross` (positive). The payments above the remaining
    /// shipments, up to the returned amount, become the seller's debt, and that amount is returned.
    /// With `refund_first` (a buyer who is not a VAT payer, п. 192.2 ПКУ) the payment stays.
    pub fn give_back(&mut self, gross: Amount, refund_first: bool) -> Amount {
        let gross = gross.abs();
        self.shipped -= gross;
        if refund_first {
            return Amount::ZERO;
        }
        let freed =
            gross.min_of((self.paid - self.shipped.max_of(Amount::ZERO)).max_of(Amount::ZERO));
        self.paid -= freed;
        self.owed += freed;
        freed
    }

    /// Applies a netting of `gross` (ЦКУ ст. 601: offsetting claims settles the debt as a payment
    /// does). It pays **at most the shipments not yet paid** and is never a first event itself, so
    /// the cover `max(S, P)` does not move: under ПКУ п. 187.1 «а», 198.2 the first event is the
    /// money credited or debited or the shipment, and a netting is neither. What it settles counts
    /// as paid, so the next money is an advance, the first event. The part of a netting above the
    /// unpaid shipments (an obligation to pay an advance, a debt the first event does not see)
    /// settles nothing of the cover: the shipment that follows is the first event of its whole
    /// amount. What the netting paid shows in [`Cover::paid`].
    pub fn settle(&mut self, gross: Amount) {
        let settled = gross
            .max_of(Amount::ZERO)
            .min_of((self.shipped - self.paid).max_of(Amount::ZERO));
        self.paid += settled;
    }

    /// Applies a netting of `gross` against a future supply («у рахунок майбутньої поставки»). What
    /// it settles of the unpaid shipments counts as paid ([`Cover::settle`]). The rest is an
    /// advance in the settlements without a first event (п. 187.1 ПКУ: a netting is neither money
    /// nor a shipment), that is, the seller's debt to the buyer ([`Cover::owed`]). The next
    /// shipment settles it and is the first event of its whole amount ([`Cover::ship`]), and a
    /// refund of it needs no tax document ([`Cover::pay`]).
    pub fn settle_into_advance(&mut self, gross: Amount) {
        let gross = gross.max_of(Amount::ZERO);
        let settled = gross.min_of((self.shipped - self.paid).max_of(Amount::ZERO));
        self.paid += settled;
        self.owed += gross - settled;
    }

    /// Applies a balance of the settlements moved to or from the contract by a replacement of a
    /// party of the obligation ([`Cap::PartyChange`]: відступлення права вимоги, переведення боргу,
    /// правонаступництво; ЦКУ ст. 104, 512, 520). The amount is signed as the register moves it:
    /// with `+` the debt of the contract grows or its advance falls, and with `−` the debt falls or
    /// the advance grows. The balance carries its first event along (the tax documents stay with
    /// the original party, пп. «д» п. 201.1 ПКУ), so the move is neither a shipment nor a payment:
    ///
    /// * a debt taken over (`+`) is a shipment already covered by the first event of the party that
    ///   gave it away: the shipments grow, and the next money for it settles it, with no advance;
    /// * a debt given away (`−`) is settled: the payments grow up to the shipments, and the cover
    ///   stays (the tax invoice of the supply stands);
    /// * an advance given away (`+`) is consumed as if shipped: the cover stays (no adjustment of
    ///   the tax invoice on the advance);
    /// * an advance taken over (`−`) is paid: the payments grow, and the next shipment within it
    ///   needs no tax invoice.
    ///
    /// The contract that takes the balance over gets this cover without its own first event, so the
    /// cover belongs to no tax document (users of [`crate::vat::cover`] keep it out of the required
    /// documents).
    pub fn transfer(&mut self, signed: Amount) {
        if signed.is_negative() {
            self.paid -= signed;
        } else {
            self.shipped += signed;
        }
    }

    /// Records the buyer's money that the seller's payment agent has received but not yet credited
    /// to the seller's account ([`VatEventKind::AgentHeld`]; a negative amount cancels it). It is
    /// not a payment for the first event (п. 187.1 «а» ПКУ) and is held as [`Cover::owed`]. A
    /// shipment settles the goods with it ([`Cover::ship`]: the shipment is the first event), and
    /// the agent's crediting makes the rest a payment ([`Cover::credit`]).
    pub fn hold(&mut self, signed: Amount) {
        self.owed = (self.owed + signed).max_of(Amount::ZERO);
    }

    /// The debt credited as the payment of the supplies to come (п. 187.1 «а»): at most the debt
    /// (what is credited moves from [`Cover::owed`] to [`Cover::paid`]).
    pub fn credit(&mut self, amount: Amount) {
        let credited = amount.max_of(Amount::ZERO).min_of(self.owed);
        self.owed -= credited;
        self.paid += credited;
    }
}

/// Returns whether a return of goods by the counterparty with card `data` on `date` lowers the
/// cover only when the money is refunded. This is so if the buyer is not a VAT payer on the date
/// (п. 192.2 ПКУ, абз. 2) or there is no counterparty at all.
pub fn refund_first(data: Option<&crate::fields::Row>, date: kernel::Date) -> Result<bool> {
    Ok(match data {
        Some(d) => !super::counterparty_vat_payer_on(d, date)?,
        None => true,
    })
}

/// A debt on one side settled by a netting (a document of [`Cap::DebtOffset`], «Взаємозалік»: Дт
/// 631 Кт 361): an expense movement of `settlements` for the buyer's debt (`Side::Customer`) or for
/// ours to the supplier (`Side::Supplier`). Or a balance moved by a replacement of a party of the
/// obligation ([`Cap::PartyChange`], [`NettingKind::Transfer`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Netting {
    pub recorder: Id,
    pub moment: Moment,
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
    /// The amount with VAT: the debt settled (positive) of a [`NettingKind::Offset`]; the
    /// balance moved, signed as the register moves it, of a [`NettingKind::Transfer`].
    pub amount: Amount,
    /// The VAT included in [`Netting::amount`], as stored in the `settlements` movement, with the
    /// same sign.
    pub vat: Amount,
    pub kind: NettingKind,
    /// The invoice for payment under which the moved settlements are kept (the `invoice`
    /// dimension); `None` means the balance of the contract.
    pub invoice: Option<Id>,
}

impl Netting {
    /// The netting in the cover of its contract: [`Cover::settle`] of an offset,
    /// [`Cover::transfer`] of a replacement of a party.
    pub fn apply(&self, cover: &mut Cover) {
        match self.kind {
            NettingKind::Offset => cover.settle(self.amount),
            NettingKind::IntoAdvance => cover.settle_into_advance(self.amount),
            NettingKind::Transfer => cover.transfer(self.amount),
        }
    }
}

/// What settles or moves the debt of a contract without money ([`Netting`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NettingKind {
    /// A netting of mutual debts ([`Cap::DebtOffset`], ЦКУ ст. 601): [`Cover::settle`].
    Offset,
    /// A netting of our debt against a future supply ([`Cap::DebtOffset`] whose movement carries
    /// [`crate::accounting::settlements::INTO_ADVANCE`]): [`Cover::settle_into_advance`].
    IntoAdvance,
    /// A balance moved to or from the contract by a replacement of a party of the obligation
    /// ([`Cap::PartyChange`]): [`Cover::transfer`].
    Transfer,
}

/// The nettings of the debts on `side` of the contracts of `org` through `through` (of one
/// counterparty, and contract, with `only`), in the order of their moments: the buyers' debts for
/// the liabilities (direction `OUT`), our debts to the suppliers for the tax credit (`IN`).
///
/// **A netting settles what was shipped and is never a first event itself**: ЦКУ ст. 601 —
/// зарахування зустрічних однорідних вимог припиняє зобов'язання, як і оплата, so the goods it
/// settles are paid for. But the first event is «дата зарахування коштів» or the shipment (п. 187.1
/// «а», «б» ПКУ) and «дата списання коштів» or the receipt (п. 198.2), and a netting is none of
/// them (ІПК ДПС від 25.08.2026 № 5066/ІПК/99-00-21-03-02, retold: `ipk-dps-5066-2026`). So the
/// cover takes it by [`Cover::settle`], at most the unpaid shipments: after a netting the next
/// money is an advance and the first event, on the side of the seller and of the buyer alike. It
/// applies only where a payment would be a first event ([`super::payment::payment_direction`]: the
/// organization is a VAT payer, the contract is inside the first event, the supplier is a VAT payer
/// on the date), the same answer as for the money.
///
/// **A replacement of a party** ([`Cap::PartyChange`]) moves a balance between two contracts, and
/// both of its movements of the side are here ([`NettingKind::Transfer`], [`Cover::transfer`]). The
/// party that takes the balance over is another party field of the document than its header
/// counterparty, so the documents are not filtered by the counterparty of the header.
pub fn nettings(
    ctx: &dyn PostingReads,
    org: &Id,
    side: Side,
    through: MomentBound,
    only: Option<(Id, Option<Id>)>,
) -> Result<Vec<Netting>> {
    // One counterparty: by the key of its settlements, a bounded read (one path for both).
    if let Some((cp, contract)) = only {
        return nettings_of_key(
            ctx,
            org,
            side,
            through,
            crate::typed::Ref::new(cp),
            contract.map(crate::typed::Ref::new),
        );
    }
    let (offsets, transfers) = netting_types(ctx);
    if offsets.is_empty() && transfers.is_empty() {
        return Ok(Vec::new());
    }
    // One query finds both. A replacement of a party names the other party in another party field,
    // so the query does not filter by the party.
    // A «Ручна операція» that moves an advance of a buyer marks its movements
    // (`docs::ADVANCE_MOVE`): moved to another buyer, the first event moves with the advance;
    // credited to the debt of another contract, the advance settles it (a move to an advance of the
    // same buyer is a refund and a new payment, events of their own).
    let marked = marked_types(ctx);
    let docs = ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(
            offsets
                .iter()
                .chain(&transfers)
                .cloned()
                .chain(marked.iter().cloned())
                .collect(),
        ),
        to: Some(through.moment().date),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    let mut out = Vec::new();
    for d in docs {
        let by_hand = marked.contains(&d.doc_type);
        let kind = if transfers.contains(&d.doc_type) {
            NettingKind::Transfer
        } else {
            NettingKind::Offset
        };
        // `netting_of` keeps only the movements of the settlements of `side`.
        for m in ctx.recorder_movements(&d.id)? {
            let Some(kind) = movement_kind(by_hand, kind, &m) else {
                continue;
            };
            if let Some(n) = netting_of(ctx, org, side, through, kind, &m)? {
                out.push(n);
            }
        }
    }
    out.sort_by_key(|n| n.moment);
    Ok(out)
}

/// Returns the nettings of one counterparty (and one contract, if given), like [`nettings`] with
/// `only`, read by the key of its settlements (the counterparty is the first dimension of the
/// register). This is a bounded read for a form and a draft hook, O(the movements of the key). It
/// takes the movements whose recorder is a netting or a replacement of a party, and the marked
/// movements of a «Ручна операція», by the same rules and in the same order as [`nettings`] (by
/// moment, and within a recorder in the order of its movements).
pub fn nettings_of_key(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    side: Side,
    through: MomentBound,
    counterparty: crate::typed::Ref<crate::kinds::Counterparty>,
    contract: Option<crate::typed::Ref<crate::kinds::Contract>>,
) -> Result<Vec<Netting>> {
    nettings_through(ctx, org, side, Some(through), counterparty, contract)
}

/// [`nettings_of_key`], all of them without `through`.
fn nettings_through(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    side: Side,
    through: Option<MomentBound>,
    counterparty: crate::typed::Ref<crate::kinds::Counterparty>,
    contract: Option<crate::typed::Ref<crate::kinds::Contract>>,
) -> Result<Vec<Netting>> {
    let counterparty = &counterparty.id();
    let contract = contract.map(|r| r.id());
    let contract = contract.as_ref();
    let (offsets, transfers) = netting_types(ctx);
    if offsets.is_empty() && transfers.is_empty() {
        return Ok(Vec::new());
    }
    let marked = marked_types(ctx);
    let mut key = RegKey::of(counterparty).eq("side", side.code());
    if let Some(c) = contract {
        key = key.eq("contract", c);
    }
    let mut moves = ctx.key_movements(SETTLEMENTS, org, &key, None, through)?;
    // Sorts in the order of `nettings`: by moment, and within a recorder in the order
    // `recorder_movements` gives them.
    moves.sort_by(|a, b| {
        (a.moment, a.source != "primary", &a.source, a.line_no, a.id).cmp(&(
            b.moment,
            b.source != "primary",
            &b.source,
            b.line_no,
            b.id,
        ))
    });
    // Maps a recorder to whether it is a «Ручна операція» and the netting kind of its type; `None`
    // means its movements net nothing.
    let mut kinds: HashMap<Id, Option<(bool, NettingKind)>> = HashMap::new();
    let mut out = Vec::new();
    for m in moves {
        let of_recorder = match kinds.get(&m.recorder_id) {
            Some(k) => *k,
            None => {
                let k = match ctx.document_type_of(&m.recorder_id)? {
                    Some(t) if transfers.contains(&t) => Some((false, NettingKind::Transfer)),
                    Some(t) if offsets.contains(&t) => Some((false, NettingKind::Offset)),
                    Some(t) if marked.contains(&t) => Some((true, NettingKind::Offset)),
                    _ => None,
                };
                kinds.insert(m.recorder_id, k);
                k
            }
        };
        let Some((by_hand, kind)) = of_recorder else {
            continue;
        };
        let Some(kind) = movement_kind(by_hand, kind, &m) else {
            continue;
        };
        // The read above is through `through` already.
        let own = MomentBound::Through(m.moment);
        if let Some(n) = netting_of(ctx, org, side, own, kind, &m)? {
            out.push(n);
        }
    }
    Ok(out)
}

/// Returns the document types of the nettings ([`Cap::DebtOffset`]) and of the replacements of a
/// party ([`Cap::PARTY_CHANGES`]).
fn netting_types(ctx: &dyn crate::posting::BoundedReads) -> (Vec<String>, Vec<String>) {
    let offsets = ctx.app().documents_with(Cap::DebtOffset);
    let transfers: Vec<String> = Cap::PARTY_CHANGES
        .iter()
        .flat_map(|c| ctx.app().documents_with(*c))
        .collect();
    (offsets, transfers)
}

/// The types whose movements of the settlements net only when marked ([`movement_kind`]): «Ручна
/// операція» and the moves of a balance between the contracts of one counterparty
/// ([`Cap::BalanceMove`]).
fn marked_types(ctx: &dyn crate::posting::BoundedReads) -> Vec<String> {
    let mut types = ctx.app().documents_with(Cap::BalanceMove);
    types.push(<crate::accounting::docs::ManualOperation as crate::typed::Kind>::CODE.to_string());
    types
}

/// Returns the netting kind of the movement `m` of a recorder whose type nets as `kind`. Movements
/// of a «Ручна операція» and of a move between contracts (`by_hand`) count only when marked (`docs::ADVANCE_MOVE`): a move to
/// another buyer is a transfer, a credit to another debt is an offset. `None` means the movement
/// nets nothing.
fn movement_kind(by_hand: bool, kind: NettingKind, m: &StoredMovement) -> Option<NettingKind> {
    if !by_hand {
        return Some(kind);
    }
    match m
        .attrs
        .as_ref()
        .and_then(|a| a.get(crate::accounting::docs::ADVANCE_MOVE))
        .and_then(serde_json::Value::as_str)
    {
        Some(crate::accounting::docs::TRANSFER) => Some(NettingKind::Transfer),
        Some(crate::accounting::docs::SETTLE) => Some(NettingKind::Offset),
        Some(_) | None => None,
    }
}

/// Returns the netting that a movement of the `side` settlements from a recorder of `kind` gives.
/// Returns `None` if it settles nothing, lies after `through`, or a payment there would not be a
/// first event.
fn netting_of(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    side: Side,
    through: MomentBound,
    kind: NettingKind,
    m: &StoredMovement,
) -> Result<Option<Netting>> {
    let settles = match kind {
        NettingKind::Offset | NettingKind::IntoAdvance => m.sign < 0,
        NettingKind::Transfer => true,
    };
    if m.register != SETTLEMENTS
        || !settles
        || !through.includes(m.moment)
        || m.row.dim("side") != Some(side.code())
    {
        return Ok(None);
    }
    let (counterparty, contract) = (m.row.dim_id("counterparty")?, m.row.dim_id("contract")?);
    if let (Some(cp), Some(c)) = (counterparty, contract)
        && super::payment::payment_direction(
            ctx,
            org,
            m.moment.date,
            side,
            crate::typed::Ref::new(cp),
            crate::typed::Ref::new(c),
        )?
        .is_none()
    {
        return Ok(None);
    }
    let signed = |v: Amount| match kind {
        NettingKind::Transfer if m.sign < 0 => -v,
        NettingKind::Offset | NettingKind::IntoAdvance | NettingKind::Transfer => v,
    };
    let kind = match kind {
        NettingKind::Offset if crate::accounting::settlements::nets_into_advance(m)? => {
            NettingKind::IntoAdvance
        }
        NettingKind::Offset | NettingKind::IntoAdvance | NettingKind::Transfer => kind,
    };
    Ok(Some(Netting {
        recorder: m.recorder_id,
        moment: m.moment,
        counterparty,
        contract,
        amount: signed(
            m.row.amount(
                crate::accounting::settlements::register::SettlementRecord::F
                    .amount
                    .name(),
            )?,
        ),
        vat: signed(m.row.amount(SettlementRecord::F.vat_amount.name())?),
        kind,
        invoice: m.row.ref_id(SettlementRecord::F.invoice)?,
    }))
}

/// Returns the side of the settlements whose money is the first event of `direction`: customers for
/// the liabilities (`OUT`), suppliers for the tax credit (`IN`).
pub fn side_of(direction: &str) -> Side {
    if direction == super::IN {
        Side::Supplier
    } else {
        Side::Customer
    }
}

/// Returns the covers of a contract per key (the first event goes by the invoice for payment that a
/// payment or a supply refers to, [`crate::accounting::settlements::invoice`]). Each cover runs
/// over the `vat_events` events of a direction through `through`, in moment order ([`walk`]).
pub fn replay(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    direction: &str,
    counterparty: crate::typed::Ref<crate::kinds::Counterparty>,
    contract: crate::typed::Ref<crate::kinds::Contract>,
    through: MomentBound,
) -> Result<KeyedCover> {
    let events = Loaded::read(
        ctx,
        org,
        direction,
        (&counterparty.id(), &contract.id()),
        through,
    )?;
    Ok(events.covers())
}

/// The keys of the first event of a contract through `through`: `None` (by the contract) first,
/// then the invoices its events and its moved settlements name, in the order they appear.
pub fn invoice_keys(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    direction: &str,
    counterparty: crate::typed::Ref<crate::kinds::Counterparty>,
    contract: crate::typed::Ref<crate::kinds::Contract>,
    through: MomentBound,
) -> Result<Vec<Option<Id>>> {
    Ok(Loaded::read(
        ctx,
        org,
        direction,
        (&counterparty.id(), &contract.id()),
        through,
    )?
    .keys())
}

/// The covers of the keys of one contract ([`replay`]) and the effect of a document on them by its
/// key, in the order the settlements take (`settlements::invoice::KeyedBalances::allocate`). A
/// shipment of invoice X is covered by the advance of X, then by the money paid without an invoice.
/// A payment of X pays only the shipments of X. A document without an invoice moves the keys of the
/// contract, the one without an invoice first. The rest stays on the key of the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyedCover {
    pub keys: Vec<(Option<Id>, Cover)>,
}

impl KeyedCover {
    /// The base covered by the first event, summed over all keys.
    pub fn value(&self) -> Amount {
        self.keys.iter().map(|(_, c)| c.value()).sum()
    }

    /// The advance summed over all keys; each key counts its own payments ahead of its own
    /// shipments.
    pub fn advance(&self) -> Amount {
        self.keys.iter().map(|(_, c)| c.advance()).sum()
    }

    /// The money owed to the buyer of all the keys ([`Cover::owed`]).
    pub fn owed(&self) -> Amount {
        self.keys.iter().map(|(_, c)| c.owed).sum()
    }

    /// The cover of one key.
    pub fn of(&self, key: Option<Id>) -> Cover {
        // A key without an event has no cover.
        match self.keys.iter().find(|(k, _)| *k == key) {
            Some((_, c)) => *c,
            None => Cover::default(),
        }
    }

    /// Returns the advance that a supply of invoice `key` may take: the advances of the keys it
    /// reaches (the invoice and the money without one, or every key for a supply without an
    /// invoice), each counting its own payments ahead of its own shipments. Returns `None` when
    /// none of these keys holds money owed to the buyer ([`Cover::owed`]); the advance of the
    /// settlements is then the advance of the first event.
    pub fn reach(&self, key: DealKey) -> Option<Amount> {
        let (advance, owed) = self.reached(key);
        owed.is_positive().then_some(advance)
    }

    /// The advance of the keys that a document of invoice `key` reaches ([`KeyedCover::reach`]).
    pub fn advance_of(&self, key: DealKey) -> Amount {
        self.reached(key).0
    }

    fn reached(&self, key: DealKey) -> (Amount, Amount) {
        let mut all = self.clone();
        let (mut advance, mut owed) = (Amount::ZERO, Amount::ZERO);
        for i in all.order(key, true) {
            let c = all.keys[i].1;
            advance += c.advance();
            owed += c.owed;
        }
        (advance, owed)
    }

    /// Returns the keys that a document with invoice `key` reaches, in order. With `up`, for what
    /// it covers by the payments (a shipment, a refund): the invoice, then the money without an
    /// invoice. Otherwise (a payment): the invoice alone. A document without an invoice reaches
    /// every key.
    fn order(&mut self, key: DealKey, up: bool) -> Vec<usize> {
        let all: Vec<Option<Id>> = self.keys.iter().map(|(k, _)| *k).collect();
        key.reach(up, all)
            .into_iter()
            .map(|k| self.index(k))
            .collect()
    }

    fn index(&mut self, key: Option<Id>) -> usize {
        match self.keys.iter().position(|(k, _)| *k == key) {
            Some(i) => i,
            None => {
                self.keys.push((key, Cover::default()));
                self.keys.len() - 1
            }
        }
    }

    /// Records a shipment of `key` ([`Cover::ship`]). It takes the payments that the keys hold
    /// ahead of their shipments, in order, and the rest is a shipment of its own key.
    pub fn ship(&mut self, key: DealKey, gross: Amount) -> Vec<(Option<Id>, Amount)> {
        let own = self.index(key.own());
        let mut rest = gross;
        let mut parts = Vec::new();
        if gross.is_positive() {
            for i in self.order(key, true) {
                let c = &mut self.keys[i].1;
                let open = (c.paid + c.owed - c.shipped).max_of(Amount::ZERO);
                let take = open.min_of(rest);
                if take.is_positive() {
                    c.ship(take);
                    rest -= take;
                    parts.push((self.keys[i].0, take));
                }
            }
        }
        if !rest.is_zero() {
            self.keys[own].1.ship(rest);
            parts.push((key.own(), rest));
        }
        parts
    }

    /// Records a payment (positive) or a refund (negative) of `key` ([`Cover::pay`]). A payment
    /// pays the unpaid shipments of the keys it reaches, and a refund returns their advances. The
    /// rest goes to its own key.
    pub fn pay(&mut self, key: DealKey, signed: Amount) -> Vec<(Option<Id>, Amount)> {
        let own = self.index(key.own());
        let up = signed.is_negative();
        let mut rest = signed.abs();
        let mut parts = Vec::new();
        for i in self.order(key, up) {
            let c = &mut self.keys[i].1;
            let open = if up {
                (c.paid + c.owed - c.shipped).max_of(Amount::ZERO)
            } else {
                (c.shipped - c.paid).max_of(Amount::ZERO)
            };
            let take = open.min_of(rest);
            if take.is_positive() {
                c.pay(if up { -take } else { take });
                rest -= take;
                parts.push((self.keys[i].0, if up { -take } else { take }));
            }
        }
        if rest.is_positive() {
            self.keys[own].1.pay(if up { -rest } else { rest });
            parts.push((key.own(), if up { -rest } else { rest }));
        }
        parts
    }

    /// Credits the money owed as a payment ([`Cover::credit`]) on the keys that `key` reaches.
    pub fn credit(&mut self, key: DealKey, amount: Amount) {
        let mut rest = amount.max_of(Amount::ZERO);
        for i in self.order(key, true) {
            let c = &mut self.keys[i].1;
            let take = c.owed.min_of(rest);
            if take.is_positive() {
                c.credit(take);
                rest -= take;
            }
        }
    }

    /// Records a return of goods worth `gross` of `key` ([`Cover::give_back`]) against the
    /// shipments of the deals that the returned supply was recorded on, and returns the money freed.
    ///
    /// A supply takes the advances it reaches and is recorded on their deals ([`KeyedCover::ship`]):
    /// a supply of invoice X on X and on the deal without an invoice, a supply without an invoice on
    /// any deal of the contract. The return follows it in the same order. Recorded on a deal that
    /// shipped nothing, a return would lower no first event, and its money would look like an
    /// advance that the entries do not have.
    pub fn give_back(&mut self, key: DealKey, gross: Amount, refund_first: bool) -> Amount {
        self.give_back_parts(key, gross, refund_first)
            .iter()
            .map(|(_, _, freed)| *freed)
            .sum()
    }

    /// [`KeyedCover::give_back`] by key: `(key, the gross returned of its shipments, the money
    /// freed)`.
    pub fn give_back_parts(
        &mut self,
        key: DealKey,
        gross: Amount,
        refund_first: bool,
    ) -> Vec<(Option<Id>, Amount, Amount)> {
        let own = self.index(key.own());
        let supply = match key {
            DealKey::Unassigned => DealKey::Contract,
            DealKey::Contract | DealKey::Invoice(_) => key,
        };
        let mut rest = gross.abs();
        let mut parts = Vec::new();
        for i in self.order(supply, true) {
            let c = &mut self.keys[i].1;
            let take = c.shipped.max_of(Amount::ZERO).min_of(rest);
            if take.is_positive() {
                let freed = c.give_back(take, refund_first);
                rest -= take;
                parts.push((self.keys[i].0, take, freed));
            }
        }
        if rest.is_positive() {
            let freed = self.keys[own].1.give_back(rest, refund_first);
            parts.push((key.own(), rest, freed));
        }
        parts
    }

    /// Credits the money of returned goods to other supplies: `freed` holds what the return freed
    /// of each key ([`KeyedCover::give_back_parts`]). It leaves those keys as a refund would and
    /// comes back as a payment of `credit` ([`KeyedCover::pay`]), so it settles the unpaid
    /// shipments that the key reaches, and the rest is an advance. Returns the payments by key.
    pub fn credit_return(
        &mut self,
        freed: &[(Option<Id>, Amount)],
        credit: DealKey,
    ) -> Vec<(Option<Id>, Amount)> {
        for (key, amount) in freed {
            let i = self.index(*key);
            self.keys[i].1.pay(-*amount);
        }
        self.pay(credit, freed.iter().map(|(_, a)| *a).sum())
    }

    /// The money of `gross` returned of `key` that a document credits. This is the money the
    /// return freed; for a buyer whose payment stays until its refund (`refund_first`, п. 192.2
    /// ПКУ) it is the part of the advance that the return made.
    pub fn money_of_return(
        &self,
        (key, gross, freed): (Option<Id>, Amount, Amount),
        refund_first: bool,
    ) -> Amount {
        if refund_first {
            self.of(key).advance().min_of(gross)
        } else {
            freed
        }
    }

    /// The money owed of the key `key` alone credited as a payment ([`Cover::credit`]).
    pub fn credit_key(&mut self, key: Option<Id>, amount: Amount) {
        let i = self.index(key);
        self.keys[i].1.credit(amount);
    }

    /// Records the money that a payment agent holds for the buyer on `key` ([`Cover::hold`]).
    pub fn hold(&mut self, key: Option<Id>, signed: Amount) {
        let i = self.index(key);
        self.keys[i].1.hold(signed);
    }
}

/// One step of [`walk`]: the event of `vat_events` that moved the cover, `None` for a netting
/// ([`Netting`]), which has no rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moved {
    pub recorder: Id,
    pub kind: VatEventKind,
    /// The rate of the event in basis points.
    pub rate_bp: i64,
    /// The code of the rate in the event attributes (`attrs.vatRate`), present for every rate
    /// without VAT ([`super::VatEvent::rate`]) and for the rates of the opening balances. `None`
    /// means that only the basis points tell the rate (a taxed rate), or nothing does (an opening
    /// advance without a rate).
    pub rate: Option<super::VatRate>,
    /// The amount with VAT and the VAT of the event, signed as the register moves them.
    pub gross: Amount,
    pub vat: Amount,
}

/// Like [`replay`], but reports to `step` the moment of every event and netting, with the cover
/// before and after it. This gives readers that follow the cover event by event the same cover
/// rule, e.g. the advance by rate ([`super::advance_lots`]).
pub fn walk(
    ctx: &dyn crate::posting::BoundedReads,
    org: &Id,
    direction: &str,
    (counterparty, contract, invoice): (&Id, Option<&Id>, Option<Id>),
    through: MomentBound,
    step: impl FnMut(Moment, &Cover, &Cover, Option<&Moved>),
) -> Result<Cover> {
    Ok(Loaded::of(ctx, org, direction, (counterparty, contract), through)?.walk(invoice, step))
}

/// The covers of a contract through a moment ([`Loaded::read`]), by the key of the first event.
pub struct Loaded {
    events: Rc<Events>,
    through: MomentBound,
}

/// The events and the nettings of a contract, read once and applied once: a contract with an
/// invoice for every supply has as many keys as documents, and a reader that follows its documents
/// asks for the covers before each of them.
struct Events {
    keys: Vec<OfKey>,
}

/// The contract whose events are read, which is their key in the memo of a replay too.
#[derive(Clone, PartialEq, Eq, Hash)]
struct OfContract {
    org: Id,
    direction: String,
    counterparty: Id,
    contract: Option<Id>,
}

/// The cover of one key, event by event in the order of the moments.
#[derive(Default)]
struct OfKey {
    invoice: Option<Id>,
    /// The first event that names the key, and the first netting: the moment and the place among
    /// the events (nettings) of the contract.
    event: Option<(Moment, usize)>,
    netting: Option<(Moment, usize)>,
    steps: Vec<Step>,
}

struct Step {
    moment: Moment,
    /// The cover after the step.
    cover: Cover,
    moved: Option<Moved>,
}

impl OfKey {
    /// The place of the key among the keys through `through`: the key without an invoice, then the
    /// invoices in the order the events name them, then those that only the nettings name. `None`:
    /// nothing through `through` names it.
    fn place(&self, through: MomentBound) -> Option<(u8, usize)> {
        let named = |first: Option<(Moment, usize)>| {
            first.filter(|(m, _)| through.includes(*m)).map(|(_, i)| i)
        };
        match (self.invoice, named(self.event), named(self.netting)) {
            (None, ..) => Some((0, 0)),
            (Some(_), Some(i), _) => Some((1, i)),
            (Some(_), None, Some(i)) => Some((2, i)),
            (Some(_), None, None) => None,
        }
    }

    /// The steps through `through`.
    fn steps(&self, through: MomentBound) -> &[Step] {
        let n = self.steps.partition_point(|s| through.includes(s.moment));
        &self.steps[..n]
    }

    fn apply(&mut self, moment: Moment, moved: Option<Moved>, change: impl FnOnce(&mut Cover)) {
        let mut cover = last_of(&self.steps);
        change(&mut cover);
        self.steps.push(Step {
            moment,
            cover,
            moved,
        });
    }
}

/// The cover after `steps`; before the first one nothing is shipped and nothing is paid.
fn last_of(steps: &[Step]) -> Cover {
    match steps.last() {
        Some(step) => step.cover,
        None => Cover::default(),
    }
}

impl Loaded {
    /// Reads the events of a direction of a contract through `through` and its nettings.
    pub fn read(
        ctx: &dyn crate::posting::BoundedReads,
        org: &Id,
        direction: &str,
        (counterparty, contract): (&Id, &Id),
        through: MomentBound,
    ) -> Result<Loaded> {
        Loaded::of(ctx, org, direction, (counterparty, Some(contract)), through)
    }

    /// [`Loaded::read`], of every contract of the counterparty without `contract`. A replay of the
    /// documents of a contract ([`replayed`]) reads the whole contract once.
    fn of(
        ctx: &dyn crate::posting::BoundedReads,
        org: &Id,
        direction: &str,
        (counterparty, contract): (&Id, Option<&Id>),
        through: MomentBound,
    ) -> Result<Loaded> {
        let of = OfContract {
            org: *org,
            direction: direction.to_string(),
            counterparty: *counterparty,
            contract: contract.copied(),
        };
        let whole = || Events::read(ctx, &of, None).map(Rc::new);
        let events = match replayed(ctx, of.clone(), whole)? {
            Some(events) => events,
            None => Rc::new(Events::read(ctx, &of, Some(through))?),
        };
        Ok(Loaded { events, through })
    }

    /// The keys in their order ([`OfKey::place`]).
    fn in_order(&self) -> Vec<&OfKey> {
        let mut keys: Vec<((u8, usize), &OfKey)> = self
            .events
            .keys
            .iter()
            .filter_map(|k| Some((k.place(self.through)?, k)))
            .collect();
        keys.sort_by_key(|(place, _)| *place);
        keys.into_iter().map(|(_, k)| k).collect()
    }

    /// The keys of the first event: `None` first, then the invoices in order.
    pub fn keys(&self) -> Vec<Option<Id>> {
        self.in_order().into_iter().map(|k| k.invoice).collect()
    }

    /// The cover of every key ([`replay`]).
    pub fn covers(&self) -> KeyedCover {
        KeyedCover {
            keys: self
                .in_order()
                .into_iter()
                .map(|k| (k.invoice, last_of(k.steps(self.through))))
                .collect(),
        }
    }

    /// [`walk`] of the key `invoice`.
    pub fn walk(
        &self,
        invoice: Option<Id>,
        mut step: impl FnMut(Moment, &Cover, &Cover, Option<&Moved>),
    ) -> Cover {
        let mut cover = Cover::default();
        // No event and no netting names the invoice: no cover.
        if let Some(k) = self.events.keys.iter().find(|k| k.invoice == invoice) {
            for s in k.steps(self.through) {
                step(s.moment, &cover, &s.cover, s.moved.as_ref());
                cover = s.cover;
            }
        }
        cover
    }
}

impl Events {
    fn read(
        ctx: &dyn crate::posting::BoundedReads,
        of: &OfContract,
        through: Option<MomentBound>,
    ) -> Result<Events> {
        // The counterparty is the first dimension of `vat_events` and of the settlements: both by
        // the key (bounded).
        let mut key = RegKey::of(of.counterparty).eq("direction", &of.direction);
        if let Some(c) = &of.contract {
            key = key.eq("contract", c);
        }
        let movements = ctx.key_movements(super::VAT_EVENTS, &of.org, &key, None, through)?;
        let nets = nettings_through(
            ctx,
            &of.org,
            side_of(&of.direction),
            through,
            crate::typed::Ref::new(of.counterparty),
            of.contract.map(crate::typed::Ref::new),
        )?;
        let card = ctx.catalog_item_opt(&of.counterparty)?.map(|c| c.data);

        let mut keys = vec![OfKey::default()];
        let mut places = HashMap::from([(None, 0)]);
        let mut place = |keys: &mut Vec<OfKey>, invoice: Option<Id>| {
            *places.entry(invoice).or_insert_with(|| {
                keys.push(OfKey {
                    invoice,
                    ..OfKey::default()
                });
                keys.len() - 1
            })
        };
        // The nettings of a key before an event go before it.
        let mut nets_of: Vec<VecDeque<&Netting>> = Vec::new();
        for (i, n) in nets.iter().enumerate() {
            let at = place(&mut keys, n.invoice);
            keys[at].netting.get_or_insert((n.moment, i));
            nets_of.resize_with(keys.len(), Default::default);
            nets_of[at].push_back(n);
        }
        let dim = SettlementRecord::F.invoice.name();
        for (i, m) in movements.iter().enumerate() {
            let at = place(&mut keys, m.row.dim_id(dim)?);
            keys[at].event.get_or_insert((m.moment, i));
            nets_of.resize_with(keys.len(), Default::default);
            while let Some(n) = nets_of[at].pop_front_if(|n| n.moment < m.moment) {
                keys[at].apply(n.moment, None, |c| n.apply(c));
            }
            if let Some(event) = m.row.dim("event").and_then(VatEventKind::parse) {
                taken(&mut keys[at], m, event, (&of.direction, card.as_ref()))?;
            }
        }
        for (of_key, rest) in keys.iter_mut().zip(nets_of) {
            for n in rest {
                of_key.apply(n.moment, None, |c| n.apply(c));
            }
        }
        Ok(Events { keys })
    }
}

/// Applies the event `m` of kind `event` to the cover of its key.
fn taken(
    of_key: &mut OfKey,
    m: &StoredMovement,
    event: VatEventKind,
    (direction, card): (&str, Option<&crate::fields::Row>),
) -> Result<()> {
    let f = crate::accounting::registers::vat_events::VatEventRecord::F;
    let value = m.row.amount(f.amount_with_vat.name())?;
    let signed = if m.sign < 0 { -value } else { value };
    let vat = m.row.amount(f.vat_amount.name())?;
    let returned = if event == VatEventKind::Return {
        Some((
            direction == super::OUT && refund_first(card, m.moment.date)?,
            credits_as_advance(m.attrs.as_ref())?,
        ))
    } else {
        None
    };
    let moved = Moved {
        recorder: m.recorder_id,
        kind: event,
        rate_bp: m.row.int(f.rate_bp.name())?,
        rate: rate_code(m.attrs.as_ref())?,
        gross: signed,
        vat: if m.sign < 0 { -vat } else { vat },
    };
    of_key.apply(m.moment, Some(moved), |cover| match event {
        VatEventKind::Shipment | VatEventKind::PriceIncrease => cover.ship(signed),
        VatEventKind::Payment => cover.pay(signed),
        // The money held by a payment agent of the seller and its crediting.
        VatEventKind::AgentHeld => cover.hold(signed),
        VatEventKind::AgentCredit => cover.credit(signed),
        VatEventKind::Return => {
            if let Some((refund_first, as_advance)) = returned {
                let freed = cover.give_back(value, refund_first);
                if as_advance {
                    cover.credit(freed);
                }
            }
        }
        // The special events (the minimum base, a conditional supply, the uses of a purchase)
        // are not a shipment, payment or return of the contract.
        VatEventKind::MinBase
        | VatEventKind::Conditional
        | VatEventKind::NotObject
        | VatEventKind::NotObjectUse
        | VatEventKind::PartialUse
        | VatEventKind::ExemptUse
        | VatEventKind::AssetLiquidation
        | VatEventKind::PayableWriteOff
        | VatEventKind::DocumentCredit => {}
    });
    Ok(())
}

/// The rate in the attributes of an event (`attrs.vatRate`, [`super::attrs::VatEventAttrs`]);
/// attributes that do not read are the error 1008.
fn rate_code(attrs: Option<&serde_json::Value>) -> Result<Option<super::VatRate>> {
    Ok(
        crate::platform::ledger::attrs::register_attrs::<super::attrs::VatEventAttrs>(attrs)?
            .vat_rate,
    )
}

/// Returns whether the attributes of a `RETURN` event mark the money of the returned goods as
/// credited to an advance ([`CREDIT_AS_ADVANCE`]). Attributes that do not parse are error 1008.
pub fn credits_as_advance(attrs: Option<&serde_json::Value>) -> Result<bool> {
    Ok(
        crate::platform::ledger::attrs::register_attrs::<super::attrs::VatEventAttrs>(attrs)?
            .credit_as_advance
            == Some(true),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().unwrap()
    }

    #[test]
    fn a_return_of_paid_goods_lowers_the_cover_and_the_money_is_a_debt() {
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("1200"));
        assert_eq!(c.give_back(a("240"), false), a("240"));
        assert_eq!(c.value(), a("960"));
        assert_eq!(c.owed, a("240"));
        assert_eq!(c.advance(), Amount::ZERO);
        // Refunding the debt leaves the cover unchanged.
        c.pay(a("-240"));
        assert_eq!((c.value(), c.owed), (a("960"), Amount::ZERO));
    }

    #[test]
    fn a_debt_settles_the_next_shipment_which_is_a_first_event_of_its_whole_amount() {
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("1200"));
        assert_eq!(c.give_back(a("240"), false), a("240"));
        c.ship(a("600"));
        // 960 → 1 560: +600, the debt settled the shipment
        assert_eq!(
            (c.value(), c.owed, c.paid),
            (a("1560"), Amount::ZERO, a("1200"))
        );
    }

    #[test]
    fn a_credited_debt_is_an_advance_that_covers_the_next_shipment() {
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("1200"));
        let freed = c.give_back(a("240"), false);
        c.credit(freed);
        // All 240 credited: no debt left, paid 960 + 240.
        assert_eq!((c.owed, c.paid), (Amount::ZERO, a("1200")));
        assert_eq!((c.value(), c.advance()), (a("1200"), a("240")));
        c.ship(a("600"));
        assert_eq!(c.value(), a("1560")); // +360
    }

    #[test]
    fn an_advance_keeps_covering_while_a_debt_waits() {
        // With a debt of 240 and a prepayment of 1 000, a shipment of 600 within the advance is no
        // new first event.
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("1200"));
        assert_eq!(c.give_back(a("240"), false), a("240"));
        c.pay(a("1000"));
        assert_eq!(c.value(), a("1960"));
        c.ship(a("600"));
        assert_eq!(
            (c.value(), c.owed, c.advance()),
            (a("1960"), a("240"), a("400"))
        );
    }

    #[test]
    fn a_return_to_a_non_payer_lowers_the_cover_only_with_the_refund() {
        let mut c = Cover::default();
        c.ship(a("600"));
        c.pay(a("600"));
        assert_eq!(c.give_back(a("120"), true), Amount::ZERO);
        assert_eq!(c.value(), a("600"));
        c.pay(a("-120"));
        assert_eq!(c.value(), a("480"));
    }

    #[test]
    fn a_netting_settles_the_shipments_and_is_never_a_first_event() {
        // After a shipment of 9 600 and a netting of 9 600, money of 214 is an advance.
        let mut c = Cover::default();
        c.ship(a("9600"));
        c.settle(a("9600"));
        assert_eq!(c.paid, a("9600"));
        assert_eq!((c.value(), c.advance()), (a("9600"), Amount::ZERO));
        c.pay(a("214"));
        assert_eq!((c.value(), c.advance()), (a("9814"), a("214")));
        // A netting ahead of the shipment (05.03 1 200, the sale 10.03 1 200) settles nothing, and
        // the shipment is the first event of its whole amount.
        let mut c = Cover::default();
        c.settle(a("1200"));
        assert_eq!(c.paid, Amount::ZERO);
        assert_eq!(c.value(), Amount::ZERO);
        c.ship(a("1200"));
        assert_eq!(c.value(), a("1200"));
        // Above the unpaid part: only the unpaid part.
        let mut c = Cover::default();
        c.ship(a("1000"));
        c.pay(a("400"));
        c.settle(a("900"));
        // 600 of the 900 settled: 400 + 600
        assert_eq!(c.paid, a("1000"));
        assert_eq!((c.value(), c.advance()), (a("1000"), Amount::ZERO));
    }

    #[test]
    fn a_return_of_unpaid_goods_frees_no_money() {
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("500"));
        assert_eq!(c.give_back(a("240"), false), Amount::ZERO);
        assert_eq!(c.value(), a("960"));
        // Partly paid above the rest: 1 100 paid, 960 left → 140 freed.
        let mut c = Cover::default();
        c.ship(a("1200"));
        c.pay(a("1100"));
        assert_eq!(c.give_back(a("240"), false), a("140"));
        assert_eq!(c.value(), a("960"));
    }

    /// A supply recorded on the deal of the advance it took gives its return to the same deal: the
    /// payment without an invoice and the shipment by one, and the other way round.
    #[test]
    fn a_return_follows_the_supply_to_the_deal_of_its_advance() {
        let invoice = Id::from_u128(7);
        for (paid, shipped, returned, on) in [
            (
                DealKey::Contract,
                DealKey::Invoice(invoice),
                DealKey::Invoice(invoice),
                None,
            ),
            (
                DealKey::Invoice(invoice),
                DealKey::Contract,
                DealKey::Unassigned,
                Some(invoice),
            ),
        ] {
            let mut c = KeyedCover::default();
            c.pay(paid, a("12000"));
            c.ship(shipped, a("12000"));
            let parts = c.give_back_parts(returned, a("2400"), false);
            assert_eq!(parts, vec![(on, a("2400"), a("2400"))]);
            assert_eq!(c.value(), a("9600"));
        }
    }
}
