//! The rules that control the balances of 643 and 644 by contract in the books.
//!
//! * `vat.pending_liabilities_match_643`: at the end of a month the debit balance of 643 «Податкові
//!   зобов'язання» of a contract is the sum of: the VAT of the advances received and not yet closed
//!   by shipments; the VAT of the decreases of the first event that have no decreasing adjustment
//!   yet (a legal balance, the reminder of the adjustment is `vat.adjustments_cover_decreases`);
//!   the VAT of the decreasing adjustments that wait for the buyer; and the VAT a module explains
//!   on the debit of 643 (the port `module_sdk_ledger::ports::VatLiabilityExplainer`: the goods at
//!   a commission agent, the tax invoice of whose transfer charged the VAT before the revenue).
//!   Under the scheme in force the tax invoices of type 14 that wait for their registration and the
//!   compensating liabilities that wait for their consolidated tax invoice are not on 643
//!   (`module_sdk_ledger::vat::liability`). Norms: Інструкція № 291, субрах. 643, ПДВ з одержаних
//!   авансів; ПКУ п. 187.1, the first event; пп. 192.1.1, останній абзац, the liabilities decrease
//!   only after the registration of the adjustment; п. 208.2, 198.6, type 14. The step «Контроль
//!   ПДВ» shows it with the same texts through `check_rules`;
//! * `vat.unconfirmed_credit_matches_644`: at the end of a month the balance of 644 «Податковий
//!   кредит» of a contract is the VAT of the goods and services received (the supply events of
//!   purchases, less the returns to the supplier) less the tax credit of the registered incoming
//!   tax invoices and adjustments (ПКУ п. 198.2, the date of the tax credit; п. 198.6, the tax
//!   credit only by a registered tax invoice), less what line 15 reduced by the accountant's
//!   statement and no registered adjustment has taken up yet (Дт 644 Кт 641 on the last day of the
//!   month of the return). The VAT of a purchase is booked to Дт 644 on the receipt and moves to Дт
//!   641 on the registration of the supplier's tax invoice, so a debit balance is the credit not
//!   confirmed yet, and a credit balance is the credit registered for a prepayment before the goods
//!   came. The credit of a tax invoice of type 14 waits on the debit of 644 from the invoice (Дт
//!   644 Кт 641) to its registration (Дт 641 Кт 644,
//!   `module_sdk_ledger::vat::liability::reverse_charge_on_644`). Інструкція № 291 names 644 «ПДВ,
//!   на яку підприємство набуло право зменшити податкове зобов'язання»; keeping the unconfirmed
//!   credit on it is the method of BAS and of chekchek, not the text of the Instruction
//!   **(unverified)**.
//!
//! The rest of the rules, built on the templates of the core: [`coverage`] (Т6), [`special`] (Т6,
//! Т10), [`credit_term`] (Т4 per document), [`state`] (Т4, Т12 and two rules by hand),
//! [`advance_supply`] and [`by_hand`] (by hand).

pub mod advance_supply;
pub mod by_hand;
pub mod coverage;
pub mod credit_term;
pub mod special;
pub mod state;

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::{
    Area, Basis, CheckCtx, Cost, Finding, Gate, Invariant, InvariantKind, Level, Outcome,
};
use module_sdk_ledger::{RuleMeta, report::std_params};

use crate::control::queries::ratios::{ContractControl, awaiting_registration, compute, key_label};
use crate::domain::dates::DATA_START;
use crate::invoices::queries::first_event::{self, ContractKey, EVENTS};
use crate::model::rates::money;
use crate::registers::vat_invoices::{InvoiceBasis, InvoiceDirection, REGISTER, VatInvoiceRecord};
use crate::vat_return::queries::declaration::line15::open_vat_by_month;
use module_sdk_ledger::acc;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind, VatEventRecord};
use module_sdk_ledger::typed::RegisterRecord;
use module_sdk_ledger::vat::Kind643;
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::role::{RoleReader, RoleSource, VatPostingRole};

/// The code of the rule on the balance of 643.
pub const PENDING_LIABILITIES_643: &str = "vat.pending_liabilities_match_643";
/// The code of the rule on the balance of 644.
pub const UNCONFIRMED_CREDIT_644: &str = "vat.unconfirmed_credit_matches_644";

const I291: &str = "Інструкція № 291 (План рахунків)";
const PKU: &str = "Податковий кодекс України";

/// The last day of the month of `date`.
fn month_end(date: NaiveDate) -> NaiveDate {
    module_sdk_ledger::kernel::dates::last_day_of_month(date)
}

/// The months of an area that have VAT data for the organization: from the month of its first entry
/// on 643 / 644 or movement in `vat_events` / `vat.invoices` to the end of the area (or the month
/// of the last of them).
pub(crate) fn months(ctx: &CheckCtx<'_>, org: &Id, area: &Area) -> Result<Vec<Period>> {
    // A closing step asks for its month, so the months of the area are used without scanning the
    // books (a month without VAT data gives no findings).
    if let (Some(from), Some(to)) = (area.from, area.to) {
        let mut out = Vec::new();
        let mut end = month_end(from);
        while end <= to {
            out.push(Period::of(end));
            end = month_end(end + chrono::Duration::days(1));
        }
        return Ok(out);
    }
    let mut dates: Vec<NaiveDate> = Vec::new();
    for account in [acc::TAX_LIABILITIES.code(), acc::TAX_CREDIT.code()] {
        let entries = ctx.read.gl_entries(&EntryQuery {
            org: Some(*org),
            to: area.to,
            account: Some(account.into()),
            ..Default::default()
        })?;
        dates.extend(entries.iter().map(|e| e.moment.date));
    }
    for register in [EVENTS, REGISTER] {
        let mut q = MovementQuery::new(register, *org);
        if let Some(to) = area.to {
            q = q.through(MomentBound::end_of_day(to));
        }
        dates.extend(ctx.read.movements(&q)?.iter().map(|m| m.moment.date));
    }
    let (Some(first), Some(last)) = (dates.iter().min().copied(), dates.iter().max().copied())
    else {
        return Ok(Vec::new());
    };
    // saturate: an area without an end is up to the last month of the data
    let last = area.to.map_or(last, |t| t.max(last));
    let mut out = Vec::new();
    let mut end = month_end(first);
    while end <= month_end(last) {
        let in_area = area.from.is_none_or(|f| end >= f) && area.to.is_none_or(|t| end <= t);
        if in_area {
            out.push(Period::of(end));
        }
        end = month_end(end + chrono::Duration::days(1));
    }
    Ok(out)
}

// --- vat.pending_liabilities_match_643 -----------------------------------------------------------

pub struct PendingLiabilitiesMatch643;

impl Invariant for PendingLiabilitiesMatch643 {
    fn code(&self) -> &str {
        PENDING_LIABILITIES_643
    }

    fn label(&self) -> &str {
        "Сальдо 643 за договором дорівнює ПДВ незакритих авансів і документів, що чекають реєстрації"
    }

    fn norm(&self) -> &str {
        "Інструкція № 291 субрах. 643 (ПДВ з одержаних авансів); ПКУ п. 187.1 (перша подія), пп. 192.1.1, останній абзац (постачальник зменшує ПЗ лише після реєстрації РК)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(I291, "субрах. 643", 2025, 12, 23))
            .also(Basis::verified(PKU, "п. 187.1", 2026, 11, 1))
            .also(Basis::verified(
                PKU,
                "пп. 192.1.1, останній абзац",
                2026,
                11,
                1,
            ))
            .area("vat")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since("0.5.0")
            .cost(Cost::PerOrgPeriod)
            .registers(&[EVENTS, REGISTER])
            .accounts(&[acc::TAX_LIABILITIES.code()])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        for period in months(ctx, org, area)? {
            let unnamed = unnamed_on_643(ctx, org, period.last_day())?;
            for c in compute(&ctx.read, org, period)? {
                let kinds = c.kind_differences();
                if !c.balance_difference().is_zero() {
                    let without_role = unnamed.get(&c.key).copied().filter(|a| !a.is_zero());
                    out.push(balance_finding(ctx, org, period, &c, without_role)?);
                } else if !kinds.is_empty() {
                    let name = key_label(&ctx.read, c.key)?;
                    out.push(kinds_finding(org, period, &name, &c, &kinds)?);
                }
            }
        }
        Ok(())
    }
}

/// The finding of a contract whose balance of 643 is not the expected one. `without_role` is the
/// net of the manual operation rows on 643 that name no role.
fn balance_finding(
    ctx: &CheckCtx<'_>,
    org: &Id,
    period: Period,
    c: &ContractControl,
    without_role: Option<Amount>,
) -> Result<Finding> {
    let end = period.last_day();
    let name = key_label(&ctx.read, c.key)?;
    // A decreasing adjustment past its term (1095 days from the tax invoice) can no longer decrease
    // the liabilities, so its balance is written off Дт 949 Кт 643.
    let expired = if c.expired_decrease.is_zero() {
        String::new()
    } else {
        format!(
            ". РК на зменшення на ПДВ {} уже не можна зареєструвати (минуло 1095 днів з дати ПН) — спишіть залишок ручною операцією Дт 949 Кт 643, вид «{}»",
            money(c.expired_decrease),
            Kind643::PendingAdjustment.label()
        )
    };
    let role = match without_role {
        Some(a) => format!(
            "; роль ПДВ не вказана в рядках ручних операцій на 643 на суму {} — вкажіть у рядку ручної операції «Роль ПДВ»",
            money(a)
        ),
        None => String::new(),
    };
    let fix = if c.expired_decrease.is_zero() {
        "Звірте податкові накладні з першою подією та проводки ПДВ документів реалізації (Дт 70x Кт 641, закриття ПДВ авансу Дт 70x Кт 643)"
    } else {
        "РК, строк реєстрації якого минув, ПЗ вже не зменшить: спишіть залишок 643 ручною операцією Дт 949 Кт 643, вид «Зменшення, що чекає реєстрації РК»"
    };
    let ContractKey {
        counterparty,
        contract,
    } = c.key;
    let account = acc::TAX_LIABILITIES.code();
    let card = json!({"account": account, "sub1": counterparty, "sub2": contract});
    Ok(Finding::new(format!(
        "ПДВ, {}: сальдо рахунку 643 за {name} — {}, а очікується {} ({}){expired}{role}",
        period.label_ua(),
        money(c.vat643),
        money(c.expected643),
        expected_parts(c),
    ))
    .org(*org)
    .at(end)
    .key(json!({"counterparty": counterparty, "contract": contract, "month": end}))
    .magnitude(c.balance_difference().abs().decimal())
    .details(balance_details(c, end, without_role)?)
    .cause(
        "Податкові накладні не відповідають першій події або ПДВ реалізації відображено не на 643",
    )
    .fix(fix)
    .link(Link::Report {
        code: "account_card".into(),
        params: std_params(org, period.first_day(), end, card),
    }))
}

/// What the expected balance of 643 consists of, as the finding says it.
fn expected_parts(c: &ContractControl) -> String {
    // Under the scheme of the first event (`module_sdk_ledger::vat::liability`), the compensating
    // liabilities and the tax invoices of type 14 are not on 643; the scheme «через податкову
    // накладну» counts them in the expected balance.
    let compensating = if module_sdk_ledger::vat::liability::pending_on_643() {
        c.compensating
    } else {
        Amount::ZERO
    };
    let type14 = if module_sdk_ledger::vat::liability::reverse_charge_on_644() {
        Amount::ZERO
    } else {
        c.awaiting_registration
    };
    let advances =
        c.expected643 - c.uncovered_decrease - c.awaiting_settlement - c.awaiting_buyer - type14
            + compensating
            - c.explained;

    let mut parts = format!("ПДВ з незакритих авансів {}", money(advances));
    // The decrease of the liabilities waits for its adjustment (пп. 192.1.1 ПКУ, останній абзац):
    // named only when there is one.
    if !c.uncovered_decrease.is_zero() {
        parts.push_str(&format!(
            " + зменшення, на яке РК ще не складено, {}",
            money(c.uncovered_decrease)
        ));
    }
    if !c.awaiting_settlement.is_zero() {
        parts.push_str(&format!(
            " + знижки, РК на які складають після розрахунку з покупцем, {}",
            money(c.awaiting_settlement)
        ));
    }
    parts.push_str(&format!(
        " + РК, що очікують реєстрації, {}",
        money(c.awaiting_buyer)
    ));
    if !type14.is_zero() {
        parts.push_str(&format!(
            " + ПН типу 14, що очікують реєстрації, {}",
            money(type14)
        ));
    }
    if !compensating.is_zero() {
        parts.push_str(&format!(
            " − ПЗ за п. 198.5, 199.1 ПКУ, що чекають зведеної ПН, {}",
            money(compensating)
        ));
    }
    // The part a module explains is named only when there is one.
    if !c.explained.is_zero() {
        parts.push_str(&format!(
            " + ПДВ товарів, переданих на комісію і ще не проданих, {}",
            money(c.explained)
        ));
    }
    parts
}

fn balance_details(c: &ContractControl, end: Date, without_role: Option<Amount>) -> Result<Value> {
    let mut details = json!({
        "key": {"counterparty": c.key.counterparty, "contract": c.key.contract},
        "balance643": c.vat643,
        "expected643": c.expected643,
        "awaitingBuyer": c.awaiting_buyer,
        "awaitingRegistration": c.awaiting_registration,
        "compensating": c.compensating,
        "difference": c.balance_difference(),
        "date": end,
    });
    let named_when_any = [
        ("explained", c.explained),
        ("uncoveredDecrease", c.uncovered_decrease),
        ("awaitingSettlement", c.awaiting_settlement),
        ("expiredDecrease", c.expired_decrease),
    ];
    for (key, amount) in named_when_any {
        if !amount.is_zero() {
            details[key] = json!(amount);
        }
    }
    details["kinds"] = serde_json::to_value(kinds_map(&c.vat643_kinds))?;
    details["expectedKinds"] = serde_json::to_value(kinds_map(&c.expected643_kinds))?;
    if let Some(amount) = without_role {
        details["withoutRole"] = json!(amount);
    }
    Ok(details)
}

/// The contract of a 643 finding (its key and its details).
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KindsParty {
    counterparty: Option<Id>,
    contract: Option<Id>,
}

/// The key of a by-kind finding: the contract and the month.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KindsKey {
    counterparty: Option<Id>,
    contract: Option<Id>,
    month: NaiveDate,
}

/// The details of a by-kind finding.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct KindsDetails {
    key: KindsParty,
    balance643: Amount,
    kinds: BTreeMap<&'static str, Amount>,
    expected_kinds: BTreeMap<&'static str, Amount>,
    date: NaiveDate,
}

/// The parameters of the 643 account card of a contract.
#[derive(serde::Serialize)]
struct CardParams {
    account: &'static str,
    sub1: Option<Id>,
    sub2: Option<Id>,
}

fn kinds_map(kinds: &[Amount; 4]) -> BTreeMap<&'static str, Amount> {
    Kind643::ALL
        .into_iter()
        .map(|k| (k.code(), kinds[k.index()]))
        .collect()
}

/// The finding for a contract whose balance of 643 matches the expected one while its kinds do not:
/// an error between the parts does not cancel out, and the rule names the kind and what to do with
/// it.
fn kinds_finding(
    org: &Id,
    period: Period,
    name: &str,
    c: &crate::control::queries::ratios::ContractControl,
    kinds: &[(Kind643, Amount)],
) -> Result<Finding> {
    let parts: Vec<String> = Kind643::ALL
        .into_iter()
        .filter(|k| {
            !c.vat643_kinds[k.index()].is_zero() || !c.expected643_kinds[k.index()].is_zero()
        })
        .map(|k| {
            format!(
                "«{}» {} (очікується {})",
                k.label(),
                money(c.vat643_kinds[k.index()]),
                money(c.expected643_kinds[k.index()])
            )
        })
        .collect();
    let undefined = !c.vat643_kinds[Kind643::Undefined.index()].is_zero();
    let magnitude = kinds
        .iter()
        .fold(Amount::ZERO, |m, (_, d)| m.max_of(d.abs()));
    let key = serde_json::to_value(KindsKey {
        counterparty: c.key.counterparty,
        contract: c.key.contract,
        month: period.last_day(),
    })?;
    let details = serde_json::to_value(KindsDetails {
        key: KindsParty {
            counterparty: c.key.counterparty,
            contract: c.key.contract,
        },
        balance643: c.vat643,
        kinds: kinds_map(&c.vat643_kinds),
        expected_kinds: kinds_map(&c.expected643_kinds),
        date: period.last_day(),
    })?;
    let card = serde_json::to_value(CardParams {
        account: acc::TAX_LIABILITIES.code(),
        sub1: c.key.counterparty,
        sub2: c.key.contract,
    })?;
    Ok(Finding::new(format!(
        "ПДВ, {}: сальдо рахунку 643 за {name} — {}, як і очікується, але за видами залишку — ні: {}",
        period.label_ua(),
        money(c.vat643),
        parts.join(", ")
    ))
    .org(*org)
    .at(period.last_day())
    .key(key)
    .magnitude(magnitude.decimal())
    .details(details)
    .cause(if undefined {
        "Залишок 643 з видом «Не визначено»: оновлення бази версії 0.15.0 не змогло визначити вид проводки ручної операції"
    } else {
        "ПДВ перейшов між видами залишку 643 без документа, що його переносить: повернення авансу, передачу на комісію, звіт чи повернення комісіонера проведено у версії без видів залишку, або ручна операція вказала не той вид"
    })
    .fix(if undefined {
        "Визначте, що це за залишок, і перенесіть його ручною операцією Дт 643 <вид> Кт 643 «Не визначено» (вид — «ПДВ авансу», «Зменшення, що чекає реєстрації РК» або «Товари в комісіонера»)"
    } else {
        "Перепроведіть документи повернення авансу, передачі на комісію, звіту й повернення комісіонера за договором або перенесіть суму між видами ручною операцією Дт 643 <вид> Кт 643 <вид>"
    })
    .link(Link::Report {
        code: "account_card".into(),
        params: std_params(org, period.first_day(), period.last_day(), card),
    }))
}

// --- vat.unconfirmed_credit_matches_644 ----------------------------------------------------------

/// The VAT of the purchases of a contract that account 644 has to hold, at the end of a day.
#[derive(Default)]
struct Expected644 {
    /// The VAT of the supplies received less the returns: the `IN` events `SHIPMENT` and `RETURN`.
    /// The events of the opening balances are first-event history from before the books of the
    /// program (the credit for an opening debt was taken before them, so 644 has no balance for
    /// it): they are not supplies received. The balance of 644 entered by the opening balances is
    /// taken as it is.
    received: Amount,
    /// The registered credit: the `IN` movements of `vat.invoices`, with the credit of type 14 kept
    /// apart.
    registered: Amount,
    /// The net of the entries on 644 from manual operation rows that name no role (the field «Роль
    /// ПДВ» is empty). They are not counted (the role of a manual entry is not guessed from its
    /// correspondence), and the warning names the missing role.
    without_role: Amount,
}

type ExpectedByContract = BTreeMap<ContractKey, Expected644>;

fn expected_644(ctx: &CheckCtx<'_>, org: &Id, end: NaiveDate) -> Result<ExpectedByContract> {
    let mut out = ExpectedByContract::new();
    add_received(ctx, org, end, &mut out)?;
    add_registered(ctx, org, end, &mut out)?;
    // The credit of a tax invoice of type 14 waits on the debit of 644 until it is registered (Дт
    // 644 Кт 641 on the date of the invoice, Дт 641 Кт 644 on the registration).
    if module_sdk_ledger::vat::liability::reverse_charge_on_644() {
        for (key, vat) in awaiting_registration(&ctx.read, org, end)? {
            out.entry(key).or_default().received += vat;
        }
    }
    add_entries_by_role(ctx, org, end, &mut out)?;
    Ok(out)
}

fn add_received(
    ctx: &CheckCtx<'_>,
    org: &Id,
    end: NaiveDate,
    out: &mut ExpectedByContract,
) -> Result<()> {
    // An increase of the price of a purchase is VAT received like the purchase itself: its adjustment
    // is in the credit (пп. 192.1.2 ПКУ).
    let supplies = [
        VatEventKind::Shipment.code(),
        VatEventKind::PriceIncrease.code(),
        VatEventKind::Return.code(),
    ];
    let filter = DimFilter::new()
        .dim(VatEventRecord::F.direction, &VatDirection::In)
        .is_in(VatEventRecord::F.event.name(), supplies);
    let query = MovementQuery::new(EVENTS, *org)
        .filter(filter)
        .through(MomentBound::end_of_day(end));
    for m in ctx.read.movements(&query)? {
        if first_event::moved_by_opening(&m)? {
            continue;
        }
        // A committent's supply to its commission agent: 644 is debited by the sales of the goods,
        // whose entries `add_entries_by_role` reads.
        if on_commission(&m)? {
            continue;
        }
        let e = VatEventRecord::from_movement(&m)?;
        let vat = e.vat_amount;
        // A return lowers the VAT received regardless of the sign it is written with.
        let signed = if e.event == VatEventKind::Return {
            -vat.abs()
        } else if m.sign < 0 {
            -vat
        } else {
            vat
        };
        let key = ContractKey {
            counterparty: e.counterparty.map(|r| r.id()),
            contract: e.contract.map(|r| r.id()),
        };
        out.entry(key).or_default().received += signed;
    }
    Ok(())
}

fn add_registered(
    ctx: &CheckCtx<'_>,
    org: &Id,
    end: NaiveDate,
    out: &mut ExpectedByContract,
) -> Result<()> {
    let v = VatInvoiceRecord::F;
    for r in ctx.read.turnovers(
        REGISTER,
        org,
        // Reads every event of VAT, from the earliest date the program accepts.
        DATA_START,
        end,
        &DimFilter::new().dim(v.direction, &InvoiceDirection::In),
        &[v.counterparty.name(), v.contract.name(), v.basis.name()],
        Periodicity::None,
    )? {
        if r.dim(v.basis.name()) == Some(InvoiceBasis::ReverseCharge.code()) {
            continue;
        }
        let vat = r.net_amount(v.vat.name())?;
        let key = ContractKey::stored(r.dim(v.counterparty.name()), r.dim(v.contract.name()))?;
        out.entry(key).or_default().registered += vat;
    }
    Ok(())
}

/// Counts the entries on 644 by their roles (`module_sdk_ledger::vat::role`). A balance that an
/// opening balance enters or a technical transfer moves is taken as it is. VAT waiting on 644 that
/// is booked by a document of a module without events of the first event is VAT received, since its
/// documents have no `IN` events to count it by. A manual operation (Дт 644 Кт 631) counts only
/// when its row names the role «ПДВ, що чекає».
fn add_entries_by_role(
    ctx: &CheckCtx<'_>,
    org: &Id,
    end: NaiveDate,
    out: &mut ExpectedByContract,
) -> Result<()> {
    let mut roles = RoleReader::new(&ctx.read)?;
    let mut has_events: BTreeMap<Id, bool> = BTreeMap::new();
    for e in ctx.read.gl_entries(&EntryQuery {
        org: Some(*org),
        to: Some(end),
        account: Some(acc::TAX_CREDIT.code().into()),
        ..Default::default()
    })? {
        let Some(posting) = roles.role(&e)? else {
            continue;
        };
        let counted = match posting.role {
            VatPostingRole::Opening | VatPostingRole::Transfer => true,
            VatPostingRole::Pending if posting.source == RoleSource::Named => true,
            VatPostingRole::Pending if posting.source == RoleSource::Unnamed => {
                if let Some((key, net)) = on_644(&e.entry)? {
                    out.entry(key).or_default().without_role += net;
                }
                false
            }
            VatPostingRole::Pending => {
                let events = match has_events.get(&e.recorder_id) {
                    Some(known) => *known,
                    None => {
                        let found = has_purchase_events(ctx, &e.recorder_id)?;
                        has_events.insert(e.recorder_id, found);
                        found
                    }
                };
                !events
            }
            VatPostingRole::Liability
            | VatPostingRole::Credit
            | VatPostingRole::LiabilityAdjustment
            | VatPostingRole::CreditAdjustment
            | VatPostingRole::PastCorrection
            | VatPostingRole::Penalty
            | VatPostingRole::Payment
            | VatPostingRole::Refund
            | VatPostingRole::Offset => false,
        };
        if counted && let Some((key, net)) = on_644(&e.entry)? {
            out.entry(key).or_default().received += net;
        }
    }
    Ok(())
}

/// Whether a document writes events of purchases.
fn has_purchase_events(ctx: &CheckCtx<'_>, recorder: &Id) -> Result<bool> {
    let direction = VatEventRecord::F.direction.name();
    let movements = ctx.read.recorder_movements(recorder)?;
    for m in &movements {
        if m.register == EVENTS
            && m.row.dim(direction) == Some(VatDirection::In.code())
            && !on_commission(m)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether an event is a committent's supply to us, its commission agent.
fn on_commission(m: &StoredMovement) -> Result<bool> {
    let attrs = m.attrs_as::<VatEventAttrs>()?;
    Ok(attrs.on_commission == Some(true))
}

/// Per contract at the end of a day: the net (debit +) on 643 of the manual operation rows that
/// name no role (`RoleSource::Unnamed`). The controls do not guess their role from the
/// correspondence; they name the missing role (for 641 / 643 / 644).
fn unnamed_on_643(
    ctx: &CheckCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let account = &acc::TAX_LIABILITIES;
    let mut roles = RoleReader::new(&ctx.read)?;
    let mut out: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for e in ctx.read.gl_entries(&EntryQuery {
        org: Some(*org),
        to: Some(end),
        account: Some(account.code().into()),
        ..Default::default()
    })? {
        let Some(posting) = roles.role(&e)? else {
            continue;
        };
        if posting.source != RoleSource::Unnamed {
            continue;
        }
        let g = &e.entry;
        let (sub, net) = match (account.covers(&g.dr), account.covers(&g.cr)) {
            (true, false) => (&g.dr_sub, g.amount),
            (false, true) => (&g.cr_sub, -g.amount),
            _ => continue,
        };
        *out.entry(ContractKey::stored(sub[0].as_deref(), sub[1].as_deref())?)
            .or_default() += net;
    }
    Ok(out)
}

/// The contract of the 644 side of an entry and the entry's effect on the debit balance of 644;
/// `None` if 644 is on both sides or on neither.
fn on_644(g: &module_sdk_ledger::gl::GlEntry) -> Result<Option<(ContractKey, Amount)>> {
    let (dr, cr) = (acc::TAX_CREDIT.covers(&g.dr), acc::TAX_CREDIT.covers(&g.cr));
    let (sub, net) = match (dr, cr) {
        (true, false) => (&g.dr_sub, g.amount),
        (false, true) => (&g.cr_sub, -g.amount),
        _ => return Ok(None),
    };
    Ok(Some((
        ContractKey::stored(sub[0].as_deref(), sub[1].as_deref())?,
        net,
    )))
}

pub struct UnconfirmedCreditMatches644;

impl Invariant for UnconfirmedCreditMatches644 {
    fn code(&self) -> &str {
        UNCONFIRMED_CREDIT_644
    }

    fn label(&self) -> &str {
        "Сальдо 644 за договором дорівнює ПДВ отриманих товарів без зареєстрованого податкового кредиту"
    }

    fn norm(&self) -> &str {
        "ПКУ п. 198.2 (дата податкового кредиту), п. 198.6 (податковий кредит — лише за зареєстрованою ПН); Інструкція № 291 субрах. 644 (норму ще звіряємо: облік непідтвердженого кредиту на 644 — метод BAS)"
    }

    fn kind(&self) -> InvariantKind {
        InvariantKind::State
    }

    fn meta(&self) -> RuleMeta {
        RuleMeta::of(self)
            .norm(Basis::verified(PKU, "п. 198.6", 2026, 11, 1))
            .also(Basis::verified(PKU, "п. 198.2", 2026, 11, 1))
            .also(Basis::new(I291, "субрах. 644"))
            .area("vat")
            .level(Level::L3)
            .gate(Gate::Close)
            .outcome(Outcome::Warn)
            .since("0.5.0")
            .cost(Cost::PerOrgPeriod)
            .registers(&[EVENTS, REGISTER])
            .accounts(&[acc::TAX_CREDIT.code()])
    }

    fn check_state(
        &self,
        ctx: &CheckCtx<'_>,
        org: &Id,
        area: &Area,
        out: &mut Vec<Finding>,
    ) -> Result<()> {
        // The credit line 15 reduced by the accountant's statement (Дт 644 Кт 641) that no
        // registered adjustment has taken up yet (the calculator `vat.line15`).
        let opens = open_vat_by_month(&ctx.read, org)?;
        for period in months(ctx, org, area)? {
            let mut expected = expected_644(ctx, org, period.last_day())?;
            for (key, months) in &opens {
                let open: Amount = months
                    .iter()
                    .filter(|(p, _)| *p <= period)
                    .map(|(_, a)| *a)
                    .sum();
                if !open.is_zero() {
                    expected.entry(*key).or_default().registered -= open;
                }
            }
            let balances = balances_644(ctx, org, period.last_day())?;
            for key in balances.keys() {
                expected.entry(*key).or_default();
            }
            for (key, of_contract) in expected {
                let balance = match balances.get(&key) {
                    Some(balance) => *balance,
                    None => Amount::ZERO,
                };
                if balance != of_contract.balance() {
                    out.push(finding_644(ctx, org, period, key, balance, &of_contract)?);
                }
            }
        }
        Ok(())
    }
}

impl Expected644 {
    fn balance(&self) -> Amount {
        self.received - self.registered
    }
}

fn balances_644(
    ctx: &CheckCtx<'_>,
    org: &Id,
    end: NaiveDate,
) -> Result<BTreeMap<ContractKey, Amount>> {
    let query = AccountQuery::new(acc::TAX_CREDIT.code()).by_subconto(2);
    let mut balances: BTreeMap<ContractKey, Amount> = BTreeMap::new();
    for b in ctx
        .read
        .account_balance(org, &query, MomentBound::end_of_day(end))?
    {
        let key = ContractKey::stored(b.sub[0].as_deref(), b.sub[1].as_deref())?;
        *balances.entry(key).or_default() += b.net();
    }
    Ok(balances)
}

/// The finding of a contract whose balance of 644 is not the expected one.
fn finding_644(
    ctx: &CheckCtx<'_>,
    org: &Id,
    period: Period,
    key: ContractKey,
    balance: Amount,
    expected: &Expected644,
) -> Result<Finding> {
    let end = period.last_day();
    let want = expected.balance();
    let difference = balance - want;
    let (received, registered) = (expected.received, expected.registered);
    let without_role = expected.without_role;
    let name = key_label(&ctx.read, key)?;
    let mut text = format!(
        "ПДВ, {}: сальдо рахунку 644 за {name} — {}, а очікується {} (ПДВ отриманих товарів і послуг {} − податковий кредит за зареєстрованими вхідними ПН і РК без зменшеного рядком 15 {})",
        period.label_ua(),
        money(balance),
        money(want),
        money(received),
        money(registered),
    );
    let (cause, fix) = if without_role.is_zero() {
        (
            "ПДВ закупівель на 644 не відповідає податковому кредиту: вхідну ПН зареєстровано за іншим договором, ПДВ закупівлі відображено не на 644 або залишок 644 введено без документа",
            "Звірте вхідні податкові накладні з надходженнями за договором і проводки рахунку 644",
        )
    } else {
        text.push_str(&format!(
            "; роль ПДВ не вказана в рядках ручних операцій на 644 на суму {}",
            money(without_role)
        ));
        (
            "Ручна операція провела суму на рахунок 644 без ролі ПДВ: програма не знає, чи це ПДВ отриманих товарів і послуг, що чекає на ПН постачальника",
            "Вкажіть у рядку ручної операції «Роль ПДВ» (для ПДВ отриманих товарів і послуг, що чекає на ПН, — «ПДВ, що чекає на 643, 644») або оформіть надходження документом",
        )
    };
    let ContractKey {
        counterparty,
        contract,
    } = key;
    let card = json!({"account": acc::TAX_CREDIT.code(), "sub1": counterparty, "sub2": contract});
    Ok(Finding::new(text)
        .org(*org)
        .at(end)
        .key(json!({"counterparty": counterparty, "contract": contract, "month": end}))
        .magnitude(difference.abs().decimal())
        .details(json!({
            "key": {"counterparty": counterparty, "contract": contract},
            "balance644": balance,
            "received": received,
            "registered": registered,
            "expected644": want,
            "difference": difference,
            "withoutRole": without_role,
            "date": end,
        }))
        .cause(cause)
        .fix(fix)
        .link(Link::Report {
            code: "account_card".into(),
            params: std_params(org, period.first_day(), end, card),
        }))
}

/// The rules the step «Контроль ПДВ» asks the registry for (`check_rules`), in the order of
/// its diagnostics.
pub const CLOSING_RULES: &[&str] = &[
    coverage::INVOICES_COVER_FIRST_EVENT,
    coverage::ADJUSTMENTS_COVER_DECREASES,
    state::REGISTERED_IS_POSTED,
    coverage::REGISTRATION_IN_TERM,
    coverage::RETAIL_DAILY_INVOICE,
    special::MIN_BASE_RESPECTED,
    special::COMPENSATING_LIABILITIES,
    by_hand::MANUAL_LIABILITIES_HAVE_INVOICE,
    special::SHARE_RECALCULATED,
    coverage::REVERSE_CHARGE_NONRESIDENT,
    state::PAID_FROM_SEA,
    advance_supply::ADVANCE_SUPPLY_RECORDED,
    PENDING_LIABILITIES_643,
];

/// Registers the rules.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.rule(PendingLiabilitiesMatch643);
    m.rule(UnconfirmedCreditMatches644);
    m.rule(coverage::INVOICES_COVER_FIRST_EVENT_RULE);
    m.rule(coverage::ADJUSTMENTS_COVER_DECREASES_RULE);
    m.rule(state::RegisteredIsPosted);
    m.rule(state::ErpnStateFollowsPosting);
    m.rule(coverage::REGISTRATION_IN_TERM_RULE);
    m.rule(coverage::RETAIL_DAILY_INVOICE_RULE);
    m.rule(special::MIN_BASE_RESPECTED_RULE);
    m.rule(special::CompensatingLiabilities);
    m.rule(by_hand::ManualLiabilitiesHaveInvoice);
    m.rule(special::ShareRecalculated);
    m.rule(coverage::REVERSE_CHARGE_NONRESIDENT_RULE);
    m.rule(state::PaidFromSea);
    m.rule(advance_supply::AdvanceSupplyRecorded);
    m.rule(state::INPUT_WITHIN_FIRST_EVENT_RULE);
    m.rule(state::SEA_LIMIT_NONNEGATIVE_RULE);
    // The legal operations (a purchase from a seller that is not a VAT payer on the date, «Без
    // ПДВ», п. 198.6 ПКУ) are named by what the documents do, not by their codes: a purchase of
    // goods, an expense paid by an accountable person, a purchase of non-current assets, the fee of
    // a commission agent or of a processor (`VAT_INPUT`). The narrow capabilities, listed in this
    // order, keep the documents of the rule in the order of their registration (`meta.invariants`,
    // `legalPaths`).
    m.rule(state::NO_CREDIT_FROM_NON_PAYER_RULE)
        .legal_path_of(module_sdk_ledger::Cap::GoodsReceipt)
        .legal_path_of(module_sdk_ledger::Cap::AdvanceReport)
        .legal_path_of(module_sdk_ledger::Cap::AssetAcquisition)
        .legal_path_of(module_sdk_ledger::Cap::VatInput);
    m.rule(credit_term::RULE);
}
