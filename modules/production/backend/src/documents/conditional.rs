//! The conditional supply of the materials of a lost product (п. 198.5 «г» ПКУ): a shortage of work
//! in progress (`production.wip_count`) and a defect returned by the customer
//! (`production.defect_act`; a provisional decision, the question is open) are goods used outside
//! the business activity. The base is the purchase price of the goods whose input VAT was in the
//! tax credit (п. 189.1 ПКУ), not the whole cost: the salary and the overhead had no input VAT
//! ([`crate::queries::loss_base`]). The liability is posted as Дт 947
//! (a shortage) or 949 (a defect) Кт 641 (ПДВ) ([`loss_vat_account`]), since Інструкція № 291 has no
//! Дт 91 / 23 / 24 Кт 64, together with the event of the
//! consolidated tax invoice of type 13 (`module_sdk_ledger::vat::conditional`).

use std::collections::BTreeMap;

use module_sdk_ledger::kinds::{ExpenseItem, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::vat::compensated::{LossNature, REDUCED_RATE_RISK, loss_vat_account};
use module_sdk_ledger::vat::{VatRate, conditional, conditional::ConditionalLine};

use crate::queries::loss_base::LossBase;
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::acc;

/// The liabilities of one conditional supply: the VAT rate, the base and the VAT.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Supply {
    pub rate: VatRate,
    pub base: Amount,
    pub vat: Amount,
}

/// The supplies of the materials of a loss, one for a rate of the base
/// ([`crate::queries::loss_base`]); a zero or exempt rate and a zero base give none.
pub(crate) fn of_loss(ctx: &dyn PostingReads, date: Date, base: &LossBase) -> Result<Vec<Supply>> {
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, date)?;
    let supply = |(rate, base): (&VatRate, &Amount)| {
        let line = ConditionalLine {
            rate: *rate,
            min_base: None,
        };
        let (base, vat) = conditional::liability(&rates, &line, *base)?;
        let rate = *rate;
        (!vat.is_zero()).then_some(Supply { rate, base, vat })
    };
    Ok(base.by_rate.iter().filter_map(supply).collect())
}

/// What the calculated base of a loss did not know, at the field `at` where the accountant enters
/// his own base.
pub(crate) fn base_notices(
    ctx: &dyn PostingReads,
    product: Ref<Item>,
    base: &LossBase,
    at: &str,
) -> Result<Vec<Notice>> {
    let name = ctx.repr(&product.to_string())?;
    let mut out = Vec::new();
    let mut put = |code, text| out.push(Notice::on(code, FieldError::new(at, text)));
    if !base.gaps.semis_whole.is_zero() {
        put(
            ProductionNotice::LossSemisWhole,
            format!(
                "«{name}»: статтю «Напівфабрикати власного виробництва» взято в базу ПЗ з ПДВ цілою — {}. У ній можуть бути зарплата й куплене без ПДВ, а базою є лише вартість придбання матеріалів (п. 189.1 ПКУ). Складіть специфікацію продукту з напівфабрикатами й задайте їм планову собівартість або впишіть суму в поле «База ПЗ з ПДВ»",
                module_sdk_ledger::kernel::format_amount_ua(base.gaps.semis_whole)
            ),
        );
    }
    if base.gaps.by_plan {
        put(
            ProductionNotice::LossBaseByPlan,
            format!(
                "«{name}»: база ПЗ з ПДВ — матеріали за плановою калькуляцією, за ставкою з картки продукту: витрат матеріалів на його випуск ще не видно, тож куплене без ПДВ чи за іншою ставкою програма не відрізняє. Проведіть вимоги й випуск і перепроведіть документ або впишіть суму в поле «База ПЗ з ПДВ»"
            ),
        );
    }
    let reduced = |r: &VatRate| matches!(r, VatRate::Seven | VatRate::Fourteen);
    if !base.gaps.by_plan && base.by_rate.keys().any(reduced) {
        put(
            ProductionNotice::LossReducedRate,
            format!(
                "«{name}»: у базі ПЗ є матеріали, куплені за зниженою ставкою ПДВ, — {REDUCED_RATE_RISK}"
            ),
        );
    }
    Ok(out)
}

/// Books the supplies: per supply Дт 947 or 949 [expense item] Кт 641 (ПДВ)
/// (`module_sdk_ledger::vat::liability::direct`), per VAT rate the `vat_events` event of the
/// consolidated tax invoice of type 13.
pub(crate) fn book(
    ctx: &dyn PostingReads,
    set: &mut MovementSet,
    supplies: &[Supply],
    (nature, expense_item): (LossNature, Option<Ref<ExpenseItem>>),
    doc: &Document,
) -> Result<()> {
    let tax = module_sdk_ledger::vat::liability::vat_tax_id(ctx)?;
    let rates = module_sdk_ledger::vat::VatRates::on(ctx, doc.date)?;
    let expense = loss_vat_account(ctx, (&doc.org, doc.date), nature)?;
    let mut by_rate: BTreeMap<VatRate, (Amount, Amount)> = BTreeMap::new();
    for supply in supplies {
        let mut entry = GlEntry::between(
            expense.account(),
            acc::TAX_LIABILITIES.account(),
            supply.vat,
        )
        .content(format!(
            "Податкові зобов'язання з ПДВ за пп. «г» п. 198.5 ПКУ, {}",
            doc.number
        ));
        if let Some(e) = expense_item {
            entry = entry.dr_subs([e.to_string()]);
        }
        set.entry(module_sdk_ledger::vat::liability::direct(
            entry,
            tax.as_deref(),
        ));
        let e = by_rate
            .entry(supply.rate)
            .or_insert((Amount::ZERO, Amount::ZERO));
        e.0 += supply.base;
        e.1 += supply.vat;
    }
    for (rate, (base, vat)) in by_rate {
        set.movement(conditional::event(&rates, rate, base, vat, &doc.doc_type));
    }
    Ok(())
}
