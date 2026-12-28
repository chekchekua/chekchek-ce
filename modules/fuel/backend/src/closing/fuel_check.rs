//! The closing step `fuel.check` «Подорожні листи і залишки в баках»: before the cost of the month
//! (order 29, the step `inventory.costing_check` is 30), it compares every posted waybill of the
//! month with what the program would compute for it now.
//!
//! A back-dated waybill, a back-dated norm order or an unposted refuelling make the chain of a
//! vehicle inconsistent (documents are not blocked). The fix of every finding is «Перепровести
//! подорожні листи» (`fuel.waybill.repost`) from the date of the first waybill.

use module_sdk_ledger::closing::StepKind;
use module_sdk_ledger::kernel;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;
use module_sdk_ledger::{Gate, RuleScope};

use crate::documents::waybill::repost::recomputed;
use crate::documents::waybill::{self, Calc, DOC_TYPE, Snapshot, WaybillHeader};
use crate::domain::norms;
use crate::queries::waybills::posted_waybills;
use crate::rules::notices::FuelNotice;

module_sdk_ledger::closing_step_kind!(
    /// The closing step «Подорожні листи і залишки в баках».
    pub FuelCheckStep = "fuel.check"
);

pub const STEP: &str = FuelCheckStep::CODE;

pub struct FuelCheck;

impl ClosingStep for FuelCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        STEP
    }

    fn label(&self) -> &str {
        "Подорожні листи і залишки в баках"
    }

    fn order(&self) -> u32 {
        29
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        // The rules of the module for the documents of the month (`fuel.tank_bounds`,
        // `fuel.register_matches_ledger`): a business rule that the commit only recorded (a refuel
        // by a document of another module) stops the closing here.
        let rules = cx.check_rules(org, period, &RuleScope::area("fuel"), Gate::Close)?;
        let read = cx.read();
        let mut out = StepOutcome::default();
        out.diagnostics.extend(rules);
        let waybills = posted_waybills(
            &read,
            org,
            period.first_day(),
            Some(period.last_day()),
            None,
        )?;
        let vat_payer = read.is_vat_payer(org, period.last_day())?;
        for waybill in &waybills {
            let check = WaybillCheck {
                doc: waybill,
                out: &mut out.diagnostics,
            };
            check.run(&read, vat_payer)?;
        }
        out.diagnostics.extend(unposted(&read, org, period)?);
        Ok(out)
    }
}

/// The waybills of the month left as drafts.
fn unposted(read: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<Diagnostic>> {
    let drafts = read.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![DOC_TYPE.into()]),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(DocStatus::Draft),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;
    Ok(drafts
        .iter()
        .map(|d| {
            Diagnostic::from(
                Notice::new(
                    FuelNotice::Unposted,
                    format!(
                        "Подорожній лист {} від {} не проведено",
                        d.number,
                        kernel::format_date_ua(d.date)
                    ),
                )
                .cause("Пальне за цим листом не списано, залишок у баку завищено")
                .link(Link::Document { id: d.id }),
            )
        })
        .collect())
}

/// A posted waybill against what the program computes for it now.
struct WaybillCheck<'a> {
    doc: &'a Document,
    out: &'a mut Vec<Diagnostic>,
}

impl WaybillCheck<'_> {
    fn run(mut self, read: &ReadCtx<'_>, vat_payer: bool) -> Result<()> {
        let (stored, fresh) = recomputed(read, self.doc)?;
        self.tank_and_norm(&stored, &fresh);
        self.odometer(&waybill::compute(read, self.doc)?)?;
        if vat_payer {
            self.supply_vat()?;
        }
        Ok(())
    }

    fn finding(&mut self, code: FuelNotice, text: String, cause: &str) {
        self.out.push(Diagnostic::from(
            Notice::new(code, text)
                .cause(cause)
                .link(Link::Document { id: self.doc.id }),
        ));
    }

    /// The fuel on departure and the norm; a changed tank explains a changed norm, so only the
    /// first is reported.
    fn tank_and_norm(&mut self, stored: &Snapshot, fresh: &Snapshot) {
        let date = kernel::format_date_ua(self.doc.date);
        let number = &self.doc.number;
        if stored.fuel_out != fresh.fuel_out || stored.refuel_qty != fresh.refuel_qty {
            let text = format!(
                "Подорожній лист {number} від {date}: залишок при виїзді {} л і заправлено {} л, а за обліком — {} л і {} л",
                litres(stored.fuel_out),
                litres(stored.refuel_qty),
                litres(fresh.fuel_out),
                litres(fresh.refuel_qty)
            );
            self.finding(
                FuelNotice::TankMismatch,
                text,
                "Після проведення листа заднім числом введено інший лист, заправку чи списання з цього бака",
            );
        } else if stored.norm_differs(fresh) {
            let text = format!(
                "Подорожній лист {number} від {date}: норма {} л розрахована не за чинним наказом (зараз — {} л)",
                litres(stored.norm_qty),
                litres(fresh.norm_qty)
            );
            self.finding(
                FuelNotice::NormChanged,
                text,
                "Наказ про норми витрат палива проведено або змінено заднім числом",
            );
        }
    }

    /// The chain of the odometer from the previous waybill.
    fn odometer(&mut self, calc: &Calc) -> Result<()> {
        let departure = self.doc.header.read(WaybillHeader::F.odometer_out)?;
        let (Some(departure), Some((prev_in, prev))) = (departure, &calc.odometer_prev) else {
            return Ok(());
        };
        let number = &self.doc.number;
        if departure < *prev_in {
            // Without a previous waybill the odometer is that of the start of the books.
            let of_waybill = match prev {
                Some(prev) => format!(" {}", prev.number),
                None => String::new(),
            };
            let text = format!(
                "Подорожній лист {number}: показник при виїзді {} менший, ніж при поверненні в попередньому листі{of_waybill} ({})",
                norms::plain(departure),
                norms::plain(*prev_in)
            );
            self.finding(
                FuelNotice::OdometerBack,
                text,
                "Лист заднім числом вставлено в ланцюжок показників одометра",
            );
        } else if departure > *prev_in {
            let text = format!(
                "Подорожній лист {number}: пробіг {} км між листами не облікований",
                norms::plain(prev_in.distance_to(departure))
            );
            self.finding(
                FuelNotice::OdometerGap,
                text,
                "Немає подорожнього листа на частину пробігу",
            );
        }
        Ok(())
    }

    /// A consumption above the norm of a VAT payer without the conditional supply.
    fn supply_vat(&mut self) -> Result<()> {
        let Some(over) = self.doc.header.read(WaybillHeader::F.over_norm_qty)? else {
            return Ok(());
        };
        if waybill::validate::over_norm_without_vat(self.doc, over)? {
            let text = format!(
                "Подорожній лист {}: перевитрата {} л без ПЗ з ПДВ (п. 198.5 ПКУ)",
                self.doc.number,
                norms::litres(over)
            );
            self.finding(
                FuelNotice::OverNormNoVatClosing,
                text,
                "Бухгалтер зняв позначку «Нараховувати ПЗ з ПДВ»",
            );
        }
        Ok(())
    }
}

/// Litres of a stored or a computed field; a blank one shows zero litres.
fn litres(value: Option<Qty>) -> String {
    norms::litres(match value {
        Some(value) => value,
        None => Qty::ZERO,
    })
}
