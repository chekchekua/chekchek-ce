//! «Контроль граничних строків розрахунків ЗЕД» (`trade.fx_settlement_terms`): exports of goods not
//! yet paid and import advances (for goods or services) not yet delivered, as the bank counts them
//! on a date, with the term in days (general, or special for the goods), the last day of the limit
//! term, the days left or overdue and the penalty estimate (Закон № 2473-VIII ст. 13 ч. 5;
//! Постанова НБУ № 18 п. 14-2, 14-6). The read model is [`crate::queries::fx_supervision`].
//! chekchek does not book the penalty: the tax authority decides it in an audit act (ст. 13 ч. 8).

use chrono::NaiveDate;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{FieldSet, Ref, ReportParams, ReportRow, ReportRowValues, TypedRow};

use crate::model::norms::{FX_MIN_AMOUNT, FX_TERM_COUNT, FX_TERMS_BEFORE_2019};
use crate::queries::fx_supervision::{self, FxKind, unmarked_advances, unmarked_notice};
use crate::rules::TradeNotice;

/// Report code.
pub const FX_SETTLEMENT_TERMS: &str = "trade.fx_settlement_terms";

pub struct FxSettlementTermsReport;

/// The parameters: the organization, the date and the kind of the operations.
#[derive(ReportParams, Debug, Clone, PartialEq)]
pub struct TermsParams {
    #[field(label = "Організація")]
    pub org: Ref<Organization>,
    #[field(label = "На дату")]
    pub date: Date,
    /// Only the exports or only the advances for an import (the signals of «Продаж» and
    /// «Закупівля»); both if empty.
    #[field(label = "Вид операції")]
    pub kind: Option<FxKind>,
}

/// A row for one operation (the `document` cell with the operation's document is added to it).
#[derive(ReportRow, Debug, Default, Clone)]
struct TermRow {
    #[column(label = "Контрагент")]
    counterparty: String,
    #[column(label = "Договір")]
    contract: String,
    #[column(label = "Операція")]
    kind: String,
    #[column(label = "Документ")]
    title: String,
    #[column(label = "Дата відліку")]
    start_date: Option<NaiveDate>,
    #[column(label = "Валюта")]
    currency: String,
    #[column(label = "Не оплачено (у валюті)", currency_of = Self::F.currency)]
    cur_amount: Option<CurAmount>,
    #[column(label = "З них погашено заліком", currency_of = Self::F.currency)]
    offset_amount: Option<CurAmount>,
    /// The term of the operation: the general one or the special one of its goods (Постанова НБУ
    /// № 67).
    #[column(label = "Строк, днів")]
    term_days: i64,
    #[column(label = "Граничний строк")]
    deadline: Option<NaiveDate>,
    #[column(label = "Днів до строку")]
    days_left: i64,
    #[column(label = "Днів прострочення")]
    days_overdue: i64,
    #[column(label = "Курс НБУ дня порушення")]
    penalty_rate: Option<Rate>,
    #[column(label = "Пеня, орієнтовно")]
    penalty_estimate: Option<Amount>,
}

impl Report for FxSettlementTermsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            FX_SETTLEMENT_TERMS,
            "Контроль граничних строків розрахунків ЗЕД",
        )
        .keywords(&[
            "валютний нагляд",
            "граничний строк",
            "експорт",
            "імпорт",
            "пеня",
        ])
        .params(TermsParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p = TermsParams::read(&module_sdk_ledger::report::params_object(params)?)?;
        let (org, at) = (p.org.id(), p.date);
        let names = ctx.names();
        let mut result = ReportResult::new(
            "Контроль граничних строків розрахунків ЗЕД",
            format!("на {}", module_sdk_ledger::format::date(at)),
            TermRow::columns(),
        );
        let asked = |kind: FxKind| p.kind.is_none_or(|k| k == kind);
        let supervised = fx_supervision::supervised(ctx, org, MomentBound::end_of_day(at), None)?;
        for op in supervised.operations {
            if !asked(op.kind) {
                continue;
            }
            let pen = fx_supervision::penalty(ctx, &op, at)?;
            let cur = |a: Amount| CurAmount::new(a, op.currency);
            let row = TermRow {
                counterparty: names.get(&op.counterparty.to_string()),
                contract: names.get(&op.contract.to_string()),
                kind: op.kind.label().to_string(),
                title: op.title.clone(),
                start_date: Some(op.start),
                currency: op.currency.as_str().to_string(),
                cur_amount: Some(cur(op.unpaid)),
                offset_amount: op.offset.is_positive().then(|| cur(op.offset)),
                term_days: i64::from(op.term_days),
                deadline: Some(op.deadline),
                days_left: crate::domain::fx_term::days_left(op.deadline, at),
                days_overdue: pen.days,
                penalty_rate: pen.rate,
                penalty_estimate: Some(pen.amount),
            };
            result.rows.push(
                ReportRow::of(0, &row)
                    .cell("document", op.document)
                    .drill(TermRow::F.title.name(), Drill::document(op.document)),
            );
        }
        let minor = supervised.minor.iter().filter(|k| asked(**k)).count();
        if minor > 0
            && let Some(min) = FX_MIN_AMOUNT.on(ctx, at)?
        {
            result.notice(Notice::new(
                TradeNotice::FxMinorOperations,
                format!(
                    "Не показано операцій, менших за {} або з меншим залишком: {minor}. Граничні строки на них не поширюються.",
                    module_sdk_ledger::format::money(min)
                ),
            ));
        }
        if p.kind != Some(FxKind::Export) {
            for op in unmarked_advances(ctx, org, MomentBound::end_of_day(at))? {
                result.notice(unmarked_notice(&names, &op));
            }
        }
        // The books reach before 07.02.2019 (the start of the accounting, else the date): the
        // operations of Закон № 185/94-ВР are not under the control of the program.
        let start = match ctx
            .catalog_item(&org)?
            .data
            .read(module_sdk_ledger::core_catalogs::OrganizationData::F.accounting_start_date)?
        {
            Some(start) => start.min(at),
            // A card without the start of the accounting: the books reach the report date.
            None => at,
        };
        if FX_TERM_COUNT.on(ctx, start)?.is_none() {
            result.notice(Notice::new(
                TradeNotice::FxTermsBefore2019,
                FX_TERMS_BEFORE_2019,
            ));
        }
        Ok(result)
    }
}
