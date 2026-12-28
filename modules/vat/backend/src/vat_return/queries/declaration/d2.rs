//! The tax credit of a period by document (lines 10.1–10.3, 11.x, 13.1, 14 of the return), with a
//! tax invoice or by a document of п. 201.11 ПКУ: the
//! items the layers of table 1 of Д2 are built from (`crate::vat_return::domain::layers`).

use std::collections::BTreeMap;

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Kind as _;
use module_sdk_ledger::typed::TypedRow;

use crate::invoices::documents::incoming_tax_invoice::drawn_on;
use crate::registers::vat_invoices::REGISTER;
use crate::vat_return::domain::layers::{CreditItem, IPN_NONRESIDENT};
use crate::vat_return::queries::declaration::document_credit::document_credits;

fn ipn_of(ctx: &dyn module_sdk_ledger::BoundedReads, id: Option<Id>) -> Result<String> {
    Ok(match id {
        Some(id) => ctx
            .catalog_item_opt(&id)?
            .map(|i| {
                i.data
                    .read(module_sdk_ledger::core_catalogs::CounterpartyData::F.ipn)
            })
            .transpose()?
            .flatten()
            .map(|s| s.trim().to_string())
            // saturate: a counterparty that is not found (or without the ІПН) has no ІПН
            .unwrap_or_default(),
        None => String::new(),
    })
}

/// The tax credit of a period by document (lines 10.1–10.3, 11.x, 13.1, 14).
pub(super) fn credit_items(
    ctx: &dyn module_sdk_ledger::PostingReads,
    org: &Id,
    period: Period,
) -> Result<Vec<CreditItem>> {
    let own_ipn = ctx
        .catalog_item_of(module_sdk_ledger::kinds::Organization::CODE, org)?
        .data
        .read_or_default(module_sdk_ledger::core_catalogs::OrganizationData::F.ipn)?
        .trim()
        .to_string();
    let mut by_recorder: BTreeMap<(Moment, Id), CreditItem> = BTreeMap::new();
    let mut movements = ctx.movements(
        &MovementQuery::new(REGISTER, *org)
            .filter(DimFilter::new().eq("direction", "IN"))
            .after(MomentBound::start_of_day(period.first_day()))
            .through(MomentBound::end_of_day(period.last_day())),
    )?;
    // Type 14: the credit of the month the invoice is drawn up in (п. 198.2 ПКУ), as the return.
    movements.retain(|m| m.row.dim("basis") != Some("REVERSE_CHARGE"));
    movements
        .extend(crate::vat_return::queries::declaration::reverse_charge_credit(ctx, org, period)?);
    for m in movements {
        // saturate: the register always writes the rate; blank otherwise
        let rate = m.row.dim("rate").unwrap_or_default();
        if !crate::model::rates::TAXED_RATES.contains(&rate) {
            continue;
        }
        let vat = m.row.amount(
            crate::registers::vat_invoices::VatInvoiceRecord::F
                .vat
                .name(),
        )?;
        let vat = if m.sign < 0 { -vat } else { vat };
        if vat.is_zero() {
            continue;
        }
        let key = (m.moment, m.recorder_id);
        if let Some(e) = by_recorder.get_mut(&key) {
            e.vat += vat;
            continue;
        }
        let ipn = if m.row.dim("basis") == Some("REVERSE_CHARGE") {
            IPN_NONRESIDENT.to_string()
        } else {
            ipn_of(
                ctx,
                m.row
                    .ref_id(crate::registers::vat_invoices::VatInvoiceRecord::F.counterparty)?,
            )?
        };
        let drawn = match ctx.document_opt(&m.recorder_id)? {
            Some(d) => Period::of(drawn_on(&d)?),
            None => period,
        };
        by_recorder.insert(
            key,
            CreditItem {
                moment: m.moment,
                ipn: if ipn.is_empty() { own_ipn.clone() } else { ipn },
                drawn,
                vat,
            },
        );
    }
    let mut out: Vec<CreditItem> = by_recorder.into_values().collect();
    // The credit without a tax invoice (п. 201.11 ПКУ) is in lines 10.1–10.3 too: by the seller's
    // ІПН and the month of the ticket, the bill or the receipt, as in table 2.1 of Д1.
    for credit in document_credits(ctx, org, period)? {
        let ipn = ipn_of(ctx, credit.counterparty)?;
        out.push(CreditItem {
            moment: credit.moment,
            ipn: if ipn.is_empty() { own_ipn.clone() } else { ipn },
            drawn: Period::of(credit.drawn_on),
            vat: credit.vat,
        });
    }
    // Customs VAT of the month (lines 11.x) goes under the payer's own ІПН (unverified), as one
    // layer dated on the last day of the month.
    let customs: Amount = crate::queries::customs::customs_by_rate(
        ctx,
        org,
        Some(period.first_day()),
        period.last_day(),
    )?
    .iter()
    .map(|(_, v)| v.vat)
    .sum();
    if !customs.is_zero() {
        out.push(CreditItem {
            moment: Moment::new(period.last_day(), i64::MAX),
            ipn: own_ipn,
            drawn: period,
            vat: customs,
        });
    }
    out.sort_by_key(|i| i.moment);
    Ok(out)
}
