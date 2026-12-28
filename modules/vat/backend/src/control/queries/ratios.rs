//! VAT control ratios by contract: issued tax invoices and decreasing adjustments against the first
//! event, the balance of 643 against the VAT of advances and of documents awaiting registration,
//! the tax credit at risk and the expected supplier adjustments.

mod build;
mod currency;

pub use build::compute;

use std::collections::BTreeMap;
use std::rc::Rc;

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;

use crate::domain::dates::DATA_START;
use crate::domain::text::contract_label;
use crate::invoices::documents::rows::InvoiceTotals;
use crate::invoices::documents::tax_adjustment::TaxAdjustmentHeader;
use crate::invoices::documents::tax_invoice::TaxInvoiceHeader;
use crate::invoices::documents::{
    TAX_ADJUSTMENT, TAX_INVOICE, adjusts_reverse_charge, decrease_registered_on,
    decreases_by_registration, invoice_basis, registered_incoming, registered_without_vat,
};
use crate::invoices::queries::first_event::{
    self, ContractKey, Direction, EventKind, MisplacedReturns,
};
use crate::invoices::registers::erpn::{self, Submitted};
use crate::model::reasons::ReasonType;
use crate::registers::vat_invoices::{InvoiceBasis, InvoiceDirection, REGISTER, VatInvoiceRecord};
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::{Kind643, liability};

/// A decrease of the first event of a contract (a return of goods, a refund of a payment, a lower
/// price), dated through the end of a period, that the decreasing adjustments drawn up through that
/// day do not cover in full. Until its adjustment is drawn up and registered, the liabilities are
/// not decreased (ПКУ пп. 192.1.1, останній абзац), so its VAT stays on the debit of 643.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenDecrease {
    pub date: NaiveDate,
    /// What decreased, in words of a message: «повернення товарів», «повернення оплати» …
    pub what: &'static str,
    /// The decrease of the cover (gross) and its VAT.
    pub gross: Amount,
    pub vat: Amount,
    /// The adjustment that a return under a contract in a foreign currency calls for, at the rate of
    /// the tax invoice, and the kopecks of its rounding (`ratios::currency`). `None` for a decrease
    /// in hryvnias, whose adjustment is for `gross`.
    pub at_invoice_rate: Option<(Amount, Amount)>,
    /// The part of `gross` and of `vat` that no decreasing adjustment covers.
    pub open: Amount,
    pub open_vat: Amount,
    /// Whether the adjustment can no longer be registered at the end of the period: 1095 days have
    /// passed (п. 192.1 абз. 2 ПКУ) since the latest tax invoice of the contract's first event
    /// dated through the decrease, which is the one the adjustment would correct first
    /// (`generator::lookup::decrease_order`).
    pub expired: bool,
}

/// Control figures of one contract for a period.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContractControl {
    pub key: ContractKey,
    /// Net shipments (minus returns) and net payments of the period.
    pub shipments: Amount,
    pub payments: Amount,
    /// First-event increases of the period (tax invoices required).
    pub required: Amount,
    /// First-event decreases of the period (decreasing adjustments required).
    pub required_decrease: Amount,
    /// Issued first-event tax invoices and increasing adjustments of the period (gross).
    pub issued: Amount,
    /// Decreasing adjustments of the period (gross).
    pub decreased: Amount,
    /// Balance of 643 (Dt − Ct) at the end of the period.
    pub vat643: Amount,
    /// VAT of decreasing adjustments drawn up through the end of the period and not registered
    /// in ЄРПН by then: it stays on Dt 643 until the registration.
    pub awaiting_buyer: Amount,
    /// VAT of unregistered decreasing adjustments whose term has passed (1095 days from the tax
    /// invoice, п. 192.1 ПКУ). They can no longer decrease the liabilities, and the balance of 643
    /// they left is written off Дт 949 Кт 643 by a manual operation. Not in `expected643`.
    pub expired_decrease: Amount,
    /// The decreases of the first event through the end of the period that no decreasing
    /// adjustment drawn up through that day covers ([`OpenDecrease`]), in their order.
    pub open_decreases: Vec<OpenDecrease>,
    /// VAT of the [`Self::open_decreases`] whose adjustment can still be registered: the decrease
    /// of the liabilities waits for its adjustment on the debit of 643 (ПКУ пп. 192.1.1, останній
    /// абзац). Included in `expected643`; the VAT of those past the term of registration goes to
    /// `expired_decrease`.
    pub uncovered_decrease: Amount,
    /// VAT of the decreases of the price that wait for the settlement at the new price: their
    /// adjustment is dated with the last payment (the policy `vat.priceDecreaseAdjustmentDate`),
    /// and until then the decrease waits on the debit of 643 like any other. The first event keeps
    /// the old price, so `expected643` includes it already.
    pub awaiting_settlement: Amount,
    /// Decreasing adjustments drawn up through the end of the period in excess of all the decreases
    /// of the first event through that day (gross): adjustments that no decrease calls for.
    pub excess_decreased: Amount,
    /// The first event through the end of the period: what the tax invoices less the decreasing
    /// adjustments should come to (gross).
    pub first_event: Amount,
    /// The returns through the end of the period recorded on a deal that shipped nothing: they
    /// lowered no first event, so [`Self::required_decrease`] and [`Self::open_decreases`] do not
    /// have them ([`first_event::misplaced_returns`]).
    pub misplaced_returns: Option<MisplacedReturns>,
    /// VAT of tax invoices of type 14 dated through the end of the period and not registered in
    /// ЄРПН by then: Dt 643 waits for the credit entry Dt 644 Ct 643 of the registration
    /// (п. 208.2, 198.2, 198.6 ПКУ).
    pub awaiting_registration: Amount,
    /// Compensating liabilities (пп. «а» п. 198.5, ст. 199 ПКУ) posted through the end of the
    /// period and not yet covered by a consolidated tax invoice of type 08. They are shown in the
    /// report; they have been on 641 since the event (Dt 949 Ct 641) and do not touch 643.
    pub compensating: Amount,
    /// VAT that a module accounts for on the debit of 643 at the end of the period
    /// (`module_sdk_ledger::ports::VatLiabilityExplainer`): the liabilities of the first event of a
    /// supply whose revenue is not recognized yet, such as goods still at a commission agent.
    pub explained: Amount,
    /// Expected balance of 643: VAT of unclosed advances + `uncovered_decrease` +
    /// `awaiting_buyer` + `awaiting_registration` + `explained` (− `compensating` only under the
    /// scheme «через податкову накладну», `module_sdk_ledger::vat::liability::pending_on_643`).
    pub expected643: Amount,
    /// The balance of 643 at the end of the period by «Вид залишку ПДВ», indexed
    /// by `Kind643::index`: «ПДВ авансу», «зменшення, що чекає реєстрації РК», «товари в
    /// комісіонера», «не визначено» (a side without a kind is counted here too).
    pub vat643_kinds: [Amount; 4],
    /// What each kind is expected to be ([`Self::expected_kinds`], filled by [`compute`]).
    pub expected643_kinds: [Amount; 4],
}

impl ContractControl {
    pub fn issue_difference(&self) -> Amount {
        self.required - self.issued
    }

    pub fn decrease_difference(&self) -> Amount {
        self.required_decrease - self.decreased
    }

    /// The part of [`Self::open_decreases`] whose adjustment can still be registered (gross).
    pub fn open_decrease(&self) -> Amount {
        self.open_decreases
            .iter()
            .filter(|d| !d.expired)
            .map(|d| d.open)
            .sum()
    }

    /// The decreases that the misplaced returns would make and no adjustment covers: an adjustment
    /// drawn up by hand is not in excess of them (gross).
    pub fn misplaced_decrease(&self) -> Amount {
        match &self.misplaced_returns {
            Some(m) => (m.decrease - self.excess_decreased).max_of(Amount::ZERO),
            None => Amount::ZERO,
        }
    }

    /// The adjustments above the decreases of the first event, those of the misplaced returns
    /// included (gross).
    pub fn undue_decreased(&self) -> Amount {
        match &self.misplaced_returns {
            Some(m) => (self.excess_decreased - m.decrease).max_of(Amount::ZERO),
            None => self.excess_decreased,
        }
    }

    pub fn balance_difference(&self) -> Amount {
        self.vat643 - self.expected643
    }

    /// The expected balance of every kind of 643. «ПДВ авансу»: the VAT of the advances not closed
    /// (the rest of [`Self::expected643`]). «зменшення»: the decreases no adjustment is drawn up
    /// for (`uncovered_decrease`), those waiting for the settlement (`awaiting_settlement`) and the
    /// adjustments waiting for their registration (`awaiting_buyer`).
    /// «товари в комісіонера»: what a module explains (`explained`). «не визначено»: only what the
    /// switched-off scheme «через податкову накладну» keeps on 643 (the tax invoices of type 14
    /// awaiting registration, less the compensating liabilities waiting for the consolidated tax
    /// invoice). The sum is [`Self::expected643`].
    pub fn expected_kinds(&self) -> [Amount; 4] {
        let type14 = if module_sdk_ledger::vat::liability::reverse_charge_on_644() {
            Amount::ZERO
        } else {
            self.awaiting_registration
        };
        let compensating = if module_sdk_ledger::vat::liability::pending_on_643() {
            self.compensating
        } else {
            Amount::ZERO
        };
        let pending = self.uncovered_decrease + self.awaiting_settlement + self.awaiting_buyer;
        let undefined = type14 - compensating;
        let advance = self.expected643 - pending - self.explained - undefined;
        [advance, pending, self.explained, undefined]
    }

    /// The kinds whose balance differs from the expected one, in the order of the catalog.
    pub fn kind_differences(&self) -> Vec<(Kind643, Amount)> {
        Kind643::ALL
            .into_iter()
            .map(|k| {
                (
                    k,
                    self.vat643_kinds[k.index()] - self.expected643_kinds[k.index()],
                )
            })
            .filter(|(_, d)| !d.is_zero())
            .collect()
    }

    pub fn is_ok(&self) -> bool {
        self.issue_difference().is_zero()
            && self.decrease_difference().is_zero()
            && self.misplaced_decrease().is_zero()
            && self.balance_difference().is_zero()
            && self.kind_differences().is_empty()
    }
}

/// The contract of an issued tax invoice or adjustment (the fields `counterparty` and
/// `contract`, the same in both headers).
fn deal_key(d: &Document) -> Result<ContractKey> {
    let f = TaxInvoiceHeader::F;
    Ok(ContractKey {
        counterparty: d.header.read(f.counterparty)?.map(|r| r.id()),
        contract: d.header.read(f.contract)?.map(|r| r.id()),
    })
}

/// The VAT total of a tax invoice or an adjustment.
fn vat_of(d: &Document) -> Result<Amount> {
    d.totals.read_or_default(InvoiceTotals::F.vat)
}

/// The reason type of a tax invoice (`None` if blank; a stored code that is not in the list is an
/// error naming the field).
fn reason_of(d: &Document) -> Result<Option<ReasonType>> {
    d.header.read(TaxInvoiceHeader::F.reason_type)
}

/// Whether an adjustment increases the liabilities
/// ([`crate::invoices::documents::tax_adjustment::effect`]). A blank kind is a decrease (`effect`);
/// a kind that is not in the list is an error.
fn is_increase(d: &Document) -> Result<bool> {
    crate::invoices::documents::tax_adjustment::is_increase(d)
}

/// The posted tax invoices and adjustments of one organization, read once for a pass that queries
/// the functions below for many months ([`PostedHeads::enter`]).
struct Posted {
    org: Id,
    through: NaiveDate,
    docs: Vec<Rc<Document>>,
}

thread_local! {
    static POSTED: std::cell::RefCell<Option<Rc<Posted>>> =
        const { std::cell::RefCell::new(None) };
}

/// The scope of a pass that computes the control for many months of one organization. «ПН не
/// складено» calls [`compute`] for every month of three years, and each call would read the tax
/// invoices and the adjustments from the start five times. So they are read once, through the last
/// day of the pass, and [`posted`] through an earlier day takes its part of them, in the same
/// order. Nothing outlives the scope (no cache of results); the first scope of a thread owns it, a
/// nested one changes nothing.
pub(crate) struct PostedHeads {
    owner: bool,
}

impl PostedHeads {
    /// Reads the posted tax invoices and adjustments of `org` dated through `through`.
    pub(crate) fn enter(ctx: &ReadCtx<'_>, org: &Id, through: NaiveDate) -> Result<PostedHeads> {
        if POSTED.with(|p| p.borrow().is_some()) {
            return Ok(PostedHeads { owner: false });
        }
        let docs = read_posted(ctx, org, &[TAX_INVOICE, TAX_ADJUSTMENT], through)?
            .into_iter()
            .map(Rc::new)
            .collect();
        let posted = Posted {
            org: *org,
            through,
            docs,
        };
        POSTED.with(|p| *p.borrow_mut() = Some(Rc::new(posted)));
        Ok(PostedHeads { owner: true })
    }
}

impl Drop for PostedHeads {
    fn drop(&mut self) {
        if self.owner {
            POSTED.with(|p| *p.borrow_mut() = None);
        }
    }
}

/// The posted documents of `types` of `org` dated through `end` and not marked for deletion, with
/// their headers and totals only, because every rule here reads the reason, the kind, the contract
/// and the VAT of the totals, never a row. Taken from the scope of [`PostedHeads`] when it holds
/// them.
fn posted(
    ctx: &ReadCtx<'_>,
    org: &Id,
    types: &[&str],
    end: NaiveDate,
) -> Result<Vec<Rc<Document>>> {
    let held = POSTED.with(|p| p.borrow().clone());
    if let Some(held) = held.filter(|h| h.org == *org && end <= h.through) {
        return Ok(held
            .docs
            .iter()
            .filter(|d| d.date <= end && types.contains(&d.doc_type.as_str()))
            .cloned()
            .collect());
    }
    Ok(read_posted(ctx, org, types, end)?
        .into_iter()
        .map(Rc::new)
        .collect())
}

/// [`posted`] read by a statement, by date and number in the day.
fn read_posted(
    ctx: &ReadCtx<'_>,
    org: &Id,
    types: &[&str],
    end: NaiveDate,
) -> Result<Vec<Document>> {
    ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(types.iter().map(|t| (*t).to_string()).collect()),
        to: Some(end),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })
}

/// VAT of the posted consolidated tax invoices of types 08 and 09 (the compensating liabilities
/// of п. 198.5 ПКУ and ст. 199 ПКУ) dated through `end`, with their adjustments (an increase on its
/// date, a decrease once registered by `end`), by contract.
pub fn consolidated_issued(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let docs = posted(ctx, org, &[TAX_INVOICE, TAX_ADJUSTMENT], end)?;
    let consolidated = |d: &Document| -> Result<bool> {
        Ok(matches!(
            reason_of(d)?,
            Some(ReasonType::NotObjectSupplies | ReasonType::ExemptSupplies)
        ))
    };
    let mut out: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for d in docs {
        let vat = if d.doc_type == TAX_INVOICE {
            if !consolidated(&d)? {
                continue;
            }
            vat_of(&d)?
        } else {
            let Some(ti) = d.header.read(TaxAdjustmentHeader::F.tax_invoice)? else {
                continue;
            };
            let of_consolidated = match ctx.document_opt(&ti.id())? {
                Some(t) => consolidated(&t)?,
                None => false,
            };
            if !of_consolidated {
                continue;
            }
            if is_increase(&d)? {
                vat_of(&d)?
            } else if decrease_registered_on(ctx, &d)?.is_some_and(|on| on <= end) {
                -vat_of(&d)?
            } else {
                continue;
            }
        };
        let key = deal_key(&d)?;
        *out.entry(key).or_default() += vat;
    }
    Ok(out)
}

/// What is drawn up for the first event of a contract, registered or not (gross).
#[derive(Debug, Clone, Copy, Default)]
struct Invoiced {
    /// The tax invoices and the increasing adjustments.
    issued: Amount,
    /// The decreasing adjustments: they cover the decreases of the first event.
    decreased: Amount,
}

impl Invoiced {
    /// The part of the adjustments that no decrease calls for, when the first event never fell. An
    /// adjustment to an invoice drawn up twice or for too much brings the invoices down to the
    /// first event, so it is not in excess. While the invoices are short of the first event, one
    /// of them is not drawn up yet, and what an adjustment answers cannot be told: nothing.
    fn undue(self, first_event: Amount) -> Amount {
        let surplus = self.issued - first_event;
        // A kopeck is the rounding of the net and the VAT of the rows.
        let tolerance = crate::domain::rows::tolerance();
        if surplus < -tolerance {
            return Amount::ZERO;
        }
        let undue = self.decreased - surplus.max_of(Amount::ZERO);
        if undue > tolerance {
            undue
        } else {
            Amount::ZERO
        }
    }
}

/// The posted decreasing adjustments of the first event of a contract dated in `period`, by date.
pub fn decreasing_documents(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: ContractKey,
    period: Period,
) -> Result<Vec<Id>> {
    let mut out = Vec::new();
    for d in posted(ctx, org, &[TAX_ADJUSTMENT], period.last_day())? {
        if period.contains(d.date) && deal_key(&d)? == key && !is_increase(&d)? {
            out.push(d.id);
        }
    }
    Ok(out)
}

/// What is drawn up for the first event through `end`, by contract: the `OUT` movements of
/// `vat.invoices` with the bases shipment and payment.
fn invoiced_through(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Invoiced>> {
    let v = VatInvoiceRecord::F;
    let mut out: BTreeMap<ContractKey, Invoiced> = BTreeMap::new();
    for r in ctx.turnovers(
        REGISTER,
        org,
        DATA_START,
        end,
        &DimFilter::new()
            .dim(v.direction, &InvoiceDirection::Out)
            .is_in(
                v.basis.name(),
                [InvoiceBasis::Shipment.code(), InvoiceBasis::Payment.code()],
            ),
        &[v.counterparty.name(), v.contract.name()],
        Periodicity::None,
    )? {
        let key = ContractKey::stored(r.dim(v.counterparty.name()), r.dim(v.contract.name()))?;
        let sums = out.entry(key).or_default();
        sums.issued += r.receipt.amount(v.base.name())? + r.receipt.amount(v.vat.name())?;
        sums.decreased += r.expense.amount(v.base.name())? + r.expense.amount(v.vat.name())?;
    }
    Ok(out)
}

/// Dates of the posted tax invoices of the first event (shipment and payment bases) dated through
/// `end`, by contract.
fn first_event_invoice_dates(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Vec<NaiveDate>>> {
    let docs = posted(ctx, org, &[TAX_INVOICE], end)?;
    let mut out: BTreeMap<ContractKey, Vec<NaiveDate>> = BTreeMap::new();
    for d in docs {
        if !matches!(
            invoice_basis(&d)?,
            InvoiceBasis::Shipment | InvoiceBasis::Payment
        ) {
            continue;
        }
        out.entry(deal_key(&d)?).or_default().push(d.date);
    }
    Ok(out)
}

/// Whether a decreasing adjustment can no longer be registered on `end`: its last day of
/// registration (1095 days from the tax invoice it adjusts, п. 192.1 абз. 2 ПКУ)
/// has passed.
fn past_registration_term(ctx: &ReadCtx<'_>, d: &Document, end: NaiveDate) -> Result<bool> {
    Ok(crate::invoices::registers::erpn::simulator::final_registration_day(ctx, d)?.0 < end)
}

/// VAT of posted decreasing adjustments dated through `end`, not registered by then and past
/// their term of registration ([`past_registration_term`]), by contract.
pub fn expired_decreases(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let docs = posted(ctx, org, &[TAX_ADJUSTMENT], end)?;
    let mut out: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for d in docs {
        if is_increase(&d)?
            || decrease_registered_on(ctx, &d)?.is_some_and(|on| on <= end)
            || !past_registration_term(ctx, &d, end)?
        {
            continue;
        }
        let key = deal_key(&d)?;
        *out.entry(key).or_default() += vat_of(&d)?;
    }
    Ok(out)
}

/// VAT of posted decreasing adjustments dated through `end` and not registered in ЄРПН by the end
/// of that day, by contract: the decrease waits on the debit of 643 until the registration, which
/// books Дт 641 Кт 643 ([`decreases_by_registration`], пп. 192.1.1 ПКУ, останній абзац). Whoever
/// registers it: the buyer, or the supplier for a buyer that is not a VAT payer (a return to a
/// shop). The document that decreased the liabilities by itself (the annual recalculation of the
/// share, a red storno Дт 949 Кт 641) leaves nothing on 643. The decrease of an adjustment to a tax
/// invoice of type 14 waits on 644.
pub fn awaiting_buyer(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let docs = posted(ctx, org, &[TAX_ADJUSTMENT], end)?;
    let mut out: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for d in docs {
        if !decreases_by_registration(ctx, &d)?
            || (liability::reverse_charge_on_644() && adjusts_reverse_charge(ctx, &d)?)
        {
            continue;
        }
        if decrease_registered_on(ctx, &d)?.is_some_and(|on| on <= end) {
            continue;
        }
        if past_registration_term(ctx, &d, end)? {
            continue;
        }
        let key = deal_key(&d)?;
        *out.entry(key).or_default() += vat_of(&d)?;
    }
    Ok(out)
}

/// VAT of posted tax invoices of type 14 (services of a nonresident) dated through `end` and not
/// registered in ЄРПН by the end of that day, by contract. Their liability is booked from the date
/// of the invoice (п. 208.2 ПКУ) and the tax credit only on registration (п. 198.2, 198.6 ПКУ).
/// Until then the VAT waits on the debit of 644
/// (`module_sdk_ledger::vat::liability::reverse_charge_on_644`; on 643 in the scheme «через
/// податкову накладну»), which is a legal balance, not a mismatch.
pub fn awaiting_registration(
    ctx: &ReadCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let docs = posted(ctx, org, &[TAX_INVOICE], end)?;
    let mut out: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for d in docs {
        if reason_of(&d)? != Some(ReasonType::NonresidentServices) {
            continue;
        }
        let registered =
            erpn::submission_in(ctx, &d.org, module_sdk_ledger::typed::AnyDocRef(d.id))?
                .filter(|r| r.status == Submitted::Registered)
                .and_then(|r| r.registered_at);
        if registered.is_some_and(|on| on <= end) {
            continue;
        }
        let key = deal_key(&d)?;
        *out.entry(key).or_default() += vat_of(&d)?;
    }
    Ok(out)
}

/// Whether purchases from a counterparty give a tax credit through incoming tax invoices, that is,
/// whether the supplier is a resident VAT payer. Imports (their credit comes from the customs
/// declaration) and purchases from non-payers have no ПН.
fn issues_tax_invoices(
    ctx: &ReadCtx<'_>,
    counterparty: Option<Id>,
    period: Period,
) -> Result<bool> {
    let Some(cp) = counterparty else {
        return Ok(false);
    };
    let Some(item) = ctx.catalog_item_opt(&cp)? else {
        return Ok(false);
    };
    // A VAT payer in the period (dated card data): registered or annulled within it still issues
    // the tax invoices of its days as a payer.
    Ok(
        module_sdk_ledger::vat::counterparty_vat_payer_on(&item.data, period.first_day())?
            || module_sdk_ledger::vat::counterparty_vat_payer_on(&item.data, period.last_day())?,
    )
}

/// The purchases of a contract against the tax invoices of its supplier at the end of a period, with
/// VAT.
struct PurchaseBalance {
    key: ContractKey,
    /// The first event of the purchases.
    cover: Amount,
    /// The part of `cover` that the opening balances entered: its tax invoices were registered
    /// before the books of the program (ПКУ п. 198.2, 198.6; [`first_event::is_opening`]).
    opening: Amount,
    /// The purchases without VAT that no tax invoice covers: they bear no tax credit.
    untaxed: Amount,
    /// The net registered incoming tax invoices and adjustments.
    registered: Amount,
}

/// The purchases of a contract at the rates without VAT, less their returns, that the supplier's
/// tax invoices at those rates do not cover. The opening balances are left out.
fn untaxed_without_invoice(
    ctx: &ReadCtx<'_>,
    org: &Id,
    key: ContractKey,
    events: &[first_event::Event],
    end: MomentBound,
) -> Result<Amount> {
    let mut bought = Amount::ZERO;
    for e in events {
        let supply = matches!(e.kind, EventKind::Shipment | EventKind::Return);
        let untaxed = e.vat.is_zero() && e.percent.is_none_or(|p| p.is_zero());
        if supply && untaxed && !first_event::is_opening_recorder(ctx, &e.recorder)? {
            bought += e.gross;
        }
    }
    if !bought.is_positive() {
        return Ok(Amount::ZERO);
    }
    let invoiced = registered_without_vat(ctx, org, key, end)?;
    Ok((bought - invoiced).max_of(Amount::ZERO))
}

/// Purchase contracts that should have tax invoices, at the end of a period. Contracts with suppliers that issue no ПН and contracts
/// without VAT in their events are skipped.
fn purchase_balances(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<PurchaseBalance>> {
    let end = MomentBound::end_of_day(period.last_day());
    let mut out = Vec::new();
    for (key, events) in first_event::load(ctx, org, Direction::In, end, None)? {
        if events.iter().all(|e| e.vat.is_zero())
            || !issues_tax_invoices(ctx, key.counterparty, period)?
        {
            continue;
        }
        let untaxed = untaxed_without_invoice(ctx, org, key, &events, end)?;
        let steps = first_event::walk(events);
        out.push(PurchaseBalance {
            key,
            cover: first_event::final_cover(&steps),
            opening: first_event::opening_rises(ctx, &steps, None)?,
            untaxed,
            registered: registered_incoming(ctx, org, key, end, None)?,
        });
    }
    Ok(out)
}

/// Purchases: a first event without registered incoming tax invoices at the end of a period, as
/// `(contract, cover, registered)`. The first event of the opening balances needs no tax invoice in
/// the program and is left out of `cover`, as on the sales side (`vat.invoices_cover_first_event`);
/// so are the purchases without VAT, which bear no credit.
pub fn credit_at_risk(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<(ContractKey, Amount, Amount)>> {
    Ok(purchase_balances(ctx, org, period)?
        .into_iter()
        .map(|b| {
            let cover = (b.cover - b.opening - b.untaxed).max_of(Amount::ZERO);
            (b.key, cover, b.registered)
        })
        .filter(|(_, cover, registered)| cover > registered)
        .collect())
}

/// Purchases: registered tax credit above the first event at the end of a period, as
/// `(contract, cover, registered)`. It comes from a return to the supplier or a refund of a
/// prepayment without the supplier's decreasing adjustment.
pub fn adjustment_expected(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<(ContractKey, Amount, Amount)>> {
    // Takes the whole cover, including that of the opening balances: an incoming tax invoice
    // entered for an opening debt is not an excess (the excess of the sales side is measured the
    // same way).
    Ok(purchase_balances(ctx, org, period)?
        .into_iter()
        .map(|b| (b.key, b.cover, b.registered))
        .filter(|(_, cover, registered)| registered > cover)
        .collect())
}

/// A human-readable name of a contract key: `ТОВ «Альфа-Маркет», договір поставки № П-1`. The
/// counterparty's name is printed as it is (`ТОВ «Альфа-Маркет»`, `ФОП Коваленко Ірина Василівна`),
/// without a second pair of quotes. A contract named «Договір …» is printed as it is (with a
/// lower-case first letter after the comma), any other contract name as `договір «…»`.
pub fn key_label(ctx: &dyn PostingReads, key: ContractKey) -> Result<String> {
    let cp = match key.counterparty {
        Some(c) => ctx.repr(&c.to_string())?.trim().to_string(),
        None => "без контрагента".to_string(),
    };
    Ok(match key.contract {
        Some(c) => format!("{cp}, {}", contract_label(&ctx.repr(&c.to_string())?)),
        None => format!("{cp} (без договору)"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(n: i64) -> Amount {
        Amount::from_int(n)
    }

    #[test]
    fn undue_is_what_takes_the_invoices_below_the_first_event() {
        let undue = |issued: i64, decreased: i64, first_event: i64| {
            Invoiced {
                issued: a(issued),
                decreased: a(decreased),
            }
            .undue(a(first_event))
        };
        assert_eq!(undue(1200, 240, 1200), a(240));
        // An invoice drawn up twice, its adjustment brings the invoices to the first event.
        assert_eq!(undue(1200, 600, 600), Amount::ZERO);
        // Half of the adjustment answers the invoice drawn up for too much.
        assert_eq!(undue(1300, 200, 1200), a(100));
        // An invoice is not drawn up yet: the adjustment may answer one drawn up twice.
        assert_eq!(undue(1200, 600, 1800), Amount::ZERO);
    }
}
