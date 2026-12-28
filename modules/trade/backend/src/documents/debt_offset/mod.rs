//! «Взаємозалік заборгованостей» (`trade.debt_offset`) with its print form «Акт взаємозаліку».

mod currency;
mod fx_warning;
mod invariants;
pub mod model;

pub mod print {
    pub mod offset_act;
    pub mod offset_notice;
}

use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::document::{BookedOn, Phase};
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::settlements::register;

use super::codes::{DEBT_OFFSET, PURCHASE_RECEIPT, SALES_INVOICE};
use super::common::party_change::balance_before;
use super::common::{Balance, Deal, Side, collect, load_deal};
use super::purchase_receipt::PurchaseReceipt;
use super::sales_invoice::SalesInvoice;
use crate::model::accounts::TradeAccounts;
pub use model::{DebtOffset, DebtOffsetHeader, DebtOffsetTotals, OffsetForm, OffsetKind};
use module_sdk_ledger::kernel::{Moment, MomentBound};
use module_sdk_ledger::typed::{DocDraft, FromBasis, Ref, Remainder, Taken, TypedRow};

/// The fields of the header.
const F: <DebtOffsetHeader as module_sdk_ledger::typed::FieldSet>::Ids = DebtOffsetHeader::F;

/// Registers the document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(DebtOffsetType)
        .legal_paths(register::RULES)
        .typed::<DebtOffset>()
        .invariants()
        .based_on::<SalesInvoice>()
        .based_on::<PurchaseReceipt>();
}

/// «Взаємозалік» entered на підставі «Реалізації» takes the counterparty and the contract of the
/// sale, the contract with the customer.
impl FromBasis<SalesInvoice> for DebtOffset {
    fn from_basis(
        basis: &DocDraft<SalesInvoice>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let b = &basis.header;
        fill_deal(doc, b.counterparty, b.contract, F.customer_contract);
        Ok(taken.whole())
    }
}

/// «Взаємозалік» entered на підставі «Надходження» takes the counterparty and the contract of the
/// receipt, the contract with the supplier.
impl FromBasis<PurchaseReceipt> for DebtOffset {
    fn from_basis(
        basis: &DocDraft<PurchaseReceipt>,
        taken: &Taken,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let b = &basis.header;
        fill_deal(doc, b.counterparty, b.contract, F.supplier_contract);
        Ok(taken.whole())
    }
}

/// Takes the counterparty from the base document and puts its contract into the offset's field
/// `contract`.
fn fill_deal(
    doc: &mut Document,
    counterparty: Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Counterparty>>,
    contract: Option<module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Contract>>,
    field: module_sdk_ledger::typed::FieldId<
        module_sdk_ledger::typed::Ref<module_sdk_ledger::kinds::Contract>,
        impl Sized,
    >,
) {
    if let Some(cp) = counterparty {
        doc.header.write(F.counterparty, cp);
    }
    if let Some(c) = contract {
        doc.header.write(field, c);
    }
}

/// Offsets our debt to a counterparty (as a supplier) against its debt to us (as a customer): Dt
/// 631 Ct 361, `settlements` (−) on both sides. The amount may not exceed either debt at the moment
/// of the offset: the moment of the document for a bilateral act, and the day the counterparty
/// received it for a notice of one party. Both contracts are in one currency; an offset in a foreign
/// one is [`currency`].
pub struct DebtOffsetType;

pub(super) fn deals(ctx: &dyn PostingReads, doc: &Document) -> Result<(Deal, Deal)> {
    let mut errors = Vec::new();
    let customer = collect(
        &mut errors,
        load_deal(
            ctx,
            doc,
            Side::Customer,
            F.counterparty.name(),
            F.customer_contract.name(),
        ),
    )?;
    let supplier = collect(
        &mut errors,
        load_deal(
            ctx,
            doc,
            Side::Supplier,
            F.counterparty.name(),
            F.supplier_contract.name(),
        ),
    )?;
    Error::check(errors)?;
    match (customer, supplier) {
        (Some(c), Some(s)) => Ok((c, s)),
        _ => Err(Error::internal("договори взаємозаліку не прочитано")),
    }
}

impl DocumentType for DebtOffsetType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            DEBT_OFFSET,
            "Взаємозалік заборгованостей",
            "Взаємозаліки заборгованостей"
        )
.total_labels(&[total_labels::TOTAL])
        .moves(&["settlements"])
        .capability(Cap::DebtOffset)
        .number_prefix("ВЗЛ-")
        .amounts_in_currency_of(F.customer_contract.name())
        .printable()
        .based_on(&[SALES_INVOICE, PURCHASE_RECEIPT])
        // The base document only fills in the counterparty and the contracts: the offset settles
        // the balances of the contracts, not the deal of its base document (ЦКУ ст. 601).
        .capability(module_sdk_ledger::Cap::Basis(BasisDeal::Fills))
        // The base document only fills in the counterparty and the contracts: the offset settles
        // the balances of the contracts on its own date, whatever documents created them.
        .base_date(BaseDate::may_precede("the sale or the receipt only fills the counterparty and the contracts: the offset settles the balances of the contracts on its own date (the settlements are kept by dates), not the debt of its base"))
        // The base document only fills in the counterparty and its contract. The offset is booked
        // by its own counterparty, contracts and amount (the settlements of 361 / 631 by contract),
        // and nothing reads the base document.
        .base_side_none("the sale or the receipt only fills the counterparty and the contract; the settlements are booked by the counterparty, the contracts and the amount of the offset itself")
        .header_of::<DebtOffsetHeader>()
        .totals_of::<DebtOffsetTotals>()
    }

    /// A notice of one party is an operation of the day the counterparty received it, and the
    /// period lock judges that day: a notice dated in a closed month and received in an open one is
    /// posted, and the closed month keeps every row (the movements are at the moment of the
    /// receipt, [`booked_at`]). Without the day of the receipt the notice is not an operation yet:
    /// it is saved and printed, not posted. A bilateral act is booked on the date of the document.
    fn booked_on(&self, doc: &Document) -> Result<BookedOn> {
        if doc.header.read(F.offset_form)? != Some(OffsetForm::UnilateralNotice) {
            return Ok(BookedOn::DocumentDate);
        }
        Ok(match doc.header.read(F.notice_received_date)? {
            Some(day) => BookedOn::Day(day),
            None => BookedOn::NotYet,
        })
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // saturate: a blank amount of a draft is zero for the totals, as the form shows it
        let amount = doc.header.read(F.amount)?.unwrap_or(Amount::ZERO);
        doc.totals.write(DebtOffsetTotals::F.total, amount);
        Ok(())
    }

    /// On posting, warns that an offset with a nonresident of a debt for an export of goods does
    /// not end the currency supervision of the limit term ([`fx_warning::warnings`], п. 14-6
    /// Постанови НБУ № 18). It reads the settlements of other documents, so it is a warning of the
    /// posting, not of the form.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase == Phase::Commit && out.shows_warnings() {
            out.notices(fx_warning::warnings(ctx, doc)?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let (customer, supplier) = deals(ctx, doc)?;
        let acc = TradeAccounts::from_policy(&ctx.policy()?)?;
        let amount = doc.header.read_req(F.amount)?;
        if customer.foreign() {
            return currency::post(ctx, doc, &acc, &customer, &supplier, amount);
        }
        // Against a future supply the amount is limited by our debt only.
        let future_supply = doc.header.read(F.offset_kind)? == Some(OffsetKind::FutureSupply);
        // A notice of one party is booked on the day it was received, and the debts are those of
        // that day (КГС ВС № 911/545/25: a debt recovered before the notice was received is not
        // offset).
        let at = booked_at(doc)?;
        let debts = Debts {
            receivable: debt_at(ctx, &customer, Side::Customer, at)?,
            payable: debt_at(ctx, &supplier, Side::Supplier, at)?,
        };
        Error::check(debts.short_of(amount, future_supply, at))?;

        let mut set = MovementSet::new();
        if future_supply {
            // The buyer's debt is offset first (Дт 631 Кт 361), and the rest becomes an advance
            // received without VAT (Дт 631 Кт 681): a netting is not a first event (п. 187.1 ПКУ),
            // and the tax invoice follows the shipment. Only a bilateral act offsets against it, so
            // it is booked on the date of the document.
            let settled = debts.receivable.debt().min_of(amount);
            let (entries, movements) = module_sdk_ledger::settlements::net_into_advance(
                &acc.settlements,
                &customer,
                &supplier,
                amount,
                debts.receivable.debt(),
                debts.vat_shares(settled, amount),
                format!("Взаємозалік у рахунок майбутньої поставки, {}", doc.number),
            );
            for e in entries {
                set.entry(e);
            }
            for m in movements {
                set.movement(m);
            }
            return Ok(set);
        }

        // The netting of the two debts (ЦКУ ст. 601): Дт 631 Кт 361 and both movements.
        let (entry, movements) = module_sdk_ledger::settlements::net(
            &acc.settlements,
            &customer,
            &supplier,
            Valued::in_uah(amount),
            debts.vat_shares(amount, amount),
            format!("Взаємозалік заборгованостей, {}", doc.number),
        );
        set.entry(entry);
        for m in movements {
            set.movement(m);
        }
        if let Some(m) = at {
            book_at(&mut set, m);
        }
        Ok(set)
    }
}

/// The two debts that the offset nets.
struct Debts {
    /// The debt of the buyer to us.
    receivable: Balance,
    /// Our debt to the supplier.
    payable: Balance,
}

impl Debts {
    /// The errors of an `amount` above the debts; `received` is the moment the notice of the offset
    /// was received, when the debts are those of that day.
    fn short_of(
        &self,
        amount: Amount,
        future_supply: bool,
        received: Option<Moment>,
    ) -> Vec<FieldError> {
        let on = if received.is_some() {
            "на дату одержання заяви"
        } else {
            "на дату документа"
        };
        let mut errors = Vec::new();
        if !future_supply && amount > self.receivable.debt() {
            errors.push(FieldError::new(
                F.amount.name(),
                format!(
                    "Сума заліку {} більша за борг покупця за договором {on} ({})",
                    format::amount(amount),
                    format::amount(self.receivable.debt())
                ),
            ));
        }
        if amount > self.payable.debt() {
            errors.push(FieldError::new(
                F.amount.name(),
                format!(
                    "Сума заліку {} більша за нашу заборгованість постачальнику за договором {on} ({})",
                    format::amount(amount),
                    format::amount(self.payable.debt())
                ),
            ));
        }
        errors
    }

    /// The VAT inside the part `receivable` of the buyer's debt and the part `payable` of ours.
    fn vat_shares(&self, receivable: Amount, payable: Amount) -> [Amount; 2] {
        [
            self.receivable.debt_vat_share(receivable),
            self.payable.debt_vat_share(payable),
        ]
    }
}

/// Books every entry and movement of the document at `moment`.
fn book_at(set: &mut MovementSet, moment: Moment) {
    for e in &mut set.gl {
        e.moment = Some(moment);
    }
    for m in &mut set.regs {
        m.moment = Some(moment);
    }
}

/// The settlements of `deal` just before `at`, or before the document if there is no such moment.
fn debt_at(ctx: &PostingCtx<'_>, deal: &Deal, side: Side, at: Option<Moment>) -> Result<Balance> {
    match at {
        Some(at) => balance_at(ctx, deal, side, at),
        None => balance_before(ctx, deal, side),
    }
}

/// The moment at which a notice of one party is booked when it was received after its date: the day
/// of the receipt, in the order of the document among the documents of that day (as a Z-report
/// books its days). `None` means the date of the document: a bilateral act, or a notice received on
/// the day it was made.
fn booked_at(doc: &Document) -> Result<Option<Moment>> {
    if doc.header.read(F.offset_form)? != Some(OffsetForm::UnilateralNotice) {
        return Ok(None);
    }
    Ok(doc
        .header
        .read(F.notice_received_date)?
        .filter(|d| *d != doc.date)
        .map(|d| Moment::new(d, doc.seq)))
}

/// The settlements of `deal` just before `at` with their parts in the ledger (as
/// [`balance_before`] reads them before the document).
fn balance_at(ctx: &PostingCtx<'_>, deal: &Deal, side: Side, at: Moment) -> Result<Balance> {
    let reads: &dyn PostingReads = ctx;
    let bound = MomentBound::Before(at);
    let row = reads.balance_total(
        module_sdk_ledger::settlements::REGISTER,
        &ctx.org(),
        bound,
        &module_sdk_ledger::settlements::filter(deal.counterparty, deal.contract, side),
    )?;
    let f = SettlementRecord::F;
    let register = Balance::of_register(
        row.amount(f.amount.name())?,
        CurAmount::new(
            row.amount(f.cur_amount.name())?,
            module_sdk_ledger::fx::contract_currency_strict(reads, Ref::new(deal.contract))?,
        ),
    )
    .with_vat(row.amount(f.vat_amount.name())?);
    module_sdk_ledger::settlements::with_ledger(
        reads,
        &ctx.org(),
        at.date,
        module_sdk_ledger::settlements::SettlementKey {
            counterparty: Ref::new(deal.counterparty),
            contract: Ref::new(deal.contract),
            side,
        },
        register,
        bound,
    )
}
