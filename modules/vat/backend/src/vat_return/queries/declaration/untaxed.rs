//! Line 10.4 of the VAT return: the purchases without VAT on the customs territory of Ukraine
//! (Порядок № 21, розд. V п. 4 пп. 1: «включаються обсяги придбання … без податку на додану вартість
//! (рядок 10.4)»). The rule names no tax invoice, so the volume is that of the primary document: a
//! purchase from a supplier that is not a VAT payer, and an exempt, zero-rated or not taxable
//! purchase from one that is. The supplier's tax invoice «Без ПДВ» confirms the same volume and adds
//! nothing to it; it gives the volume only where the books have no purchase yet (an advance).

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::document::party::deal_party_id;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::settlements::SettlementRecord;
use module_sdk_ledger::tax_profile::vat_return_periods;
use module_sdk_ledger::typed::RegisterRecord;
use module_sdk_ledger::vat::VatRate;
use module_sdk_ledger::vat::treatment::counterparty_vat_payer;

use crate::invoices::queries::first_event::{ContractKey, EVENTS, moved_by_opening};
use crate::model::changed_rules::UNTAXED_PURCHASES_BY_RECEIPTS;
use crate::model::sources::{GOODS_RECEIPT, PURCHASE};
use crate::registers::vat_invoices::{
    InvoiceDirection, InvoiceKind, REGISTER, UNTAXED, VatInvoiceRecord,
};
use crate::vat_return::domain::lines::{L10_4, in_line};

/// The purchases without VAT of a period, `(document, volume)`: line 10.4, column A.
pub fn untaxed_volumes(
    ctx: &dyn PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<(Id, Amount)>> {
    let mut out = from_non_payers(ctx, org, period)?;
    out.extend(from_payers(ctx, org, period)?);
    Ok(out)
}

/// What a volume of a contract is known by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    /// The purchase: a receipt of goods, services or assets.
    Receipt,
    /// The registered tax invoice of the supplier.
    Invoice,
}

/// A purchase or a tax invoice without VAT of one contract.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Volume {
    document: Id,
    moment: Moment,
    proof: Proof,
    amount: Amount,
}

/// The purchases without VAT from suppliers that are VAT payers. In the months of the former rule
/// ([`UNTAXED_PURCHASES_BY_RECEIPTS`]) only their tax invoices gave the volume.
///
/// An organization that was not a payer on any day of the period has no return for it.
fn from_payers(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Vec<(Id, Amount)>> {
    if !files_returns(ctx, org, period)? {
        return Ok(Vec::new());
    }

    let start = MomentBound::start_of_day(period.first_day());
    let end = MomentBound::end_of_day(period.last_day());
    let former =
        module_sdk_ledger::rule_start::fixed_through(ctx, org, &UNTAXED_PURCHASES_BY_RECEIPTS)?;

    let of_period = invoices(ctx, org, Some(start), end)?;
    if former.is_some_and(|last| period.last_day() <= last) {
        return Ok(of_period
            .into_values()
            .flatten()
            .map(|v| (v.document, v.amount))
            .collect());
    }

    let mut receipts = receipts(ctx, org, None, Some(start), end)?;
    let active: BTreeSet<ContractKey> = receipts
        .keys()
        .copied()
        .chain(of_period.into_keys())
        .collect();
    if active.is_empty() {
        return Ok(Vec::new());
    }

    // The tax invoices of the earlier months: an advance they covered is not counted again.
    let mut invoices = invoices(ctx, org, None, end)?;
    let mut out = Vec::new();
    for key in active {
        let received = receipts.remove(&key).into_iter().flatten();
        // A contract without such tax invoices needs no history: each receipt is a volume.
        let Some(issued) = invoices.remove(&key) else {
            out.extend(received.map(|v| (v.document, v.amount)));
            continue;
        };
        let mut volumes: Vec<Volume> = self::receipts(ctx, org, Some(key), None, end)?
            .remove(&key)
            .into_iter()
            .flatten()
            .collect();
        volumes.extend(issued);
        out.extend(counted_once(volumes, former, period));
    }
    Ok(out)
}

/// Whether the organization is a VAT payer on a day of `period`.
fn files_returns(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<bool> {
    let (first, last) = (period.first_day(), period.last_day());
    Ok(ctx.is_vat_payer(org, last)? || !vat_return_periods(ctx, org, first, last)?.is_empty())
}

/// The volume each document of a contract adds in `period`. The receipts and the tax invoices prove
/// the same purchases, so what is counted is the larger of their sums, and a document adds what it
/// raises it by: the tax invoice of a receipt adds nothing in whatever month it comes, nor does the
/// receipt of an advance whose tax invoice was counted.
///
/// Up to `former` only the tax invoices were counted. What they covered in advance stays covered; a
/// receipt of those months without a tax invoice was not shown, so its later tax invoice is counted.
fn counted_once(
    mut volumes: Vec<Volume>,
    former: Option<Date>,
    period: Period,
) -> Vec<(Id, Amount)> {
    volumes.sort_by_key(|v| v.moment);
    let mut out = Vec::new();
    let (mut received, mut invoiced) = (Amount::ZERO, Amount::ZERO);
    let mut in_former = former.is_some();
    for v in volumes {
        let date = v.moment.date;
        if in_former && former.is_some_and(|last| date > last) {
            in_former = false;
            invoiced = (invoiced - received).max_of(Amount::ZERO);
            received = Amount::ZERO;
        }
        let before = received.max_of(invoiced);
        match v.proof {
            Proof::Receipt => received += v.amount,
            Proof::Invoice => invoiced += v.amount,
        }
        let added = received.max_of(invoiced) - before;
        if period.contains(date) && !added.is_zero() {
            out.push((v.document, added));
        }
    }
    out
}

/// The tax invoices without VAT registered through `end` (from `after`, if given), by contract.
fn invoices(
    ctx: &dyn PostingReads,
    org: &Id,
    after: Option<MomentBound>,
    end: MomentBound,
) -> Result<BTreeMap<ContractKey, Vec<Volume>>> {
    let f = VatInvoiceRecord::F;
    let mut query = MovementQuery::new(REGISTER, *org)
        .filter(
            DimFilter::new()
                .dim(f.direction, &InvoiceDirection::In)
                .dim(f.kind, &InvoiceKind::Invoice)
                .is_in(f.rate.name(), UNTAXED.map(VatRate::code)),
        )
        .through(end);
    if let Some(after) = after {
        query = query.after(after);
    }

    let mut out: BTreeMap<ContractKey, Vec<Volume>> = BTreeMap::new();
    for m in ctx.movements(&query)? {
        let rec = VatInvoiceRecord::from_movement(&m)?;
        if in_line(rec.basis, rec.rate) != Some(L10_4) {
            continue;
        }
        let key = ContractKey {
            counterparty: rec.counterparty.map(|r| r.id()),
            contract: rec.contract.map(|r| r.id()),
        };
        out.entry(key).or_default().push(Volume {
            document: m.recorder_id,
            moment: m.moment,
            proof: Proof::Invoice,
            amount: if m.sign < 0 { -rec.base } else { rec.base },
        });
    }
    Ok(out)
}

/// The purchases without VAT from the VAT payers, by contract, of one contract if `only` is given.
/// The returns and the adjustments are left out: the return does not show them (ЗІР 101.24 № 42456).
fn receipts(
    ctx: &dyn PostingReads,
    org: &Id,
    only: Option<ContractKey>,
    after: Option<MomentBound>,
    end: MomentBound,
) -> Result<BTreeMap<ContractKey, Vec<Volume>>> {
    let f = VatEventRecord::F;
    let mut query = MovementQuery::new(EVENTS, *org)
        .filter(
            only.map_or_else(DimFilter::new, |key| key.rows())
                .dim(f.direction, &VatDirection::In)
                .is_in(
                    f.event.name(),
                    [
                        VatEventKind::Shipment.code(),
                        VatEventKind::NotObject.code(),
                    ],
                ),
        )
        .through(end);
    if let Some(after) = after {
        query = query.after(after);
    }

    let mut out: BTreeMap<ContractKey, Vec<Volume>> = BTreeMap::new();
    let mut suppliers = Suppliers::default();
    for m in ctx.movements(&query)? {
        let event = VatEventRecord::from_movement(&m)?;
        if m.sign < 0 || !untaxed(&event) || moved_by_opening(&m)? {
            continue;
        }
        let key = ContractKey {
            counterparty: event.counterparty.map(|r| r.id()),
            contract: event.contract.map(|r| r.id()),
        };
        if suppliers.pays_vat(ctx, key, m.moment.date)? {
            out.entry(key).or_default().push(Volume {
                document: m.recorder_id,
                moment: m.moment,
                proof: Proof::Receipt,
                amount: event.amount_with_vat,
            });
        }
    }
    for (key, volume) in receipts_without_events(ctx, org, only, after, end)? {
        out.entry(key).or_default().push(volume);
    }
    Ok(out)
}

/// Whether an event bears no VAT: the rate is 0 % or there is none.
fn untaxed(event: &VatEventRecord) -> bool {
    event.rate_bp == 0 && event.vat_amount.is_zero()
}

/// The purchases without VAT whose documents write events of the taxed rows only (the receipt of
/// non-current assets): the supplier's debt above those events, if the document has a row without
/// VAT.
fn receipts_without_events(
    ctx: &dyn PostingReads,
    org: &Id,
    only: Option<ContractKey>,
    after: Option<MomentBound>,
    end: MomentBound,
) -> Result<Vec<(ContractKey, Volume)>> {
    let goods = ctx.app().documents_with(GOODS_RECEIPT);
    let mut types = ctx.app().documents_with(PURCHASE);
    types.retain(|t| !goods.contains(t));
    if types.is_empty() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    let mut suppliers = Suppliers::default();
    for d in ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(types),
        counterparty: only.and_then(|key| key.counterparty),
        from: after.map(|b| b.moment().date),
        to: Some(end.moment().date),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })? {
        let movements = ctx.recorder_movements(&d.id)?;
        let Some(key) = supplier_contract(&movements)? else {
            continue;
        };
        if only.is_some_and(|k| k != key) || !suppliers.pays_vat(ctx, key, d.date)? {
            continue;
        }
        let mut volume = supplier_debt(&movements)?;
        for m in movements.iter().filter(|m| m.register == EVENTS) {
            volume -= VatEventRecord::from_movement(m)?.amount_with_vat;
        }
        if volume.is_positive() && has_untaxed_row(ctx, &d.id)? {
            out.push((
                key,
                Volume {
                    document: d.id,
                    moment: d.moment(),
                    proof: Proof::Receipt,
                    amount: volume,
                },
            ));
        }
    }
    Ok(out)
}

/// Whether a document has a row at a rate without VAT.
fn has_untaxed_row(ctx: &dyn PostingReads, id: &Id) -> Result<bool> {
    let Some(doc) = ctx.document_opt(id)? else {
        return Ok(false);
    };
    for row in doc.tables.values().flatten() {
        let rate = VatRate::parse(&row.text_of("vatRate", "Ставка ПДВ")?);
        if rate.is_some_and(|r| UNTAXED.contains(&r)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The settlements with the supplier that a purchase raises.
fn debts(movements: &[StoredMovement]) -> impl Iterator<Item = &StoredMovement> {
    movements.iter().filter(|m| {
        m.register == module_sdk_ledger::settlements::REGISTER
            && m.row.dim(SettlementRecord::F.side.name()) == Some("SUPPLIER")
            && m.sign > 0
    })
}

/// The volume of a purchase: the debt to the supplier that it raised.
fn supplier_debt(movements: &[StoredMovement]) -> Result<Amount> {
    debts(movements)
        .map(|m| m.row.amount(SettlementRecord::F.amount.name()))
        .sum()
}

/// The supplier and the contract of a purchase.
fn supplier_contract(movements: &[StoredMovement]) -> Result<Option<ContractKey>> {
    debts(movements)
        .next()
        .map(|m| {
            Ok(ContractKey {
                counterparty: m.row.ref_id(SettlementRecord::F.counterparty)?,
                contract: m.row.ref_id(SettlementRecord::F.contract)?,
            })
        })
        .transpose()
}

/// The suppliers already asked about in one read.
#[derive(Default)]
struct Suppliers(BTreeMap<(Id, Date), bool>);

impl Suppliers {
    /// Whether the supplier of a contract is a resident that pays VAT on `date`: the purchases from
    /// the others are [`from_non_payers`], and those from a nonresident go to other lines.
    fn pays_vat(&mut self, ctx: &dyn PostingReads, key: ContractKey, date: Date) -> Result<bool> {
        let Some(supplier) = key.counterparty else {
            return Ok(false);
        };
        if let Some(known) = self.0.get(&(supplier, date)) {
            return Ok(*known);
        }
        let pays = match ctx.catalog_item_opt(&supplier)? {
            Some(card) => {
                module_sdk_ledger::vat::counterparty_vat_payer_on(&card.data, date)?
                    && !module_sdk_ledger::settlements::is_nonresident(ctx, &supplier)?
            }
            None => false,
        };
        self.0.insert((supplier, date), pays);
        Ok(pays)
    }
}

/// A period's purchases on the customs territory of Ukraine from suppliers that are not VAT payers,
/// `(recorder, volume)`: line 10.4 of the VAT return, column A.
///
/// Порядок № 21, розд. V п. 4 пп. 1: «до розділу II … включаються обсяги придбання … з податком на
/// додану вартість (рядки 10.1, 10.2 та 10.3) або без податку на додану вартість (рядок 10.4)
/// товарів/послуг, необоротних активів на митній території України»; the line of the form reads «з
/// нульовою ставкою та/або без податку на додану вартість». A non-payer issues no tax invoice
/// (п. 201.1 ПКУ), so the source is the purchase itself (`Cap::Supply(Supplier)`, found by its
/// capability, not by another module's type). It is a posted purchase whose supplier (the deal
/// party by the role of its field, not a field named `counterparty`) is not a VAT payer on its
/// date; its volume is the debt to the supplier that it raised (`settlements`, side `SUPPLIER`). A
/// nonresident is left out: imported goods go to line 11 (ЗІР 101.24 № 42594: ввезені без ПДВ — р.
/// 11.4), and its services in Ukraine go to the type 14 tax invoice (lines 13.x). Returns and
/// adjustments of such purchases are not shown (ЗІР 101.24 № 42456).
fn from_non_payers(ctx: &dyn PostingReads, org: &Id, period: Period) -> Result<Vec<(Id, Amount)>> {
    let types = ctx.app().documents_with(PURCHASE);
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    // The header is enough (the counterparty); the volume comes from the movements.
    for d in ctx.all_document_heads(&DocFilter {
        org: Some(*org),
        types: Some(types),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })? {
        if counterparty_vat_payer(ctx, &d)? != Some(false) {
            continue;
        }
        // The supplier is taken by the role of its field (`party(…, settles)`), as
        // `counterparty_vat_payer` above reads it, not from another module's literal field
        // `counterparty`: its blank would read as a nonresident and drop the purchase from line
        // 10.4. A non-payer was found above, so the deal party exists.
        let Some(cp) = deal_party_id(ctx.app(), &d)? else {
            continue;
        };
        if module_sdk_ledger::settlements::is_nonresident(ctx, &cp)? {
            continue;
        }
        let volume = supplier_debt(&ctx.recorder_movements(&d.id)?)?;
        if volume.is_positive() {
            out.push((d.id, volume));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volume(day: &str, proof: Proof, amount: i64) -> Volume {
        let date = day.parse().expect("a date");
        Volume {
            document: Id::from_u128(1),
            moment: Moment::new(date, amount),
            proof,
            amount: Amount::from_int(amount),
        }
    }

    fn total(volumes: &[Volume], former: Option<&str>, period: &str) -> Amount {
        counted_once(
            volumes.to_vec(),
            former.map(|d| d.parse().expect("a date")),
            period.parse().expect("a period"),
        )
        .into_iter()
        .map(|(_, a)| a)
        .sum()
    }

    /// The tax invoice of a receipt adds nothing, and the receipt of an advance adds what its tax
    /// invoice did not have.
    #[test]
    fn a_purchase_is_counted_once() {
        use Proof::{Invoice, Receipt};
        let late = [
            volume("2026-10-07", Receipt, 72_000),
            volume("2026-11-05", Invoice, 72_000),
        ];
        assert_eq!(total(&late, None, "2026-10"), Amount::from_int(72_000));
        assert_eq!(total(&late, None, "2026-11"), Amount::ZERO);

        let advance = [
            volume("2026-10-16", Invoice, 8_000),
            volume("2026-11-10", Receipt, 12_000),
        ];
        assert_eq!(total(&advance, None, "2026-10"), Amount::from_int(8_000));
        assert_eq!(total(&advance, None, "2026-11"), Amount::from_int(4_000));
    }

    /// A receipt the former rule did not show is counted by its later tax invoice; an advance it did
    /// show is not counted again.
    #[test]
    fn the_former_months_keep_their_volumes() {
        use Proof::{Invoice, Receipt};
        let former = Some("2026-10-31");
        let unseen = [
            volume("2026-10-07", Receipt, 72_000),
            volume("2026-11-05", Invoice, 72_000),
        ];
        assert_eq!(total(&unseen, former, "2026-11"), Amount::from_int(72_000));

        let seen = [
            volume("2026-10-16", Invoice, 8_000),
            volume("2026-11-10", Receipt, 8_000),
        ];
        assert_eq!(total(&seen, former, "2026-11"), Amount::ZERO);
    }
}
