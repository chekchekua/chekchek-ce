//! What the documents of a commission agent share: we sell the goods of a committent in our own name
//! for a fee (ЦКУ ст. 1011, 1020, 1022). The goods stay the property of the committent, so they are
//! off the balance, on 024 ([`super::held_stock`]).
//!
//! VAT (пп. 14.1.191 «е», п. 189.3, 189.4 ПКУ). The hand-over of goods on commission is a supply, so
//! the registered tax invoice of a committent who is a VAT payer gives the credit of the whole batch
//! at once (Дт 641 Кт 644), and what we owe the committent includes its VAT only as the goods are
//! sold (Дт 644 Кт 685). The credit balance of 644 is the VAT of the unsold goods. A committent who
//! is not a payer gives no credit; the tax on the whole price of new goods reduces its money, and
//! for used goods the base is our fee alone.

use module_sdk_ledger::kernel::{MomentBound, Percent, Rounding};
use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::registers::vat_events::VatDirection;
use module_sdk_ledger::registers::{Exclude, RegKey};
use module_sdk_ledger::typed::{DimValue, FieldId, Kind, Ref, RegisterRecord, TableId};
use module_sdk_ledger::vat::attrs::{AdjustmentReason, VatEventAttrs};
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates};

use super::common::{G, GOODS_LABEL, explain_kind, own_contract, path, rate_code, row_msg};
use super::held_stock::Owner;
use crate::model::COMMITTENT;
use crate::registers::committent_sales::{COMMITTENT_SALES, CommittentSalesRecord, F};

/// Metadata of a contract field of a commission agent's document: a contract of the organization
/// with the committent, of the kind «З комітентом».
pub(crate) fn committent_contract(name: &str, label: &str, cp_field: &str) -> FieldMeta {
    let mut f = own_contract(name, label, cp_field, &[COMMITTENT]);
    explain_kind(
        &mut f,
        "Договір має бути з комітентом (вид «З комітентом»). Оберіть договір комісії",
    );
    f
}

/// The committent of a document and how the VAT of its goods goes on the date.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Committent {
    pub owner: Owner,
    /// We are a VAT payer.
    pub we_pay_vat: bool,
    /// The committent is a VAT payer (its dated status).
    pub pays_vat: bool,
}

impl Committent {
    pub fn on(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        org: &Id,
        date: Date,
        counterparty: Ref<Counterparty>,
        contract: Ref<Contract>,
    ) -> Result<Committent> {
        let pays_vat = match ctx.catalog_item_opt(&counterparty.id())? {
            Some(cp) => module_sdk_ledger::vat::counterparty_vat_payer_on(&cp.data, date)?,
            None => false,
        };
        Ok(Committent {
            owner: Owner {
                counterparty,
                contract,
            },
            we_pay_vat: ctx.is_vat_payer(org, date)?,
            pays_vat,
        })
    }

    /// The tax invoice of the committent gives us a credit: both are VAT payers (п. 198.2, 198.6
    /// ПКУ).
    pub fn gives_credit(&self) -> bool {
        self.we_pay_vat && self.pays_vat
    }

    /// The base of the goods is our fee alone: used goods taken from a person who is not a VAT
    /// payer (п. 189.3 ПКУ).
    pub fn fee_is_the_base(&self, used: bool) -> bool {
        used && self.we_pay_vat && !self.pays_vat
    }

    /// `[counterparty, contract]`: the subconto of 685 and 644.
    pub fn parties(&self) -> [Id; 2] {
        [self.owner.counterparty.id(), self.owner.contract.id()]
    }

    /// Adds a VAT event of the committent's supply to us, when it gives a credit. The credit of
    /// goods on commission is booked by the tax invoice alone and never waits on the debit of 644
    /// (`on_commission`).
    pub fn supply_event(
        &self,
        set: &mut MovementSet,
        rates: &VatRates,
        (event, reason): (&str, Option<AdjustmentReason>),
        doc_type: &str,
        by_rate: Vec<(Option<VatRate>, Amount, Amount)>,
    ) {
        if !self.gives_credit() {
            return;
        }
        let [counterparty, contract] = self.parties();
        for (rate, gross, vat) in by_rate {
            if gross.is_zero() {
                continue;
            }
            set.movement(
                VatEvent::new(VatDirection::In.code(), event)
                    .party(counterparty, contract)
                    .amounts(gross, vat)
                    .rate(rates, rate_code(rate))
                    .attrs(VatEventAttrs {
                        vat_rate: rate,
                        doc_type: Some(doc_type.to_string()),
                        adjustment_reason: reason,
                        on_commission: Some(true),
                        ..Default::default()
                    })
                    .movement(),
            );
        }
    }
}

/// Goods of a committent sold and not reported yet, of one item.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sold {
    pub qty: Qty,
    pub amount: Amount,
    pub withheld_vat: Amount,
}

impl Sold {
    /// Takes `qty` out: a share of the amounts, the whole of them with the last unit.
    pub fn take(&mut self, qty: Qty) -> Sold {
        let taken = Sold {
            qty,
            amount: qty.share_of(self.qty, self.amount),
            withheld_vat: qty.share_of(self.qty, self.withheld_vat),
        };
        self.qty -= taken.qty;
        self.amount -= taken.amount;
        self.withheld_vat -= taken.withheld_vat;
        taken
    }

    /// The movement of the register: `sign` +1 for a sale, −1 for a report.
    pub fn movement(&self, owner: Owner, item: Ref<Item>, sign: i8) -> RegMovement {
        CommittentSalesRecord {
            counterparty: Some(owner.counterparty),
            contract: Some(owner.contract),
            item: Some(item),
            qty: self.qty,
            amount: self.amount,
            withheld_vat: self.withheld_vat,
        }
        .movement(sign)
    }
}

/// The goods of a contract sold and not reported yet just before `doc`, by item (the movements of
/// the document itself are not counted).
pub(crate) fn sold_goods(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    owner: Owner,
) -> Result<Vec<(Ref<Item>, Sold)>> {
    let key =
        RegKey::of(owner.counterparty.dim_text()).eq(F.contract.name(), owner.contract.dim_text());
    let names = ctx.names();
    let mut out = Vec::new();
    for r in ctx.key_balance_excluding(
        COMMITTENT_SALES,
        &doc.org,
        MomentBound::Before(module_sdk_ledger::stock::stock_moment(doc)),
        &key,
        &[F.item.name()],
        &Exclude::recorder(doc.id),
    )? {
        let Some(item) = Ref::<Item>::from_dim(F.item.name(), r.dim(F.item.name()))? else {
            continue;
        };
        let sold = Sold {
            qty: r.qty(F.qty.name())?,
            amount: r.amount(F.amount.name())?,
            withheld_vat: r.amount(F.withheld_vat.name())?,
        };
        if sold.qty.is_positive() {
            out.push((names.sort_key(&item.id().to_string()), item, sold));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out
        .into_iter()
        .map(|(_, item, sold)| (item, sold))
        .collect())
}

/// Whether the income of `org` is its fee alone, in a book of income: an entrepreneur on the single
/// tax (п. 292.4 ПКУ).
pub(crate) fn fee_is_the_income(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<bool> {
    let profile = ctx.tax_profile(org, date)?;
    Ok(profile.is_fop() && !profile.tax_system.is_general())
}

/// Our fee `percent` of the proceeds, to the kopeck.
pub(crate) fn fee_of(total: Amount, percent: Percent) -> Amount {
    total.percent(percent, Rounding::Kopeck)
}

/// The error of a row that takes more goods than the contract has on 024.
pub(crate) fn not_enough<R>(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    table: TableId<R, impl Sized>,
    row: usize,
    item: Ref<Item>,
    (wanted, left): (Qty, Qty),
) -> Result<FieldError> {
    let text = format!(
        "«{}» — потрібно {}, а на 024 за цим договором {}",
        ctx.catalog_item_of(Item::CODE, &item.id())?.name,
        format::qty(wanted),
        format::qty(left)
    );
    Ok(FieldError::new(
        path(table, row, G.qty),
        row_msg(GOODS_LABEL, row, &text),
    ))
}

/// Checks that a document of a commission agent is one the program can account for. The income of an
/// agent is its fee alone (п. 292.4 ПКУ); the income book of an entrepreneur on the single tax takes
/// only the fee out of the money of the buyers (`module_sdk_ledger::ports::CommittentProceeds`), the
/// other books of income would take the whole of it, so such a sale is refused.
pub(crate) fn check_tax_system(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
    field: FieldId<Ref<Contract>, impl Sized>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let profile = ctx.tax_profile(org, date)?;
    if profile.is_fop() == profile.tax_system.is_general() {
        errors.push(FieldError::new(
            field.name(),
            "Продаж товарів комітента ведуть юридичні особи на загальній системі та ФОП на єдиному податку: в інших книга доходів взяла б у дохід усі кошти покупця, а доходом комісіонера є лише винагорода (п. 292.4 ПКУ)",
        ));
    }
    Ok(())
}
