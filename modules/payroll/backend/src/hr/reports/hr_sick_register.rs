//! Report `hr.sick_register` «Реєстр листків непрацездатності (ЕЛН)».

use chrono::NaiveDate;
use module_sdk_ledger::kernel::Days;
use module_sdk_ledger::kernel::count;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, ReportRowValues, TypedRow};

use crate::domain::text::{OrBlank, fmt_date};
use crate::hr::print::common::enum_label;
use crate::hr::queries::employment::doc_types;
use crate::hr::reports::common::{RangeParams, order_text, read_params, repr};
use crate::payroll::{MaternityLeaveHeader, SICK_CAUSES, SickLeaveHeader};

/// A register row: a sick-leave or maternity certificate (ЕЛН). A zero amount is left blank.
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq)]
pub struct SickRegisterRow {
    #[column(label = "№ з/п")]
    pub n: i64,
    #[column(label = "Працівник")]
    pub name: String,
    #[column(label = "Табельний номер")]
    pub tab_number: String,
    #[column(label = "Номер ЕЛН")]
    pub certificate: String,
    #[column(label = "Причина")]
    pub cause: String,
    #[column(label = "З")]
    pub from: NaiveDate,
    #[column(label = "По")]
    pub to: NaiveDate,
    #[column(label = "Календарних днів")]
    pub days: Days,
    #[column(label = "Днів роботодавця")]
    pub employer_days: Days,
    #[column(label = "Сума роботодавця")]
    pub employer_amount: Option<Amount>,
    #[column(label = "Днів ПФУ")]
    pub pfu_days: Days,
    #[column(label = "Сума ПФУ")]
    pub pfu_amount: Option<Amount>,
    #[column(label = "ЕЛН сформовано")]
    pub eln_formed_on: Option<NaiveDate>,
    #[column(label = "Заяву-розрахунок подано")]
    pub claim_date: Option<NaiveDate>,
    #[column(label = "Документ")]
    pub document: String,
}

/// The register totals (zeros included).
#[derive(module_sdk_ledger::typed::ReportRow, Debug, Clone, PartialEq)]
struct SickRegisterTotals {
    #[column(label = "Сума роботодавця")]
    employer_amount: Amount,
    #[column(label = "Сума ПФУ")]
    pfu_amount: Amount,
}

/// A money cell of a flow column: a zero is left blank (`ReportRow::amount`).
fn flow(a: Amount) -> Option<Amount> {
    (!a.is_zero()).then_some(a)
}

/// The calendar days of `start..=end`.
fn calendar_days(start: NaiveDate, end: NaiveDate) -> Days {
    Days::new((end - start).num_days() + 1)
}

/// The cause of a leave and what the employer and the PFU pay for it.
struct LeavePay {
    cause: String,
    certificate: String,
    employer_days: Days,
    employer: Amount,
    pfu_days: Days,
    pfu: Amount,
}

impl LeavePay {
    fn of(d: &Document, start: NaiveDate, end: NaiveDate) -> Result<Self> {
        if d.doc_type != doc_types::SICK_LEAVE {
            let f = MaternityLeaveHeader::F;
            return Ok(LeavePay {
                cause: "Вагітність і пологи".into(),
                certificate: d.header.read_or_default(f.certificate)?,
                employer_days: Days::new(0),
                employer: Amount::ZERO,
                pfu_days: calendar_days(start, end),
                pfu: d.header.read_or_default(f.amount)?,
            });
        }
        let f = SickLeaveHeader::F;
        Ok(LeavePay {
            cause: enum_label(SICK_CAUSES, &d.header.text_at(f.cause)?),
            certificate: d.header.read_or_default(f.certificate)?,
            employer_days: d.header.read_or_default(f.employer_days)?,
            employer: d.header.read_or_default(f.employer_amount)?,
            pfu_days: d.header.read_or_default(f.pfu_days)?,
            pfu: d.header.read_or_default(f.pfu_amount)?,
        })
    }
}

/// `hr.sick_register` «Реєстр листків непрацездатності (ЕЛН)».
pub struct SickRegister;

impl Report for SickRegister {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of("hr.sick_register", "Реєстр листків непрацездатності (ЕЛН)")
            .params(RangeParams::field_metas())
            .sortable(false)
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: RangeParams = read_params(params)?;
        let org = p.org.id();
        let (from, to) = p.range()?;
        let mut result = ReportResult::new(
            "Реєстр листків непрацездатності (ЕЛН)",
            format!(
                "{}–{}; перші 5 днів — за рахунок роботодавця (абз. 2 ч. 2 ст. 15 Закону № 1105-XIV), за нещасного випадку на виробництві з 04.04.2025 — 17 днів (абз. 3 ч. 3 ст. 36); решта — ПФУ за заявою-розрахунком (ст. 26)",
                fmt_date(from),
                fmt_date(to)
            ),
            SickRegisterRow::columns(),
        );
        let docs = ctx.all_documents(&DocFilter {
            org: Some(org),
            types: Some(vec![
                doc_types::SICK_LEAVE.into(),
                doc_types::MATERNITY_LEAVE.into(),
            ]),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ascending: true,
            ..Default::default()
        })?;
        let mut list = Vec::new();
        for d in docs {
            let dates = (
                d.header.get_date("startDate")?,
                d.header.get_date("endDate")?,
            );
            let (Some(start), Some(end)) = dates else {
                continue;
            };
            if end < from || start > to {
                continue;
            }
            let name = repr(ctx, d.header.get_id("employee")?)?;
            list.push((start, end, name, d));
        }
        list.sort_by_cached_key(|(start, _, name, _)| {
            (*start, module_sdk_ledger::catalog::uk_sort_key(name))
        });

        let (mut te, mut tp) = (Amount::ZERO, Amount::ZERO);
        for (n, (start, end, name, d)) in list.into_iter().enumerate() {
            let pay = LeavePay::of(&d, start, end)?;
            te += pay.employer;
            tp += pay.pfu;
            let tab_number = match d.header.get_id("employee")? {
                Some(id) => ctx.catalog_item_opt(&id)?.map(|i| i.code).or_blank(),
                None => String::new(),
            };
            // The payroll documents «Тимчасова непрацездатність» and «Відпустка у зв'язку з
            // вагітністю та пологами» (m-pay): read by their keys.
            let row = SickRegisterRow {
                n: count::line_no(n),
                name,
                tab_number,
                certificate: pay.certificate,
                cause: pay.cause,
                from: start,
                to: end,
                days: calendar_days(start, end),
                employer_days: pay.employer_days,
                employer_amount: flow(pay.employer),
                pfu_days: pay.pfu_days,
                pfu_amount: flow(pay.pfu),
                eln_formed_on: d.header.get_date("elnFormedOn")?,
                claim_date: d.header.get_date("claimDate")?,
                document: order_text(&d),
            };
            result.rows.push(
                ReportRow::of(0, &row).drill(SickRegisterRow::F.document, Drill::document(d.id)),
            );
        }
        result.totals = SickRegisterTotals {
            employer_amount: te,
            pfu_amount: tp,
        }
        .cells();
        Ok(result)
    }
}
