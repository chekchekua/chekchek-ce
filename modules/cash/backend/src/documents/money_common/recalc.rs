//! The recalculation of a money document (`recalc`): the defaults of the operation (the
//! contract of «Інша операція», the VAT rate by the contract, the acquiring figures), the step of
//! the type, the rate and the hryvnia amount of a currency holder, the VAT, the interest and the
//! principal of a payment under a financial contract and the totals of the settlement plan (the
//! debt, the advance, the exchange difference).

use module_sdk_ledger::acc;
use module_sdk_ledger::cash::Holder;
use module_sdk_ledger::cash::HolderRef;
use module_sdk_ledger::cash::MoneyNature;
use module_sdk_ledger::cash::PaidDealView;
use module_sdk_ledger::explain::Subject;
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::gl::SubcontoKey;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::trace::Source;
use module_sdk_ledger::kernel::{CurAmount, Currency, FxRate, Valued};
use module_sdk_ledger::meta::derived;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::register_side::{RegisterAccounts, fill_contract, fill_only_contract};
use module_sdk_ledger::settlements::{Side, payments};
use module_sdk_ledger::typed::FieldValue;
use module_sdk_ledger::typed::{AnyDocRef, AnyItemRef, Ref, SubcontoValue, TypedRow};
use module_sdk_ledger::vat::VatRates;
use module_sdk_ledger::vat::payment::RatePart;
use module_sdk_ledger::vat::{PaymentVatRate, Treatment};

use super::model::{MoneyTail, MoneyTotals};
use super::paid_vat::PaidGoods;
use super::posting::{build_plan, contract_payment};
use super::shared::{
    MoneyShared, PaymentRate, amount_of, draft_amount, draft_sum, id_at, paid_in_full,
};
use super::validate::customs_declaration;
use super::{MoneyDocSpec, dividends, holder_rate, returned, row_subs_of, vat_fields};
use crate::documents::common::{key_balance_excluding, lower_first, preview_bound};
use crate::model::ops::{Direction, Op};
use crate::ports::debt_settlement::finance_settlement;

/// The side of the VAT of an operation: for a payment from a customer or a refund to it the
/// organization is the seller, for any other operation the counterparty is.
fn vat_side(op: Option<Op>) -> Side {
    match op.and_then(Op::side) {
        Some(Side::Customer) => Side::Customer,
        _ => Side::Supplier,
    }
}

/// The VAT treatment of a payment (`module_sdk_ledger::vat::vat_treatment`). A seller who is not a
/// VAT payer on the date of the payment (the organization for customer payments, the supplier for
/// supplier payments) gives `NON_PAYER` (ст. 180, п. 201.1 ПКУ); a contract without VAT gives
/// `EXEMPT` (ст. 197 ПКУ); an export contract gives `0_export` (a nonresident customer under a
/// contract of an ordinary mode pays at the rate like a resident); services supplied abroad give
/// `NOT_OBJECT` (п. 186.3 ПКУ); otherwise 20 %, which the user may change. A forced code leaves no
/// choice: the field is read-only ([`vat_rate_states`]).
///
/// «Інша операція» on the account of the settlements of a contract (tr-c-01) is the payment it
/// equals ([`contract_payment`]): the side and the contract come from the account, not from the
/// header. Other income of a VAT payer has its own default ([`other_income_treatment`]).
pub(crate) fn payment_vat_treatment(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
) -> Result<Treatment> {
    let f = MoneyShared::F;
    if let Some((as_op, party)) = contract_payment(ctx, doc, op)? {
        if !party.in_register
            && customs_declaration(ctx, doc, AnyItemRef(party.counterparty))?.is_some()
        {
            return Ok(Treatment {
                code: PaymentVatRate::NonPayer.code().to_string(),
                forced: true,
                reason: Some(CUSTOMS_VAT.to_string()),
                basis: None,
            });
        }
        let mut view = doc.clone();
        view.header
            .write(f.counterparty, Ref::new(party.counterparty));
        view.header.write(f.contract, Ref::new(party.contract));
        return module_sdk_ledger::vat::vat_treatment(
            ctx,
            &view,
            vat_side(Some(as_op)),
            f.contract.name(),
        );
    }
    if let Some(treatment) = other_income_treatment(ctx, doc, op)? {
        return Ok(treatment);
    }
    module_sdk_ledger::vat::vat_treatment(ctx, doc, vat_side(op), f.contract.name())
}

/// The reason of «Без ПДВ» on the money paid to a customs office: the VAT of an import is a tax
/// credit, but the document of the credit is the customs declaration, not the payment.
const CUSTOMS_VAT: &str = "Платіж митниці ПДВ не містить: ПДВ, сплачений під час ввезення, — податковий кредит за митною декларацією (п. 198.2, 201.12 ПКУ), його проводить документ «Митна декларація»";

/// The operation of a document as its VAT and settlements see it: for «Інша операція» on the
/// settlements of a contract, the settlement operation it equals ([`contract_payment`]).
fn settlement_op(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
) -> Result<Option<Op>> {
    Ok(contract_payment(ctx, doc, op)?
        .map(|(as_op, _)| as_op)
        .or(op))
}

/// What a payment or a refund pays for ([`PaidGoods`]: the goods of its base, or the refunded
/// advance), only while the program does not force the rate ([`payment_vat_treatment`]). «Інша
/// операція» on the settlements of a contract uses the counterparty and the contract of the
/// account.
fn paid_goods(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
    treatment: &Treatment,
) -> Result<Option<PaidGoods>> {
    if treatment.forced {
        return Ok(None);
    }
    let party = contract_payment(ctx, doc, op)?;
    let (as_op, counterparty, contract) = match party {
        Some((as_op, p)) => (Some(as_op), Some(p.counterparty), Some(p.contract)),
        None => (
            op,
            id_at(&doc.header, MoneyShared::F.counterparty)?,
            id_at(&doc.header, MoneyShared::F.contract)?,
        ),
    };
    match (as_op, counterparty) {
        (Some(op), Some(cp)) => PaidGoods::of(ctx, doc, op, Ref::new(cp), contract.map(Ref::new)),
        _ => Ok(None),
    }
}

/// The hint of a forced rate whose treatment gives no reason.
const VAT_RATE_FORCED_HINT: &str =
    "Ставку ПДВ визначено статусом платника ПДВ сторони або договором";

/// The VAT inside the rent `uah` received from a tenant: at the rate of the supply under the contract,
/// if the organization, the lessor, is a VAT payer. The status of the tenant changes nothing (ПКУ
/// п. 187.1 «а», 188.1).
pub(super) fn vat_of_rent(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    uah: Amount,
) -> Result<Amount> {
    if !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(Amount::ZERO);
    }
    let contract = MoneyShared::F.contract.name();
    let treatment = module_sdk_ledger::vat::vat_treatment(ctx, doc, Side::Customer, contract)?;
    let rates = VatRates::on(ctx, doc.date)?;
    Ok(module_sdk_ledger::vat::in_gross(
        &rates,
        uah,
        &treatment.code,
    ))
}

/// The VAT treatment of «Інше надходження» of a VAT payer that is no payment under a contract; `None`
/// for any other money. «Інше списання» on the income of a supply returns the price of the supply, so
/// it has the rate too, unless it gives back a receipt, whose VAT it takes
/// ([`returned::vat_given_back`]). What the money is for is known only to the accountant, so the rate is a
/// field of the form, and the account gives its default: the basic rate for the income of a supply
/// ([`is_supply_income`]), «Не є об'єктом» for the rest. A fine, a compensation of damage or money of
/// others is no price of a supply (ПКУ п. 185.1, 188.1 абз. 3), while a compensation of the cost of
/// goods or services is, and the accountant chooses its rate.
fn other_income_treatment(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
) -> Result<Option<Treatment>> {
    let Some(op @ (Op::OtherIncome | Op::OtherExpense)) = op else {
        return Ok(None);
    };
    if contract_payment(ctx, doc, Some(op))?.is_some() {
        return Ok(None);
    }
    let Some(account) = doc.header.read(MoneyShared::F.corr_account)? else {
        return Ok(None);
    };
    if op == Op::OtherExpense
        && (!is_supply_income(&account) || returned::receipt(ctx, doc)?.is_some())
    {
        return Ok(None);
    }
    let unsettled = matches!(
        MoneyNature::of_counter_account(&account, Direction::In.sign()),
        MoneyNature::Sale | MoneyNature::OtherIncome | MoneyNature::NeedsDecision
    );
    if !unsettled || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(None);
    }

    if is_supply_income(&account) {
        let contract = MoneyShared::F.contract.name();
        return module_sdk_ledger::vat::vat_treatment(ctx, doc, Side::Customer, contract).map(Some);
    }
    Ok(Some(Treatment::rate(
        module_sdk_ledger::vat::VAT_NOT_OBJECT,
    )))
}

/// Whether the form shows «Ставка ПДВ» for the operation `op`: a payment of a buyer or a supplier,
/// «Інша операція» on the settlements of a contract, or other income of a VAT payer and its return
/// ([`other_income_treatment`]). The money of any other operation has no VAT of its own; its header
/// may still keep a rate, which the user does not see.
pub(super) fn has_vat_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
) -> Result<bool> {
    Ok(op.and_then(Op::side).is_some()
        || contract_payment(ctx, doc, op)?.is_some()
        || other_income_treatment(ctx, doc, op)?.is_some())
}

/// Whether `account` is of the income of a supply: 70, 712, 713. The rest of 71 and 74 is mostly
/// not (fines, compensations, free aid).
fn is_supply_income(account: &module_sdk_ledger::typed::Account) -> bool {
    [
        acc::SALES_REVENUE.code(),
        acc::OTHER_CURRENT_ASSET_SALES_INCOME.code(),
        acc::OPERATING_LEASE_INCOME.code(),
    ]
    .iter()
    .any(|supply| account.code().starts_with(supply))
}

/// The state of the field `name` that is not shown.
fn hidden_field(name: &str) -> (String, FieldState) {
    let state = FieldState {
        visible: Some(false),
        ..FieldState::default()
    };
    (name.to_string(), state)
}

/// The states of a payment without the VAT on it. «Ставка ПДВ авансу» has no condition of its own
/// in the metadata (`meta::advance_rate_by_states`), so for every operation the server says whether
/// it is shown.
fn no_vat_fields() -> Vec<(String, FieldState)> {
    let f = MoneyShared::F;
    [
        f.vat_rate.name(),
        f.vat_amount.name(),
        f.advance_vat_rate.name(),
    ]
    .map(hidden_field)
    .to_vec()
}

/// `fieldStates` of the rate. While the treatment is forced it is read-only, with the reason of the
/// treatment (the VAT status of the seller, the exemption of the contract, with the norm) as the
/// hint (for an operation with counterparty settlements; the field is hidden for the others). There
/// is no warning: most suppliers of a small business are not VAT payers, and a warning on each of
/// their payments would be noise.
///
/// «Інша операція» on the settlements of a contract shows the rate and the VAT (which the metadata
/// hides for that operation), because its VAT is the first event of the payment (tr-c-01).
pub(super) fn vat_rate_states(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &Document,
) -> Result<Vec<(String, FieldState)>> {
    let op = s.op_of(doc)?;
    let hidden_advance = || hidden_field(MoneyShared::F.advance_vat_rate.name());
    if !has_vat_rate(ctx, doc, op)? {
        return Ok(vec![hidden_advance()]);
    }
    if op.and_then(Op::side).is_some() && awaits_seller(ctx, doc, op)? {
        return Ok(no_vat_fields());
    }

    let treatment = payment_vat_treatment(ctx, doc, op)?;
    // A sale of an organization that pays no VAT has no rate to show: every one would be «Без ПДВ».
    if treatment.forced
        && treatment.code == PaymentVatRate::NonPayer.code()
        && vat_side(settlement_op(ctx, doc, op)?) == Side::Customer
    {
        return Ok(no_vat_fields());
    }
    let goods = paid_goods(ctx, doc, op, &treatment)?;
    let amount = draft_sum(doc, MoneyTail::F.amount_uah)?;
    let mut out = Vec::new();
    let mut rate = FieldState::default();
    // «Інша операція»: the metadata hides both fields for it.
    if op.and_then(Op::side).is_none() {
        rate.visible = Some(true);
        let mut vat = FieldState::read_only();
        vat.visible = Some(true);
        out.push((MoneyShared::F.vat_amount.name().to_string(), vat));
    }
    if treatment.forced {
        let hint = treatment
            .reason
            .unwrap_or_else(|| VAT_RATE_FORCED_HINT.to_string());
        rate = FieldState {
            visible: rate.visible,
            ..FieldState::read_only().with_hint(hint)
        };
    } else if let Some(goods) = &goods {
        // The rate of the goods paid for or of the advance refunded; a rate suggested by the cards
        // of the items stays open to the accountant.
        let state = if goods.is_suggested() {
            FieldState::default()
        } else {
            FieldState::read_only()
        };
        rate = FieldState {
            visible: rate.visible,
            ..state.with_hint(goods.hint(ctx, amount)?)
        };
    }
    if rate != FieldState::default() {
        out.insert(0, (MoneyShared::F.vat_rate.name().to_string(), rate));
    }
    // «Ставка ПДВ авансу» is shown only while the payment settles a debt and exceeds it, with the
    // amount, the rate and the VAT of the advance
    let advance = match goods.as_ref().filter(|g| g.settles_debt()) {
        Some(g) => match g.above_debt(amount) {
            Some(part) => (
                MoneyShared::F.advance_vat_rate.name().to_string(),
                FieldState {
                    visible: Some(true),
                    // «Без ПДВ» is the state of a seller, not a rate of an advance: it is shown but
                    // not offered, with the reason (posting rejects it, see `validate`)
                    options: Some(
                        module_sdk_ledger::vat::PAYMENT_VAT_RATES
                            .iter()
                            .map(|(code, _)| *code)
                            .filter(|code| *code != PaymentVatRate::NonPayer.code())
                            .map(str::to_string)
                            .collect(),
                    ),
                    disabled_options: Some(
                        [(
                            PaymentVatRate::NonPayer.code().to_string(),
                            ADVANCE_NON_PAYER.to_string(),
                        )]
                        .into_iter()
                        .collect(),
                    ),
                    ..FieldState::default().with_hint(g.advance_hint(&part)?)
                },
            ),
            None => hidden_advance(),
        },
        None => hidden_advance(),
    };
    out.push(advance);
    Ok(out)
}

/// Whether the VAT of a payment of a non-payer of VAT is not known yet: the seller is the
/// counterparty, and it is not chosen. A payer of VAT sees the basic rate at once.
fn awaits_seller(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
) -> Result<bool> {
    Ok(vat_side(op) == Side::Supplier
        && id_at(&doc.header, MoneyShared::F.counterparty)?.is_none()
        && !ctx.is_vat_payer(&doc.org, doc.date)?)
}

/// «Виплата дивідендів»: fills the sum left to pay to the participant before the document
/// ([`dividends::due`]), and the amount while it is blank. Other operations drop the field.
fn dividend_defaults(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    op: Option<Op>,
) -> Result<()> {
    let f = MoneyShared::F;
    let participant = match op {
        Some(Op::DividendPayment) => id_at(&doc.header, f.counterparty)?,
        _ => None,
    };
    let Some(participant) = participant else {
        doc.header.unset(f.dividends_due);
        return Ok(());
    };
    let left = dividends::due(ctx, &doc.org, Ref::new(participant), preview_bound(doc))?;
    doc.header.write(f.dividends_due, left);
    let amount = amount_of(ctx, s, doc)?;
    if !amount.is_some_and(|a| a.is_positive()) && left.is_positive() {
        // The dividends are accrued in hryvnias (a currency holder is refused by the checks).
        doc.header
            .write_cur(s.amount_field(), CurAmount::new(left, Currency::UAH));
    }
    Ok(())
}

/// The VAT inside `amount` of a document whose form shows the rate (`has_rate`, [`has_vat_rate`]).
/// While the rate is a rate with VAT, it is computed by the rates of the goods paid for (the refunded advance);
/// otherwise at the rate of the header (п. 193.1 ПКУ: `amount × rate / (100 + rate)`). `None` for
/// an operation without the rate or a rate without a VAT fraction.
fn vat_of(
    rates: &module_sdk_ledger::vat::VatRates,
    doc: &Document,
    has_rate: bool,
    goods: Option<&PaidGoods>,
    amount: Amount,
) -> Result<Option<Amount>> {
    if !has_rate {
        return Ok(None);
    }
    let Some((rate, _)) = vat_fields(rates, doc)? else {
        return Ok(None);
    };
    let taxed = PaymentRate::taxed_in(doc)?;
    Ok(Some(match goods {
        Some(g) if taxed => g.vat(amount),
        _ => kernel::GrossAmount::from_amount(amount)
            .split_vat(rate, kernel::Rounding::Kopeck)
            .vat(),
    }))
}

/// The VAT inside `amount` of a money document by the same rule as its `vatAmount` ([`recalc`]).
/// The forms of a currency holder print the VAT of the amount in the currency of the document, so
/// the amount on the form and the VAT inside it are in one currency (otherwise 1 200 USD at 41,25
/// would print «у т. ч. ПДВ 8 250 USD», the hryvnia `vatAmount` with the code of the currency,
/// instead of 200,00 USD); the tax in hryvnias stays in the entries. Zero for an operation without
/// VAT. `op` is the operation of the document.
pub(crate) fn vat_in_amount(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
    amount: CurAmount,
) -> Result<CurAmount> {
    let treatment = payment_vat_treatment(ctx, doc, op)?;
    let goods = paid_goods(ctx, doc, op, &treatment)?;
    let has_rate = has_vat_rate(ctx, doc, op)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let vat = match vat_of(&rates, doc, has_rate, goods.as_ref(), amount.amount())? {
        Some(vat) => vat,
        // The operation has no VAT.
        None => Amount::ZERO,
    };
    Ok(CurAmount::new(vat, amount.currency()))
}

/// The VAT inside `amount` split by rate, when the goods paid for (the refunded advance) bear
/// several rates ([`PaidGoods::mixed`]) and the rate of the document is a rate with VAT. The VAT of
/// these parts sums to [`vat_in_amount`], which is the `vatAmount` of a hryvnia document (п. 193.1
/// ПКУ, п. 16 Порядку № 1307: the VAT of each rate). Empty for one rate, a forced rate or an
/// operation without counterparty settlements, and then the VAT of the amount is one sum at the
/// rate of the header. The purpose of a payment instruction names these parts.
pub(crate) fn vat_parts_in_amount(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    op: Option<Op>,
    amount: CurAmount,
) -> Result<Vec<RatePart>> {
    let treatment = payment_vat_treatment(ctx, doc, op)?;
    let Some(goods) = paid_goods(ctx, doc, op, &treatment)? else {
        return Ok(Vec::new());
    };
    let as_op = settlement_op(ctx, doc, op)?;
    // The same conditions as `vat_of`: the VAT by the goods only for a rate with VAT.
    let by_goods = as_op.and_then(Op::side).is_some()
        && vat_fields(goods.rates(), doc)?.is_some()
        && PaymentRate::taxed_in(doc)?
        && goods.mixed(amount.amount());
    Ok(if by_goods {
        goods.parts(amount.amount())
    } else {
        Vec::new()
    })
}

/// The code of the rule that derives «Ставка ПДВ» of a money document
/// ([`derive_payment_vat_rate`]).
pub(crate) const PAYMENT_VAT_RATE_RULE: &str = "cash.paymentVatRate";

/// Derives «Ставка ПДВ» of a money document: the code of [`payment_vat_treatment`] (a seller who is
/// not a VAT payer on the date, a contract without VAT, an export, services supplied abroad,
/// otherwise the basic rate of the date), applied to the document as its recalculation sees it
/// ([`prepare`]). The accountant may choose another rate while the treatment is not forced; the
/// recalculation ([`recalc`]) writes the rate of the goods paid for.
pub(crate) fn derive_payment_vat_rate(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let Some(s) = super::spec_of(scope.form) else {
        return Ok(None);
    };
    let (Some(org), Some(date)) = (scope.org, scope.date) else {
        return Ok(None);
    };
    let mut view = Document::new(scope.form, org, date);
    if let Some(id) = scope.id {
        view.id = id;
    }
    view.header = scope.header.clone();
    let op = prepare(ctx, s, &mut view)?;
    let treatment = payment_vat_treatment(ctx, &view, op)?;
    Ok(Some(rate_value(rate_of(&treatment.code)?)))
}

/// The code of the rule that derives «Видати» of a cash order ([`derive_issued_to`]).
pub(crate) const ISSUED_TO_RULE: &str = "cash.issuedTo";

/// Derives «Видати» of «Видатковий касовий ордер»: the participant that a payment of dividends pays
/// («Виплата дивідендів»), until the accountant types in whoever receives the cash (Положення НБУ
/// № 148 розд. III п. 25). Another operation has none, so a typed name stays.
pub(crate) fn derive_issued_to(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let Some(s) = super::spec_of(scope.form) else {
        return Ok(None);
    };
    let op = (s.op.read)(scope.header)?;
    if op != Some(Op::DividendPayment) {
        return Ok(None);
    }
    let Some(participant) = scope.id(MoneyShared::F.counterparty.name()) else {
        return Ok(None);
    };
    let reads: &dyn module_sdk_ledger::BoundedReads = ctx;
    Ok(Some(Value::String(reads.repr(&participant.to_string())?)))
}

/// The stored value of a rate (as the field «Ставка ПДВ» keeps it).
fn rate_value(rate: PaymentRate) -> Value {
    FieldValue::write_value(&rate)
}

/// Writes, as taken, a rate that the recalculation takes on purpose: the forced rate of
/// the treatment over a rate the accountant chose before the seller or the contract changed, the
/// rate of the goods paid for, or the rate of the advance that the accountant entered. A derived
/// field is written only by its rule or in this way
/// (`module_sdk_ledger::meta::derived::set_taken_value`).
fn take_rate(doc: &mut Document, rate: PaymentRate) {
    let f = MoneyShared::F.vat_rate;
    // saturate(input): a blank or malformed rate of a draft counts as none; the field check reports
    // it
    if doc.header.read(f).ok().flatten() == Some(rate) {
        return;
    }
    derived::set_taken_value(&mut doc.header, f.name(), rate_value(rate));
}

/// Fills the defaults of a money document that its VAT reads: the operation of a document saved
/// without one, and the contract of «Інша операція» on a settlement account. Returns the operation.
fn prepare(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
) -> Result<Option<Op>> {
    let f = MoneyShared::F;
    // Documents saved through the API without `doc.new` get the same defaults.
    if s.op_blank(doc) {
        s.set_op(doc, s.ops[0]);
    }
    let op = s.op_of(doc)?;
    // The contract of a payment that refers to an invoice for payment is derived from the invoice
    // ([`INVOICE_CONTRACT_RULE`]). «Інша операція» on a settlement account: a blank contract gets
    // the only contract of the counterparty (the register needs it)
    if matches!(op, Some(Op::OtherIncome | Op::OtherExpense))
        && let Some(code) = doc.header.read(f.corr_account)?
    {
        let registers = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
        let mut subs = row_subs_of(doc)?;
        // On a settlement account, the program fills in the contract of its side; on another
        // account kept by counterparty and contract (377, 685…), the only contract of the
        // counterparty.
        let code = code.code();
        let filled = fill_contract(ctx, &doc.org, &registers, code, &mut subs)?
            || fill_only_contract(ctx, &doc.org, &registers, code, &mut subs)?;
        if filled {
            for (field, v) in [f.corr_sub1, f.corr_sub2, f.corr_sub3]
                .into_iter()
                .zip(subs)
            {
                if let Some(v) = v {
                    // The stored text of the subconto (an id, or a code of a kind without a
                    // catalog) as the register sides give it.
                    let value = match Id::parse(&v) {
                        Ok(id) => SubcontoValue::Ref(id),
                        Err(_) => SubcontoValue::Code(v),
                    };
                    doc.header.write(field, value);
                }
            }
        }
    }
    Ok(op)
}

/// The defaults and the figures of a money document.
pub(super) fn recalc(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
) -> Result<()> {
    let op = prepare(ctx, s, doc)?;
    let goods = settle_vat_rate(ctx, s, doc, op)?;
    if op != Some(Op::CustomerPayment) {
        doc.header.unset(MoneyShared::F.withheld_amount);
    }
    acquiring_amounts(ctx, s, doc, op)?;
    dividend_defaults(ctx, s, doc, op)?;
    // The step of the type (the purpose of a payment instruction).
    if let Some(step) = s.recalc {
        step(ctx, doc, s.op_of(doc)?)?;
    }

    let amount = draft_amount(ctx, s, doc)?;
    doc.totals = Row::new();
    doc.totals.write(MoneyTotals::F.total, amount);
    let Some(holder) = draft_holder(ctx, s, doc)? else {
        clear_hryvnias(doc);
        return Ok(());
    };
    let Some(rate) = hryvnia_amount(ctx, s, doc, &holder, amount)? else {
        return Ok(());
    };

    let op = s.op_of(doc)?;
    // «Інша операція» on the settlements of a contract counts as the payment it equals (tr-c-01)
    let as_op = settlement_op(ctx, doc, op)?;
    // The VAT is in all that the buyer paid, the commission withheld included.
    let currency = holder.iso_currency()?;
    let paid = CurAmount::new(paid_in_full(ctx, s, doc)?, currency);
    let paid = Valued::at(paid, &document_rate(currency, rate)?)?;
    vat_figures(ctx, doc, op, goods.as_ref(), &holder, paid)?;
    finance_parts(ctx, doc, op, &holder, rate, amount)?;
    if as_op.and_then(Op::side).is_some() {
        settlement_totals(ctx, s, doc, rate)?;
    }
    Ok(())
}

/// Settles «Ставка ПДВ» and returns what the money pays for.
///
/// The rate is derived ([`derive_payment_vat_rate`]) until the accountant changes it. A seller who
/// is not a VAT payer, export, non-residents and contracts without VAT allow no other rate, even
/// over a rate chosen before. `NON_PAYER` is never the choice of the user: a seller who is a payer
/// on the date gets the rate of the treatment back.
fn settle_vat_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    op: Option<Op>,
) -> Result<Option<PaidGoods>> {
    let f = MoneyShared::F;
    let treatment = payment_vat_treatment(ctx, doc, op)?;
    let entered = doc.header.read(f.vat_rate)?;
    if derived::is_kept(&doc.header, f.vat_rate.name())
        && (treatment.forced || entered == Some(PaymentRate::One(PaymentVatRate::NonPayer)))
    {
        take_rate(doc, rate_of(&treatment.code)?);
    }

    // A payment for the goods of an invoice, a sale or a receipt shows the rate of the goods, a
    // refund the rate of the advance refunded.
    let mut goods = paid_goods(ctx, doc, op, &treatment)?;
    // The rate of the advance part of a debt payment is kept apart from the rate the header shows,
    // before the header takes the rate of the debt.
    if keep_advance_rate(ctx, doc, goods.as_ref(), treatment.forced)? {
        goods = paid_goods(ctx, doc, op, &treatment)?;
    }
    if let Some(g) = &goods {
        // With no amount entered yet, this is the rate of an empty payment (the basic rate of the
        // date).
        let amount = paid_in_full(ctx, s, doc)?;
        take_rate(doc, rate_of(&g.rate(amount)?)?);
    }
    Ok(goods)
}

/// «Відшкодування за еквайрингом»: the amount credited = card operations − commission, on a hryvnia
/// account (the checks reject a currency one). Other operations drop these fields.
fn acquiring_amounts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    op: Option<Op>,
) -> Result<()> {
    let f = MoneyShared::F;
    if op != Some(Op::AcquiringSettlement) {
        doc.header.unset(f.gross_amount);
        doc.header.unset(f.fee);
        doc.header.unset(f.period_from);
        doc.header.unset(f.period_to);
        return Ok(());
    }

    let gross = draft_sum(doc, f.gross_amount)?;
    let fee = draft_sum(doc, f.fee)?;
    let amount = amount_of(ctx, s, doc)?;
    if gross.is_positive() {
        // saturate: a draft without an amount is in hryvnias
        let currency = amount.map_or(Currency::UAH, |a| a.currency());
        doc.header
            .write_cur(s.amount_field(), CurAmount::new(gross - fee, currency));
    } else if let Some(a) = amount.filter(|a| a.is_positive()) {
        doc.header.write(f.gross_amount, a.amount() + fee);
    }
    Ok(())
}

/// The holder of the draft, with the flag of a currency holder written to the header; `None` if it
/// is blank or refused.
fn draft_holder(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
) -> Result<Option<Holder>> {
    let holder = match s.holder_of(doc)? {
        Some(id) => {
            // A draft whose holder is rejected recalculates without it; posting rejects the draft.
            module_sdk_ledger::unless_refused(Holder::load(
                ctx,
                s.holder,
                &doc.org,
                HolderRef::new(id),
            ))?
        }
        None => None,
    };
    // The flag is always stored, `false` too: a blank flag marks a document saved before the flag,
    // whose rate and hryvnia amount the form shows (`MoneyTail::foreign_holder`); the typed writing
    // of a `bool` leaves a blank key blank for `false`.
    doc.header.write_explicit(
        MoneyTail::F.foreign_holder,
        holder.as_ref().is_some_and(Holder::is_foreign),
    );
    Ok(holder)
}

/// Clears the rate, the hryvnia amount and its VAT.
fn clear_hryvnias(doc: &mut Document) {
    doc.header.unset(MoneyTail::F.rate);
    doc.header.unset(MoneyTail::F.amount_uah);
    doc.header.unset(MoneyShared::F.vat_amount);
}

/// Writes the hryvnia value of `amount` and returns the rate of the holder's currency.
///
/// `None` for a currency holder without the НБУ rate on the date: the hryvnia amount (and its VAT)
/// is unknown (П(С)БО 21 п. 5), and the currency amount is not taken for hryvnias; validation
/// rejects the posting.
fn hryvnia_amount(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    holder: &Holder,
    amount: Amount,
) -> Result<Option<Rate>> {
    let t = MoneyTail::F;
    if !holder.is_foreign() {
        doc.header.unset(t.rate);
        doc.header.write(t.amount_uah, amount);
        return Ok(Some(Rate::from_int(1)));
    }
    let Some(rate) = holder_rate(ctx, holder, doc.date)? else {
        clear_hryvnias(doc);
        doc.header.unset(MoneyShared::F.interest_amount);
        doc.header.unset(MoneyShared::F.principal_amount);
        return Ok(None);
    };

    // The hryvnia value of the amount in the currency of the holder at its НБУ rate (П(С)БО 21
    // п. 5).
    let currency = holder.currency_code().ok_or_else(|| {
        Error::validation(format!("Код валюти «{}» не за ISO 4217", holder.currency))
    })?;
    let fx = FxRate::entered(currency, rate).map_err(|e| Error::validation(e.to_string()))?;
    doc.header.write(t.rate, rate);
    // The formula of `FxRate::convert`, which also leaves its explanation («100,00 USD × 41,25 =
    // 4 125,00 грн», `cash.amount_uah`).
    let mut calc = ctx.explain().calc();
    let cur = calc.cur_amount("amount", CurAmount::new(amount, currency), || {
        Source::field(s.amount_field().name())
    });
    let by_rate = calc.fx_rate("rate", fx, || Source::field(t.rate.name()));
    let uah = calc.to_uah(&cur, &by_rate);
    doc.header.write(t.amount_uah, uah.amount());
    ctx.explain().put(
        || Subject::field(t.amount_uah.name()),
        calc.finish(super::explain::AMOUNT_UAH, &uah),
    );
    Ok(Some(rate))
}

/// The rate of a document in `currency`: one for hryvnias.
fn document_rate(currency: Currency, rate: Rate) -> Result<FxRate> {
    if currency.is_uah() {
        return Ok(FxRate::uah());
    }
    FxRate::entered(currency, rate).map_err(|e| Error::validation(e.to_string()))
}

/// Writes the VAT of what was paid and the hryvnia total of the money.
///
/// `vatAmount` is the VAT of the hryvnia amount, the tax figure the posting books (Порядок № 1307
/// п. 4: the tax in hryvnias); the forms print the VAT of the amount in the currency of the
/// document ([`vat_in_amount`]). The totals are in the currency of the document, like `total`:
/// `vat` is the VAT of the amount, and next to it `vatUah` is the tax in hryvnias.
fn vat_figures(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    op: Option<Op>,
    goods: Option<&PaidGoods>,
    holder: &Holder,
    paid: Valued,
) -> Result<()> {
    let vat_amount = MoneyShared::F.vat_amount;
    let totals = MoneyTotals::F;
    let uah = draft_sum(doc, MoneyTail::F.amount_uah)?;
    let rates = VatRates::on(ctx, doc.date)?;
    let has_rate = has_vat_rate(ctx, doc, op)?;
    let vat_uah = vat_of(&rates, doc, has_rate, goods, paid.uah())?;
    let vat_cur = vat_of(&rates, doc, has_rate, goods, paid.cur().amount())?;
    match (vat_uah, vat_cur) {
        (Some(vat), Some(cur)) => {
            doc.header.write(vat_amount, vat);
            if holder.is_foreign() {
                doc.totals.write(totals.vat, cur);
                doc.totals.write(totals.vat_uah, vat);
            } else {
                doc.totals.write(totals.vat, vat);
            }
        }
        _ => doc.header.unset(vat_amount),
    }
    doc.totals.write(totals.amount_uah, uah);
    Ok(())
}

/// The interest and the principal of a payment under a financial contract, as the finance module
/// splits it; blank for any other payment.
fn finance_parts(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    op: Option<Op>,
    holder: &Holder,
    rate: Rate,
    amount: Amount,
) -> Result<()> {
    let settled = match op {
        Some(op) if op.uses_finance() && amount.is_positive() => {
            let bound = Some(preview_bound(doc));
            let settled = finance_settlement(ctx, doc, op, amount, holder, rate, bound);
            module_sdk_ledger::unless_refused(settled)?.flatten()
        }
        _ => None,
    };

    let f = MoneyShared::F;
    match settled {
        Some(parts) => {
            doc.header.write(f.interest_amount, parts.interest.amount());
            doc.header
                .write(f.principal_amount, parts.principal.amount());
        }
        None => {
            doc.header.unset(f.interest_amount);
            doc.header.unset(f.principal_amount);
        }
    }
    Ok(())
}

/// The debt, the advance and the exchange difference the form shows before the posting: those of
/// the plan of the posting, read just before the document.
fn settlement_totals(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    rate: Rate,
) -> Result<()> {
    let bound = preview_bound(doc);
    let reader = |f: &DimFilter| {
        key_balance_excluding(
            ctx,
            module_sdk_ledger::settlements::REGISTER,
            &doc.org,
            bound,
            f,
            AnyDocRef(doc.id),
        )
    };
    let plan = build_plan(ctx, doc, s, rate, &reader, Some(bound), true);
    let Some(plan) = module_sdk_ledger::unless_refused(plan)? else {
        return Ok(());
    };

    let paid = plan.debt.uah() + plan.advance.uah();
    // An account outside the register of settlements (377 of a customs office) keeps its debt in
    // its own balance: the plan, which reads the register, sees an advance.
    let debt = match own_debt(ctx, s, doc, bound)? {
        Some(owed) => owed.min_of(paid),
        None => plan.debt.uah(),
    };
    let totals = MoneyTotals::F;
    doc.totals.write(totals.debt, debt);
    doc.totals.write(totals.advance, paid - debt);
    if let Some(fx) = &plan.fx {
        doc.totals.write(totals.fx_difference, fx.amount);
    }
    Ok(())
}

/// What «Інша операція» on the settlements of a contract kept outside the register `settlements`
/// has to settle: the balance of the account for the counterparty and the contract on the side the
/// money closes. `None` for any other operation (the register answers for it) and for a refund.
fn own_debt(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &Document,
    bound: MomentBound,
) -> Result<Option<Amount>> {
    let op = s.op_of(doc)?;
    let Some((_, party)) = contract_payment(ctx, doc, op)?.filter(|(_, p)| !p.in_register) else {
        return Ok(None);
    };
    let money_in = op.is_some_and(|o| o.direction().sign() > 0);
    if !payments::is_payment(party.side, money_in) {
        return Ok(None);
    }
    let Some(account) = doc.header.read(MoneyShared::F.corr_account)? else {
        return Ok(None);
    };
    let [Some(first), second, third] = super::row_subs_of(doc)? else {
        return Ok(None);
    };
    let mut key = SubcontoKey::new(account.code().trim(), first);
    if let Some(second) = second {
        key = key.sub2(second);
    }
    if let Some(third) = third {
        key = key.sub3(third);
    }
    let net = ctx.account_net_of(&doc.org, &key, bound)?;
    let owed = if money_in { net } else { -net };
    Ok(Some(owed.max_of(Amount::ZERO)))
}

/// Why «Без ПДВ» is not a rate of «Ставка ПДВ авансу»: the reason on the disabled option of the
/// field ([`vat_rate_states`]) and in the rejection of the posting (`validate`). A seller who is
/// not a VAT payer has no advance part to tax at all: the program then forces «Без ПДВ» on the
/// whole payment ([`payment_vat_treatment`]) and shows no such field.
pub(super) const ADVANCE_NON_PAYER: &str = "«Без ПДВ» — стан продавця, а не ставка авансу: продавець — платник ПДВ, аванс понад борг оподатковується за ставкою товарів, що будуть поставлені (ст. 180, п. 187.1, 193.1 ПКУ)";

/// «Ставка ПДВ авансу»: the rate of the part of a payment above the debt of the contract, which is
/// an advance for the goods to be supplied (п. 187.1 «а», 201.1 «е», «ж» ПКУ), never the rate of
/// the debt settled. It is a separate field because the recalculation writes the rate of the
/// largest part to «Ставка ПДВ»: with one field for both, a debt of 10 700,00 at 7 % would turn the
/// advance of 6 000,00 into 7 % on the next save (392,52 instead of 1 000,00), and the 7 % that the
/// accountant chose for an advance above a debt at 20 % would become 20 %.
///
/// * the payment settles a debt ([`PaidGoods::settles_debt`]): a blank rate of the advance takes
///   the rate the payment was entered with (for a new payment, the default of «Ставка ПДВ», the
///   basic rate; temporary); a rate already there stays, so the accountant's choice holds through
///   later saves. «Без ПДВ» entered there is not replaced either: the field does not offer it, and
///   posting rejects it with its reason ([`ADVANCE_NON_PAYER`]; a choice that is silently replaced
///   does not hold);
/// * otherwise the money has no part above a debt: the rate of the advance returns to «Ставка ПДВ»
///   while the program does not decide that rate (no goods paid for, no forced rate), and the field
///   is cleared.
///
/// `true` means the rate of the advance differs from the one that `goods` were resolved with:
/// resolve them again.
fn keep_advance_rate(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    goods: Option<&PaidGoods>,
    forced: bool,
) -> Result<bool> {
    let f = MoneyShared::F;
    let used = PaymentRate::advance_code(doc)?;
    let entered = doc.header.read(f.advance_vat_rate)?;
    if goods.is_some_and(PaidGoods::settles_debt) {
        let rate = match entered {
            Some(r) => r,
            None => match PaymentRate::of_doc(doc)?.and_then(PaymentRate::one) {
                Some(r) if r != PaymentVatRate::NonPayer => r,
                // «Кілька ставок» or «Без ПДВ» of a previous save: the basic rate of the date
                _ => {
                    let code = VatRates::on(ctx, doc.date)?.standard()?.code();
                    PaymentVatRate::parse(code).ok_or_else(|| {
                        Error::internal(format!("«{code}» is not a code of a VAT rate"))
                    })?
                }
            },
        };
        doc.header.write(f.advance_vat_rate, rate);
        return Ok(rate.code() != used);
    }
    if let Some(rate) = entered
        && rate != PaymentVatRate::NonPayer
        && goods.is_none()
        && !forced
    {
        take_rate(doc, PaymentRate::One(rate));
    }
    doc.header.unset(f.advance_vat_rate);
    Ok(false)
}

/// The rate for a code from the treatment or from the goods paid for (`""` means several rates).
fn rate_of(code: &str) -> Result<PaymentRate> {
    PaymentRate::of_code(code)
        .ok_or_else(|| Error::internal(format!("«{code}» is not a code of a VAT rate")))
}

/// `fieldStates.cashFlowItem` of a blank «Стаття руху грошових коштів». Posting classifies the
/// money by the operation, the contract and the split of the payment (`posting::cash_flow`, НП(С)БО
/// 1 дод. 3), so the hint says which items it takes, and the empty field does not read as «без
/// статті». The hint names the item of the operation: the plan of the posting ([`build_plan`])
/// reads the settlements beyond one key and is not computed for the form. A chosen item has no
/// hint: it is posted as chosen.
pub(super) fn cash_flow_states(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &Document,
) -> Result<Vec<(String, FieldState)>> {
    let t = MoneyTail::F;
    if !doc.header.blank_at(t.cash_flow_item) {
        return Ok(Vec::new());
    }
    let Some(op) = s.op_of(doc)? else {
        return Ok(Vec::new());
    };
    // The items of the posting plan (the split of the payment by the settlements, a financial
    // contract) need the reads of the posting (the port `DebtSettlement` scans). For an operation
    // with settlements or a financial contract the item of the operation may not be the one the
    // posting takes, and a wrong hint is worse than none, so there is no hint until the totals are
    // read; the posting classifies as before.
    if op.side().is_some() || op.uses_finance() {
        return Ok(Vec::new());
    }
    let mut items: Vec<(Id, String)> = Vec::new();
    if items.is_empty()
        && let Some(item) = crate::documents::common::seeded_ref::<
            module_sdk_ledger::kinds::CashFlowItem,
        >(ctx, op.cash_flow())?
    {
        items.push((item.id(), String::new()));
    }
    let names = items
        .iter()
        .map(|(id, content)| {
            let name = ctx.repr(&id.to_string())?;
            Ok(if items.len() > 1 && !content.is_empty() {
                format!("«{name}» ({})", lower_first(content))
            } else {
                format!("«{name}»")
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let hint = match names.as_slice() {
        [] => return Ok(Vec::new()),
        [one] => format!("Не обрано — проведення візьме статтю за видом операції: {one}"),
        many => format!(
            "Не обрано — проведення візьме статті за видом операції і договором: {}",
            many.join(", ")
        ),
    };
    Ok(vec![(
        t.cash_flow_item.name().to_string(),
        FieldState::default().with_hint(hint),
    )])
}

/// Makes the cash-flow item follow the operation the accountant chooses. An item that the operation
/// alone decides ([`Op::fixed_cash_flow`]) is filled in. An item that the form filled for the
/// previous operation (the default item of any operation of the type) gives way to the new one, or
/// to a blank field where the posting decides. An item the accountant chose stays.
pub(super) fn follow_operation_item(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    s: &MoneyDocSpec,
    doc: &mut Document,
    changed: &[String],
) -> Result<()> {
    let t = MoneyTail::F;
    if !changed.iter().any(|c| c == "operation") {
        return Ok(());
    }
    let Some(op) = s.op_of(doc)? else {
        return Ok(());
    };
    let current: Option<Ref<module_sdk_ledger::kinds::CashFlowItem>> =
        doc.header.read(t.cash_flow_item)?;
    if let Some(current) = current {
        let code = ctx.catalog_item_opt(&current.id())?.map(|i| i.code);
        let filled_by_form = code.is_some_and(|code| {
            s.ops
                .iter()
                .any(|o| o.cash_flow() == code || o.advance_cash_flow() == code)
        });
        if !filled_by_form {
            return Ok(());
        }
    }
    match op.fixed_cash_flow() {
        Some(_) => fill_fixed_item(ctx, doc, op)?,
        None => doc.header.unset(t.cash_flow_item),
    }
    Ok(())
}

/// Puts the item that the operation alone decides ([`Op::fixed_cash_flow`]) into «Стаття руху
/// грошових коштів», as choosing the operation on the form does ([`follow_operation_item`]). The
/// factories «на підставі» that set such an operation call it too: a payment of dividends on a
/// decision of the participants, an issue or a return of money on an advance report. For another
/// operation the field stays.
pub(super) fn fill_fixed_item(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &mut Document,
    op: Op,
) -> Result<()> {
    let t = MoneyTail::F;
    let Some(code) = op.fixed_cash_flow() else {
        return Ok(());
    };
    match crate::documents::common::seeded_ref::<module_sdk_ledger::kinds::CashFlowItem>(ctx, code)?
    {
        Some(item) => doc.header.write(t.cash_flow_item, item),
        None => doc.header.unset(t.cash_flow_item),
    }
    Ok(())
}

/// The rule for «Договір» of a payment that refers to an invoice for payment: the contract of the
/// invoice of the same party (the deal of the payment is that of the invoice), until the accountant
/// chooses another (a payment of the invoice under a commission contract).
pub const INVOICE_CONTRACT_RULE: &str = "cash.invoiceContract";

/// [`INVOICE_CONTRACT_RULE`] for the form of `scope`.
pub(crate) fn derive_invoice_contract(
    ctx: &module_sdk_ledger::ReadCtx<'_>,
    scope: &module_sdk_ledger::meta::derived::DeriveScope<'_>,
) -> Result<Option<Value>> {
    let f = MoneyShared::F;
    let invoice = scope
        .id(super::INVOICE_FIELD)
        .or_else(|| scope.id(super::SUPPLIER_INVOICE_FIELD));
    let Some(invoice) = invoice else {
        return Ok(None);
    };
    let Some(invoice) = ctx.document_opt(&invoice)? else {
        return Ok(None);
    };
    let deal = PaidDealView::F;
    let counterparty = scope.value(f.counterparty).and_then(Value::as_str);
    // The invoice is a stored document: a damaged value is an error naming it.
    let of_invoice = invoice.header.read(deal.counterparty)?;
    if of_invoice.map(|c| c.id().to_string()).as_deref() != counterparty {
        return Ok(None);
    }
    Ok(invoice
        .header
        .read(deal.contract)?
        .map(|c| FieldValue::write_value(&c)))
}
