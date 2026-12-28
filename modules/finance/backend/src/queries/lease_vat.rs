//! The VAT of the rent under an operating lease: the lease of property is a supply of services, so a
//! rent of a lessor that is a VAT payer holds VAT.
//!
//! * **The lessee.** The VAT is no expense (НП(С)БО 16 п. 6.3): it waits on 644 for the tax invoice
//!   of the lessor, and the expense is the rent without VAT. The tax credit follows the first event
//!   (п. 198.2 ПКУ), which is either the payment ([`LeaseVat::payment`]) or the services of the
//!   month, taken by the schedule of the contract ([`LeaseVat::services`]).
//! * **The lessor.** The VAT is no income (НП(С)БО 15 п. 6 пп. 6.1). The liabilities follow the first
//!   event (п. 187.1 ПКУ): the payment of the tenant ([`LeaseVat::payment`], Дт 643 Кт 641) or the
//!   act of the services, which is a sale (`trade.sales_invoice`) and books them itself. The
//!   straight-line recognition is no event: the step only closes on 643 the VAT of the rent paid
//!   and supplied ([`crate::queries::lessor_month`]).

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{ContractData, ContractVatMode};
use module_sdk_ledger::kernel::{GrossAmount, NetAmount, Period, VatSplit};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::vat::payment::payment_direction;
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates};

use crate::domain::rent_month::months_paid_for;
use crate::domain::schedule::Row as SchedRow;
use crate::model::changed_rules::OPERATING_LEASE_VAT;
use crate::model::contract::FinContract;
use crate::queries::lease_settlement::LeaseParty;

/// How the rent under a contract holds VAT on a date.
pub struct LeaseVat {
    /// `direction` of the events: the credit of the lessee, the liabilities of the lessor.
    direction: &'static str,
    rates: VatRates,
    rate: VatRate,
    /// The amounts of the schedule are without VAT («ПДВ зверху ціни»).
    on_top: bool,
}

impl LeaseVat {
    /// The VAT of the rent under `c` on `date`. `None` if there is none: the contract is not an
    /// operating lease, the organization (for the lessee, the lessor too) is not a VAT payer, the
    /// contract is «без ПДВ» or the lessor is a nonresident. A contract in a foreign currency keeps
    /// its amounts as they are.
    pub fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        c: &FinContract,
        date: NaiveDate,
    ) -> Result<Option<LeaseVat>> {
        if !acts_on(ctx, &c.org, &OPERATING_LEASE_VAT, date)? {
            return Ok(None);
        }
        let side = match LeaseParty::of(c.kind) {
            Some(LeaseParty::Lessee) => Side::Supplier,
            Some(LeaseParty::Lessor) => Side::Customer,
            None => return Ok(None),
        };
        if c.is_foreign() {
            return Ok(None);
        }
        let Some(direction) =
            payment_direction(ctx, &c.org, date, side, c.counterparty_ref(), c.r())?
        else {
            return Ok(None);
        };
        let rates = VatRates::on(ctx, date)?;
        let rate = rates.standard()?;
        let mode = match ctx.catalog_item_opt(&c.id)? {
            Some(card) => card.data.read(ContractData::F.vat_mode)?,
            None => None,
        };
        Ok(Some(LeaseVat {
            direction,
            rate,
            on_top: mode == Some(ContractVatMode::Excluded),
            rates,
        }))
    }

    /// An amount of the schedule split into the rent without VAT and its VAT.
    fn of_schedule(&self, amount: Amount) -> VatSplit {
        if self.on_top {
            self.rates.on_net(self.rate, NetAmount::from_amount(amount))
        } else {
            self.rates
                .in_gross(self.rate, GrossAmount::from_amount(amount))
        }
    }

    /// The rent of the whole term without VAT (what the straight-line method recognizes).
    pub fn net_total(&self, rows: &[SchedRow]) -> Amount {
        rows.iter().map(|r| self.of_row(r).net().amount()).sum()
    }

    /// The rent of a payment of the schedule.
    pub fn of_row(&self, row: &SchedRow) -> VatSplit {
        self.of_schedule(row.principal)
    }

    /// The services of `month` by the schedule: the amount with VAT and its VAT of the payments for
    /// that month ([`months_paid_for`]), which may be due in the next one.
    pub fn services_of(
        &self,
        rows: &[SchedRow],
        term: (NaiveDate, NaiveDate),
        month: Period,
    ) -> (Amount, Amount) {
        let dates: Vec<NaiveDate> = rows.iter().map(|r| r.date).collect();
        rows.iter()
            .zip(months_paid_for(&dates, term))
            .filter(|(_, paid_for)| *paid_for == month)
            .map(|(r, _)| self.of_schedule(r.principal))
            .fold((Amount::ZERO, Amount::ZERO), |(gross, vat), s| {
                (gross + s.gross().amount(), vat + s.vat())
            })
    }

    /// The first event of the services of a month.
    pub fn services(&self, c: &FinContract, (gross, vat): (Amount, Amount)) -> RegMovement {
        self.event(c, "SHIPMENT", gross, vat)
    }

    /// Whether the prices of the contract exclude the VAT, which is charged on top of them.
    pub fn on_top(&self) -> bool {
        self.on_top
    }

    /// The VAT in money that always holds it: a payment, the rent supplied.
    pub fn in_money(&self, gross: Amount) -> Amount {
        self.rates
            .in_gross(self.rate, GrossAmount::from_amount(gross))
            .vat()
    }

    /// The first event of a payment of `paid`, which always holds the VAT.
    pub fn payment(&self, c: &FinContract, paid: Amount) -> RegMovement {
        self.event(c, "PAYMENT", paid, self.in_money(paid))
    }

    fn event(&self, c: &FinContract, event: &str, gross: Amount, vat: Amount) -> RegMovement {
        VatEvent::new(self.direction, event)
            .party(c.counterparty, c.id)
            .amounts(gross, vat)
            .rate(&self.rates, self.rate.code())
            .movement()
    }
}
