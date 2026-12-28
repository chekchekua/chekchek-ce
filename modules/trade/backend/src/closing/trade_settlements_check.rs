//! Closing step `trade.settlements_check`: diagnostics of the trade documents and settlements of a
//! month (no movements).
//!
//! * `trade.unposted_document` (warning): a trade document of the month is still a draft;
//! * `trade.mutual_debts_offset` (info): a counterparty owes us and we owe it at the same time
//!   (hryvnia contracts), so a debt offset is possible. This is the module's rule
//!   ([`crate::rules::mutual_debts`]), called through the registry;
//! * `trade.advance_and_debt` (info): on one side of a counterparty there is an advance under one
//!   contract and a debt under another;
//! * `trade.fx_settlement_term` (warning): the limit term for the settlements of an export or of an
//!   import advance has run out by the end of the month and the bank still sees it unpaid (Закон
//!   № 2473-VIII ст. 13 ч. 5, Постанова НБУ № 18 п. 14-2; [`fx_term_diagnostics`]);
//! * `trade.fx_import_unmarked` (warning): an import advance under a contract whose card does not
//!   say whether it is under the limit term ([`fx_unmarked_diagnostics`]);
//! * `trade.fx_overpayment_idle` (warning): a buyer's advance in a foreign currency has not moved
//!   since before the month. If the parties agreed to return it in money, «Вимога про повернення
//!   переплати» makes it a monetary item from its date ([`idle_overpayments`]);
//! * `trade.recipient_vat_not_charged` (warning): in the first month under the rule
//!   [`RECIPIENT_VAT_OF_NON_PAYER`], the VAT on the services of nonresidents that the months closed
//!   by an earlier release do not have ([`recipient_vat_of_closed_months`]); in every month, the
//!   VAT that the receipts have not booked ([`receipts_without_recipient_vat`]).

use std::collections::BTreeMap;

use module_sdk_ledger::format;
use module_sdk_ledger::kernel::dates;
use module_sdk_ledger::norms::keys::TAX_LIMITATION_DAYS;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::fixed_through;
use module_sdk_ledger::{Gate, RuleScope};

use crate::documents::codes::{
    CUSTOMER_RETURN, DEBT_OFFSET, PURCHASE_RECEIPT, SALES_ADJUSTMENT, SALES_INVOICE,
    SUPPLIER_RETURN,
};
use crate::documents::common::{
    NO_RECIPIENT_VAT, RecipientOfServices, UAH, charges_recipient_vat, contract_currency,
    recipient_of_services,
};
use crate::documents::purchase_receipt::posting::{
    RecipientVat, booked_recipient_vat, recipient_vat_of_receipt,
};
use crate::model::changed_rules::RECIPIENT_VAT_OF_NON_PAYER;
use crate::reports::RECONCILIATION_ACT;
use crate::rules::TradeNotice;
use module_sdk_ledger::notice::Notice;

/// Code of the step.
pub const CODE: &str = "trade.settlements_check";

/// See the module documentation.
pub struct SettlementsCheck;

/// The balance of one contract in hryvnias.
struct ContractBalance {
    contract: Id,
    amount: Amount,
}

/// Balances of one counterparty: per side, per contract.
#[derive(Default)]
struct CounterpartyBalances {
    customer: Vec<ContractBalance>,
    supplier: Vec<ContractBalance>,
}

impl ClosingStep for SettlementsCheck {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        CODE
    }

    fn label(&self) -> &str {
        "Перевірка розрахунків з контрагентами"
    }

    fn order(&self) -> u32 {
        45
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let mut out = StepOutcome::default();
        out.diagnostics.extend(unposted_documents(cx, org, period)?);

        let (by_counterparty, overpaid) = balances(cx, org, period.last_day())?;
        out.diagnostics
            .extend(advances_and_debts(cx, org, period, &by_counterparty));
        out.diagnostics
            .extend(fx_term_diagnostics(&cx.read(), org, period.last_day())?);
        out.diagnostics
            .extend(fx_unmarked_diagnostics(&cx.read(), org, period.last_day())?);
        out.diagnostics
            .extend(idle_overpayments(&cx.read(), org, period, overpaid)?);
        out.diagnostics
            .extend(recipient_vat_of_closed_months(cx, org, period)?);
        out.diagnostics
            .extend(receipts_without_recipient_vat(cx, org, period)?);
        out.diagnostics.extend(cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[crate::rules::mutual_debts::CODE]),
            Gate::Close,
        )?);

        out.skipped = out.diagnostics.is_empty();
        Ok(out)
    }
}

/// A warning for each trade document of the month that is still a draft.
fn unposted_documents(cx: &StepCtx<'_, '_>, org: &Id, period: Period) -> Result<Vec<Diagnostic>> {
    let types = [
        SALES_INVOICE,
        CUSTOMER_RETURN,
        SALES_ADJUSTMENT,
        PURCHASE_RECEIPT,
        SUPPLIER_RETURN,
        DEBT_OFFSET,
    ];
    let drafts = cx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types.iter().map(|s| s.to_string()).collect()),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        status: Some(DocStatus::Draft),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;

    let mut out = Vec::new();
    for d in drafts {
        let title = cx
            .document_title(&d.id)?
            .unwrap_or_else(|| d.number.clone());
        let notice = Notice::new(
            TradeNotice::UnpostedDocument,
            format!("«{title}» не проведено"),
        )
        .cause("Документ збережено як чернетку: його суми не потрапили в облік і розрахунки")
        .link(Link::Document { id: d.id });
        out.push(Diagnostic::from(notice));
    }
    Ok(out)
}

/// The recipient's VAT (п. 208.2 ПКУ) on the services of nonresidents received in the months that an
/// earlier release closed, for the days in which the tax may be assessed (п. 102.1 ПКУ).
fn recipient_vat_of_closed_months(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    period: Period,
) -> Result<Option<Diagnostic>> {
    let read = cx.read();
    let before = dates::prev_day(period.first_day());
    if fixed_through(&read, org, &RECIPIENT_VAT_OF_NON_PAYER)? != Some(before) {
        return Ok(None);
    }
    let days = TAX_LIMITATION_DAYS.on(&read, before)?;
    let from = before - chrono::Duration::days(days.get());
    let mut total = Amount::ZERO;
    let mut titles = Vec::new();
    for (doc, vat) in recipient_vat_of_receipts(cx, org, (from, before))? {
        let owed = vat.of_month() + vat.of_earlier_months();
        total += owed;
        titles.push(format!(
            "{} — {}",
            receipt_title(&doc),
            format::amount(owed)
        ));
    }
    if !total.is_positive() {
        return Ok(None);
    }
    Ok(Some(Diagnostic::from(
        Notice::new(
            TradeNotice::RecipientVatNotCharged,
            format!(
                "На послуги нерезидентів у закритих місяцях програма не нарахувала ПДВ отримувача {} грн: {}",
                format::amount(total),
                titles.join("; ")
            ),
        )
        .cause(format!("Юридична особа — неплатник ПДВ сама нараховує ПДВ на послуги нерезидента з місцем постачання в Україні (п. 208.2 ПКУ). Програма робить це з цього місяця, а закритих місяців не змінює. Якщо ви не нарахували цей ПДВ самі, подайте розрахунок податкових зобов'язань за місяць послуг або їх оплати, якщо вона була раніше (п. 187.8, 208.4 ПКУ), і проведіть його ручною операцією: за цей рік — Дт рахунка послуг Кт 641, за минулі роки — Дт 44 Кт 641 (НП(С)БО 6 п. 4). {NO_RECIPIENT_VAT}")),
    )))
}

/// The recipient's VAT of the month's receipts that their entries do not have: of the receipts an
/// earlier release posted, which posting again charges, and of the payments of the earlier months,
/// which the accountant charges by their dates (п. 187.8 ПКУ).
fn receipts_without_recipient_vat(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    let read = cx.read();
    let days = (period.first_day(), period.last_day());
    if read.is_vat_payer(org, days.0)? && read.is_vat_payer(org, days.1)? {
        return Ok(Vec::new());
    }
    let mut to_repost = (Amount::ZERO, Vec::new());
    let mut paid_earlier = (Amount::ZERO, Vec::new());
    for (doc, vat) in recipient_vat_of_receipts(cx, org, days)? {
        if !charges_recipient_vat(&read, &doc)? {
            continue;
        }
        let of_month = vat.of_month();
        let booked = booked_recipient_vat(&read, &doc)?;
        if booked < of_month {
            to_repost.0 += of_month - booked;
            to_repost.1.push(format!(
                "{} — {}",
                receipt_title(&doc),
                format::amount(of_month - booked)
            ));
        }
        if vat.of_earlier_months().is_positive() {
            paid_earlier.0 += vat.of_earlier_months();
            let extra = if booked > of_month {
                " (документ нарахував і цей ПДВ: перепроведіть його)"
            } else {
                ""
            };
            paid_earlier.1.push(format!(
                "{} — оплачено раніше: {}{extra}",
                receipt_title(&doc),
                vat.earlier_text()
            ));
        }
    }

    let mut out = Vec::new();
    if to_repost.0.is_positive() {
        out.push(Diagnostic::from(
            Notice::new(
                TradeNotice::RecipientVatNotCharged,
                format!(
                    "Надходження послуг нерезидентів не мають ПДВ отримувача {} грн: {}. Відкрийте місяць і перепроведіть їх: програма нарахує податок",
                    format::amount(to_repost.0),
                    to_repost.1.join("; ")
                ),
            )
            .cause(format!(
                "Документи проведено до оновлення програми або до зміни договору чи оплати. Якщо ви вже провели цей ПДВ ручною операцією, скасуйте її. {NO_RECIPIENT_VAT}"
            )),
        ));
    }
    if paid_earlier.0.is_positive() {
        out.push(Diagnostic::from(
            Notice::new(
                TradeNotice::RecipientVatNotCharged,
                format!(
                    "ПДВ отримувача {} грн виник датою оплати послуг у попередніх місяцях, надходження його не нараховують: {}",
                    format::amount(paid_earlier.0),
                    paid_earlier.1.join("; ")
                ),
            )
            .cause(format!(
                "Податок виникає датою оплати або акта — що раніше (п. 187.8 ПКУ). Якщо ви не нарахували цей ПДВ самі, проведіть його ручною операцією датою оплати, а якщо місяць закрито — датою акта (Дт рахунка послуг Кт 641) і подайте розрахунок податкових зобов'язань за місяць кожної оплати (п. 208.4 ПКУ). {NO_RECIPIENT_VAT}"
            )),
        ));
    }
    Ok(out)
}

/// «№ 5 від 10.12.2026».
fn receipt_title(doc: &Document) -> String {
    format!(
        "№ {} від {}",
        doc.number,
        module_sdk_ledger::kernel::format_date_ua(doc.date)
    )
}

/// The posted receipts of a legal entity with the recipient's VAT from the first to the last of
/// `days`, and that VAT.
fn recipient_vat_of_receipts(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    days: (Date, Date),
) -> Result<Vec<(Document, RecipientVat)>> {
    let read = cx.read();
    let receipts = cx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(vec![PURCHASE_RECEIPT.to_string()]),
        from: Some(days.0),
        to: Some(days.1),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })?;

    let mut out = Vec::new();
    for d in receipts {
        let doc = read.document(&d.id)?;
        if recipient_of_services(&read, &doc)? != Some(RecipientOfServices::LegalEntity) {
            continue;
        }
        // A receipt the program cannot value any more has its own refusal.
        let vat = module_sdk_ledger::unless_refused(recipient_vat_of_receipt(&read, &doc))?;
        if let Some(vat) = vat {
            out.push((doc, vat));
        }
    }
    Ok(out)
}

/// The settlements at the end of `on` by counterparty and, from the same balances without reading
/// the register again, the buyers' advances in a foreign currency.
fn balances(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    on: Date,
) -> Result<(BTreeMap<Id, CounterpartyBalances>, Vec<Overpaid>)> {
    let f = module_sdk_ledger::settlements::SettlementRecord::F;
    let mut by_counterparty: BTreeMap<Id, CounterpartyBalances> = BTreeMap::new();
    let mut overpaid = Vec::new();
    for r in cx.balance(
        "settlements",
        org,
        MomentBound::end_of_day(on),
        &DimFilter::new(),
        &["counterparty", "contract", "side"],
    )? {
        let (Some(counterparty), Some(contract)) =
            (r.ref_id(f.counterparty)?, r.ref_id(f.contract)?)
        else {
            continue;
        };
        let currency = match cx.catalog_item_opt(&contract)? {
            Some(c) => Some(contract_currency(&cx.read(), &c)?),
            None => None,
        };
        let entry = by_counterparty.entry(counterparty).or_default();
        let amount = r.amount(f.amount.name())?;
        let balance = ContractBalance { contract, amount };
        if r.dim("side") == Some("SUPPLIER") {
            entry.supplier.push(balance);
            continue;
        }

        entry.customer.push(balance);
        let cur = r.amount(f.cur_amount.name())?;
        if let Some(currency) = currency.filter(|c| c != UAH)
            && cur.is_negative()
            && amount.is_negative()
        {
            let currency = module_sdk_ledger::kernel::Currency::parse(&currency)
                .map_err(|e| Error::validation(e.to_string()))?;
            overpaid.push(Overpaid {
                counterparty,
                contract,
                cur: module_sdk_ledger::kernel::CurAmount::new(cur, currency),
            });
        }
    }
    Ok((by_counterparty, overpaid))
}

/// A notice for each side of a counterparty with an advance under one contract and a debt under
/// another.
fn advances_and_debts(
    cx: &StepCtx<'_, '_>,
    org: &Id,
    period: Period,
    by_counterparty: &BTreeMap<Id, CounterpartyBalances>,
) -> Vec<Diagnostic> {
    let names = cx.names();
    let mut out = Vec::new();
    for (cp, balances) in by_counterparty {
        let sides = [
            ("покупцем", &balances.customer),
            ("постачальником", &balances.supplier),
        ];
        for (side, rows) in sides {
            let advance = rows.iter().find(|b| b.amount.is_negative());
            let debt = rows.iter().find(|b| b.amount.is_positive());
            let (Some(advance), Some(debt)) = (advance, debt) else {
                continue;
            };
            let notice = Notice::new(
                TradeNotice::AdvanceAndDebt,
                format!(
                    "{}: аванс {} за договором «{}» і борг {} за договором «{}»",
                    names.get(&cp.to_string()),
                    format::amount(-advance.amount),
                    names.get(&advance.contract.to_string()),
                    format::amount(debt.amount),
                    names.get(&debt.contract.to_string())
                ),
            )
            .cause(format!(
                "Розрахунки з {side} ведуться за договорами: аванс одного договору не зараховується в борг іншого"
            ))
            .link(Link::Report {
                code: RECONCILIATION_ACT.to_string(),
                params: json!({
                    "org": org,
                    "from": period.first_day(),
                    "to": period.last_day(),
                    "counterparty": cp,
                }),
            });
            out.push(Diagnostic::from(notice));
        }
    }
    out
}

/// A warning for each operation under currency supervision whose limit term has run out by `at`
/// (the last day of the month), with the penalty estimated as of that day. The program does not
/// book the penalty (the tax authority decides it, ст. 13 ч. 8 Закону № 2473-VIII).
fn fx_term_diagnostics(ctx: &ReadCtx<'_>, org: &Id, at: Date) -> Result<Vec<Diagnostic>> {
    use crate::queries::fx_supervision::{self, FxKind, open_operations};
    let mut out = Vec::new();
    let names = ctx.names();
    for op in open_operations(ctx, *org, MomentBound::end_of_day(at), None)? {
        let pen = fx_supervision::penalty(ctx, &op, at)?;
        if pen.days == 0 {
            continue;
        }
        let what = match op.kind {
            FxKind::Export => format!(
                "Експорт за {}: не надійшло {} {}",
                op.title,
                format::amount(op.unpaid),
                op.currency.as_str()
            ),
            FxKind::ImportAdvance => format!(
                "Аванс за імпорт товарів ({}): не поставлено товару на {} {}",
                op.title,
                format::amount(op.unpaid),
                op.currency.as_str()
            ),
        };
        out.push(
            Diagnostic::from(Notice::new(TradeNotice::FxSettlementTerm, format!(
                    "{}, {what}: граничний строк розрахунків ({} днів, п. 14-2 Постанови НБУ № 18) сплив {}",
                    names.get(&op.counterparty.to_string()),
                    op.term_days,
                    format::date(op.deadline)
                ),
            )
            .cause(format!(
                "Пеня — за кожен день прострочення (ст. 13 ч. 5 Закону № 2473-VIII): на {} — {} дн., орієнтовно {}. Пеню нараховує податковий орган; програма її не проводить",
                format::date(at),
                pen.days,
                format::money(pen.amount)
            ))
            .link(Link::Report {
                code: crate::reports::FX_SETTLEMENT_TERMS.to_string(),
                params: serde_json::to_value(TermsLink { org: *org, date: at })?,
            })),
        );
    }
    Ok(out)
}

/// A warning for each import advance at `at` whose contract does not say whether the limit term
/// applies: without the mark nothing watches its term.
fn fx_unmarked_diagnostics(ctx: &ReadCtx<'_>, org: &Id, at: Date) -> Result<Vec<Diagnostic>> {
    use crate::queries::fx_supervision::{unmarked_advances, unmarked_notice};
    let names = ctx.names();
    Ok(unmarked_advances(ctx, *org, MomentBound::end_of_day(at))?
        .iter()
        .map(|op| Diagnostic::from(unmarked_notice(&names, op)))
        .collect())
}

/// Parameters of a warning's link to the report of the limit terms.
#[derive(serde::Serialize)]
struct TermsLink {
    org: Id,
    date: Date,
}

/// A buyer's advance under a contract in a foreign currency at the end of the month (the register
/// `settlements`, the side of the customer, negative in the currency and in hryvnias).
struct Overpaid {
    counterparty: Id,
    contract: Id,
    /// The balance in the currency of the contract (negative).
    cur: module_sdk_ledger::kernel::CurAmount,
}

/// Warns about buyers' advances under contracts in a foreign currency (`overpaid`, from the
/// balances of the step) whose last movement in the currency was before the month: such an
/// overpayment has stayed unchanged for longer than the period. An advance is a non-monetary item
/// and is not revalued at the balance date (НП(С)БО 21 п. 7). If the parties have determined that
/// it is to be returned in money, it is a monetary item from the date of that document, which the
/// program learns of only from «Вимога про повернення переплати». A buyer's demand that was known
/// before the balance date but entered later is a reason to repost the month (НП(С)БО 6 п. 17; a
/// later demand does not change it).
fn idle_overpayments(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    overpaid: Vec<Overpaid>,
) -> Result<Vec<Diagnostic>> {
    use module_sdk_ledger::settlements::{REGISTER, SettlementRecord, Side, filter};
    let f = SettlementRecord::F;
    let at = MomentBound::end_of_day(period.last_day());
    let names = ctx.names();
    let mut out = Vec::new();
    for Overpaid {
        counterparty: cp,
        contract,
        cur,
    } in overpaid
    {
        // Finds the last movement of the contract in the currency (a revaluation of its hryvnias
        // moves no currency).
        let q = module_sdk_ledger::registers::MovementQuery::new(REGISTER, *org)
            .filter(filter(cp, contract, Side::Customer))
            .through(at);
        let mut last: Option<Date> = None;
        for m in ctx.movements(&q)? {
            if !m.row.amount(f.cur_amount.name())?.is_zero() {
                last = last.max(Some(m.moment.date));
            }
        }
        let Some(last) = last.filter(|d| *d < period.first_day()) else {
            continue;
        };
        out.push(
            Diagnostic::from(Notice::new(TradeNotice::FxOverpaymentIdle, format!(
                    "{}: переплата {} {} за договором «{}» без руху з {}",
                    names.get(&cp.to_string()),
                    format::amount(-cur.amount()),
                    cur.currency().as_str(),
                    names.get(&contract.to_string()),
                    format::date(last)
                ),
            )
            .cause("Переплата покупця в іноземній валюті — аванс, немонетарна стаття: на дату балансу її не переоцінюють (НП(С)БО 21 п. 7). Якщо сторони визначили, що її повернуть грошима, від дати такого документа вона монетарна стаття: курсові різниці — на дату балансу й на дату повернення (п. 4, 7, 8)")
            .link(Link::Report {
                code: crate::reports::SETTLEMENTS.to_string(),
                params: serde_json::to_value(SettlementsLink {
                    org: *org,
                    date: period.last_day(),
                    side: Side::Customer.code(),
                })?,
            })),
        );
    }
    Ok(out)
}

/// The parameters of a warning's link to the report on settlements with buyers.
#[derive(serde::Serialize)]
struct SettlementsLink {
    org: Id,
    date: Date,
    side: &'static str,
}
