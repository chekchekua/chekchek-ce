//! «Фінансові умови» of the contract card: the module extends the core catalog `contract` (the
//! extension `Of<Contract>`). Without `finKind` the contract is an ordinary one and none of these
//! fields is checked; the section appears on the card as soon as a kind is chosen (`visibleWhen`).
//!
//! The fields are the structure [`ContractTerms`]: the metadata of the card is generated from it,
//! and the terms of a contract and of `finance.schedule.calculate {terms}` are read with it
//! ([`crate::model::terms::Terms::parse`]). The principal, the fair value and the lease payment are
//! amounts in the currency of the contract (`currency_of` its field «Валюта»); the value of the
//! object of an operating lease is in hryvnias, since the off-balance account 01 keeps no currency.

use crate::model::settings::RATE_MAX_PERCENT;
use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::analytics::address_history::AddressRow;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::cash::{BankAccountData, BankAccountKind};
use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::core_catalogs::ContractTermsHint;
use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::core_catalogs::ItemKind;
use module_sdk_ledger::extension::{Checks, Draft, ExtRow, Extension, Of, Phase, Read};
use module_sdk_ledger::kernel::{CurAmount, Percent};
use module_sdk_ledger::kinds::{BankAccount, Contract, ExpenseItem};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Account, CatalogFields, Currencies, DocTables, FieldKey, Ref, TypedRow,
};

use crate::domain::dates::PayDay;
use crate::domain::interest::{DayCount, InterestMethod};
use crate::domain::schedule::ScheduleMethod;
use crate::model::contract::currency_code;
use crate::model::fin_kind::FinKind;
use crate::model::terms::Terms;
use crate::queries::lease_expense;
use crate::registers::DebtRecord;
use crate::rules::notices::FinanceNotice;

use FinKind::{
    AidIssued, AidReceived, Deposit, LeaseInFinance, LeaseInOperating, LeaseOutOperating,
    LoanIssued, LoanReceived,
};

const ALL: &[&str] = &[
    LoanReceived.code(),
    AidReceived.code(),
    LoanIssued.code(),
    AidIssued.code(),
    Deposit.code(),
    LeaseInFinance.code(),
    LeaseInOperating.code(),
    LeaseOutOperating.code(),
];
const WITH_PRINCIPAL: &[&str] = &[
    LoanReceived.code(),
    AidReceived.code(),
    LoanIssued.code(),
    AidIssued.code(),
    Deposit.code(),
];
const WITH_RATE: &[&str] = &[
    LoanReceived.code(),
    LoanIssued.code(),
    Deposit.code(),
    LeaseInFinance.code(),
];
const LOANS: &[&str] = &[LoanReceived.code(), LoanIssued.code()];
const WITH_DAY_COUNT: &[&str] = &[LoanReceived.code(), LoanIssued.code(), Deposit.code()];
const WITH_SCHEDULE: &[&str] = &[
    LoanReceived.code(),
    AidReceived.code(),
    LoanIssued.code(),
    AidIssued.code(),
    Deposit.code(),
    LeaseInOperating.code(),
    LeaseOutOperating.code(),
];
const WITH_COUNT: &[&str] = &[
    LoanReceived.code(),
    AidReceived.code(),
    LoanIssued.code(),
    AidIssued.code(),
    Deposit.code(),
    LeaseInFinance.code(),
];
const DEPOSIT: &[&str] = &[Deposit.code()];
const FINANCE_LEASE: &[&str] = &[LeaseInFinance.code()];
const OPERATING_LEASE_IN: &[&str] = &[LeaseInOperating.code()];
const OPERATING_LEASE_OUT: &[&str] = &[LeaseOutOperating.code()];
const RECEIVED: &[&str] = &[LoanReceived.code(), LeaseInFinance.code()];

/// The semantic field groups on the contract card: the groups of the core («Облік», «Розрахунки»)
/// and the module's own, by the dictionary. «Вид фінансового договору» has none: like «Вид
/// договору», it is the contract itself.
const TERMS: &str = "Умови";
const AMOUNT: &str = "Сума";
const DATES: &str = "Строки";
const ACCOUNTING: &str = "Облік";
const SETTLEMENTS: &str = "Розрахунки";

/// The settlement side of a financial contract: «Вид договору» is derived from «Вид фінансового
/// договору» (a provisional decision). The lessee pays the lessor, so its
/// lease is a contract «З постачальником» (Дт 685 / 631 Кт 311), and the lessor's is «З покупцем»
/// (ЦКУ ст. 759: the lessee pays the rent). A loan, an aid and a deposit are «Інший» (the hint of
/// the kind: «позика, фінансова допомога — рахунки 377, 685»; the bank of a loan is neither a buyer
/// nor a supplier, Дт 311 Кт 601 / Дт 601 Кт 311 (unverified)). The accountant may change it.
pub fn side_of(kind: FinKind) -> &'static str {
    match kind {
        LeaseInFinance | LeaseInOperating => {
            module_sdk_ledger::core_catalogs::CONTRACT_KIND_PURCHASE
        }
        LeaseOutOperating => module_sdk_ledger::core_catalogs::CONTRACT_KIND_SALE,
        LoanReceived | AidReceived | LoanIssued | AidIssued | Deposit => {
            module_sdk_ledger::core_catalogs::CONTRACT_KIND_OTHER
        }
    }
}

/// What «Вид фінансового договору» says about the contract (the contribution to
/// `module_sdk_ledger::core_catalogs::ContractTermSources`): the side ([`side_of`]) and the
/// activity ([`FinKind::activity`]). «Вид діяльності» decides the account of the exchange
/// difference of the contract (НП(С)БО 21 п. 8 абз. 3); both stay changeable.
pub fn terms_of(card: &Row) -> module_sdk_ledger::core_catalogs::ContractTermsHint {
    // saturate(input): a draft kind that does not read says nothing (the check of the field names
    // it)
    match card.read(ContractTerms::F.fin_kind).ok().flatten() {
        Some(kind) => module_sdk_ledger::core_catalogs::ContractTermsHint {
            kind: Some(side_of(kind)),
            activity: Some(kind.activity()),
        },
        None => ContractTermsHint::default(),
    }
}

/// «Вид фінансового договору»: the finance lease of a lessee is offered where «ОЗ і НМА» applies.
fn lease_side(f: FieldMeta) -> FieldMeta {
    // A lessee's finance lease puts the object among the fixed assets (НП(С)БО 14 розд. II п. 1;
    // the contract names the asset), so the kind applies wherever the area «ОЗ і НМА» does, a ФОП
    // included.
    f.with_value(LeaseInFinance.code(), |v| {
        v.visible(
            module_sdk_ledger::assets::applies(),
            "об'єкт фінансової оренди — основний засіб: увімкніть у картці організації «Є основні засоби і НМА»",
        )
    })
}

/// «Рахунок …» of the card: a leaf of the chart (the pseudo-parameter `$leaf` of the choice is
/// the platform's).
fn leaf(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::value(module_sdk_ledger::meta::LEAF_PARAM, Value::Bool(true))
            .message("Рахунок {value} має субрахунки — оберіть субрахунок"),
    )
}

/// «Адреса витрат» of an operating lease taken: the account (a leaf, with the expense accounts as a
/// soft choice; blank means 92), the expense item (blank means «Оренда»), the division (23, 91),
/// the product (23: not a group, not a service) and the organization's types.
fn lease_address(f: FieldMeta) -> FieldMeta {
    f.address_account(|a| {
        leaf(a.hint("Порожньо — 92")).choice(
            ChoiceParam::values(
                module_sdk_ledger::meta::ACCOUNT_PARAM,
                &["23", "91", "92", "93", "94"],
            )
            .soft(),
        )
    })
    .address_part::<ExpenseItem>("Стаття витрат на оренду", |p| {
        p.hint("Порожньо — «Оренда»").choice(
            ChoiceParam::is_group(false).message("«{value}» — група статей витрат, оберіть статтю"),
        )
    })
    .address_part::<module_sdk_ledger::kinds::Division>("Підрозділ", |p| {
        p.hint("Для рахунків 23 і 91: підрозділ, у якому використовується орендований об'єкт")
    })
    .address_part::<module_sdk_ledger::kinds::Item>("Продукція", |p| {
        p.hint("Лише для рахунку 23: продукція, на собівартість якої віднесено оренду")
            .choice(
                ChoiceParam::is_group(false)
                    .message("«{value}» — група номенклатури; оберіть продукцію"),
            )
            .choice(
                ChoiceParam::values(ItemData::F.kind.name(), &[ItemKind::Service.code()])
                    .negate()
                    .message("«{value}» — послуга; оберіть продукцію"),
            )
    })
}

/// «Депозитний рахунок у банку»: softly a deposit account.
fn deposit_account(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(
            BankAccountData::F.kind.name(),
            &[BankAccountKind::Deposit.code()],
        )
        .soft()
        .message("Рахунок «{value}» не є депозитним"),
    )
}

/// The financial terms of a contract: the fields the module adds to the card of the core
/// catalog `contract`, in their order on the card.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct ContractTerms {
    #[field(key, closing_input,
        label = "Вид фінансового договору",
        hint = "Кредит, позика, фінансова допомога, депозит або оренда: з'являється розділ «Фінансові умови»",
        meta = lease_side
    )]
    pub fin_kind: Option<FinKind>,
    #[field(closing_input,
        label = "Рахунок обліку",
        hint = "Порожньо — за видом договору: 601/602 (до 12 міс.), 501/502, 685, 377, 531…",
        meta = leaf,
        visible_when(Condition::field_in(Self::F.fin_kind, ALL)),
        facet = ACCOUNTING
    )]
    // not-a-cost-address: the settlement account of a financial contract (601/602, 501/502, 685,
    // 377, 531); the expense item of the interest is an item of 951 by the rule of steps 13–14
    pub account: Option<Account>,
    #[field(closing_input,
        label = "Сума договору (тіло)",
        currency_of(ContractData::F.currency),
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_PRINCIPAL)),
        facet = AMOUNT
    )]
    pub principal: Option<CurAmount>,
    #[field(closing_input,
        label = "Процентна ставка, % річних",
        ctor = decimal,
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_RATE)),
        facet = TERMS
    )]
    pub rate: Option<Percent>,
    #[field(closing_input,
        label = "Ставка на прострочене тіло, % річних",
        ctor = decimal,
        hint = "Порожньо — звичайна ставка",
        visible_when(Condition::field_in(Self::F.fin_kind, LOANS)),
        facet = TERMS
    )]
    pub overdue_rate: Option<Percent>,
    #[field(closing_input,
        label = "База нарахування відсотків",
        hint = "Порожньо — факт/факт",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_DAY_COUNT)),
        facet = TERMS
    )]
    pub day_count: Option<DayCount>,
    #[field(closing_input,
        label = "Спосіб нарахування відсотків",
        hint = "Фінансова оренда — постійна періодична ставка",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_RATE)),
        facet = TERMS
    )]
    pub interest_method: Option<InterestMethod>,
    #[field(closing_input,
        label = "Дата видачі (початку)",
        visible_when(Condition::field_in(Self::F.fin_kind, ALL)),
        facet = DATES
    )]
    pub start_date: Option<Date>,
    #[field(closing_input,
        label = "Дата погашення (закінчення)",
        visible_when(Condition::field_in(Self::F.fin_kind, ALL)),
        facet = DATES
    )]
    pub maturity_date: Option<Date>,
    #[field(closing_input,
        label = "Спосіб погашення",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_SCHEDULE)),
        facet = DATES
    )]
    pub schedule_method: Option<ScheduleMethod>,
    #[field(closing_input,
        label = "Кількість платежів",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_COUNT)),
        facet = DATES
    )]
    pub payments_count: Option<i64>,
    #[field(closing_input,
        label = "День платежу",
        hint = "Порожньо — день першого платежу",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_COUNT)),
        facet = DATES
    )]
    pub payment_day: Option<PayDay>,
    #[field(closing_input,
        label = "Дата першого платежу",
        visible_when(Condition::field_in(Self::F.fin_kind, WITH_COUNT)),
        facet = DATES
    )]
    pub first_payment_date: Option<Date>,
    #[field(closing_input,
        label = "Депозитний рахунок у банку",
        hint = "Для депозиту строком до 3 місяців (рахунок 313/314)",
        meta = deposit_account,
        visible_when(Condition::field_in(Self::F.fin_kind, DEPOSIT)),
        facet = SETTLEMENTS
    )]
    pub deposit_account: Option<Ref<BankAccount>>,
    #[field(protected,
        label = "Об'єкт оренди (основний засіб)",
        visible_when(Condition::field_in(Self::F.fin_kind, FINANCE_LEASE)),
        facet = TERMS
    )]
    pub asset: Option<Ref<FixedAsset>>,
    #[field(closing_input,
        label = "Справедлива вартість об'єкта",
        currency_of(ContractData::F.currency),
        visible_when(Condition::field_in(Self::F.fin_kind, FINANCE_LEASE)),
        facet = AMOUNT
    )]
    pub fair_value: Option<CurAmount>,
    #[field(closing_input,
        label = "Орендний платіж",
        currency_of(ContractData::F.currency),
        visible_when(Condition::field_in(Self::F.fin_kind, FINANCE_LEASE)),
        facet = AMOUNT
    )]
    pub payment_amount: Option<CurAmount>,
    #[field(protected,
        label = "Право власності переходить до орендаря",
        visible_when(Condition::field_in(Self::F.fin_kind, FINANCE_LEASE)),
        facet = TERMS
    )]
    pub ownership_transfer: bool,
    /// Hryvnias: the off-balance account 01 keeps the object at the value of the contract
    /// (НП(С)БО 14 розд. II п. 4), without a currency.
    #[field(protected,
        label = "Вартість об'єкта за договором (рахунок 01)",
        visible_when(Condition::field_in(Self::F.fin_kind, OPERATING_LEASE_IN)),
        facet = AMOUNT
    )]
    pub object_value: Option<Amount>,
    /// «Адреса витрат» of the straight-line expense of an operating lease taken ([`lease_address`]).
    #[field(closing_input,
        label = "Рахунок витрат на оренду",
        meta = lease_address,
        visible_when(Condition::field_in(Self::F.fin_kind, OPERATING_LEASE_IN)),
        facet = ACCOUNTING
    )]
    pub expense: Option<CostAddress>,
    #[field(closing_input,
        label = "Рахунок доходу від оренди",
        hint = "Порожньо — 713",
        meta = leaf,
        visible_when(Condition::field_in(Self::F.fin_kind, OPERATING_LEASE_OUT)),
        facet = ACCOUNTING
    )]
    // not-a-cost-address: the income account of an operating lease (713), not an expense
    pub income_account: Option<Account>,
    #[field(closing_input,
        label = "Стаття витрат на відсотки",
        hint = "Порожньо — «Відсотки за кредитами і позиками» або «Відсотки за фінансовою орендою»",
        visible_when(Condition::field_in(Self::F.fin_kind, RECEIVED)),
        facet = ACCOUNTING
    )]
    pub interest_expense_item: Option<Ref<ExpenseItem>>,
}

/// The card's read-only table of the changes of the cost address of an operating lease taken
/// ([`lease_expense`]).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct LeaseTables {
    #[table(label = "Зміни рахунку витрат на оренду", rename = "expenseHistory")]
    pub expense_history: Vec<AddressRow>,
}

/// The «Фінансові умови» section at the end of the contract card; its checks on its own fields
/// block saving the card.
impl Extension for ContractTerms {
    type On = Of<Contract>;
    type Fields = Self;
    type Tables = LeaseTables;

    /// Writes the history of the cost address: a change applies from the first month whose rent is
    /// not recognized yet.
    fn fill(r: &dyn PostingReads, on: &Read<Self>, ext: &mut ExtRow<'_, Self>) -> Result<()> {
        match lease_expense::track(r, &on.item)?.rows() {
            Some(rows) => ext.set_rows(LeaseTables::F.expense_history, rows),
            None => ext.unset_rows(LeaseTables::F.expense_history),
        }

        Ok(())
    }

    /// The note that a new cost address does not change the months already recognized.
    fn check(
        r: &dyn BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }

        if let Some(note) = lease_expense::change_note(r, &on.item)? {
            out.notice(
                Notice::new(FinanceNotice::ExpenseAddressFromNextMonth, note)
                    .at(data_path(ContractTerms::F.expense.name())),
            );
        }
        Ok(())
    }

    /// The checks of the card when it is saved ([`check`]).
    /// A frozen term is checked against the settlements of the contract (which reads the
    /// movements), so the checks run only on save.
    fn check_books(
        r: &dyn PostingReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let mut errors = Vec::new();
        check(r, &on.item, &mut errors)?;
        // Keeps one message per field, the first one, as the save of the card reported the messages
        // of a catalog extension: it dropped the repeat of a field already reported.
        let mut seen: Vec<String> = Vec::new();
        for e in errors {
            if seen.contains(&e.field) {
                continue;
            }
            seen.push(e.field.clone());
            error_on_field(out, &e.field, e.message)?;
        }
        Ok(())
    }
}

/// Puts the error `text` on the card field at `path` (`data.<field>` of [`ContractTerms`]). The
/// checks of the terms name only the fields of the extension; another path is an internal error
/// naming the extension: a check of the module names a card field that it does not guard, because
/// the extension has no `GUARDS`.
fn error_on_field(out: &mut Checks<ContractTerms>, path: &str, text: String) -> Result<()> {
    let name = match path.strip_prefix("data.") {
        Some(name) => name,
        None => path,
    };
    match FieldKey::<ContractTerms>::find(name) {
        Some(field) => {
            out.error(field, text);
            Ok(())
        }
        None => Err(Error::internal(format!(
            "розширення «{}» вийшло за свої оголошення: помилка на полі «{name}», яке не є полем \
             розширення, а GUARDS у нього немає",
            std::any::type_name::<ContractTerms>()
        ))),
    }
}

/// Checks of the extension (`data.<field>`).
fn check(ctx: &dyn PostingReads, item: &CatalogItem, errors: &mut Vec<FieldError>) -> Result<()> {
    if item.data.blank_at(ContractTerms::F.fin_kind) {
        return Ok(());
    }
    let currency = currency_code(ctx, item.data.read(ContractData::F.currency)?)?;
    let terms = Terms::parse(&Currencies::of(ctx), &item.data, currency, "data", errors);
    let Some(kind) = terms.kind else {
        return Ok(());
    };
    terms.check("data", true, RATE_MAX_PERCENT.get_in_check(ctx)?, errors);
    let f = ContractTerms::F;
    if kind == FinKind::Deposit {
        let short = terms.class(ctx, item.org.as_ref())?.short_deposit;
        if short && terms.deposit_account.is_none() && terms.account.is_empty() {
            let months = match (&item.org, terms.start) {
                (Some(org), Some(start)) => {
                    crate::model::policy::cash_equivalent_months(&ctx.policy(org, start)?)?
                }
                _ => crate::model::policy::cash_equivalent_months_default()?,
            };
            errors.push(FieldError::new(
                data_path(f.deposit_account.name()),
                format!(
                    "Для депозиту строком до {months} місяців (еквівалент грошових коштів, рахунок 313) вкажіть депозитний рахунок у банку"
                ),
            ));
        }
        if let Some(acc) = terms.deposit_account
            && let Some(bank) = ctx.catalog_item_opt(&acc.id())?
            && bank.org.is_some()
            && bank.org != item.org
        {
            errors.push(FieldError::new(
                data_path(f.deposit_account.name()),
                format!("Рахунок «{}» належить іншій організації", bank.name),
            ));
        }
    }
    check_frozen(ctx, item, errors)?;
    Ok(())
}

/// The error path of a field of the card.
fn data_path(name: &str) -> String {
    format!("data.{name}")
}

/// What replaces a change of the kind, the account or the start date of a contract with postings.
const ANOTHER_CONTRACT: &str = "Якщо в картці помилка, скасуйте проведення операцій за договором, виправте картку й проведіть їх знову; нові умови внесіть окремим договором";

/// A frozen field of the card: its key and what the message calls it.
struct Frozen {
    name: &'static str,
    what: &'static str,
    /// What the accountant does instead.
    instead: &'static str,
    changed: fn(&Row, &Row) -> Result<bool>,
}

/// Whether a field's value differs between the stored and the new data. It reads leniently, so the
/// same value written differently (`1000` and `1000.00`) is not a change; a damaged value is the
/// error of the field.
fn differs<T: module_sdk_ledger::typed::FieldValue>(
    field: module_sdk_ledger::typed::FieldId<T, impl Sized>,
) -> impl Fn(&Row, &Row) -> Result<bool> {
    move |old, new| Ok(old.read(field)? != new.read(field)?)
}

/// Fields that do not change once the contract has postings. The currency is one of them by the
/// rule of the core (`CatalogInvariants for Contract`: a contract with movements of a register in
/// its currency, `finance.debt` among them, keeps its currency, `data.currency`). The core reports
/// it before the checks of the extension, so the module does not report it again.
fn frozen() -> [Frozen; 4] {
    let t = ContractTerms::F;
    [
        Frozen {
            name: t.fin_kind.name(),
            what: "вид фінансового договору",
            instead: ANOTHER_CONTRACT,
            changed: |o, n| differs(ContractTerms::F.fin_kind)(o, n),
        },
        Frozen {
            name: t.account.name(),
            what: "рахунок обліку",
            instead: ANOTHER_CONTRACT,
            changed: |o, n| differs(ContractTerms::F.account)(o, n),
        },
        Frozen {
            name: t.principal.name(),
            what: "суму договору",
            instead: "Збільшення ліміту чи суми за додатковою угодою внесіть окремим фінансовим договором на суму збільшення; новий графік платежів суми договору не змінює",
            changed: |o, n| Ok(principal_number(o)? != principal_number(n)?),
        },
        Frozen {
            name: t.start_date.name(),
            what: "дату видачі",
            instead: ANOTHER_CONTRACT,
            changed: |o, n| differs(ContractTerms::F.start_date)(o, n),
        },
    ]
}

/// The principal number in the data (its currency is the field «Валюта», compared separately); a
/// damaged value is the error of the field.
fn principal_number(data: &Row) -> Result<Option<Amount>> {
    data.read_number(ContractTerms::F.principal)
}

/// A contract with postings keeps its kind, account, currency, principal and start date: only the
/// dates and the amounts of the payments change, by a new schedule.
fn check_frozen(
    ctx: &dyn PostingReads,
    item: &CatalogItem,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let Some(old) = ctx.catalog_item_opt(&item.id)? else {
        return Ok(());
    };
    let mut changed: Vec<Frozen> = Vec::new();
    for f in frozen() {
        if (f.changed)(&old.data, &item.data)? {
            changed.push(f);
        }
    }
    if changed.is_empty() || old.data.blank_at(ContractTerms::F.fin_kind) {
        return Ok(());
    }
    let Some(org) = item.org else { return Ok(()) };
    let has = !ctx
        .movements(
            &MovementQuery::new(DebtRecord::CODE, org).filter(
                DimFilter::new().dim(DebtRecord::F.contract, &Ref::<Contract>::new(item.id)),
            ),
        )?
        .is_empty();
    if has {
        for f in changed {
            errors.push(FieldError::new(
                data_path(f.name),
                format!(
                    "За договором уже є операції: не можна змінити {}. {}",
                    f.what, f.instead
                ),
            ));
        }
    }
    Ok(())
}
