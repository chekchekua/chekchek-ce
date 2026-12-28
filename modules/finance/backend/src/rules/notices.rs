//! The notice catalog of the `finance` module (framework: `module_sdk_ledger::notice`), registered
//! by
//! [`super::register`]: remarks of the closing steps (an overdue loan, a currency lease that cannot
//! be recognised, a rent of a lessor without a payment or an act, the income that the months closed
//! before an update recognized with VAT or twice) and warnings of the documents (the initial direct costs of
//! a lessee before 07.02.2023, the interest missing in the opening balances of a contract, the
//! profit in a dividend decision of a resident of Дія Сіті).

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

/// НП(С)БО 21 п. 5: a foreign currency operation is recognised in hryvnias at the NBU rate on its
/// date.
const NPSBO21: NoticeNorm = NoticeNorm::law(
    "НП(С)БО 21 «Вплив змін валютних курсів», наказ Мінфіну від 10.08.2000 № 193",
    "п. 5, 6",
);

/// Положення № 88: a correction is entered in the period in which the error is found.
const CORRECTION_88: NoticeNorm = NoticeNorm::law(
    "Положення про документальне забезпечення записів у бухгалтерському обліку, наказ Мінфіну від 24.05.1995 № 88",
    "п. 4.6, 4.11",
);

module_sdk_ledger::notices! {
    /// The notices of the module `finance`.
    pub enum FinanceNotice {
        /// The step `finance.overdue`: the principal of payments past their due date is unpaid.
        LoanOverdue = "finance.loan_overdue" => NoticeSpec {
            label: "Прострочено погашення за договором",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця за договором позики чи кредиту не сплачено тіло платежів \
                        графіка, строк яких минув",
            norm: NoticeNorm::law(
                "Інструкція про застосування Плану рахунків, наказ Мінфіну від 30.11.1999 № 291",
                "рахунок 60, субрахунки 605, 606",
            ),
            fix: Fix::document(
                "finance.schedule",
                "Сплатіть заборгованість або оформіть новий графік платежів (реструктуризацію)",
            ),
        },
        /// The card of an operating lease taken: a change of the cost address applies from the first
        /// month whose rent is not recognized yet.
        ExpenseAddressFromNextMonth = "finance.expense_address_from_next_month" => NoticeSpec {
            label: "Нова адреса витрат на оренду діє з першого ненарахованого місяця",
            kind: NoticeKind::Warning,
            condition: "Останню зміну рахунку витрат на оренду в договорі ще не застосовано: \
                        місяці з нарахованою орендою лишаються за попередньою адресою, і \
                        перезакриття їх не змінює",
            norm: NoticeNorm::law("Закон № 996-XIV", "ч. 1 ст. 9"),
            fix: Fix::field(
                "contract",
                "expense",
                "Щоб виправити адресу закритого місяця, відкрийте цей місяць, запишіть картку з попередньою адресою, а потім — з новою: зміна діятиме з першого відкритого місяця",
            ),
        },
        /// A foreign currency lease whose settlement account is not a currency account: the step
        /// `finance.lease_straight_line` stops.
        LeaseAccountNotCurrency = "finance.lease_account_not_currency" => NoticeSpec {
            label: "Рахунок розрахунків валютної оренди не валютний",
            kind: NoticeKind::Error,
            condition: "Договір операційної оренди в іноземній валюті, а рахунок розрахунків \
                        договору в плані рахунків бази не має ознаки валютного обліку",
            norm: NPSBO21,
            fix: Fix::field(
                "contract",
                "account",
                "Оберіть у договорі валютний рахунок розрахунків: орендарю — 685 або 632, орендодавцю — 377 або 362",
            ),
        },
        /// A lease in a foreign currency whose closed months keep a former calculation of the step
        /// `finance.lease_straight_line`: the difference is the accountant's to enter.
        LeaseEarlierMonths = "finance.lease_earlier_months" => NoticeSpec {
            label: "Валютна оренда: різниця за закриті місяці року",
            kind: NoticeKind::Warning,
            condition: "Після оновлення програми рівні частки оренди за договором в іноземній \
                        валюті інші, а закриті місяці року лишилися за попереднім розрахунком",
            norm: CORRECTION_88,
            fix: Fix::document(
                "manual_operation",
                "Внесіть різницю бухгалтерською довідкою («Ручна операція») або перезакрийте ті місяці",
            ),
        },
        /// A lease in a foreign currency, and no rate of the currency at all: the step
        /// `finance.lease_straight_line` stops.
        FxRateMissing = "finance.fx_rate_missing" => NoticeSpec {
            label: "Немає курсу валюти оренди",
            kind: NoticeKind::Error,
            condition: "Договір операційної оренди в іноземній валюті, а для валюти договору не \
                        встановлено жодного курсу НБУ на останній день місяця чи раніше",
            norm: NPSBO21,
            fix: Fix::method(
                "rates.set",
                "Задайте курс валюти на останній день місяця в розділі «Курси валют» і повторіть закриття",
            ),
        },
        /// The month of a lessor that is a VAT payer has neither a payment nor an act of the rent.
        LeaseVatEventMissing = "finance.lease_vat_event_missing" => NoticeSpec {
            label: "Оренда за місяць без акта й без оплати: ПДВ не нараховано",
            kind: NoticeKind::Warning,
            condition: "Орендодавець — платник ПДВ; за договором операційної оренди з ПДВ за \
                        місяць визнано дохід, а оплати чи акта, які покривають цей місяць, немає",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 187.1"),
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::GoodsSale.code(),
                "Якщо акт підписано, введіть його документом «Реалізація товарів і послуг» за цим договором останнім днем місяця й складіть податкову накладну; дохід акта закриття вдруге не визнає",
            ),
        },
        /// The opening balances of a contract hold less interest than its terms give by their date.
        OpeningInterestShort = "finance.opening_interest_short" => NoticeSpec {
            label: "У залишках менше відсотків, ніж нараховано за договором",
            kind: NoticeKind::Warning,
            condition: "«Введення залишків за фінансовими договорами»: нараховані несплачені відсотки \
                        менші, ніж дають умови договору від дати останнього платежу до дня перед \
                        датою залишків",
            norm: NoticeNorm::law("НП(С)БО 31 «Фінансові витрати»", "п. 4"),
            fix: Fix::document(
                "opening_balance",
                "Додайте відсотки до дати залишків на рахунок відсотків документом «Введення залишків» або уточніть дату останнього платежу",
            ),
        },
        /// The former rule recognized the rent of a lessor with its VAT in the closed months.
        LeaseIncomeWithVat = "finance.lease_income_with_vat" => NoticeSpec {
            label: "До оновлення дохід від оренди визнано разом з ПДВ",
            kind: NoticeKind::Warning,
            condition: "Перший місяць після оновлення бази; у закритих до нього місяцях закриття \
                        визнало дохід орендодавця — платника ПДВ разом з ПДВ",
            norm: NoticeNorm::law("НП(С)БО 15 «Дохід»", "п. 6 пп. 6.1"),
            fix: Fix::document(
                "manual_operation",
                "Введіть ручну операцію першим відкритим місяцем: Дт 713 Кт 643 (або 641) на суму ПДВ закритих місяців",
            ),
        },
        /// The books started inside the term of a lease, and its schedule has no payment for the months
        /// before them.
        LeaseScheduleFromLater = "finance.lease_schedule_from_later" => NoticeSpec {
            label: "Графік оренди починається пізніше за договір",
            kind: NoticeKind::Warning,
            condition: "Облік почато посеред строку договору операційної оренди орендодавця, а в \
                        графіку немає платежів за місяці до початку обліку; у першому місяці обліку й у \
                        місяці нового графіка",
            norm: NoticeNorm::law("НП(С)БО 14 «Оренда»", "розд. III п. 8"),
            fix: Fix::document(
                "finance.schedule",
                "Внесіть у «Графік платежів» усі платежі від першого місяця договору й перезакрийте місяць. Якщо перші місяці безоплатні або їх оплачують пізнішим платежем (наприклад, раз на квартал), нічого не змінюйте",
            ),
        },
        /// The former rule recognized the rent of a lessor by the acts and by the closing.
        LeaseIncomeTwice = "finance.lease_income_twice" => NoticeSpec {
            label: "До оновлення дохід від оренди визнано двічі",
            kind: NoticeKind::Warning,
            condition: "Перший місяць після оновлення бази; у закритих до нього місяцях дохід за \
                        договором оренди орендодавця визнали і акти, і закриття",
            norm: NoticeNorm::law("НП(С)БО 15 «Дохід»", "п. 5, 8"),
            fix: Fix::document(
                "manual_operation",
                "Введіть ручну операцію першим відкритим місяцем: сторно зайвого доходу закриття",
            ),
        },
        /// A lessee's initial direct costs included in the cost of the asset of a finance lease
        /// recognised before 07.02.2023 (the wording of НП(С)БО 14 by order № 468).
        LeaseDirectCostsBefore2023 = "finance.lease_direct_costs_before_2023" => NoticeSpec {
            label: "Первісні прямі витрати орендаря до 07.02.2023",
            kind: NoticeKind::Info,
            condition: "Фінансову оренду визнано датою до 07.02.2023, а на об'єкті оренди є \
                        первісні прямі витрати орендаря, включені у вартість активу (рахунок 152)",
            norm: NoticeNorm::law(
                "НП(С)БО 14 «Оренда» (до ред. наказу Мінфіну № 468); НП(С)БО 7 «Основні засоби»",
                "розд. II п. 1 абз. 2; п. 8",
            ),
            fix: Fix::Informational,
        },
        /// A resident of Дія Сіті on the special conditions decides on dividends from the profit of
        /// a year not on those conditions, without that year's object of taxation (п. 60 підрозд. 4
        /// розд. XX ПКУ).
        DividendsProfitObjectMissing = "finance.dividends_profit_object_missing" => NoticeSpec {
            label: "Не заповнено об'єкт оподаткування року прибутку",
            kind: NoticeKind::Warning,
            condition: "Резидент Дія Сіті на особливих умовах на дату рішення нараховує дивіденди з \
                        прибутку року, не всього на особливих умовах, а об'єкт оподаткування \
                        податком на прибуток того року не заповнено",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "finance.dividends_accrual",
                "profitObject",
                "Заповніть об'єкт оподаткування (рядок 04 декларації з податку на прибуток за рік прибутку)",
            ),
        },
        /// Profit of the year the regime changed: only the dividends from the profit of the part on
        /// the general conditions reduce the base (a provisional decision).
        DividendsTransitionYear = "finance.dividends_transition_year" => NoticeSpec {
            label: "Дивіденди з прибутку року переходу",
            kind: NoticeKind::Warning,
            condition: "Резидент Дія Сіті на особливих умовах на дату рішення нараховує дивіденди з \
                        прибутку року, протягом якого режим оподаткування змінювався",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "finance.dividends_accrual",
                "profitBeforeTransition",
                "Вкажіть за протоколом дивіденди з прибутку частини року на загальних умовах (не більше чистого прибутку цієї частини)",
            ),
        },
        /// The statement of the interest has rows: how a row and its segments are computed and
        /// rounded.
        InterestStatementRounding = "finance.interest_statement_rounding" => NoticeSpec {
            label: "Як пораховано відсотки довідки-розрахунку",
            kind: NoticeKind::Info,
            condition: "Довідка-розрахунок відсотків має рядки процентних періодів",
            norm: NoticeNorm::law("НП(С)БО 31 «Фінансові витрати»", "п. 4"),
            fix: Fix::Informational,
        },
        /// The lease disclosure includes a contract in a foreign currency: its figures are in
        /// hryvnias at the NBU rate of the disclosure date.
        LeaseDisclosureCurrencyRate = "finance.lease_disclosure_currency_rate" => NoticeSpec {
            label: "Договори оренди в іноземній валюті — у гривні за курсом НБУ",
            kind: NoticeKind::Info,
            condition: "Серед договорів розкриття оренди на дату є договір в іноземній валюті",
            norm: NoticeNorm::law(
                "НП(С)БО 21 «Вплив змін валютних курсів», наказ Мінфіну від 10.08.2000 № 193",
                "п. 7 пп. «а»",
            ),
            fix: Fix::Informational,
        },
        /// The registered capital grows while a contribution to it is owed.
        CapitalGrowsUnpaid = "finance.capital_grows_unpaid" => NoticeSpec {
            label: "Збільшення капіталу до внесення всіх вкладів",
            kind: NoticeKind::Warning,
            condition: "Статутний капітал збільшується, а на рахунку 46 є невнесені вклади \
                        учасників",
            norm: NoticeNorm::law(
                "Закон України «Про товариства з обмеженою та додатковою відповідальністю» № 2275-VIII",
                "ст. 16 ч. 1",
            ),
            fix: Fix::document(
                "finance.capital_change",
                "Проведіть внески учасників (Кт 46) або зменште капітал на невнесену частину",
            ),
        },
        /// A resident of Дія Сіті on the special conditions pays a stake above the contribution.
        ExitWithdrawnCapital = "finance.exit_withdrawn_capital" => NoticeSpec {
            label: "Виплата частки понад внесок — виведений капітал",
            kind: NoticeKind::Warning,
            condition: "Резидент Дія Сіті на особливих умовах виплачує юридичній особі, що виходить \
                        зі складу учасників, більше за внесене до статутного капіталу",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 135.2.1.2"),
            fix: Fix::field(
                "finance.participant_exit",
                "shareValue",
                "Перевірте вартість частки; на дату виплати введіть документ «Операція з виведення капіталу»",
            ),
        },
    }
}
