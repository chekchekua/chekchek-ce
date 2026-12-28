//! When a «Ручна операція» moves an advance received from a buyer from one contract to another (Дт
//! 681 А Кт 681 Б: a supplementary agreement, a letter of the buyer; Дт 681 А Кт 361 Б: the advance
//! credited to the debt of another contract), the program books the consequences for VAT itself (a
//! temporary decision). A warning alone is not enough: the next sale under Б would close on 643 a
//! VAT never charged under Б, while the tax invoice of the shipment would double the liabilities.
//!
//! A contract's first-event mode ([`Regime`]): with VAT (a payment is a first event with VAT),
//! without VAT (an exempt supply: the tax invoice «Без ПДВ») or none (an export: п. 187.11 ПКУ; an
//! organization that is not a VAT payer).
//!
//! | the move | what the program books |
//! |---|---|
//! | to an advance of another buyer, the same mode | a replacement of the buyer («Підстави для РК за п. 192.1 ПКУ відсутні»): the first event moves with the advance; with VAT also Дт 643 Б Кт 643 А «ПДВ авансу» |
//! | to an advance of the same buyer, or of another mode | the advance leaves А as refunded (the tax invoice on the advance is adjusted on the date of the operation; with VAT Дт 643 «зменшення, що чекає реєстрації РК» Кт 643 «ПДВ авансу»); under Б it is a new payment, a first event with its tax invoice (with VAT Дт 643 Б Кт 641): at the rates of the goods of the last invoice for payment under Б, otherwise of the same mode at the rates of the advance of А, of another mode at the basic rate |
//! | to a debt | the advance leaves А as refunded; under Б the debt of a supply is settled |
//! | between two contracts without an event (an export) | nothing for VAT |
//!
//! A move within the same mode is not a mere transfer: the tax authority holds that an advance
//! credited as payment under another contract is a new first event on the date of the crediting
//! document, and it allows the adjustment to the tax invoice on the advance (ІПК ДФС від 17.01.2018
//! № 196/6/99-99-15-03-02-15/ІПК, від 20.10.2017 № 2322/6/99-99-15-03-02-15/ІПК, ЗІР 101.04
//! № 40079, № 43980, ІПК ДПС від 28.05.2026 № 3092/ІПК/99-00-21-03-02). ЗІР 101.24 № 43102 (an
//! advance credited to the debt of another contract) and № 43216 (a prepayment for goods in Ukraine
//! turned into an export) give the date of the change as the date of the adjustment. These are
//! supporting positions, not norms (п. 187.1 «а», п. 192.1 ПКУ do not name the case).
//!
//! The same operation records a change of the subject of the supply that a document confirms before
//! the shipment (an advance «без ПДВ», a supplementary agreement on taxed goods, or the reverse):
//! the adjustment, the new tax invoice and the liabilities are dated by the agreement, not by the
//! shipment.

use crate::kinds::{Contract, Counterparty};
use std::collections::BTreeMap;

use kernel::{Amount, Id, MomentBound};

use super::{EntryLineDraft, EntrySide};
use crate::accounting::caps::Cap;
use crate::accounting::catalogs::contract::contract_vat_mode;
use crate::accounting::rule_start::acts_on;
use crate::accounting::settlements;
use crate::accounting::settlements::{
    BuyerDeal, ContractSide, Deal, Moved, SettlementAccounts, Side, Transfer, contract_side,
    transfer,
};
use crate::accounting::tax_profile::TaxProfileReadExt;
use crate::accounting::vat::payment::RateLines;
use crate::accounting::vat::{self, Kind643, VatEvent, VatRates, balance_kind, liability};
use crate::document::{Document, MovementSet};
use crate::error::Result;
use crate::fields::Row;
use crate::gl::GlEntry;
use crate::posting::{BoundedReads, PostingCtx, PostingReads};
use crate::register_side::RegisterAccounts;
use crate::typed::Ref;

/// The attribute of a `settlements` movement of a «Ручна операція» that moves a buyer's advance
/// between contracts ([`crate::accounting::vat::cover::nettings`] reads it): [`TRANSFER`] means the
/// first event moves with the balance (to another buyer), [`SETTLE`] means the advance settles the
/// debt of a supply of another contract.
pub const ADVANCE_MOVE: &str = "advanceMove";
/// See [`ADVANCE_MOVE`].
pub const TRANSFER: &str = "TRANSFER";
/// See [`ADVANCE_MOVE`].
pub const SETTLE: &str = "SETTLE";

/// The contract of an invoice for payment.
const CONTRACT_FIELD: &str = "contract";

/// The mode of the first event of a contract of sale on a date (the module documentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Regime {
    WithVat,
    WithoutVat,
    NoEvent,
}

/// The mode of the first event of the contract of `deal`. A contract «без ПДВ» of a VAT payer has
/// one: an advance for an exempt supply is a first event without VAT (п. 187.1 «а», 201.7 ПКУ), as
/// the receipt of the money books it.
pub fn regime(
    ctx: &dyn BoundedReads,
    org: &Id,
    date: kernel::Date,
    deal: BuyerDeal,
) -> Result<Regime> {
    if contract_vat_mode(ctx, &deal.contract.id())?.is_some_and(|m| m.is_exempt()) {
        let acts = ctx.is_vat_payer(org, date)?
            && acts_on(ctx, org, &vat::payment::ADVANCE_MOVE_CHANGES_SUBJECT, date)?;
        return Ok(if acts {
            Regime::WithoutVat
        } else {
            Regime::NoEvent
        });
    }
    let direction = vat::payment::payment_direction(
        ctx,
        org,
        date,
        Side::Customer,
        deal.counterparty,
        deal.contract,
    )?;
    Ok(match direction {
        Some(_) => Regime::WithVat,
        None => Regime::NoEvent,
    })
}

/// A row of the operation that moves an advance received from the buyer of `from` to `to`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Move {
    /// The index of the row.
    pub line: usize,
    pub from: ContractSide,
    pub to: ContractSide,
    /// The credit side is a debt account (361 / 362): the advance settles a debt of `to`.
    pub into_debt: bool,
    pub amount: Amount,
}

impl Move {
    /// The deal the advance leaves.
    fn giver(&self) -> BuyerDeal {
        buyer_deal(&self.from)
    }

    /// The deal that takes it.
    fn taker(&self) -> BuyerDeal {
        buyer_deal(&self.to)
    }
}

/// The deal of a side of a move: both are settlements with a buyer ([`moves`]).
pub(super) fn buyer_deal(side: &ContractSide) -> BuyerDeal {
    BuyerDeal {
        counterparty: Ref::new(side.counterparty),
        contract: Ref::new(side.contract),
    }
}

/// The rows of the operation that move a buyer's advance to another contract: a debit of a
/// contract's advance account against a buyer's settlement account under a different contract.
pub fn moves(
    ctx: &dyn BoundedReads,
    org: &Id,
    date: kernel::Date,
    accounts: &RegisterAccounts,
    lines: &[(&Row, EntryLineDraft)],
) -> Result<Vec<Move>> {
    use crate::accounting::policy::PolicyReadExt;
    let settlement = SettlementAccounts::from_policy(&ctx.policy(org, date)?)?;
    let advance = settlement.advance(Side::Customer);
    let mut out = Vec::new();
    for (i, (_, line)) in lines.iter().enumerate() {
        let Some(amount) = line.amount.filter(|a| a.is_positive()) else {
            continue;
        };
        let (dr, cr) = (EntrySide::Dr.account(line), EntrySide::Cr.account(line));
        if dr != advance {
            continue;
        }
        let (Some(from), Some(to)) = (
            contract_side(ctx, accounts, dr, &EntrySide::Dr.subs(line))?,
            contract_side(ctx, accounts, cr, &EntrySide::Cr.subs(line))?,
        ) else {
            continue;
        };
        if from.side != Side::Customer
            || to.side != Side::Customer
            || !to.in_register
            || (from.counterparty, from.contract) == (to.counterparty, to.contract)
        {
            continue;
        }
        out.push(Move {
            line: i,
            from,
            to,
            into_debt: cr != advance,
            amount,
        });
    }
    Ok(out)
}

/// The warning for a row that moves a buyer's advance to an advance under another contract of the
/// same buyer and mode: the tax authority's reading that the program follows, and what it costs
/// until the buyer registers the adjustment. `None` for any other move.
pub fn same_buyer_warning(
    ctx: &dyn BoundedReads,
    org: &Id,
    date: kernel::Date,
    m: &Move,
) -> Result<Option<String>> {
    if m.into_debt {
        return Ok(None);
    }
    Ok(moved_text(ctx, org, date, m.giver(), m.taker(), m.amount)?
        .map(|text| format!("Рядок {}: {text}", m.line + 1)))
}

/// What the tax authority reads into an advance `amount` moved from the deal `a` to the deal `b` of
/// the same buyer and mode; `None` for any other move.
fn moved_text(
    ctx: &dyn BoundedReads,
    org: &Id,
    date: kernel::Date,
    a: BuyerDeal,
    b: BuyerDeal,
    amount: Amount,
) -> Result<Option<String>> {
    if a.counterparty != b.counterparty {
        return Ok(None);
    }
    let from = regime(ctx, org, date, a)?;
    let to = regime(ctx, org, date, b)?;
    if from != to || from == Regime::NoEvent {
        return Ok(None);
    }
    let (ca, cb) = (
        ctx.repr(&a.contract.to_string())?,
        ctx.repr(&b.contract.to_string())?,
    );
    if from == Regime::WithoutVat {
        return Ok(Some(format!(
            "аванс {} за звільнене від ПДВ постачання перенесено з договору «{ca}» на договір «{cb}» того самого покупця. За роз'ясненнями ДПС це повернення авансу за договором «{ca}» і нова оплата за договором «{cb}» датою операції: «Сформувати ПН» складе розрахунок коригування до податкової накладної «Без ПДВ» на аванс і нову податкову накладну «Без ПДВ» за договором «{cb}»; обидва реєструє продавець",
            kernel::format_amount_ua(amount),
        )));
    }
    Ok(Some(format!(
        "аванс {} перенесено з договору «{ca}» на договір «{cb}» того самого покупця. За роз'ясненнями ДПС це повернення авансу за договором «{ca}» і нова оплата за договором «{cb}» датою операції: «Сформувати ПН» складе розрахунок коригування до податкової накладної на аванс (реєструє покупець) і нову податкову накладну за договором «{cb}». Доки покупець не зареєстрував розрахунок коригування, ПДВ авансу нараховано двічі. Податковий кодекс цього прямо не визначає (п. 187.1 «а», п. 192.1 ПКУ)",
        kernel::format_amount_ua(amount),
    )))
}

/// What one advance move books ([`effects`]): the settlements of both sides (their VAT and the VAT
/// of the first event they record, [`crate::accounting::settlements::FIRST_EVENT_VAT`]), the
/// entries of 643 / 641 and the VAT events of the first event.
#[derive(Debug, Clone)]
pub struct Effect {
    pub line: usize,
    /// The side of the contract the advance leaves.
    pub from: SideVat,
    /// The side of the contract that takes it.
    pub to: SideVat,
    /// The VAT of the moved advance taken off 643 «ПДВ авансу» of the contract it leaves.
    vat_part: Amount,
    from_regime: Regime,
    /// The parts by rate of the advance refunded under the contract it leaves.
    refunded: Vec<vat::payment::RatePart>,
    /// The new first event under the contract that takes it, by rate.
    paid: Vec<vat::payment::RatePart>,
    from_deal: BuyerDeal,
    to_deal: BuyerDeal,
}

/// The VAT carried by the `settlements` movement of one side of a move.
#[derive(Debug, Clone, Copy, Default)]
pub struct SideVat {
    /// [`ADVANCE_MOVE`] of the movement.
    pub move_kind: Option<&'static str>,
    /// `settlements.vatAmount`: the VAT inside the balance moved.
    pub vat: Amount,
    /// The VAT of the first event that the movement records.
    pub first_event: Amount,
}

/// The effects of the operation's moves, in order: the advance and VAT that earlier rows moved off
/// a contract are no longer there for later rows.
pub fn effects(ctx: &PostingCtx<'_>, doc: &Document, moves: &[Move]) -> Result<Vec<Effect>> {
    let mut out = Vec::new();
    if moves.is_empty() {
        return Ok(out);
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let mut moved: BTreeMap<BuyerDeal, MovedAdvance> = BTreeMap::new();
    for m in moves {
        let (from, to) = (m.giver(), m.taker());
        let from_regime = regime(ctx, &doc.org, doc.date, from)?;
        let to_regime = if m.into_debt {
            None
        } else {
            Some(regime(ctx, &doc.org, doc.date, to)?)
        };
        let moved = moved.entry(from).or_default();
        let part = moved.take(ctx, doc, from, m.amount)?;
        let mut e = Effect {
            line: m.line,
            from: SideVat::default(),
            to: SideVat::default(),
            vat_part: part.vat,
            from_regime,
            refunded: Vec::new(),
            paid: Vec::new(),
            from_deal: from,
            to_deal: to,
        };
        let other_buyer = from.counterparty != to.counterparty;
        match (from_regime, to_regime == Some(from_regime)) {
            // Between two contracts without an event (an export), there is no VAT to move.
            (Regime::NoEvent, true) => {}
            // Another buyer takes the advance: a replacement of the buyer, so the first event and
            // the VAT follow the advance.
            (Regime::WithVat | Regime::WithoutVat, true) if other_buyer => {
                let side = SideVat {
                    move_kind: Some(TRANSFER),
                    vat: if from_regime == Regime::WithVat {
                        part.vat
                    } else {
                        Amount::ZERO
                    },
                    first_event: Amount::ZERO,
                };
                e.from = side;
                e.to = side;
            }
            // The same buyer or another mode: a refund under А and a new payment under Б.
            (Regime::WithVat | Regime::WithoutVat | Regime::NoEvent, _) => {
                refund(ctx, &rates, doc, part, &mut e)?;
                match to_regime {
                    Some(regime) => pay(ctx, &rates, doc, (regime, m.amount), &mut e)?,
                    None => e.to = settled_debt(ctx, doc, to, m.amount)?,
                }
            }
        }
        out.push(e);
    }
    Ok(out)
}

/// An advance with the VAT inside it.
#[derive(Debug, Clone, Copy, Default)]
struct MovedAdvance {
    advance: Amount,
    vat: Amount,
}

impl MovedAdvance {
    /// Takes `amount` off the advance of `deal` that is left after the earlier rows (`self`), with
    /// its share of the VAT on 643 «ПДВ авансу». The part above the advance bears no VAT (the sign
    /// of 681 warns of it).
    fn take(
        &mut self,
        ctx: &PostingCtx<'_>,
        doc: &Document,
        deal: BuyerDeal,
        amount: Amount,
    ) -> Result<MovedAdvance> {
        let balance = settlements::balance(ctx, deal.counterparty, deal.contract, Side::Customer)?;
        let advance = balance.advance() - self.advance;
        let held = balance_kind::kind_balance(
            ctx,
            &doc.org,
            &deal.counterparty.to_string(),
            &deal.contract.to_string(),
            Kind643::Advance,
            MomentBound::Before(doc.moment()),
        )? - self.vat;
        let part = amount.min_of(advance.max_of(Amount::ZERO));
        let vat = if !part.is_positive() || !held.is_positive() {
            Amount::ZERO
        } else if part >= advance {
            held
        } else {
            liability::share(held, part, advance)
        };
        self.advance += part;
        self.vat += vat;
        Ok(MovedAdvance { advance: part, vat })
    }
}

/// The advance `part` leaves its contract as refunded.
fn refund(
    ctx: &PostingCtx<'_>,
    rates: &VatRates,
    doc: &Document,
    part: MovedAdvance,
    e: &mut Effect,
) -> Result<()> {
    match e.from_regime {
        Regime::WithVat => {
            e.refunded = refunded_by_rate(ctx, rates, doc, e.from_deal, part.advance)?;
            e.from = SideVat {
                move_kind: None,
                vat: part.vat,
                first_event: e.refunded.iter().map(|p| p.vat).sum(),
            };
        }
        // Only the money whose receipt was a first event: a payment marked «Не є об'єктом» under the
        // same contract has no tax invoice to adjust.
        Regime::WithoutVat => {
            let open = exempt_advance(ctx, rates, doc, e.from_deal)?.min_of(part.advance);
            if open.is_positive() {
                e.refunded = vec![exempt(open)];
            }
        }
        Regime::NoEvent => {}
    }
    Ok(())
}

/// A payment of an advance under the contract that takes it is a first event on the date of the
/// operation: at the rates of the goods that the last invoice for payment under this contract
/// names ([`invoiced_goods`]); without one, with the same mode, at the rates of the advance it
/// leaves (the goods are those it was paid for); the amount above that advance, and any other mode,
/// at the basic rate.
fn pay(
    ctx: &PostingCtx<'_>,
    rates: &VatRates,
    doc: &Document,
    (regime, amount): (Regime, Amount),
    e: &mut Effect,
) -> Result<()> {
    match regime {
        Regime::WithVat => {
            let code = rates.standard()?.code().to_string();
            let goods = invoiced_goods(ctx, doc, e.to_deal)?;
            if !goods.is_empty() {
                e.paid = vat::payment::vat_by_rates(rates, &goods, amount);
            } else if e.from_regime == Regime::WithVat {
                e.paid = e.refunded.clone();
            }
            let carried: Amount = e.paid.iter().map(|p| p.gross).sum();
            let rest = amount - carried;
            if rest.is_positive() {
                e.paid.push(vat::payment::RatePart {
                    vat: vat::math::in_gross(rates, rest, &code),
                    rate: code,
                    gross: rest,
                });
            }
            let vat: Amount = e.paid.iter().map(|p| p.vat).sum();
            e.to = SideVat {
                move_kind: None,
                vat,
                first_event: vat,
            };
        }
        Regime::WithoutVat => e.paid = vec![exempt(amount)],
        Regime::NoEvent => {}
    }
    Ok(())
}

/// The goods, by rate, of the last invoice for payment to the buyer under the contract that takes
/// the advance, dated no later than the operation: the subject of the supply that the parties agreed
/// on. A supplementary agreement that replaces exempt goods with taxed ones makes the new payment
/// taxed on its own date, before the shipment. Empty when there is no such invoice.
fn invoiced_goods(ctx: &PostingCtx<'_>, doc: &Document, deal: BuyerDeal) -> Result<RateLines> {
    if !acts_on(
        ctx,
        &doc.org,
        &vat::payment::ADVANCE_MOVE_CHANGES_SUBJECT,
        doc.date,
    )? {
        return Ok(RateLines::new());
    }
    let app = ctx.app();
    let mut last: Option<Document> = None;
    for kind in app.documents_with(Cap::InvoiceForPayment) {
        for invoice in
            ctx.documents_naming(&doc.org, deal.contract.into(), &kind, CONTRACT_FIELD)?
        {
            let to_buyer = crate::document::party::deal_party_id(app, &invoice)?
                == Some(deal.counterparty.id());
            if invoice.date <= doc.date
                && to_buyer
                && last.as_ref().is_none_or(|l| l.moment() <= invoice.moment())
            {
                last = Some(invoice);
            }
        }
    }
    match last {
        Some(invoice) => vat::payment::goods_lines(ctx, &invoice),
        None => Ok(RateLines::new()),
    }
}

/// The advance settles the debt of a supply under `deal`: the VAT inside the part of the debt.
fn settled_debt(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    deal: BuyerDeal,
    amount: Amount,
) -> Result<SideVat> {
    let debt = settlements::balance(ctx, deal.counterparty, deal.contract, Side::Customer)?;
    let vat = if regime(ctx, &doc.org, doc.date, deal)? == Regime::NoEvent {
        Amount::ZERO
    } else {
        debt.debt_vat_share(amount.min_of(debt.debt()))
    };
    Ok(SideVat {
        move_kind: Some(SETTLE),
        vat,
        first_event: Amount::ZERO,
    })
}

/// A part of an advance under an exempt supply.
fn exempt(gross: Amount) -> vat::payment::RatePart {
    vat::payment::RatePart {
        rate: vat::PaymentVatRate::Exempt.code().to_string(),
        gross,
        vat: Amount::ZERO,
    }
}

/// The entries of 643 / 641 and the events of the first event of the moves, into `set`.
pub fn post(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    effects: &[Effect],
    set: &mut MovementSet,
) -> Result<()> {
    if effects.is_empty() {
        return Ok(());
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let tax = liability::vat_tax_id(ctx)?;
    let advance_kind = balance_kind::kind_id(ctx, Kind643::Advance)?;
    for e in effects {
        let (a, b) = (e.from_deal, e.to_deal);
        let (a_party, b_party) = (a.counterparty.id(), b.counterparty.id());
        let (a_contract, b_contract) = (a.contract.id(), b.contract.id());
        if e.from.move_kind == Some(TRANSFER) {
            if e.vat_part.is_positive() && e.from_regime == Regime::WithVat {
                set.entry(
                    GlEntry::between(
                        crate::acc::TAX_LIABILITIES.account(),
                        crate::acc::TAX_LIABILITIES.account(),
                        e.vat_part,
                    )
                    .dr_subs(balance_kind::subs(b_party, b_contract, &advance_kind))
                    .cr_subs(balance_kind::subs(a_party, a_contract, &advance_kind))
                    .content(format!(
                        "ПДВ авансу, перенесеного на іншого покупця, {}",
                        doc.number
                    )),
                );
            }
            continue;
        }
        if e.from_regime == Regime::WithVat
            && let Some(entry) = balance_kind::transition(
                ctx,
                [Some(a_party.to_string()), Some(a_contract.to_string())],
                Kind643::Advance,
                Kind643::PendingAdjustment,
                e.vat_part,
                format!(
                    "ПДВ авансу, перенесеного на інший договір, чекає реєстрації розрахунку коригування (пп. 192.1.1 ПКУ), {}",
                    doc.number
                ),
            )?
        {
            set.entry(entry);
        }
        for p in &e.refunded {
            set.movement(
                VatEvent::out("PAYMENT")
                    .sign(-1)
                    .party(a_party, a_contract)
                    .amounts(p.gross, p.vat)
                    .rate(&rates, &p.rate)
                    .movement(),
            );
        }
        for p in &e.paid {
            set.movement(
                VatEvent::out("PAYMENT")
                    .party(b_party, b_contract)
                    .amounts(p.gross, p.vat)
                    .rate(&rates, &p.rate)
                    .movement(),
            );
        }
        let vat: Amount = e.paid.iter().map(|p| p.vat).sum();
        if let Some(entry) = liability::advance(
            balance_kind::subs(b_party, b_contract, &advance_kind),
            vat,
            tax.as_deref(),
            format!(
                "Податкові зобов'язання з ПДВ з авансу, перенесеного з іншого договору, {}",
                doc.number
            ),
        ) {
            set.entry(entry);
        }
    }
    Ok(())
}

/// A `settlements` movement of one side of a moved advance with the VAT it carries ([`SideVat`]):
/// `vatAmount`, the VAT of the first event it records and its kind of move.
pub fn stamp(mut m: crate::registers::RegMovement, v: SideVat) -> crate::registers::RegMovement {
    use crate::registers::ResValue;
    let vat_name = settlements::SettlementRecord::F.vat_amount.name();
    match m.values.iter_mut().find(|(n, _)| n == vat_name) {
        Some((_, value)) => *value = ResValue::Amount(v.vat),
        None => m
            .values
            .push((vat_name.to_string(), ResValue::Amount(v.vat))),
    }
    let mut attrs = match m.attrs.take() {
        Some(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    attrs.insert(
        settlements::FIRST_EVENT_VAT.into(),
        crate::platform::ledger::attrs::to_value(&settlements::FirstEventVat(v.first_event)),
    );
    if let Some(kind) = v.move_kind {
        attrs.insert(ADVANCE_MOVE.into(), kind.into());
    }
    m.attrs = Some(serde_json::Value::Object(attrs));
    m
}

/// The rate parts of `part` of the advance of `deal` before the operation, using the rates of the
/// advance as its first event records them (a refund adjusts the tax invoice on the advance by its
/// rates); the basic rate if none is known.
pub(super) fn refunded_by_rate(
    ctx: &dyn PostingReads,
    rates: &VatRates,
    doc: &Document,
    deal: BuyerDeal,
    part: Amount,
) -> Result<Vec<vat::payment::RatePart>> {
    let code = rates.standard()?.code().to_string();
    let lines = advance_lines(ctx, rates, doc, deal, &code)?;
    if lines.is_empty() {
        return Ok(vec![vat::payment::RatePart {
            vat: vat::math::in_gross(rates, part, &code),
            rate: code,
            gross: part,
        }]);
    }
    Ok(vat::payment::vat_by_rates(rates, &lines, part))
}

/// The advance of `deal` before the operation whose first event is an exempt supply.
fn exempt_advance(
    ctx: &dyn PostingReads,
    rates: &VatRates,
    doc: &Document,
    deal: BuyerDeal,
) -> Result<Amount> {
    let code = vat::PaymentVatRate::Exempt.code();
    Ok(advance_lines(ctx, rates, doc, deal, code)?
        .into_iter()
        .filter(|(rate, _)| rate == code)
        .map(|(_, open)| Amount::new(open))
        .sum())
}

/// The open advance of `deal` before the operation by rate; `rate` is the rate of the document that
/// asks.
fn advance_lines(
    ctx: &dyn PostingReads,
    rates: &VatRates,
    doc: &Document,
    deal: BuyerDeal,
    rate: &str,
) -> Result<RateLines> {
    let q = vat::payment::PaymentQuery {
        payment: doc,
        side: Side::Customer,
        counterparty: deal.counterparty.id(),
        contract: Some(deal.contract.id()),
        refund: true,
        before: MomentBound::Before(doc.moment()),
        rate,
        foreign_holder: false,
    };
    vat::payment::advance_lines(ctx, rates, &q, &deal.contract.id())
}

/// An advance that a document moves between two contracts of one counterparty
/// ([`move_buyer_advance`], [`move_supplier_advance`]).
#[derive(Debug)]
pub struct AdvanceMove<'a> {
    pub doc: &'a Document,
    pub from: &'a Deal,
    pub to: &'a Deal,
    pub amount: Amount,
    /// The content of the entry Дт 681 Кт 681.
    pub content: String,
}

/// Moves an advance of a buyer between two contracts as a row Дт 681 `from` Кт 681 `to` of «Ручна
/// операція» does (the module documentation): the entry, both `settlements` movements, the VAT on
/// 643 / 641 and the first events.
pub fn move_buyer_advance(
    ctx: &PostingCtx<'_>,
    accounts: &SettlementAccounts,
    mv: AdvanceMove<'_>,
    set: &mut MovementSet,
) -> Result<()> {
    let side = |deal: &Deal| ContractSide {
        side: Side::Customer,
        counterparty: deal.counterparty,
        contract: deal.contract,
        in_register: true,
    };
    let moves = [Move {
        line: 0,
        from: side(mv.from),
        to: side(mv.to),
        into_debt: false,
        amount: mv.amount,
    }];
    let effects = effects(ctx, mv.doc, &moves)?;
    let (entry, [from, to]) = transfer(
        accounts,
        &Transfer {
            side: Side::Customer,
            moved: Moved::Advance,
            from: mv.from,
            to: mv.to,
            amount: mv.amount,
            vat: Amount::ZERO,
        },
        mv.content,
    );
    set.entry(entry);
    for e in &effects {
        set.movement(stamp(from.clone(), e.from));
        set.movement(stamp(to.clone(), e.to));
    }
    post(ctx, mv.doc, &effects, set)
}

/// Moves our advance to a supplier between two of its contracts, the mirror of
/// [`move_buyer_advance`] (the temporary decision of the module documentation, the buyer's side):
/// Дт 371 `to` Кт 371 `from`, a refund of the prepayment under `from` and a new payment under `to`
/// on the date of the document. The document books no VAT entry. The credit under `from` falls in
/// the month of the document by the mechanism of a refunded prepayment (п. 192.1 ПКУ; the
/// registered adjustment, otherwise line 15 of the return), and the credit under `to` comes with
/// its registered tax invoice (п. 198.6 ПКУ).
pub fn move_supplier_advance(
    ctx: &PostingCtx<'_>,
    accounts: &SettlementAccounts,
    mv: AdvanceMove<'_>,
    set: &mut MovementSet,
) -> Result<()> {
    let rates = VatRates::on(ctx, mv.doc.date)?;
    let (refunded, paid) = supplier_parts(ctx, &rates, &mv)?;
    let (entry, [from, to]) = transfer(
        accounts,
        &Transfer {
            side: Side::Supplier,
            moved: Moved::Advance,
            from: mv.from,
            to: mv.to,
            amount: mv.amount,
            vat: Amount::ZERO,
        },
        mv.content,
    );
    set.entry(entry);
    for (movement, deal, parts, sign) in [(from, mv.from, &refunded, -1), (to, mv.to, &paid, 1)] {
        let vat = parts.iter().map(|p| p.vat).sum();
        set.movement(stamp(
            movement,
            SideVat {
                move_kind: None,
                vat,
                first_event: vat,
            },
        ));
        for m in payment_events(&rates, SupplierDeal::of(deal), parts, sign) {
            set.movement(m);
        }
    }
    Ok(())
}

/// The parts by rate of an advance to a supplier refunded under the contract it leaves and paid
/// under the one that takes it.
fn supplier_parts(
    ctx: &PostingCtx<'_>,
    rates: &VatRates,
    mv: &AdvanceMove<'_>,
) -> Result<(Vec<vat::payment::RatePart>, Vec<vat::payment::RatePart>)> {
    let (from, to) = (SupplierDeal::of(mv.from), SupplierDeal::of(mv.to));
    let refunded = refunded_parts(ctx, rates, mv.doc, from, mv.amount)?;
    let paid = if !pays_first_event(ctx, mv.doc, to)? {
        Vec::new()
    } else if refunded.is_empty() {
        standard_part(rates, mv.amount)?
    } else {
        refunded.clone()
    };
    Ok((refunded, paid))
}

/// A contract with a supplier whose advance moves.
#[derive(Debug, Clone, Copy)]
struct SupplierDeal {
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
}

impl SupplierDeal {
    fn of(deal: &Deal) -> Self {
        SupplierDeal {
            counterparty: Ref::new(deal.counterparty),
            contract: Ref::new(deal.contract),
        }
    }
}

/// Whether money paid to the supplier under the contract is a first event of the tax credit on the
/// date of the document: not when the supplier or the organization is not a VAT payer or the
/// contract is exempt.
fn pays_first_event(ctx: &PostingCtx<'_>, doc: &Document, deal: SupplierDeal) -> Result<bool> {
    let direction = vat::payment::payment_direction(
        ctx,
        &doc.org,
        doc.date,
        Side::Supplier,
        deal.counterparty,
        deal.contract,
    )?;
    Ok(direction.is_some()
        && !contract_vat_mode(ctx, &deal.contract.id())?.is_some_and(|m| m.is_exempt()))
}

/// The whole amount at the standard rate.
fn standard_part(rates: &VatRates, amount: Amount) -> Result<Vec<vat::payment::RatePart>> {
    let rate = rates.standard()?.code().to_string();
    Ok(vec![vat::payment::RatePart {
        vat: vat::math::in_gross(rates, amount, &rate),
        rate,
        gross: amount,
    }])
}

/// The parts by rate of an advance `amount` refunded by a supplier under a contract; none where a
/// payment is no first event of the tax credit.
fn refunded_parts(
    ctx: &PostingCtx<'_>,
    rates: &VatRates,
    doc: &Document,
    deal: SupplierDeal,
    amount: Amount,
) -> Result<Vec<vat::payment::RatePart>> {
    if !pays_first_event(ctx, doc, deal)? {
        return Ok(Vec::new());
    }
    let code = rates.standard()?.code().to_string();
    let q = vat::payment::PaymentQuery {
        payment: doc,
        side: Side::Supplier,
        counterparty: deal.counterparty.id(),
        contract: Some(deal.contract.id()),
        refund: true,
        before: MomentBound::Before(doc.moment()),
        rate: &code,
        foreign_holder: false,
    };
    let lines = vat::payment::advance_lines(ctx, rates, &q, &deal.contract.id())?;
    if lines.is_empty() {
        standard_part(rates, amount)
    } else {
        Ok(vat::payment::vat_by_rates(rates, &lines, amount))
    }
}

/// The tax credit of our advance `amount` to a supplier that will never meet a supply (a bad debt
/// written off, Дт 944 Кт 371): the first event of the prepayment is taken back as by its refund,
/// so the credit falls by the option of the policy for a refunded prepayment (п. 192.1, 198.5 ПКУ;
/// the calculator `vat.line15`). Returns `movement` of `settlements` with its VAT and the events.
pub fn supplier_advance_lost(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    amount: Amount,
    movement: crate::registers::RegMovement,
) -> Result<Vec<crate::registers::RegMovement>> {
    let rates = VatRates::on(ctx, doc.date)?;
    let deal = SupplierDeal {
        counterparty,
        contract,
    };
    let parts = refunded_parts(ctx, &rates, doc, deal, amount)?;
    if parts.is_empty() {
        return Ok(vec![movement]);
    }
    let vat = parts.iter().map(|p| p.vat).sum();
    let mut out = vec![stamp(
        movement,
        SideVat {
            move_kind: None,
            vat,
            first_event: vat,
        },
    )];
    out.extend(payment_events(&rates, deal, &parts, -1));
    Ok(out)
}

/// The first events of a payment to a supplier (`sign` 1) or of its refund (−1), by rate.
fn payment_events(
    rates: &VatRates,
    deal: SupplierDeal,
    parts: &[vat::payment::RatePart],
    sign: i8,
) -> Vec<crate::registers::RegMovement> {
    parts
        .iter()
        .map(|p| {
            VatEvent::credit("PAYMENT")
                .sign(sign)
                .party(deal.counterparty.id(), deal.contract.id())
                .amounts(p.gross, p.vat)
                .rate(rates, &p.rate)
                .movement()
        })
        .collect()
}

/// The warning of a document that moves an advance `amount` of a buyer between two of its contracts
/// ([`same_buyer_warning`] of a row of «Ручна операція»).
pub fn advance_moved_text(
    ctx: &dyn BoundedReads,
    doc: &Document,
    from: &Deal,
    to: &Deal,
    amount: Amount,
) -> Result<Option<String>> {
    let deal = |d: &Deal| BuyerDeal {
        counterparty: Ref::new(d.counterparty),
        contract: Ref::new(d.contract),
    };
    let text = moved_text(ctx, &doc.org, doc.date, deal(from), deal(to), amount)?;
    Ok(text.map(|t| format!("За цим документом {t}")))
}

/// Marks a `settlements` movement of a debt that passes between two contracts of one counterparty
/// ([`crate::caps::Cap::BalanceMove`]): the first event of the supply moves with the debt, so the
/// payment under the new contract settles it and is no advance.
pub fn moved_with_first_event(
    mut m: crate::registers::RegMovement,
) -> crate::registers::RegMovement {
    let mut attrs = match m.attrs.take() {
        Some(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    };
    attrs.insert(ADVANCE_MOVE.into(), TRANSFER.into());
    m.attrs = Some(serde_json::Value::Object(attrs));
    m
}
