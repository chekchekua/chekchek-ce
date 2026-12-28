//! Accounting-policy options of the module.
//!
//! The options live under the module code in the policy, `{"fop": {"esvSchedule": "MONTHLY", …}}`,
//! as one typed structure, [`FopPolicy`]. One reader serves both the metadata of the policy form
//! and what the module reads (`policy.set` moves a flat key `"fop.<name>"` into the section).
//! `policy.set` checks their values against the metadata. There is no `incomeBookMode` (a default
//! mode of the income book): the income book groups its records by the report parameters.

use module_sdk_ledger::acc;
use module_sdk_ledger::app::Policy;
use module_sdk_ledger::calendar::PaymentCount;
use module_sdk_ledger::policy::PolicySection;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocFields, FieldEnum, FieldSet};

/// `esvSchedule` — the payment calendar of ЄСВ за себе (ч. 8 ст. 9 Закону № 2464-VI allows paying
/// by the 20th of the month after the quarter).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EsvSchedule {
    #[value(code = "QUARTERLY", label = "Щокварталу")]
    Quarterly,
    #[value(code = "MONTHLY", label = "Щомісяця")]
    Monthly,
}

/// `refundAfterExcess`: which rate class a refund reduces once the limit is exceeded. It is the
/// class of the latest receipt, so the excess of the period is reduced first (ПКУ пп. 3 п. 293.8:
/// 15 % «до суми перевищення»; пп. 5 п. 292.11: a refunded advance is no income). It has one value:
/// `NORMAL_RATE` is retired ([`RETIRED`]), since in the quarter of the excess it taxed a refunded
/// amount at 15 %.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefundAfterExcess {
    /// The class of the latest receipt.
    #[value(code = "LATEST_FIRST", label = "Клас останнього надходження")]
    LatestFirst,
}

/// `singleTaxExpenseAccount`: the account of the single tax and the military levy of a legal
/// entity. НП(С)БО 16 п. 18 names «податки, збори та інші передбачені законодавством обов'язкові
/// платежі» among the administrative expenses, so the first policy of a new organization names 92;
/// a record without the option keeps 949, the account of the earlier releases. Both are row 2180 of
/// the form № 2-м. 98 is retired ([`RETIRED`]): the article «Податок на прибуток» shows the profit
/// tax (НП(С)БО 25 розд. II п. 5.8), and Інструкція № 291, рах. 98 names no single tax.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SingleTaxExpenseAccount {
    #[value(code = "92", label = "92 «Адміністративні витрати»")]
    Admin92,
    #[value(
        code = "949",
        label = "949 «Інші витрати операційної діяльності»",
        hint = "НП(С)БО 16 п. 18 відносить податки до адміністративних витрат (рахунок 92)"
    )]
    Other949,
}

impl SingleTaxExpenseAccount {
    /// The code of the account in the plan.
    pub fn account(self) -> &'static str {
        match self {
            SingleTaxExpenseAccount::Admin92 => acc::ADMINISTRATIVE_EXPENSES.code(),
            SingleTaxExpenseAccount::Other949 => acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
        }
    }
}

/// The values removed from the options of the section: a stored record reads the legal code,
/// `policy.set` writes it with a warning.
pub const RETIRED: &[module_sdk_ledger::policy::RetiredValue] = &[
    module_sdk_ledger::policy::RetiredValue {
        path: "refundAfterExcess",
        from: "NORMAL_RATE",
        to: "LATEST_FIRST",
        why: "повернення коштів зменшує насамперед суму перевищення обсягу доходу (ПКУ пп. 3 п. 293.8, пп. 5 п. 292.11)",
    },
    module_sdk_ledger::policy::RetiredValue {
        path: "singleTaxExpenseAccount",
        from: "98",
        to: "949",
        why: "єдиний податок не є податком на прибуток: рахунок 98 і стаття «Податок на прибуток» його не містять (Інструкція № 291, рах. 98; НП(С)БО 25 розд. II п. 5.8)",
    },
];

/// `cardPaymentIncomeDate`: the income date of a card sale with a fiscal check (a policy option).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CardPaymentIncomeDate {
    /// The date of the fiscal check (the ДПС position: ЗІР 107.01.03 № 44181; for a legal entity
    /// ЗІР 108.01.02 № 43114). The whole sale of the Z-report is income, and the acquirer's
    /// crediting (333 → 311) is not income a second time.
    #[value(
        code = "CHECK_DATE",
        label = "Дата фіскального чека",
        hint = "Позиція ДПС (ЗІР 107.01.03 № 44181): дохід — уся сума продажу датою чека, зарахування від еквайра доходом удруге не є"
    )]
    CheckDate,
    /// The date the money is credited to the account (the letter of п. 292.6 ПКУ: «дата надходження
    /// коштів»): the whole sale, commission included, is income on the date the acquirer credits
    /// it. When the check and the crediting fall in different quarters, a warning names the risk
    /// with ДПС.
    #[value(
        code = "ACCOUNT_CREDIT_DATE",
        label = "Дата зарахування коштів на рахунок",
        hint = "Буква п. 292.6 ПКУ; ДПС вважає датою доходу дату чека (ЗІР 107.01.03 № 44181), тож дохід кварталу чека можуть донарахувати зі штрафом 10 % (п. 123.1 ПКУ) і пенею"
    )]
    AccountCreditDate,
}

/// `commissionWithheldIncomeDate` — the date of the income of the fee a commission agent withheld
/// from the proceeds of the principal (a policy option; the whole proceeds are income in either
/// case). An offset instead of money does not depend on it: its income is of its own date.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CommissionWithheldIncomeDate {
    /// The first money of the agent for the report (п. 292.6 ПКУ knows one date of the income in
    /// money — the date it is received).
    #[value(
        code = "RECEIPT_DATE",
        label = "Дата першого надходження коштів від комісіонера",
        hint = "П. 292.6 ПКУ знає одну дату грошового доходу — надходження коштів: утримана винагорода входить у дохід разом з першим платежем за звітом, без пропорції"
    )]
    ReceiptDate,
    /// The report of the agent, which confirms the fee was withheld.
    #[value(
        code = "REPORT_DATE",
        label = "Дата звіту комісіонера",
        hint = "Якщо винагороду фактично утримано раніше, ніж надійшли кошти: звіт комісіонера підтверджує утримання (ЦКУ ст. 1020, 1022)"
    )]
    ReportDate,
}

/// `financeLeaseDepreciationStart` — when an entrepreneur on the general system starts to
/// depreciate an object under a finance lease (a policy option). The body of a lease payment and
/// the reward of the lessor are no expense in either case.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FinanceLeaseDepreciationStart {
    /// The cautious choice: nothing before the ownership passes.
    #[value(
        code = "AFTER_OWNERSHIP",
        label = "Після переходу права власності",
        hint = "Обережний варіант: доки об'єкт — власність лізингодавця, амортизації у витратах ФОП немає"
    )]
    AfterOwnership,
    /// From the month after the object is put into use: the choice of the entrepreneur, with the
    /// warning that the Code does not set this right directly.
    #[value(
        code = "FROM_COMMISSIONING",
        label = "З місяця після введення в експлуатацію",
        hint = "За вибором підприємця: право амортизувати об'єкт фінансового лізингу до переходу права власності Податковий кодекс прямо не встановлює; радимо отримати індивідуальну податкову консультацію (ст. 52 ПКУ)"
    )]
    FromCommissioning,
}

/// `depreciationAfterSingleTax` — whether an entrepreneur on the general system depreciates the
/// fixed assets put into use on the single tax (a policy option; the depreciation is a right,
/// пп. 177.4.6 ПКУ).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DepreciationAfterSingleTax {
    /// The entrepreneur does not use the right.
    #[value(
        code = "NOT_INCLUDED",
        label = "Не включати до витрат",
        hint = "Амортизація — право, а не обов'язок підприємця: таких відрахувань у книзі обліку доходів і витрат немає"
    )]
    NotIncluded,
    /// From the month after the month of the transition, for the rest of the term.
    #[value(
        code = "FROM_NEXT_MONTH",
        label = "З місяця, наступного за місяцем переходу",
        hint = "Первісна вартість ділиться на податковий строк картки, але не менший за мінімальний (пп. 177.4.7, 177.4.9 ПКУ); знос за місяці на єдиному податку до витрат не входить. Місяць початку прямо встановлює лише роз'яснення ДПС (ЗІР 104.05 № 38549)"
    )]
    FromNextMonth,
}

/// `ownAssetsDepreciation` — whether an entrepreneur on the general system depreciates the fixed
/// assets put into use on the general system. The payment for them is no expense by either choice
/// (пп. 177.4.5 ПКУ); the depreciation is a right (пп. 177.4.6).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnAssetsDepreciation {
    /// The entrepreneur does not use the right.
    #[value(
        code = "NOT_INCLUDED",
        label = "Не включати до витрат",
        hint = "Амортизація — право, а не обов'язок підприємця. Оплата основного засобу витратою не є і без амортизації (пп. 177.4.5 ПКУ)"
    )]
    NotIncluded,
    /// From the month after the object is put into use.
    #[value(
        code = "FROM_COMMISSIONING",
        label = "З місяця після введення в експлуатацію",
        hint = "Первісна вартість з поліпшеннями ділиться на податковий строк картки, але не менший за мінімальний (пп. 177.4.7, 177.4.9 ПКУ)"
    )]
    FromCommissioning,
}

/// `pastGoodsPayments` — what the expenses of the past years hold of the goods paid for then and
/// not sold (a policy option). It matters only in a database that an earlier release kept: that
/// release booked every payment for goods as an expense.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PastGoodsPayments {
    /// The returns of those years are left as they are.
    #[value(
        code = "ALREADY_EXPENSED",
        label = "Уже у витратах минулих років",
        hint = "Товар, оплату якого включено до витрат минулого року, вдруге витратою не стає, навіть коли його продано цього року"
    )]
    AlreadyExpensed,
    /// The entrepreneur gave the clarifying returns.
    #[value(
        code = "CORRECTED",
        label = "Минулі роки виправлено уточнюючими деклараціями",
        hint = "Вартість товару, не проданого на кінець минулого року, стане витратою, коли його продано. Оберіть, коли подано уточнюючі декларації (п. 50.1 ПКУ), політикою з першого дня незакритого місяця: товар, проданий раніше цього року, теж увійде до витрат"
    )]
    Corrected,
}

/// The `fop` section of the accounting policy: the options of the single tax module with their
/// defaults (the first value of each). They are tax accounting settings, not elements of the
/// accounting policy ([`SECTION_NO`]): they are numbered but not printed.
#[derive(DocFields, PolicySection, Debug, Clone, PartialEq, Eq)]
#[policy(section = "fop", retired = RETIRED)]
pub struct FopPolicy {
    /// `QUARTERLY` | `MONTHLY` — payment calendar of ЄСВ за себе (ч. 8 ст. 9 Закону № 2464-VI
    /// allows paying by the 20th of the month after the quarter).
    #[field(
        label = "Сплата ЄСВ за себе",
        hint = "Щокварталу — до 20 числа місяця, що настає за кварталом (Закон № 2464-VI ст. 9 ч. 8)",
        default_value(json!(EsvSchedule::Quarterly.code()))
    )]
    #[option(org_setting, no_amounts)]
    pub esv_schedule: EsvSchedule,
    /// `LATEST_FIRST` — which rate class a refund reduces after the limit was exceeded
    /// ([`RefundAfterExcess`]).
    #[field(
        label = "Повернення коштів після перевищення обсягу доходу зменшує дохід за ставкою",
        hint = "ПКУ пп. 3 п. 293.8, пп. 5 п. 292.11: повернення зменшує насамперед суму перевищення",
        default_value(json!(RefundAfterExcess::LatestFirst.code()))
    )]
    #[option(org_setting, amounts)]
    pub refund_after_excess: RefundAfterExcess,
    /// The retired option «Без штрафу й пені за самостійне виправлення помилок під час воєнного
    /// стану». It is not a choice: пп. 69.38 підрозд. 10 розд. XX ПКУ exempts every payer from
    /// 01.08.2023 until martial law ends. That is a dated parameter of the legislation (the norm
    /// `tax_self_correction_relief`, read on the day of the clarifying declaration). The key stays
    /// declared so that the policy of a database that set it can still be written. Nothing reads
    /// its value, and clause 21.3 keeps its number ([`SELF_PENALTY_CLAUSE`]).
    #[field(label = "Без штрафу й пені за самостійне виправлення (не діє)")]
    #[option(
        internal,
        reason = "Не діє з 12.12.2026: звільнення від штрафу й пені за самостійне виправлення помилок встановлює закон — з 01.08.2023 до припинення або скасування воєнного стану (ПКУ пп. 69.38 підрозд. 10 розд. XX); програма застосовує його за параметром законодавства на дату уточнюючої декларації"
    )]
    pub self_penalty_exempt: Option<bool>,
    /// `92` | `949` — account of the single tax and the military levy of a legal entity
    /// ([`SingleTaxExpenseAccount`]).
    #[field(
        label = "Рахунок витрат на єдиний податок і військовий збір юридичної особи",
        default_value(json!(SingleTaxExpenseAccount::Other949.code()))
    )]
    #[option(org_setting, amounts)]
    pub single_tax_expense_account: SingleTaxExpenseAccount,
    /// `CHECK_DATE` | `ACCOUNT_CREDIT_DATE`: the income date of a card sale with a fiscal check
    /// ([`CardPaymentIncomeDate`]).
    #[field(
        label = "Дата доходу від продажу з оплатою карткою",
        hint = "Програма діє за позицією ДПС — дата фіскального чека (ЗІР 107.01.03 № 44181); буква п. 292.6 ПКУ називає дату надходження коштів. Оплата без фіскального чека й післяплата — дохід датою зарахування за будь-якого вибору",
        default_value(json!(CardPaymentIncomeDate::CheckDate.code()))
    )]
    #[option(org_setting, amounts)]
    pub card_payment_income_date: CardPaymentIncomeDate,
    /// `RECEIPT_DATE` | `REPORT_DATE` — the date of the income of the fee withheld by a commission
    /// agent ([`CommissionWithheldIncomeDate`]).
    #[field(
        label = "Дата доходу утриманої комісіонером винагороди",
        hint = "Доходом ФОП-комітента є вся виручка разом з утриманою винагородою (пп. 1 п. 292.1 ПКУ; допоміжно — ЗІР 107.01.03 № 43022); дати утриманої частини закон окремо не називає",
        default_value(json!(CommissionWithheldIncomeDate::ReceiptDate.code()))
    )]
    #[option(org_setting, amounts)]
    pub commission_withheld_income_date: CommissionWithheldIncomeDate,
    /// `AFTER_OWNERSHIP` | `FROM_COMMISSIONING` — the start of the depreciation of an object under a
    /// finance lease ([`FinanceLeaseDepreciationStart`]).
    #[field(
        label = "Амортизація об'єкта фінансового лізингу у витратах ФОП на загальній системі",
        hint = "Амортизація — право підприємця (пп. 177.4.6 ПКУ). Тіло лізингового платежу й винагорода лізингодавця до витрат не входять за будь-якого вибору",
        default_value(json!(FinanceLeaseDepreciationStart::AfterOwnership.code()))
    )]
    #[option(org_setting, amounts)]
    pub finance_lease_depreciation_start: FinanceLeaseDepreciationStart,
    /// `NOT_INCLUDED` | `FROM_NEXT_MONTH` — the depreciation of the fixed assets put into use on the
    /// single tax ([`DepreciationAfterSingleTax`]).
    #[field(
        label = "Амортизація основних засобів, введених на єдиному податку, у витратах ФОП на загальній системі",
        hint = "Включати амортизацію до витрат — право підприємця (пп. 177.4.6 ПКУ). Земля, житло й легкові автомобілі не амортизуються: квартиру чи будинок позначте в картці основного засобу як «Невиробничий»",
        default_value(json!(DepreciationAfterSingleTax::NotIncluded.code()))
    )]
    #[option(org_setting, amounts)]
    pub depreciation_after_single_tax: DepreciationAfterSingleTax,
    /// `NOT_INCLUDED` | `FROM_COMMISSIONING` — the depreciation of the fixed assets put into use on
    /// the general system ([`OwnAssetsDepreciation`]).
    #[field(
        label = "Амортизація основних засобів, введених на загальній системі, у витратах ФОП",
        hint = "Включати амортизацію до витрат — право підприємця (пп. 177.4.6 ПКУ). Земля, житло й легкові автомобілі не амортизуються",
        default_value(json!(OwnAssetsDepreciation::NotIncluded.code()))
    )]
    #[option(org_setting, amounts)]
    pub own_assets_depreciation: OwnAssetsDepreciation,
    /// `ALREADY_EXPENSED` | `CORRECTED` — the goods paid for in the past years and not sold then
    /// ([`PastGoodsPayments`]).
    #[field(
        label = "Товари, оплачені в минулих роках і не продані, у витратах ФОП на загальній системі",
        hint = "Стосується баз, які вела попередня версія програми: вона включала до витрат усю оплату товарів. Витратою є лише оплачений і проданий чи використаний товар (Порядок № 261, графа 6)",
        default_value(json!(PastGoodsPayments::AlreadyExpensed.code()))
    )]
    #[option(org_setting, amounts)]
    pub past_goods_payments: PastGoodsPayments,
}

impl FopPolicy {
    /// The options of a policy (the single reader, `AccountingPolicy::section`).
    pub fn from_policy(policy: &AccountingPolicy) -> Result<Self> {
        policy.section::<FopPolicy>()
    }

    /// The options of an organization on a date (the policy changes from the 1st of a month).
    pub fn of(ctx: &dyn module_sdk_ledger::BoundedReads, org: &Id, date: Date) -> Result<Self> {
        Self::from_policy(&ctx.policy(org, date)?)
    }
}

/// The day from which the 10 days for payment after a declaration's deadline count for `org` on
/// `date`. The option `tax.paymentDueFromMovedDeadline` in the «Податки» section of the policy sets
/// it, the same for every calendar ([`module_sdk_ledger::calendar::PaymentCount::of_policy`]). By
/// default they count from the unmoved deadline, as the official tax calendar of the DPS does.
pub fn payment_count(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    date: Date,
) -> Result<module_sdk_ledger::calendar::PaymentCount> {
    PaymentCount::of_policy(&ctx.policy(org, date)?)
}

/// The number of the section of the single tax in the order on the accounting policy. The section
/// is numbered but not printed: an entrepreneur keeps no accounting policy (Закон № 996-XIV ст. 2
/// ч. 1, ред. від 01.04.2026: the law covers legal entities and the branches of foreign ones), and
/// the options are settings of the tax accounting.
pub const SECTION_NO: u16 = 21;

/// The title of the section on the policy form.
pub const SECTION_LABEL: &str = "Податки ФОП і єдиний податок";

/// A fixed clause that keeps the number of the option `selfPenaltyExempt`, because no number is
/// freed before a new epoch: the rule that the declarations apply by the dated norm
/// `tax_self_correction_relief`.
pub const SELF_PENALTY_CLAUSE: &str = "Штраф за самостійне виправлення помилок (п. 50.1 ПКУ) і пеню не нараховувати в уточнюючій декларації, поданій з 01.08.2023 до припинення або скасування воєнного стану; поза цим періодом — нараховувати";

/// Registers the section `fop` and its options (clauses 21.1–21.10 in the order of the fields of
/// [`FopPolicy`], not printed; 21.3 — the fixed clause [`SELF_PENALTY_CLAUSE`]).
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.policy(Policy::section(
        PolicyOrderSection::new(FopPolicy::KEY, SECTION_NO, SECTION_LABEL).printed(false),
    ));
    m.policy(Policy::statement(
        FopPolicy::KEY,
        3,
        "selfPenaltyExempt",
        SELF_PENALTY_CLAUSE,
        Some(module_sdk_ledger::Basis::verified(
            "ПКУ",
            "пп. 69.38 підрозд. 10 розд. XX",
            2026,
            11,
            28,
        )),
    ));
    m.policy(Policy::typed::<FopPolicy>(|_, f| {
        // The clause number is the option's place among the fields of the section. Every option is
        // a field, and an entry that is not one gets no number.
        match (1u16..)
            .zip(FopPolicy::field_metas())
            .find(|(_, x)| x.name == f.name)
        {
            // The first policy of a new organization names the account of НП(С)БО 16 п. 18; a record
            // of an earlier release without the option keeps 949.
            Some((no, _)) if f.name == FopPolicy::F.single_tax_expense_account.name() => f
                .clause(no)
                .value_of_new(json!(SingleTaxExpenseAccount::Admin92.code()))
                .into(),
            Some((no, _)) => f.clause(no).into(),
            None => f.into(),
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    use module_sdk_ledger::typed::{FieldId, FieldValue, TypedRow};

    fn read(section: Row) -> Result<FopPolicy> {
        let mut p = AccountingPolicy::default();
        p.merge_json(FopPolicy::KEY, Value::Object(section));
        FopPolicy::from_policy(&p)
    }

    /// The section with one option set.
    fn with<T: FieldValue>(field: FieldId<T, FopPolicy>, value: T) -> FopPolicy {
        let mut section = Row::new();
        section.write_explicit(field, value);
        read(section).unwrap()
    }

    /// Every option the module reads ([`FopPolicy::from_policy`]) is an option of the form, and
    /// nothing else is declared.
    #[test]
    fn every_option_read_is_an_option() {
        let read_options = [
            "esvSchedule",
            "refundAfterExcess",
            "singleTaxExpenseAccount",
            "cardPaymentIncomeDate",
            "commissionWithheldIncomeDate",
            "financeLeaseDepreciationStart",
            "depreciationAfterSingleTax",
            "ownAssetsDepreciation",
            "pastGoodsPayments",
        ];
        let declared: Vec<String> = FopPolicy::options()
            .into_iter()
            .filter(|(_, u)| matches!(u, module_sdk_ledger::policy::OptionUse::Form { .. }))
            .map(|(f, _)| f.name)
            .collect();
        assert_eq!(declared, read_options);
        // Each of them changes what the module reads.
        let d = read(Row::new()).unwrap();
        let f = FopPolicy::F;
        assert_ne!(with(f.esv_schedule, EsvSchedule::Monthly), d);
        // `refundAfterExcess` and `singleTaxExpenseAccount` keep one value: a
        // retired value reads as it
        let mut retired = Row::new();
        retired.insert("refundAfterExcess".into(), Value::from("NORMAL_RATE"));
        retired.insert("singleTaxExpenseAccount".into(), Value::from("98"));
        assert_eq!(read(retired).unwrap(), d);
        // `selfPenaltyExempt` is a key kept off the form: a stored value still reads, and changes
        // nothing else the module reads.
        let mut stored = Row::new();
        stored.insert("selfPenaltyExempt".into(), Value::from(false));
        let kept = read(stored).unwrap();
        assert_eq!(kept.self_penalty_exempt, Some(false));
        assert_eq!(
            FopPolicy {
                self_penalty_exempt: None,
                ..kept
            },
            d
        );
        assert_ne!(
            with(
                f.card_payment_income_date,
                CardPaymentIncomeDate::AccountCreditDate
            ),
            d
        );
        assert_ne!(
            with(
                f.commission_withheld_income_date,
                CommissionWithheldIncomeDate::ReportDate
            ),
            d
        );
        assert_ne!(
            with(
                f.finance_lease_depreciation_start,
                FinanceLeaseDepreciationStart::FromCommissioning
            ),
            d
        );
        assert_ne!(
            with(
                f.depreciation_after_single_tax,
                DepreciationAfterSingleTax::FromNextMonth
            ),
            d
        );
        assert_ne!(
            with(
                f.own_assets_depreciation,
                OwnAssetsDepreciation::FromCommissioning
            ),
            d
        );
        assert_ne!(with(f.past_goods_payments, PastGoodsPayments::Corrected), d);
    }

    #[test]
    fn options_are_read_from_the_module_object_with_the_defaults() {
        let d = FopPolicy::from_policy(&AccountingPolicy::default()).unwrap();
        assert_eq!(d.esv_schedule, EsvSchedule::Quarterly);
        assert_eq!(d.refund_after_excess, RefundAfterExcess::LatestFirst);
        assert_eq!(d.self_penalty_exempt, None);
        assert_eq!(
            d.single_tax_expense_account,
            SingleTaxExpenseAccount::Other949
        );
        let o = FopPolicy::F;
        let mut section = Row::new();
        section.write(o.esv_schedule, EsvSchedule::Monthly);
        let f = read(section).unwrap();
        assert_eq!(f.esv_schedule, EsvSchedule::Monthly);
        // An unknown value is an error of the field, not the default (no silent fallback).
        let mut stored = Row::new();
        stored.insert(
            o.single_tax_expense_account.name().into(),
            Value::from("93"),
        );
        let e = read(stored).unwrap_err();
        let Error::Validation { messages } = e else {
            panic!("validation")
        };
        assert_eq!(messages[0].field, "policy.fop.singleTaxExpenseAccount");
    }
}
