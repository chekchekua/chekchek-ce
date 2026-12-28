//! VAT on the services of a performer who is a tax nonresident: the recipient charges it (п. 180.2,
//! 208.2 ПКУ; пп. 14.1.122 «в»: a natural person is a nonresident too), except a gig contract
//! (п. 208.7), a royalty (пп. 196.1.6) and the place of supply outside Ukraine (п. 186.2, 186.3).
//! The act books no VAT: it tells its services to the VAT module ([`services_of`]), which enters the
//! tax invoice of type 14 «на підставі» the act, and warns until then ([`notice`]).

use module_sdk_ledger::app::ByDocType;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{PurchaseTaxInvoices, ReverseChargeStatus};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::contractor::{ContractorServices, NonresidentServices, ServicesOf};

use super::authorship::FeeParts;
use super::{
    GphAct, GphActHeader, GphContractKind, WORKS, WorkLine, advance, contract_data, contract_of,
};
use crate::hr::Employee;
use crate::payroll::extensions::person::Nonresident;
use crate::payroll::rules::notices::PayrollDocNotice;

/// The services of the act for the VAT module ([`ServicesOf`]).
pub(super) fn services_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    act: &Document,
) -> Result<Option<NonresidentServices>> {
    let Some(performer) = act.header.read(GphActHeader::F.employee)? else {
        return Ok(None);
    };
    let Some(contract) = contract_of(ctx, act)? else {
        return Ok(None);
    };
    let card = contract_data(&contract)?;
    // п. 208.7 ПКУ
    if card.kind == Some(GphContractKind::Gig) {
        return Ok(None);
    }
    let fee = advance::act_amount(act, GphActHeader::F.amount)?;
    let mut royalty = FeeParts::of(act, fee)?.royalty;
    if royalty.is_positive() && royalty == fee {
        return Ok(None);
    }
    let employee = Employee::load(ctx, &performer.id())?;
    if Nonresident::of(ctx, &employee, act.date)?.is_none() {
        return Ok(None);
    }

    let mut lines = Vec::new();
    for row in act.rows(WORKS.name()) {
        if let Some(amount) = row.read(WorkLine::F.amount)? {
            // The check of the act asks for the name of a work.
            lines.push((row.read_or_default(WorkLine::F.name)?, amount));
        }
    }
    // The royalty is not named by a row of its own: it leaves the rows from the last one.
    for (_, amount) in lines.iter_mut().rev() {
        let off = royalty.min_of(*amount);
        *amount -= off;
        royalty -= off;
    }
    lines.retain(|(_, amount)| !amount.is_zero());
    let mut services = NonresidentServices {
        performer: employee.name,
        contract: contract.name,
        counterparty: card.counterparty,
        abroad: card.supply_place_abroad == Some(true),
        lines,
        prepaid: Amount::ZERO,
        prepaid_on: None,
    };
    let taken = advance::allocate(ctx, &act.org, performer, Some(act))?.of(&act.id);
    for (payment, _, parts) in &taken.from {
        if payment.date < act.date {
            services.prepaid += parts.iter().copied().sum::<Amount>();
            services.prepaid_on = services.prepaid_on.max(Some(payment.date));
        }
    }
    Ok(Some(services))
}

/// What the act of a nonresident says of VAT: a VAT payer draws up the tax invoice of type 14, or
/// what is missing for it; a payer of the single tax without VAT reads the notice of the VAT
/// module. `None` for a resident, a gig contract and services supplied outside Ukraine.
pub(super) fn notice(ctx: &dyn PostingReads, act: &Document) -> Result<Option<Notice>> {
    let Some(services) = services_of(ctx, act)? else {
        return Ok(None);
    };
    if services.abroad {
        return Ok(None);
    }
    let contract = GphActHeader::F.contract;
    if !ctx.is_vat_payer(&act.org, act.date)? {
        return without_vat(ctx, act);
    }
    let Some(status) = ctx.port::<dyn ReverseChargeStatus>() else {
        return Ok(None);
    };
    let what = match status.refusal(ctx, act)? {
        Some(reason) => reason,
        None => {
            let mut text = format!(
                "Складіть податкову накладну типу 14 на підставі цього акта: база {}, без утримання податків",
                module_sdk_ledger::kernel::format_amount_ua(services.raised())
            );
            if let Some(day) = services.prepaid_on {
                text.push_str(&format!(
                    ". Ще {} виплачено до акта: на цю суму введіть накладну вручну датою виплати {} (п. 187.8 ПКУ)",
                    module_sdk_ledger::kernel::format_amount_ua(services.prepaid),
                    module_sdk_ledger::kernel::format_date_ua(day)
                ));
            }
            text
        }
    };
    Ok(Some(Notice::on(
        PayrollDocNotice::NonresidentServicesVat,
        contract.error(format!(
            "{} — податковий нерезидент: ПДВ на його послуги з місцем постачання в Україні нараховує отримувач (п. 180.2, 208.2 ПКУ). {what}",
            services.performer
        )),
    )))
}

/// The recipient that is not a VAT payer. A payer of the single tax of groups 1–3 reads the notice
/// of the VAT module on the two positions, unless its policy charges the VAT; that VAT, and the VAT
/// of any other recipient (п. 208.4 ПКУ), the act does not book.
fn without_vat(ctx: &dyn PostingReads, act: &Document) -> Result<Option<Notice>> {
    let contract = GphActHeader::F.contract;
    let system = ctx.tax_profile(&act.org, act.date)?.tax_system;
    let single = matches!(system, module_sdk_ledger::TaxSystem::SingleTax { group } if (1..=3).contains(&group));
    if single {
        let Some(vat) = ctx.port::<dyn PurchaseTaxInvoices>() else {
            return Ok(None);
        };
        if let Some(n) = vat.nonresident_services_without_vat(ctx, &act.org, act.date)? {
            return Ok(Some(n.at(contract.name())));
        }
    }
    Ok(Some(Notice::on(
        PayrollDocNotice::NonresidentServicesVat,
        contract.error(
            "Виконавець — податковий нерезидент. Отримувач його послуг, який не є платником ПДВ, нараховує ПДВ і подає розрахунок податкових зобов'язань (п. 208.2, 208.4 ПКУ). Акт цього ПДВ не проводить: нарахуйте його ручною операцією, розрахунок подайте через Електронний кабінет",
        ),
    )))
}

/// Registers the services of the act for the VAT module.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    let services: ServicesOf = services_of;
    m.contribute::<ContractorServices>(ByDocType::of::<GphAct>(services));
}
