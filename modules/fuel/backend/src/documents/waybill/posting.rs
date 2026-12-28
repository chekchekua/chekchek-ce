//! The posting of «Подорожній лист» (П(С)БО 9 п. 16 — at cost by FIFO or the average of the
//! tank, through the costing requests of the core):
//!
//! * refuel rows — transfers into the tank: Dt 203 [fuel, tank] Ct 203 [fuel, source];
//! * within the norm — Dt 23 / 91 / 92 / 93 [expense item; division; product] Ct 203 [tank];
//! * above the norm by the decision of the waybill: unjustified — Dt 949 (policy) [«Перевитрата
//!   палива понад норми»] Ct 203 and the VAT of a conditional supply (п. 198.5 «г» ПКУ,
//!   [`crate::calculators::fuel_conditional`]); justified by an order — the expense account of
//!   the waybill; charged to the driver — Dt 947 [«Нестачі»] Ct 203 (VAT by the flag) and Dt 375
//!   Ct 716;
//! * the turnover registers `fuel.vehicle_work` (km, t·km, hours) and `fuel.vehicle_fuel` (litres by the
//!   norm, the fact, above the norm, the saving).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::core_catalogs::{IncomeItem, Vehicle};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::count::line_no;
use module_sdk_ledger::kinds::{Counterparty, Employee, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::StockAccount;
use module_sdk_ledger::stock::StockAccounts;
use module_sdk_ledger::typed::{Account, Kind, Ref, RegisterRecord, TypedRow};
use module_sdk_ledger::vat::VatRates;

use super::calc::{Calc, compute};
use super::meta::{OverNormReason, T, WaybillHeader};
use crate::calculators::fuel_conditional as conditional;
use crate::domain::consumption;
use crate::model::OVER_NORM_EXPENSE;
use crate::model::policy::OverNormAccount;
use crate::registers::{VehicleFuelRecord, VehicleWorkRecord};

/// The decision on the consumption above the norm with its fields: the posting reads the header
/// as one value and handles every decision (no `_ =>`).
enum OverNorm {
    /// Not justified: other expenses (the account of the policy), the VAT of a conditional
    /// supply by the flag.
    Unjustified,
    /// Justified by an order: the expense account of the waybill, no VAT.
    Justified,
    /// Charged to the driver: 947 and the recovery from the culpable person (375 / 716).
    Driver {
        culpable: Option<Ref<Counterparty>>,
        recovery: Option<Amount>,
    },
}

impl OverNorm {
    fn of(doc: &Document) -> Result<OverNorm> {
        let f = WaybillHeader::F;
        Ok(
            // saturate: a blank reason for the fuel above the norm means the default of the field,
            // unjustified (an expense not counted)
            match doc.header.read(f.over_norm_reason)?.unwrap_or_default() {
                OverNormReason::Unjustified => OverNorm::Unjustified,
                OverNormReason::Justified => OverNorm::Justified,
                OverNormReason::Driver => OverNorm::Driver {
                    culpable: doc.header.read(f.culpable_person)?,
                    recovery: doc.header.read(f.recovery_amount)?,
                },
            },
        )
    }
}

/// The movements of a waybill (`DocumentType::post`).
pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let trip = Trip::load(ctx, doc)?;
    let mut set = MovementSet::new();
    let refuels = trip.refuels(ctx, &mut set)?;
    let next_line = line_no(refuels);
    trip.within_norm(&mut set, next_line);
    if trip.calc.over.is_positive() {
        let decision = OverNorm::of(doc)?;
        set.cost(trip.over_norm(ctx, &decision)?.line(next_line + 1));
        trip.recovery(&decision, &mut set)?;
    }
    trip.turnover(&mut set)?;
    Ok(set)
}

/// A waybill with what its movements share.
struct Trip<'a> {
    doc: &'a Document,
    calc: Calc,
    chart: Chart,
    vehicle: Ref<Vehicle>,
    /// `None`: the entrepreneur himself.
    driver: Option<Ref<Employee>>,
    tank: Ref<Warehouse>,
    fuel: Ref<Item>,
    /// The account of the fuel in the stock (203 by default).
    stock_account: StockAccount,
    /// The litres consumed.
    actual: Qty,
    /// The cost address of the fuel: its account and its analytics (the item of expenses, the
    /// division, the product, the types of the organization).
    address: CostAddress,
}

impl<'a> Trip<'a> {
    fn load(ctx: &PostingCtx<'_>, doc: &'a Document) -> Result<Trip<'a>> {
        let f = WaybillHeader::F;
        let calc = compute(ctx, doc)?;
        let vehicle = doc.header.read_req(f.vehicle)?;
        let driver = doc.header.read(f.driver)?;
        let (Some(tank), Some(fuel)) = (calc.tank, calc.fuel) else {
            return Err(Error::field(
                f.vehicle.name(),
                "Не вказано бак або пальне ТЗ",
            ));
        };
        let stock = StockAccounts::for_posting(ctx)?;
        // The check of the waybill requires the fuel left for the actual method, so the consumption
        // is known before posting; without it the litres would leave the tank unposted.
        let actual = calc.actual.ok_or_else(|| {
            Error::field(
                f.fuel_in.name(),
                "Не заповнено поле «Залишок при поверненні, л»",
            )
        })?;
        Ok(Trip {
            doc,
            chart: ctx.chart()?,
            vehicle,
            driver,
            tank,
            fuel,
            stock_account: stock.of(ctx, &fuel.id())?,
            actual,
            address: doc.header.read_req(f.expense)?,
            calc,
        })
    }

    /// The transfers of the refuels into the tank; gives the number of the rows.
    fn refuels(&self, ctx: &PostingCtx<'_>, set: &mut MovementSet) -> Result<usize> {
        let (tank, fuel) = (self.tank, self.fuel);
        let tank_name = ctx.repr(&tank.id().to_string())?;
        let refuels = self.doc.table(T.refuels)?;
        for (i, row) in refuels.iter().enumerate() {
            let source = row.source;
            let account = Account::parse(&self.stock_account, &self.chart)?;
            set.cost(
                CostingRequest::of_stock(source, fuel, row.qty, account)
                    .cr_account(&self.stock_account)
                    .dr_by_kind(
                        &self.chart,
                        [(Item::CODE, fuel.id()), (Warehouse::CODE, tank.id())],
                    )
                    .transfer_to(tank.id())
                    .content(format!(
                        "Заправка, подорожній лист {}: {} → {tank_name}",
                        self.doc.number,
                        ctx.repr(&source.id().to_string())?,
                    ))
                    .line(line_no(i)),
            );
        }
        Ok(refuels.len())
    }

    /// The consumption within the norm, an expense of the cost address.
    fn within_norm(&self, set: &mut MovementSet, line: i64) {
        let within = consumption::within_norm(self.actual, self.calc.norm_qty);
        if within.is_positive() {
            set.cost(
                self.to_address(within)
                    .content(format!(
                        "Пальне за нормою, подорожній лист {}",
                        self.doc.number
                    ))
                    .line(line),
            );
        }
    }

    /// The litres `qty` of the tank to the cost address of the waybill.
    fn to_address(&self, qty: Qty) -> CostingRequest {
        CostingRequest::of_stock(self.tank, self.fuel, qty, self.address.account.clone())
            .dr_analytics(&self.chart, &self.address.analytics)
            .cr_account(&self.stock_account)
    }

    /// The consumption above the norm by the decision of the waybill, with the VAT of the
    /// conditional supply.
    fn over_norm(&self, ctx: &PostingCtx<'_>, decision: &OverNorm) -> Result<CostingRequest> {
        let over_norm_account = self.calc.policy.over_norm_account;
        let request = match decision {
            // Justified by an order: no conditional supply.
            OverNorm::Justified => {
                return Ok(self.to_address(self.calc.over).content(format!(
                    "Перевитрата палива понад норму (обґрунтовано), подорожній лист {}",
                    self.doc.number
                )));
            }
            OverNorm::Driver { .. } => self.over_to(
                ctx,
                acc::SHORTAGES_AND_SPOILAGE.account(),
                ExpenseItem::SHORTAGE.code(),
                "Перевитрата палива понад норму за рахунок водія",
            )?,
            OverNorm::Unjustified => self.over_to(
                ctx,
                over_norm_account.account(),
                OVER_NORM_EXPENSE.code(),
                "Перевитрата палива понад норму",
            )?,
        };
        let mut request = self.with_supply_vat(ctx, request)?;

        // An unjustified consumption without a culpable person that goes to 947 «Нестачі і втрати
        // від псування цінностей» also goes to Dt 072 until the culprits are found (Інструкція
        // № 291, субрах. 947 і 072; НП(С)БО 9 п. 27). The one calculator `inventory.off_balance`
        // books it, as for «Списання товарів»; 949 has no such entry.
        if matches!(decision, OverNorm::Unjustified)
            && over_norm_account == OverNormAccount::Shortages
        {
            request.attrs = Some(module_sdk_ledger::stock::with_off_balance(
                request.attrs.take(),
            ));
        }
        Ok(request)
    }

    /// The litres above the norm to `account` with the seeded expense item.
    fn over_to(
        &self,
        ctx: &PostingCtx<'_>,
        account: Account,
        item: &str,
        content: &str,
    ) -> Result<CostingRequest> {
        let item = module_sdk_ledger::seeding::require_seeded(ctx, ExpenseItem::CODE, item)?;
        Ok(
            CostingRequest::of_stock(self.tank, self.fuel, self.calc.over, account)
                .dr_by_kind(&self.chart, [(ExpenseItem::CODE, item)])
                .cr_account(&self.stock_account)
                .content(format!("{content}, подорожній лист {}", self.doc.number)),
        )
    }

    /// The VAT of a conditional supply (п. 198.5 «г» ПКУ), if the waybill of a VAT payer charges it.
    fn with_supply_vat(
        &self,
        ctx: &PostingCtx<'_>,
        request: CostingRequest,
    ) -> Result<CostingRequest> {
        let charged = self.doc.header.read(WaybillHeader::F.conditional_supply)? == Some(true)
            && ctx.is_vat_payer(&self.doc.org, self.doc.date)?;
        if !charged {
            return Ok(request);
        }
        // Takes the rate from the card of the fuel, or the basic rate on the date for a card without
        // one (the one rule `module_sdk_ledger::vat::item_rate`, пп. «а» п. 193.1 ПКУ).
        let rates = VatRates::on(ctx, self.doc.date)?;
        let rate = module_sdk_ledger::vat::item_rate_of(ctx, self.fuel, &rates)?;
        Ok(request.with(&conditional::attrs(rate)))
    }

    /// Дт 375 Кт 716: what the driver repays.
    fn recovery(&self, decision: &OverNorm, set: &mut MovementSet) -> Result<()> {
        let OverNorm::Driver {
            culpable: Some(person),
            recovery: Some(amount),
        } = decision
        else {
            return Ok(());
        };
        if !amount.is_positive() {
            return Ok(());
        }
        let income: Ref<IncomeItem> = self
            .doc
            .header
            .read_req(WaybillHeader::F.recovery_income_item)?;
        set.entry(
            acc::entry(
                acc::DAMAGES_RECEIVABLE.with(*person),
                acc::WRITTEN_OFF_ASSETS_RECOVERED.with(Some(income)),
                *amount,
            )
            .content(format!(
                "Відшкодування водієм перевитрати палива, подорожній лист {}",
                self.doc.number
            )),
        );
        Ok(())
    }

    /// The work and the fuel of the vehicle, for the reports.
    fn turnover(&self, set: &mut MovementSet) -> Result<()> {
        let f = WaybillHeader::F;
        let (vehicle, driver) = (self.vehicle, self.driver);
        // A waybill without the odometer counts the mileage of its routes.
        let km = match self.calc.mileage {
            Some(by_odometer) => by_odometer,
            None => self.calc.km,
        };
        // saturate: blank equipment or heater hours count as none
        let hours = |h: Option<kernel::Hours>| Qty::new(h.unwrap_or_default().value());
        set.movement(
            VehicleWorkRecord {
                vehicle,
                driver,
                km: Qty::new(km.value()),
                tkm: Qty::new(self.calc.tkm.value()),
                equipment_hours: hours(self.doc.header.read(f.equipment_hours)?),
                heater_hours: hours(self.doc.header.read(f.heater_hours)?),
            }
            .receipt(),
        );
        set.movement(
            VehicleFuelRecord {
                vehicle,
                driver,
                item: self.fuel,
                norm_qty: self.calc.norm_qty,
                actual_qty: self.actual,
                over_norm_qty: self.calc.over,
                economy_qty: self.calc.economy,
            }
            .receipt(),
        );
        Ok(())
    }
}
