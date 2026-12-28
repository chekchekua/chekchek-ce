//! The closing step `vat.control` (order 50): the diagnostics of the VAT controls of a month
//! (see [`crate::control`]).

mod checks;
mod issued;

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{AnyDocRef, TypedRow};
use module_sdk_ledger::{Gate, RuleScope};

use checks::{
    control_diagnostics, filed_differs, goods_not_supplied, self_invoices_over_write_off,
};

use crate::control::queries::ratios::{
    ContractControl, adjustment_expected, compute, credit_at_risk, key_label,
};
use crate::invoices::documents::incoming_tax_invoice::{self, RegistrationState, Term, Waiting};
use crate::invoices::documents::{INCOMING, INCOMING_ADJUSTMENT, TAX_INVOICE};
use crate::invoices::queries::first_event::ContractKey;
use crate::invoices::queries::input_credit::schedule;
use crate::invoices::registers::erpn::status_lines::issued_documents;
use crate::model::rates::{money, ua_date};
use crate::rules::notices::VatNotice;
use crate::vat_return::queries::declaration::line15::{self, Decrease, InvoiceTerm};
use module_sdk_ledger::notice::Notice;

/// A contract with the first events of its purchases and the tax invoices registered for them, with
/// VAT.
type Balance = (ContractKey, Amount, Amount);

/// Diagnostics of the VAT controls for a period as of `today`.
pub fn diagnostics(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    today: NaiveDate,
) -> Result<(Vec<Diagnostic>, bool)> {
    let controls = compute(ctx, org, period)?;
    let docs = issued_documents(ctx, org, period.first_day(), period.last_day())?;
    let incoming = ctx.document_exists(&DocFilter {
        org: Some(*org),
        types: Some(vec![INCOMING.into(), INCOMING_ADJUSTMENT.into()]),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        include_deleted: Some(false),
        ..Default::default()
    })?;
    let risk = credit_at_risk(ctx, org, period)?;
    let waiting = incoming_tax_invoice::waiting(ctx, org, period.last_day(), today)?;
    let expected = adjustment_expected(ctx, org, period)?;
    let extra = control_diagnostics(ctx, org, period)?;
    // A month may have no document of VAT but the payable written off.
    let mut written_off = refund_self_invoice_missing(ctx, org, period)?;
    written_off.extend(write_off_without_liability(ctx, org, period)?);
    written_off.extend(self_invoices_over_write_off(ctx, org, period, &docs)?);
    let active = controls.iter().any(|c| {
        *c != ContractControl {
            key: c.key,
            ..Default::default()
        }
    }) || !docs.is_empty()
        || incoming
        || !risk.is_empty()
        || !waiting.is_empty()
        || !expected.is_empty()
        || !extra.is_empty()
        || !written_off.is_empty();
    if !active {
        return Ok((Vec::new(), false));
    }
    // The coverage of the first event by the tax invoices and of its decreases by the adjustments
    // are the registry rules `vat.invoices_cover_first_event` and `vat.adjustments_cover_decreases`
    // (one check, one rule), as is the balance of 643 (`vat.pending_liabilities_match_643`). The
    // step adds their findings.
    let mut out = issued::remarks(ctx, &docs, today)?;
    out.extend(goods_not_supplied(ctx, org, period)?);
    out.extend(credit_without_invoice(ctx, risk, &waiting)?);
    out.extend(waiting.iter().filter_map(registration_term));
    out.extend(adjustments_awaited(ctx, org, period, expected, today)?);
    out.extend(change_of_rate_awaited(ctx, org, period)?);
    out.extend(
        line15::former_rule_in_closing(ctx, org, period)?
            .into_iter()
            .map(Diagnostic::from),
    );
    out.extend(written_off);
    out.extend(extra);
    out.extend(filed_differs(ctx, org, period)?);
    Ok((out, true))
}

/// The remarks on the tax credit of the first events of purchases that no registered tax invoice of
/// the supplier covers.
fn credit_without_invoice(
    ctx: &ReadCtx<'_>,
    risk: Vec<Balance>,
    waiting: &[Waiting],
) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    for (key, cover, registered) in risk {
        // The part that an invoice in the books already covers has its own remark below, by its
        // term; within the term there is nothing to remark.
        let mut entered = Amount::ZERO;
        for w in waiting {
            if schedule::key_of(&w.doc)? == key {
                entered += w.gross;
            }
        }
        if cover - registered <= entered {
            continue;
        }
        out.push(
            Diagnostic::from(Notice::new(VatNotice::CreditAtRisk, format!(
                    "Податковий кредит під ризиком: за {} перша подія закупівель {}, зареєстровано вхідних ПН на {}",
                    key_label(ctx, key)?,
                    money(cover),
                    money(registered)
                ),
            )
            .cause("Постачальник ще не зареєстрував податкову накладну або її не внесено в облік")),
        );
    }
    Ok(out)
}

/// The remarks on the credit registered beyond the first events of purchases: the supplier's
/// adjustment is expected.
fn adjustments_awaited(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
    expected: Vec<Balance>,
    today: NaiveDate,
) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    for (key, cover, registered) in expected {
        // Finds the tax invoices whose adjustment can no longer be registered (п. 192.1 абз. 2
        // ПКУ): for them the advice to get the supplier's adjustment cannot be followed.
        let (terms, without_invoice) =
            crate::vat_return::queries::declaration::line15::outstanding_terms(
                ctx, org, key, period,
            )?;
        // The refunds past the term that the liabilities of п. 198.5 ПКУ compensate wait for no
        // adjustment; the check of their tax invoice «на себе» is below.
        if !without_invoice
            && !terms.is_empty()
            && terms.iter().all(|t| t.late() && t.compensated())
        {
            continue;
        }
        let (cause, fix) = expected_advice(registered - cover, &terms, without_invoice, today);
        out.push(
            Diagnostic::from(Notice::new(VatNotice::CreditAdjustmentExpected, format!(
                    "Очікується РК постачальника: за {} зареєстровано вхідних ПН і РК на {}, а перша подія закупівель — {}",
                    key_label(ctx, key)?,
                    money(registered),
                    money(cover)
                ),
            )
            .cause(format!("{cause}. {fix}"))),
        );
    }
    Ok(out)
}

/// The remarks on a receipt at a rate other than that of the tax invoice on the advance: the sums with VAT
/// agree but the VAT does not (1 000,00 credited, 392,52 of the goods), so going by the VAT, the
/// supplier's adjustment with code 104 is expected.
fn change_of_rate_awaited(ctx: &ReadCtx<'_>, org: &Id, period: Period) -> Result<Vec<Diagnostic>> {
    let mut out = Vec::new();
    for r in crate::vat_return::queries::declaration::line15::return_credit(ctx, org, period)? {
        let vat = r.nomenclature_vat();
        if !vat.is_positive() {
            continue;
        }
        out.push(
            Diagnostic::from(Notice::new(VatNotice::CreditAdjustmentExpected, format!(
                    "Очікується РК постачальника з кодом 104: за {} податковий кредит за ПН на аванс перевищує ПДВ отриманого товару на {} — товар надійшов за іншою ставкою, ніж ПН на аванс",
                    key_label(ctx, r.key)?,
                    money(vat)
                ),
            )
            .cause(format!(
                "Податковий кредит зменшено на {} рядком 15 у місяці надходження на підставі бухгалтерської довідки (пп. «б» пп. 192.1.1 ПКУ; тимчасове рішення, правило уточнюється); РК постачальника зі зміною номенклатури ще не зареєстровано",
                money(vat)
            ))),
        );
    }
    Ok(out)
}

/// The remark on an invoice of a supplier that waits for the registration in ЄРПН: none within the
/// supplier's term, a warning after it, and a warning that asks for a decision once the right to the
/// credit is lost. The month still closes, and the workplace of the section shows the lost right as
/// an error (`crate::review::signals::AWAITING`). The program does not write the VAT off itself:
/// the invoice may still have been registered in time.
fn registration_term(w: &Waiting) -> Option<Diagnostic> {
    let name = format!("Вхідна ПН {} від {}", w.doc.number, ua_date(w.drawn));
    let notice = match w.term {
        Term::InTerm => return None,
        Term::Overdue => {
            let reason = match w.state {
                RegistrationState::Suspended => "реєстрацію зупинено".to_string(),
                RegistrationState::Refused => "у реєстрації відмовлено".to_string(),
                RegistrationState::NotRegistered | RegistrationState::Registered => {
                    format!("не зареєстровано, строк — {}", ua_date(w.deadline))
                }
            };
            Notice::new(
                VatNotice::CreditRegistrationOverdue,
                format!("{name}: {reason}, ПДВ {} без кредиту", money(w.vat)),
            )
            .cause(format!(
                "ПДВ залишається на рахунку 644. Кредит можна отримати, якщо накладну зареєструють не пізніше {} (п. 198.6 ПКУ)",
                ua_date(w.last_day)
            ))
        }
        Term::Lost => Notice::new(
            VatNotice::CreditRightLost,
            format!(
                "{name}: право на податковий кредит {} втрачено {}",
                money(w.vat),
                ua_date(w.last_day)
            ),
        )
        .cause("Накладну не зареєстровано в ЄРПН протягом 365 днів з дати складання (п. 198.6 ПКУ), тож ПДВ на рахунку 644 уже не є активом. Потрібне ваше рішення: внести дату реєстрації, якщо накладну зареєстровано в строк, або списати ПДВ — Дт 949 Кт 644"),
    };
    Some(Diagnostic::from(notice).link(Link::Document { id: w.doc.id }))
}

/// The option `SELF_INVOICE`: finds a refund of a prepayment in the month, past the term of the
/// supplier's tax invoice on the advance (п. 192.1 абз. 2 ПКУ), whose liabilities by the mechanism
/// of п. 198.5 ПКУ have no consolidated tax invoice «на себе» yet. The liability is on 641, line
/// 4.1 of the return waits for the invoice («Сформувати ПН»), and the invoice is to be registered
/// within the term of п. 201.10 ПКУ.
fn refund_self_invoice_missing(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    use crate::model::reasons::ReasonType;
    let mut out = Vec::new();
    for (key, part) in
        crate::vat_return::queries::declaration::line15::self_invoice_parts(ctx, org, period)?
    {
        let drawn = crate::invoices::documents::generator::existing_for(
            ctx,
            org,
            TAX_INVOICE,
            &AnyDocRef(part.recorder),
        )?
        .into_iter()
        .map(|d| {
            d.header
                .read(crate::invoices::documents::tax_invoice::TaxInvoiceHeader::F.reason_type)
        })
        .collect::<Result<Vec<_>>>()?
        .contains(&Some(ReasonType::NonBusinessUse));
        if drawn {
            continue;
        }
        let invoice = match ctx.document_opt(&part.registration)? {
            Some(d) => format!(
                "ПН № {} від {}",
                // Required by a posted registration (`validate`).
                d.header.read_req(
                    crate::invoices::documents::incoming_tax_invoice::IncomingTaxInvoiceHeader::F
                        .supplier_number
                )?,
                ua_date(crate::invoices::documents::incoming_tax_invoice::drawn_on(
                    &d
                )?)
            ),
            None => "ПН на аванс".to_string(),
        };
        if part.written_off {
            out.push(
                Diagnostic::from(Notice::new(VatNotice::RefundSelfInvoiceMissing, format!(
                        "Не складено ПН за списанням кредиторської заборгованості: {}, {invoice} — зобов'язання за механізмом п. 198.5 ПКУ: база {}, ПДВ {}",
                        key_label(ctx, key)?,
                        money(part.base),
                        money(part.vat)
                    ),
                )
                .cause(format!(
                    "ПДВ за {invoice} був у податковому кредиті, а борг постачальникові списано на дохід: за обліковою політикою кредит компенсують зобов'язання за механізмом п. 198.5 ПКУ (ЗІР 101.24 № 43482), рядок 4.1 декларації. «Сформувати ПН» за {}: зведена ПН «на себе» з типом причини 13 останнім днем місяця, зареєструйте її в ЄРПН",
                    period.label_ua()
                ))
                .link(Link::Document { id: part.recorder })),
            );
            continue;
        }
        out.push(
            Diagnostic::from(Notice::new(VatNotice::RefundSelfInvoiceMissing, format!(
                    "Не складено ПН за поверненням передоплати: {}, {invoice} — зобов'язання за механізмом п. 198.5 ПКУ: база {}, ПДВ {}",
                    key_label(ctx, key)?,
                    money(part.base),
                    money(part.vat)
                ),
            )
            .cause(format!(
                "{invoice} складена понад 1095 днів тому, розрахунок коригування до неї вже не зареєструвати (п. 192.1 ПКУ): за обліковою політикою кредит компенсують зобов'язання за механізмом п. 198.5 ПКУ (ЗІР 101.15 № 41571), рядок 4.1 декларації. «Сформувати ПН» за {}: зведена ПН «на себе» з типом причини 13 останнім днем місяця, зареєструйте її в ЄРПН",
                period.label_ua()
            ))
            .link(Link::Document { id: part.recorder })),
        );
    }
    Ok(out)
}

/// The payables written off whose VAT was in the tax credit under the option
/// `vat.payableWriteOffLiability` = `NONE`: neither liabilities nor a correction — the risk with
/// its sources.
fn write_off_without_liability(
    ctx: &ReadCtx<'_>,
    org: &Id,
    period: Period,
) -> Result<Vec<Diagnostic>> {
    use crate::model::policy::PayableWriteOff;
    let mut out = Vec::new();
    for w in crate::vat_return::queries::declaration::write_off::of_period(ctx, org, period)? {
        let (base, vat) = w.sums();
        if w.mode != PayableWriteOff::None || !vat.is_positive() {
            continue;
        }
        out.push(
            Diagnostic::from(Notice::new(VatNotice::PayableWriteOffWithoutLiability, format!(
                    "Списано борг {}: {} з ПДВ, у податковому кредиті було {} (база {}) — ні зобов'язань, ні зменшення кредиту немає",
                    key_label(ctx, w.key)?,
                    money(w.gross),
                    money(vat),
                    money(base)
                ),
            )
            .cause("Так задано в обліковій політиці. Пункт 198.5 ПКУ списання боргу не називає, але ДПС вимагає податкових зобов'язань за його механізмом і зведеної ПН (ЗІР 101.24 № 43482), а Верховний Суд — зменшення податкового кредиту за п. 192.1 ПКУ (постанова від 11.09.2018 у справі № 804/4180/17). Ризик: донарахування ПДВ, штраф 10 % (п. 123.1 ПКУ) і штраф за нескладену ПН".to_string())
            .link(Link::Document { id: w.recorder })),
        );
    }
    Ok(out)
}

/// The cause and the fix of `vat.credit_adjustment_expected` for an excess of the registered credit
/// over the first event. The supplier's adjustment is asked for the tax invoices it can still be
/// registered to (with its last day when the ordinary deadline would fall after it). For those
/// whose term of registration (п. 192.1 абз. 2 ПКУ) passed by `today`, the program says the
/// adjustment will not come and line 15 has already reduced the credit, adding the position of the
/// tax authority when the return itself came after the term.
fn expected_advice(
    excess: Amount,
    terms: &[InvoiceTerm],
    without_invoice: bool,
    today: NaiveDate,
) -> (String, String) {
    let mut cause = format!(
        "Після повернення товарів постачальнику, зниження ним ціни або повернення авансу податковий кредит зменшується на {} (з ПДВ): у декларації — рядком 15 у місяці повернення чи зниження ціни, навіть без РК (пп. «б» пп. 192.1.1 ПКУ); РК постачальника потрібен для обліку на рахунку 641",
        money(excess)
    );
    let ask = "Отримайте від постачальника РК на зменшення, зареєструйте його в ЄРПН і проведіть документ «Вхідний розрахунок коригування»";
    let labels = |ts: &[&InvoiceTerm]| ts.iter().map(|t| t.label()).collect::<Vec<_>>().join(", ");
    let (closed, open): (Vec<&InvoiceTerm>, Vec<&InvoiceTerm>) =
        terms.iter().partition(|t| t.last_day < today);
    let Some(first) = closed.first() else {
        let limits: Vec<String> = open
            .iter()
            .filter(|t| t.short())
            .map(|t| t.short_warning())
            .collect();
        return if limits.is_empty() {
            (cause, ask.to_string())
        } else {
            (cause, format!("{ask}. {}", limits.join("; ")))
        };
    };
    cause.push_str(&format!(
        ". РК до {} уже не зареєструвати: минуло {} днів з дати складання (п. 192.1 абз. 2 ПКУ)",
        closed
            .iter()
            .map(|t| format!("{} (останній день — {})", t.label(), ua_date(t.last_day)))
            .collect::<Vec<_>>()
            .join(", "),
        first.max_days_text()
    ));
    let mut fix: Vec<String> = Vec::new();
    // The returns after the term: the position of the tax authority.
    let late: Vec<&InvoiceTerm> = closed
        .iter()
        .copied()
        .filter(|t| t.late() && !t.compensated())
        .collect();
    // A refund compensated by the liabilities of п. 198.5 ПКУ.
    let compensated: Vec<&InvoiceTerm> = closed
        .iter()
        .copied()
        .filter(|t| t.late() && t.compensated())
        .collect();
    if !compensated.is_empty() {
        fix.push(format!(
            "Розрахунку коригування до {} не буде: повернення передоплати — після граничного строку; кредит компенсують зобов'язання за механізмом п. 198.5 ПКУ — зведена ПН «на себе» з типом причини 13 («Сформувати ПН», рядок 4.1; ЗІР 101.15 № 41571)",
            labels(&compensated)
        ));
    }
    if !late.is_empty() {
        let mut authority: Vec<String> = Vec::new();
        for t in &late {
            let a = match t.what {
                Decrease::Refund => {
                    "ДПС радить інше: зобов'язання й податкова накладна за механізмом п. 198.5 ПКУ (ЗІР 101.15 № 41571)"
                }
                Decrease::Return => {
                    "ДПС вважає таке повернення постачанням покупця — потрібна податкова накладна на постачальника (ЗІР 101.15 № 44888); без неї можливий штраф 50 % суми ПДВ (п. 120-1.2 ПКУ)"
                }
                // No position of the tax authority on a decrease of the price past the term.
                Decrease::Price => continue,
            };
            if !authority.iter().any(|x| x == a) {
                authority.push(a.to_string());
            }
        }
        let mut text = format!(
            "Розрахунку коригування до {} не буде: повернення чи зниження ціни — після граничного строку, податковий кредит уже зменшено рядком 15",
            labels(&late)
        );
        for a in authority {
            text.push_str(&format!(". {a}"));
        }
        fix.push(text);
    }
    // For the returns within the term whose adjustment was not registered in time, line 15 stands.
    let expired: Vec<&InvoiceTerm> = closed.iter().copied().filter(|t| !t.late()).collect();
    if !expired.is_empty() {
        fix.push(format!(
            "Розрахунок коригування до {} уже не зареєструвати: податковий кредит уже зменшено рядком 15 (пп. «б» пп. 192.1.1 ПКУ)",
            labels(&expired)
        ));
    }
    if !open.is_empty() || without_invoice {
        let mut ask = format!("{ask} до решти ПН");
        for t in open.iter().filter(|t| t.short()) {
            ask.push_str(&format!("; {}", t.short_warning()));
        }
        fix.push(ask);
    }
    (cause, fix.join(". "))
}

/// The info diagnostic «the ratios hold», shown when no control has a finding.
fn ok_info(period: Period) -> Diagnostic {
    Diagnostic::from(Notice::new(
        VatNotice::ControlOk,
        format!(
            "ПДВ, {}: контрольні співвідношення виконуються",
            period.label_ua()
        ),
    ))
}

/// Closing step `vat.control`.
pub struct VatControlStep;

impl ClosingStep for VatControlStep {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        "vat.control"
    }

    fn label(&self) -> &str {
        "Контроль ПДВ: перша подія, ПН/РК, сальдо 643"
    }

    fn order(&self) -> u32 {
        50
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        // now: the terms of the registration (п. 201.10 ПКУ) and of the credit (п. 198.6 ПКУ) are
        // judged on the day of the closing: a remark says what can still be done.
        let (mut diagnostics, active) = diagnostics(cx, org, period, cx.today())?;
        // Runs the controls that are rules of the registry: the coverage of the first event, the
        // registration in term, the special events, the type 14, the payment from the СЕА and the
        // balance of 643. Their codes are the codes of the rules.
        let rules = cx.check_rules(
            org,
            period,
            &RuleScope::rules(crate::control::rules::CLOSING_RULES),
            Gate::Close,
        )?;
        let active = active || !rules.is_empty();
        // What must be dated in the month blocks its closing.
        let blocking = crate::control::rules::special::BLOCK_AT_CLOSING;
        diagnostics.extend(rules.into_iter().map(|d| {
            if blocking.contains(&d.code()) {
                d.blocking()
            } else {
                d
            }
        }));
        if active && diagnostics.is_empty() {
            diagnostics.push(ok_info(period));
        }
        Ok(StepOutcome {
            movements: MovementSet::new(),
            diagnostics,
            skipped: !active,
        })
    }
}
