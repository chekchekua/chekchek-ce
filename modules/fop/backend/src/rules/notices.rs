//! The notice catalogue of the module `fop` (the framework is `module_sdk_ledger::notice`),
//! registered by
//! `crate::rules::register`: the diagnostics of the closing steps, the warnings of documents,
//! receipts, the tax status and setup, and the remarks of the declaration packages.

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::cash::HolderKind;
use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

/// The single tax of a FOP: the tax period, the rates and the exemptions (ПКУ гл. 1 розд. XIV).
const PKU_295: NoticeNorm = NoticeNorm::law("ПКУ", "п. 295.1–295.5");
/// The ESV of an entrepreneur for himself.
const ESV_LAW: NoticeNorm = NoticeNorm::law("Закон № 2464-VI", "ст. 4, 7, 9");
/// The income of a single tax payer (п. 292.1 ПКУ).
const PKU_292: NoticeNorm = NoticeNorm::law("ПКУ", "п. 292.1");
/// The income limits of the groups.
const PKU_LIMIT: NoticeNorm = NoticeNorm::law("ПКУ", "п. 291.4, 293.4, пп. 298.2.3");
/// The declaration of a single tax payer cumulative from the beginning of the year.
const PKU_296: NoticeNorm = NoticeNorm::law("ПКУ", "п. 296.2, 296.3");

/// The net income of a ФОП on the general system and the advance payments of the year.
const PKU_177: NoticeNorm = NoticeNorm::law("ПКУ", "п. 177.2, пп. 177.5.1, 177.5.3");

/// The payment to a supplier, where the accountant says what it is for.
const PAYMENT: &str = Cap::MoneyPayment(HolderKind::Bank).code();

/// The classification of a receipt for the book of income.
const CLASSIFY: Fix = Fix::method(
    "fop.receipt.classify",
    "Відкрийте документ і натисніть «Класифікувати» (дохід від продажу, інший дохід, не дохід) або виправте рахунок проводки",
);
/// The document «Вступні дані єдиного податку».
const OPENING: Fix = Fix::document(
    "fop.opening",
    "Внесіть документ «Вступні дані єдиного податку»: дохід з 1 січня за кварталами, податок за попередній звітний період і ЄСВ за себе до початку обліку",
);
/// The document «Податковий статус».
const TAX_STATUS: Fix = Fix::document(
    "tax_status",
    "Оформіть документ «Податковий статус» з датою, з якої діє зміна",
);
/// Fill the declaration by the books again.
const DECLARATION: Fix = Fix::document(
    "fop.declaration",
    "Відкрийте декларацію, заповніть її за даними обліку й перевірте рядки",
);

module_sdk_ledger::notices! {
    /// The notices of the module `fop`.
    pub enum FopNotice {
        /// The hire brings the employees of a ФОП of groups 1–2 over the limit of the group.
        StaffLimitOnHire = "fop.staff_limit_on_hire" => NoticeSpec {
            label: "Прийняття на роботу перевищує межу працівників групи єдиного податку",
            kind: NoticeKind::Warning,
            condition: "ФОП на дату початку роботи — платник єдиного податку групи 1 або 2, а \
                        найманих осіб разом із новою більше, ніж дозволяє група (працівників у \
                        відпустці через вагітність і пологи, для догляду за дитиною та \
                        мобілізованих не враховано)",
            norm: NoticeNorm::law("ПКУ", "пп. 1, 2 п. 291.4"),
            fix: Fix::document(
                "tax_status",
                "Перевірте дату початку роботи; якщо працівників справді більше, оформіть перехід до групи 3 документом «Податковий статус»",
            ),
        },
        /// A reminder that the income a person received through digital platforms outside the business
        /// counts toward the limit (п. 292.17 ПКУ from 01.01.2027): the year has no record
        /// of it.
        PlatformIncomeNotCounted = "fop.platform_income_not_counted" => NoticeSpec {
            label: "Дохід через цифрові платформи поза підприємницькою діяльністю для ліміту не внесено",
            kind: NoticeKind::Info,
            condition: "Ліміт доходу ФОП — платника єдиного податку на дату від 01.01.2027, а записів \
                        такого доходу за рік немає",
            norm: NoticeNorm::law("ПКУ", "п. 292.17, ст. 178¹"),
            fix: Fix::document(
                "fop.income_entry",
                "Якщо такий дохід був, внесіть «Запис доходу (вручну)» з видом «Через цифрову платформу, не як підприємець»",
            ),
        },
        /// Group 2 renders services to a payer of the general system (пп. 2 п. 291.4 ПКУ).
        G2ServiceToGeneral = "fop.g2_service_to_general" => NoticeSpec {
            label: "ФОП групи 2 надає послуги платнику на загальній системі",
            kind: NoticeKind::Warning,
            condition: "ФОП групи 2 у місяці реалізував послуги покупцю на загальній системі \
                        оподаткування або отримав від нього оплату не лише за товари",
            norm: NoticeNorm::law("ПКУ", "пп. 2 п. 291.4, пп. 1 пп. 298.2.3"),
            fix: Fix::document(
                "tax_status",
                "Перевірте систему оподаткування покупця і зміст платежу (оплата товарів групі 2 дозволена); у разі порушення оформіть документ «Податковий статус» (група 3) з дати переходу",
            ),
        },
        /// The books changed after the last version of the form of the goods in stock was formed.
        GoodsStockSheetChanged = "fop.goods_stock_sheet_changed" => NoticeSpec {
            label: "Дані обліку змінились після формування форми обліку товарних запасів",
            kind: NoticeKind::Warning,
            condition: "Записи останньої проведеної версії форми за період і місце продажу \
                        відрізняються від тих, які дають документи обліку зараз",
            norm: NoticeNorm::law("Порядок № 496", "розд. II п. 3, 6"),
            fix: Fix::document(
                "fop.goods_stock_sheet",
                "Створіть «Форму обліку товарних запасів» за той самий період і місце продажу, натисніть «Заповнити за даними обліку» і проведіть: вона отримає наступний номер версії",
            ),
        },
        /// The depreciation of an object under a finance lease in the expenses of a ФОП on the
        /// general system: the right is not set by the Code directly.
        LeaseDepreciationUnconfirmed = "fop.lease_depreciation_unconfirmed" => NoticeSpec {
            label: "Амортизація об'єкта фінансового лізингу до переходу права власності",
            kind: NoticeKind::Warning,
            condition: "За обліковою політикою у витрати ФОП на загальній системі за місяць \
                        включено амортизацію об'єкта фінансового лізингу",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.6, ст. 52"),
            fix: Fix::policy(
                "fop.financeLeaseDepreciationStart",
                "Отримайте індивідуальну податкову консультацію (ст. 52 ПКУ) або оберіть у політиці «Після переходу права власності»",
            ),
        },
        /// The depreciation of the fixed assets put into use on the single tax: the Code says nothing
        /// of the transition. In the first month in the expenses and in the months after the end
        /// of the term counted from the use.
        DepreciationAfterSingleTax = "fop.depreciation_after_single_tax" => NoticeSpec {
            label: "Амортизація основних засобів, введених на єдиному податку",
            kind: NoticeKind::Warning,
            condition: "За обліковою політикою у витрати ФОП на загальній системі за місяць \
                        включено амортизацію основного засобу, введеного на єдиному податку: \
                        перший місяць у витратах або місяць після кінця строку від введення",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.6, 177.4.7, 177.4.9, ст. 52"),
            fix: Fix::policy(
                "fop.depreciationAfterSingleTax",
                "Отримайте індивідуальну податкову консультацію (ст. 52 ПКУ) або оберіть у політиці «Не включати до витрат»",
            ),
        },
        /// The tax system of the day an asset was put into use is not in the records.
        DepreciationSystemUnknown = "fop.depreciation_system_unknown" => NoticeSpec {
            label: "Амортизація: система оподаткування на день введення невідома",
            kind: NoticeKind::Warning,
            condition: "За обліковою політикою амортизуються основні засоби, введені на єдиному \
                        податку, а на день введення об'єкта немає документа «Податковий статус»: \
                        його амортизацію до витрат не включено",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.6"),
            fix: Fix::document(
                "tax_status",
                "Проведіть «Податковий статус» з датою, з якої ФОП був на єдиному податку, і перезакрийте місяць",
            ),
        },
        /// The own fixed assets put into use on the general system are not depreciated by the policy.
        OwnDepreciationNotChosen = "fop.own_depreciation_not_chosen" => NoticeSpec {
            label: "Амортизацію нового основного засобу не включено до витрат",
            kind: NoticeKind::Info,
            condition: "ФОП на загальній системі ввів в експлуатацію основний засіб, а в обліковій \
                        політиці амортизацію таких об'єктів не обрано",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5, 177.4.6"),
            fix: Fix::policy(
                "fop.ownAssetsDepreciation",
                "Щоб включати амортизацію до витрат, оберіть у політиці «З місяця після введення в експлуатацію». Амортизація — право, а не обов'язок",
            ),
        },
        /// An advance to a supplier without a receipt: no expense yet.
        AdvanceNotExpense = "fop.advance_not_expense" => NoticeSpec {
            label: "Аванс постачальнику ще не є витратою",
            kind: NoticeKind::Info,
            condition: "ФОП на загальній системі сплатив постачальнику аванс, надходження за ним до \
                        кінця місяця немає, а в оплаті не вказано, що вона за послуги, основний \
                        засіб чи утримання об'єкта, який не амортизується",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5, 177.4.6"),
            fix: Fix::document_with(
                PAYMENT,
                "Якщо аванс за послуги чи оренду, оберіть в оплаті «За що оплата» — «Послуги, роботи, оренда»: витрата буде датою оплати. Інакше витрата з'явиться датою надходження, а за основний засіб — не з'явиться",
            ),
        },
        /// A payment of a debt for an asset and other things together, without a purpose.
        MixedDebtPayment = "fop.mixed_debt_payment" => NoticeSpec {
            label: "Оплата закрила частину боргу за основний засіб і товари разом",
            kind: NoticeKind::Warning,
            condition: "Оплата постачальнику без призначення частково закрила борг за договором, за \
                        яким не оплачено і основний засіб, і товари чи послуги",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5"),
            fix: Fix::document_with(
                PAYMENT,
                "Якщо оплата за інше, оберіть в ній «За що оплата» і проведіть її знову",
            ),
        },
        /// Paid as services, a fixed asset came.
        ServicesPaymentForAsset = "fop.services_payment_for_asset" => NoticeSpec {
            label: "Аванс за послуги закрито надходженням основного засобу",
            kind: NoticeKind::Warning,
            condition: "В авансі постачальнику обрано «Послуги, роботи, оренда», а за договором \
                        надійшов основний засіб чи нематеріальний актив",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5"),
            fix: Fix::document_with(
                PAYMENT,
                "Перевірте «За що оплата» в авансі: для основного засобу оберіть «Основні засоби, нематеріальні активи, їх поліпшення» і проведіть оплату знову (закритий місяць спершу відкрийте)",
            ),
        },
        /// The payments for assets in the expenses of the closed months of the year, taken out.
        AssetPaymentCorrected = "fop.asset_payment_corrected" => NoticeSpec {
            label: "Оплату основних засобів вилучено з витрат року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і в закритих до оновлення місяцях цього \
                        року оплата основного засобу потрапила до витрат ФОП на загальній системі: \
                        у першому відкритому місяці зроблено виправний запис",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5, 177.5.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Порахуйте авансові платежі за минулі квартали без цієї оплати й доплатіть різницю ПДФО і військового збору. ЄСВ тих місяців теж занижено, і програма його не виправляє: порахуйте внесок кожного місяця з доходу без цих витрат, різницю нарахуйте ручною операцією Дт 949 Кт 651 і сплатіть",
            ),
        },
        /// The payments for assets in the expenses of a past year.
        AssetPaymentPastYear = "fop.asset_payment_past_year" => NoticeSpec {
            label: "Оплата основних засобів у витратах минулого року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і у витратах минулого року, закритого \
                        до оновлення, є оплата основного засобу",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.5, п. 50.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Якщо декларацію за той рік подано з цими витратами, подайте уточнюючу: зменште витрати на суму оплати, а амортизацію за той рік включіть, якщо маєте на неї право (п. 50.1 ПКУ). У витрати поточного року помилку минулого не переносять",
            ),
        },
        /// The VAT in the prices of the suppliers of the closed months, put into the expenses.
        SupplierVatAdded = "fop.supplier_vat_added" => NoticeSpec {
            label: "ПДВ у ціні постачальників додано до витрат року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, ФОП на загальній системі — не платник \
                        ПДВ, а в закритих до оновлення місяцях цього року з оплат постачальникам \
                        віднято ПДВ: у першому відкритому місяці зроблено виправний запис",
            norm: NoticeNorm::law("ПКУ", "п. 177.3, пп. 177.5.1"),
            fix: Fix::report(
                "fop.income_expense_book",
                "Платити нічого не треба: зайві ПДФО й військовий збір за минулі квартали програма зніме наприкінці кварталу. ЄСВ програма не виправляє: запис не зменшує внеску цього місяця, а внесок закритих місяців лишився від більшого доходу — звірте його з витратами тих місяців в «Обліку доходів і витрат»",
            ),
        },
        /// The expenses of a past year without the VAT in the prices of the suppliers.
        SupplierVatPastYear = "fop.supplier_vat_past_year" => NoticeSpec {
            label: "Витрати минулого року без ПДВ у ціні постачальників",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, ФОП на загальній системі — не платник \
                        ПДВ, а у витратах минулого року, закритого до оновлення, з оплат \
                        постачальникам віднято ПДВ",
            norm: NoticeNorm::law("ПКУ", "п. 177.3, 50.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Якщо декларацію за той рік ще не подано, додайте цю суму до її витрат; якщо подано, можна подати уточнюючу й повернути зайве сплачений податок (п. 50.1 ПКУ). У витрати поточного року її не переносять",
            ),
        },
        /// The expenses of the days of the single tax in the closed quarters of the year.
        SingleTaxExpensesLeftOut = "fop.single_tax_expenses_left_out" => NoticeSpec {
            label: "Витрати днів єдиного податку не зменшують податок загальної системи",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, ФОП цього року перейшов з єдиного \
                        податку на загальну систему, а в кварталах, закритих до оновлення, \
                        чистий дохід зменшили й витрати днів єдиного податку",
            norm: NoticeNorm::law("ПКУ", "п. 177.2, пп. 177.5.1, пп. 2 п. 297.1"),
            fix: Fix::report(
                "fop.income_expense_book",
                "Порахуйте авансові платежі за минулі квартали без цієї суми й доплатіть різницю ПДФО і військового збору. Річна сума буде правильною",
            ),
        },
        /// The expenses of the days of the single tax in the tax of a past year.
        SingleTaxExpensesPastYear = "fop.single_tax_expenses_past_year" => NoticeSpec {
            label: "Витрати днів єдиного податку в розрахунку минулого року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, ФОП минулого року був і на єдиному \
                        податку, і на загальній системі, а чистий дохід року, закритого до \
                        оновлення, зменшили й витрати днів єдиного податку",
            norm: NoticeNorm::law("ПКУ", "п. 177.2, 50.1, пп. 2 п. 297.1"),
            fix: Fix::report(
                "fop.income_expense_book",
                "Якщо декларацію за той рік ще не подано, не включайте цю суму до її витрат; якщо подано — подайте уточнюючу (п. 50.1 ПКУ)",
            ),
        },
        /// The services received on the general system for the money paid on the single tax.
        ServicesAfterSingleTax = "fop.services_after_single_tax" => NoticeSpec {
            label: "Послуги, оплачені на єдиному податку й отримані на загальній системі, — у витратах",
            kind: NoticeKind::Warning,
            condition: "ФОП перейшов з єдиного податку на загальну систему й отримав на ній послуги, \
                        оплачені до переходу. У базі попередньої версії — такі послуги місяців, \
                        закритих до оновлення: у першому відкритому місяці зроблено виправний запис",
            norm: NoticeNorm::law("ПКУ", "п. 177.2, пп. 177.4.4, ст. 52"),
            fix: Fix::report(
                "fop.income_expense_book",
                "Програма бере їх у витрати датою отримання. Щоб не ризикувати, отримайте індивідуальну податкову консультацію (ст. 52 ПКУ)",
            ),
        },
        /// The taxes in the expenses of the closed months of the year that are none, taken out.
        TaxPaymentCorrected = "fop.tax_payment_corrected" => NoticeSpec {
            label: "Сплачені податки, які не є витратами, вилучено з витрат року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і в закритих до оновлення місяцях цього \
                        року до витрат ФОП на загальній системі потрапив сплачений ПДВ (якщо ФОП — \
                        платник ПДВ), акцизний податок, податок на житлову нерухомість або власний \
                        податок ФОП: у першому відкритому місяці зроблено виправний запис",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.3, 177.5.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Порахуйте авансові платежі за минулі квартали без цієї суми й доплатіть різницю ПДФО і військового збору. ЄСВ тих місяців теж занижено, і програма його не виправляє: порахуйте внесок кожного місяця з доходу без цих витрат, різницю нарахуйте ручною операцією Дт 949 Кт 651 і сплатіть",
            ),
        },
        /// A payment of ПДВ by an entrepreneur whose registration changed, without its month.
        VatPaymentMonthUnknown = "fop.vat_payment_month_unknown" => NoticeSpec {
            label: "Не вказано, за який місяць сплачено ПДВ",
            kind: NoticeKind::Warning,
            condition: "ФОП на загальній системі сплатив ПДВ, його реєстрація платником ПДВ \
                        починалася чи закінчувалася, а поле «ПДВ за місяць» порожнє або платіж \
                        проведено не видом операції «Сплата податків і зборів»: ПДВ за період \
                        реєстрації — не витрата, за інший період — витрата, до з'ясування сума у \
                        витрати не входить",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.3, п. 177.3, 184.6"),
            fix: Fix::document_with(
                PAYMENT,
                "Вкажіть у платежі «ПДВ за місяць». «Інше списання» замініть операцією «Сплата податків і зборів»: у ній є це поле",
            ),
        },
        /// The paid ПДВ in the book of the closed months of an entrepreneur on the single tax.
        VatPaymentInClosedBook = "fop.vat_payment_in_closed_book" => NoticeSpec {
            label: "Сплачений ПДВ у книзі за закриті місяці",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і в закритих до оновлення місяцях графа \
                        7 розділу II «Облік доходів і витрат» ФОП групи 3 — платника ПДВ містить \
                        сплачений до бюджету ПДВ",
            norm: NoticeNorm::law("наказ Мінфіну № 405", "розд. I п. 10"),
            fix: Fix::report(
                "fop.income_expense_book",
                "На єдиний податок сума не впливає. Якщо показуєте облік податковому органу, відніміть її від графи 7 і графи 8 або поясніть у примітці",
            ),
        },
        /// The taxes in the expenses of a past year that are none.
        TaxPaymentPastYear = "fop.tax_payment_past_year" => NoticeSpec {
            label: "Сплачені податки, які не є витратами, у витратах минулого року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і у витратах ФОП на загальній системі за \
                        минулий рік, закритий до оновлення, є сплачений ПДВ (якщо ФОП — платник \
                        ПДВ), акцизний податок, податок на житлову нерухомість або власний податок \
                        ФОП",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.3, п. 50.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Якщо декларацію за той рік ще не подано, не включайте цю суму до її витрат; якщо подано — подайте уточнюючу (п. 50.1 ПКУ). У витрати поточного року помилку минулого не переносять",
            ),
        },
        /// The unsold goods in the expenses of the closed months of the year, taken out.
        GoodsPaymentCorrected = "fop.goods_payment_corrected" => NoticeSpec {
            label: "Оплату непроданого товару вилучено з витрат року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і в закритих до оновлення місяцях цього \
                        року до витрат ФОП на загальній системі потрапила вся оплата товарів: у \
                        першому відкритому місяці зроблено виправний запис на суму непроданого й \
                        авансів без надходження",
            norm: NoticeNorm::law("наказ Мінфіну № 261", "розд. I п. 3, розд. II п. 1 пп. 6"),
            fix: Fix::document_with(
                PAYMENT,
                "Порахуйте авансові платежі за минулі квартали без цієї суми й доплатіть різницю ПДФО і військового збору. ЄСВ тих місяців теж занижено, і програма його не виправляє: порахуйте внесок кожного місяця з доходу без цих витрат, різницю нарахуйте ручною операцією Дт 949 Кт 651 і сплатіть. Коли товар буде продано, його вартість увійде до витрат сама",
            ),
        },
        /// The unsold goods in the expenses of the years that are over.
        GoodsPaymentPastYear = "fop.goods_payment_past_year" => NoticeSpec {
            label: "Непроданий товар у витратах минулого року",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, і у витратах минулого року, закритого \
                        до оновлення, є оплата товару, якого на кінець року не продано",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.1, п. 50.1"),
            fix: Fix::policy(
                "fop.pastGoodsPayments",
                "Якщо декларацію за той рік ще не подано, не включайте цю суму до її витрат; якщо подано — подайте уточнюючу (п. 50.1 ПКУ). Після цього оберіть у політиці, з першого дня незакритого місяця, «Минулі роки виправлено уточнюючими деклараціями», і вартість товару стане витратою, коли його продано",
            ),
        },
        /// The goods of the corrected past years sold since, put into the expenses of this year.
        PastGoodsExpensed = "fop.past_goods_expensed" => NoticeSpec {
            label: "Товар минулих років, проданий цього року, включено до витрат",
            kind: NoticeKind::Info,
            condition: "Облікова політика ФОП на загальній системі каже, що минулі роки виправлено \
                        уточнюючими деклараціями: проданий цього року товар, оплачений тоді, став \
                        витратою",
            norm: NoticeNorm::law("наказ Мінфіну № 261", "розд. II п. 1 пп. 6"),
            fix: Fix::policy(
                "fop.pastGoodsPayments",
                "Звірте суму з уточнюючою декларацією: на вартість цього товару витрати минулого року мають бути зменшені",
            ),
        },
        /// The expenses of a database of an earlier release without a closed month, counted anew.
        GoodsExpensesRecalculated = "fop.goods_expenses_recalculated" => NoticeSpec {
            label: "Витрати за товарами перераховано за новим правилом",
            kind: NoticeKind::Info,
            condition: "Базу вела попередня версія програми, жодного місяця до оновлення не закрито: \
                        замість усієї оплати товарів до витрат входить вартість оплаченого й \
                        проданого чи використаного",
            norm: NoticeNorm::law("наказ Мінфіну № 261", "розд. II п. 1 пп. 6"),
            fix: Fix::document_with(
                PAYMENT,
                "Перевірте «Облік доходів і витрат»: графа 6 — вартість оплаченого й проданого товару. Якщо декларацію за цей рік уже подано, звірте витрати з нею",
            ),
        },
        /// Sold and paid for by the buyer, not paid for to the supplier at the end of the year.
        GoodsSoldUnpaid = "fop.goods_sold_unpaid" => NoticeSpec {
            label: "Товар продано, а постачальникові не оплачено",
            kind: NoticeKind::Warning,
            condition: "На 31 грудня ФОП на загальній системі має проданий товар, за який \
                        постачальникові не сплачено",
            norm: NoticeNorm::law("наказ Мінфіну № 261", "розд. II п. 1 пп. 6"),
            fix: Fix::document_with(
                PAYMENT,
                "Щоб ця вартість увійшла до витрат року, сплатіть постачальникові до 31 грудня. Оплата наступного року стане витратою датою оплати, але податкова може її не визнати: дохід за товар одержано в попередньому році",
            ),
        },
        /// The receipts not paid for when the method of valuing the issues became the average cost.
        GoodsUnpaidAtMethodChange = "fop.goods_unpaid_at_method_change" => NoticeSpec {
            label: "Метод оцінки вибуття змінено, а надходження оплачено не повністю",
            kind: NoticeKind::Warning,
            condition: "ФОП на загальній системі перейшов на середньозважену собівартість, а \
                        надходження товару до цієї дати оплачено не повністю: їх пізніша оплата \
                        спершу покриває товар, проданий до зміни методу, а решта ділиться між \
                        товарами за залишком надходження на день зміни",
            norm: NoticeNorm::law("ПКУ", "п. 177.2, пп. 177.4.1"),
            fix: Fix::document_with(
                PAYMENT,
                "Перевірте, чи внесено всі оплати цих надходжень. Коли сплатите решту, звірте вартість товарів у звіті «Облік доходів і витрат» за місяць оплати",
            ),
        },
        /// The goods of a shop at sale prices: their cost is not followed.
        ShopGoodsNotExpense = "fop.shop_goods_not_expense" => NoticeSpec {
            label: "Товари магазину за продажними цінами не у витратах",
            kind: NoticeKind::Warning,
            condition: "ФОП на загальній системі передав товар у магазин, який веде товари за \
                        продажними цінами (рахунок 282), або оплатив товар, прийнятий туди",
            norm: NoticeNorm::law("наказ Мінфіну № 261", "розд. II п. 1 пп. 6"),
            fix: Fix::catalog(
                "warehouse",
                "Програма не рахує вартість проданого з такого магазину для книги доходів і витрат. Ведіть товари магазину за цінами придбання",
            ),
        },
        /// The fuel of a passenger car: whether it is an expense the Code does not say.
        PassengerCarFuel = "fop.passenger_car_fuel" => NoticeSpec {
            label: "Пальне легкового автомобіля у витратах ФОП",
            kind: NoticeKind::Warning,
            condition: "ФОП на загальній системі має картку легкового автомобіля, і в місяці списано \
                        пальне",
            norm: NoticeNorm::law("ПКУ", "пп. 177.4.1, 177.4.5, ст. 52"),
            fix: Fix::document_with(
                PAYMENT,
                "Отримайте індивідуальну податкову консультацію (ст. 52 ПКУ). Якщо пальне легкового автомобіля до витрат не включаєте, оберіть в його оплаті «Ремонт, страхування, утримання землі, житла, легкового автомобіля»",
            ),
        },
        /// An income of a commission agent's sale in a record made by hand and in the book already.
        CommissionIncomeTwice = "fop.commission_income_twice" => NoticeSpec {
            label: "Дохід від продажу через комісіонера може бути враховано двічі",
            kind: NoticeKind::Warning,
            condition: "Проведено «Запис доходу (вручну)» з тим самим комісіонером у кварталі, у \
                        якому програма сама внесла до книги доходів утриману винагороду чи \
                        зараховану взаємозаліком виручку, або на ту саму суму в тому самому році \
                        (контрагент — цей комісіонер або не вказаний)",
            norm: NoticeNorm::law("ПКУ", "п. 292.1, 292.6"),
            fix: Fix::document(
                "fop.income_entry",
                "Звірте ручний запис із розрахунками з комісіонером. Якщо це той самий дохід, скасуйте проведення ручного запису (закритий місяць спершу відкрийте) або внесіть «Коригування» з від'ємною сумою; якщо це інший дохід, нічого не змінюйте. Сама програма запису не вилучає",
            ),
        },
        /// An income of a commission agent's sale of a period closed or declared before the update
        /// that is in the book neither by the program nor by hand.
        CommissionIncomeBeforeUpdate = "fop.commission_income_before_update" => NoticeSpec {
            label: "Дохід від продажу через комісіонера не внесено: період закрито до оновлення",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми; у періоді, закритому чи \
                        задекларованому до оновлення, комісіонер утримав винагороду або виручку \
                        зараховано взаємозаліком, і «Запису доходу (вручну)» на цей дохід немає",
            norm: NoticeNorm::law("ПКУ", "п. 292.1, 292.6, 50.1"),
            fix: Fix::document(
                "fop.income_entry",
                "Перевірте, чи враховано цей дохід. Якщо ні, внесіть «Запис доходу (вручну)» датою доходу (закритий місяць спершу відкрийте), а за поданою декларацією складіть уточнюючу (п. 50.1 ПКУ)",
            ),
        },
        /// A payment for what a legal entity sold before the single tax is in the income of a period
        /// closed or declared before the update.
        EarlierSaleInIncome = "fop.earlier_sale_in_income" => NoticeSpec {
            label: "Оплата за продане до переходу на єдиний податок лишилася в доході",
            kind: NoticeKind::Warning,
            condition: "Юридична особа перейшла на єдиний податок; у періоді, закритому чи \
                        задекларованому до оновлення програми, дохід містить оплату за продане \
                        до переходу або зменшений поверненням грошей, які доходом не були",
            norm: NoticeNorm::law("ПКУ", "пп. 6, 7 п. 292.11, п. 50.1"),
            fix: Fix::document_with(
                Cap::MoneyReceipt(HolderKind::Bank).code(),
                "Відкрийте місяць, у документі оплати чи повернення виберіть «⋮» → «Класифікувати для книги доходів» → «Не дохід» і закрийте місяць знову. Якщо в тій самій оплаті є й гроші за продане після переходу, їхню суму внесіть «Записом доходу (вручну)». За поданою декларацією складіть уточнюючу (п. 50.1 ПКУ)",
            ),
        },
        /// The income of a sale for an advance received before the single tax is not in the book of a
        /// period closed or declared before the update.
        EarlierAdvanceNotInIncome = "fop.earlier_advance_not_in_income" => NoticeSpec {
            label: "Відвантаження за авансом, одержаним до переходу на єдиний податок, не внесено до доходу",
            kind: NoticeKind::Warning,
            condition: "Юридична особа перейшла на єдиний податок; у періоді, закритому чи \
                        задекларованому до оновлення програми, відвантажено товар чи послуги за \
                        авансом, одержаним до переходу, і «Запису доходу (вручну)» на цю суму немає",
            norm: NoticeNorm::law("ПКУ", "п. 292.3, 292.6, 50.1"),
            fix: Fix::document(
                "fop.income_entry",
                "Внесіть «Запис доходу (вручну)» з цим покупцем і сумою датою відвантаження (закритий місяць спершу відкрийте), а за поданою декларацією складіть уточнюючу (п. 50.1 ПКУ)",
            ),
        },
        /// The income of a sale for an advance received before the single tax was entered by hand,
        /// and the program books it too.
        EarlierAdvanceTwice = "fop.earlier_advance_twice" => NoticeSpec {
            label: "Дохід за авансом, одержаним до переходу на єдиний податок, може бути враховано двічі",
            kind: NoticeKind::Warning,
            condition: "Програма внесла до доходу відвантаження за авансом, одержаним до переходу на \
                        єдиний податок, а в тому самому році є «Запис доходу (вручну)» цього \
                        покупця в тому самому кварталі або на ту саму суму (покупець — цей або \
                        не вказаний)",
            norm: NoticeNorm::law("ПКУ", "п. 292.3, 292.6"),
            fix: Fix::document(
                "fop.income_entry",
                "Якщо це той самий дохід, скасуйте проведення ручного запису (закритий місяць спершу відкрийте); якщо інший, нічого не змінюйте. Сама програма запису не вилучає",
            ),
        },
        /// A payment for what was sold before the single tax was taken out of the income by hand, and
        /// the program does not count it either.
        EarlierSaleTakenOutTwice = "fop.earlier_sale_taken_out_twice" => NoticeSpec {
            label: "Оплату за продане до переходу на єдиний податок може бути вилучено з доходу двічі",
            kind: NoticeKind::Warning,
            condition: "Програма не внесла до доходу оплату за продане до переходу на єдиний податок, \
                        а в тому самому кварталі є «Коригування», що зменшує дохід цього покупця чи \
                        без покупця, або в тому самому році — на ту саму суму",
            norm: NoticeNorm::law("ПКУ", "пп. 6 п. 292.11"),
            fix: Fix::document(
                "fop.income_entry",
                "Якщо коригування — про ту саму оплату, скасуйте його проведення (закритий місяць спершу відкрийте); якщо про інше, нічого не змінюйте. Сама програма запису не вилучає",
            ),
        },
        /// The income of the month of the registration of groups 1–2, closed before the update, is
        /// taxed by nothing.
        RegistrationMonthBeforeUpdate = "fop.registration_month_before_update" => NoticeSpec {
            label: "Дохід місяця державної реєстрації не оподатковано за загальною системою",
            kind: NoticeKind::Warning,
            condition: "ФОП груп 1–2 має дохід у місяці державної реєстрації, а цей місяць \
                        або його перші дні закрито, задекларовано чи заборонено змінювати до \
                        оновлення програми",
            norm: NoticeNorm::law("ПКУ", "пп. 298.1.2, п. 294.4, 177.2"),
            fix: Fix::document(
                "manual_operation",
                "Якщо цих податків ще не внесено: від доходу відніміть витрати, оплачені в ці дні, а податки з решти внесіть ручною операцією: Дт 949 Кт 641 — ПДФО ФОП, 18 %; Дт 949 Кт 642 — військовий збір ФОП на загальній системі за ставкою того місяця. Дохід покажіть у декларації про майновий стан і доходи за той рік",
            ),
        },
        /// The military levy of the month is not accrued: an exemption.
        MilitaryLevyExempt = "fop.military_levy_exempt" => NoticeSpec {
            label: "Військовий збір не нараховано — звільнення",
            kind: NoticeKind::Info,
            condition: "Місяць ФОП звільнено від військового збору: військова служба, територія \
                        бойових дій чи окупації, звільнення від єдиного податку на час хвороби чи \
                        відпустки",
            norm: NoticeNorm::law("ПКУ", "п. 16¹ підрозд. 10 розд. XX"),
            fix: Fix::Informational,
        },
        /// A receipt whose nature cannot be determined: the month cannot be closed.
        ReceiptNeedsDecision = "fop.receipt_needs_decision" => NoticeSpec {
            label: "Надходження потребує класифікації",
            kind: NoticeKind::Error,
            condition: "Рахунок другого боку проводки надходження коштів не має ролі для книги \
                        доходів, і бухгалтер не класифікував надходження",
            norm: PKU_292,
            fix: CLASSIFY,
        },
        /// A refund to a buyer on the basis of a receipt that is no income.
        RefundOfNoIncome = "fop.refund_of_no_income" => NoticeSpec {
            label: "Повернення зменшило дохід, якого не було",
            kind: NoticeKind::Warning,
            condition: "Повернення коштів покупцю введено на підставі надходження, яке не є \
                        доходом: книга доходів зменшена на суму, якої в ній не було",
            norm: PKU_292,
            fix: Fix::document_with(
                Cap::MoneyReceipt(HolderKind::Bank).code(),
                "Перевведіть списання на підставі того самого надходження: програма візьме його рахунок і контрагента",
            ),
        },
        /// A receipt taken to the income as «інший дохід» by the kind of the operation.
        IncomeOther = "fop.income_other" => NoticeSpec {
            label: "Надходження включено до доходу як інший дохід",
            kind: NoticeKind::Warning,
            condition: "Вид операції не визначає, чи є надходження доходом, і його включено до \
                        доходу як «інший дохід» без класифікації бухгалтера",
            norm: PKU_292,
            fix: CLASSIFY,
        },
        /// the card sales are income on the date of the crediting, the checks are of
        /// another quarter.
        CardIncomeCreditDate = "fop.card_income_credit_date" => NoticeSpec {
            label: "Дата доходу від оплати карткою — в іншому кварталі, ніж чеки",
            kind: NoticeKind::Warning,
            condition: "За обліковою політикою дохід від продажу з оплатою карткою визнано датою \
                        зарахування коштів від еквайра, а фіскальні чеки цих продажів — іншого \
                        кварталу",
            norm: NoticeNorm::Reading,
            fix: Fix::policy(
                "fop.cardPaymentIncomeDate",
                "Перевірте вибір «Дата доходу від продажу з оплатою карткою» в обліковій політиці (типове — дата фіскального чека)",
            ),
        },
        /// The acquirer credited more for some days than the card sales of those days in the books.
        CreditWithoutChecks = "fop.acquirer_credit_without_checks" => NoticeSpec {
            label: "Відшкодування еквайра без продажів карткою за ті самі дні",
            kind: NoticeKind::Warning,
            condition: "Еквайр відшкодував за дні операцій більше, ніж за ці дні введено продажів з \
                        оплатою карткою (Z-звітів), а дохід визнано датою фіскального чека",
            norm: PKU_292,
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::MoneyReceipt(module_sdk_ledger::cash::HolderKind::Bank).code(),
                "Введіть Z-звіт за ці дні: «Роздріб» → «Імпорт Z-звітів ПРРО» або «Звіт про роздрібні продажі». Якщо дні в надходженні вказано неправильно, виправте поля «Операції з» і «Операції по»",
            ),
        },
        /// A receipt for an invoice smaller than the invoice: a commission may be withheld.
        NetSettlement = "fop.net_settlement" => NoticeSpec {
            label: "Надходження менше за суму продажу",
            kind: NoticeKind::Warning,
            condition: "Надходження коштів за рахунком на оплату менше за суму рахунку, але не \
                        нульове",
            norm: PKU_292,
            fix: Fix::document_with(
                Cap::MoneyReceipt(HolderKind::Bank).code(),
                "Якщо різницю утримав посередник, внесіть її в поле «Утримано посередником» надходження",
            ),
        },
        /// A commission withheld from a payment in a foreign currency.
        WithheldAbroad = "fop.withheld_abroad" => NoticeSpec {
            label: "Комісія, утримана іноземною платформою: ставка уточнюється",
            kind: NoticeKind::Warning,
            condition: "У надходженні від покупця на валютний рахунок платника єдиного податку \
                        заповнено «Утримано посередником»",
            norm: NoticeNorm::law("ПКУ", "п. 291.6, 292.1, 293.4"),
            fix: Fix::document_with(
                Cap::MoneyReceipt(HolderKind::Bank).code(),
                "Перевірте, що утримана сума — комісія за умовами платформи. Якщо вона істотна, отримайте індивідуальну податкову консультацію щодо ставки",
            ),
        },
        /// A refund of an advance received in an earlier period calls for a clarifying declaration.
        RefundPriorPeriod = "fop.refund_prior_period" => NoticeSpec {
            label: "Повернення авансу, отриманого в попередньому періоді",
            kind: NoticeKind::Warning,
            condition: "Покупцю повернуто аванс, отриманий у попередньому звітному періоді: дохід \
                        того періоду зменшується уточнюючою декларацією",
            norm: NoticeNorm::law("ПКУ", "пп. 5 п. 292.11, п. 50.1"),
            fix: Fix::document(
                "fop.declaration",
                "Подайте уточнюючу декларацію за період, у якому отримано аванс",
            ),
        },
        /// A later document showed whose goods a payment of an earlier period was for.
        IncomeCorrectedPriorPeriod = "fop.income_corrected_prior_period" => NoticeSpec {
            label: "Дохід комісіонера за попередній період уточнено",
            kind: NoticeKind::Warning,
            condition: "Після оплати покупця, отриманої в попередньому звітному періоді, продано \
                        товар комітента чи власний товар або складено звіт комітентові, і дохід \
                        того періоду змінився",
            norm: NoticeNorm::law("ПКУ", "п. 292.4, 292.6, 50.1"),
            fix: Fix::document(
                "fop.declaration",
                "Якщо декларацію за період надходження вже подано, виправте її: до граничного строку — «звітною новою», після нього — уточнюючою",
            ),
        },
        /// The money of a committent is left in the income: the receipts of the buyer do not cover the
        /// reduction.
        IncomeCorrectionNotCovered = "fop.income_correction_not_covered" => NoticeSpec {
            label: "Дохід комісіонера зменшено не повністю",
            kind: NoticeKind::Warning,
            condition: "Після продажу товару комітента чи звіту комітентові дохід за оплатою \
                        покупця треба зменшити, але цьому покупцеві вже повернуто гроші, і його \
                        оплат, що лишилися в доході того року, не вистачає",
            norm: NoticeNorm::law("ПКУ", "п. 292.4"),
            fix: Fix::document(
                "fop.income_entry",
                "Перевірте оплати й повернення цього покупця. Якщо повернуто оплату минулого року, зайве лишилося в торішньому доході: виправте торішню декларацію уточнюючою, а дохід цього року не зменшуйте. Якщо повернуто оплату цього року, внесіть «Запис доходу (вручну)» з видом «Коригування» і від'ємною сумою",
            ),
        },
        /// The single tax of the month is not accrued: the tax holiday (п. 295.5 ПКУ).
        TaxHolidayMonth = "fop.tax_holiday_month" => NoticeSpec {
            label: "Єдиний податок не нараховано — звільнення на час хвороби чи відпустки",
            kind: NoticeKind::Info,
            condition: "Місяць ФОП групи 1–2 звільнено від сплати єдиного податку документом \
                        «Звільнення від сплати єдиного податку (відпустка, хвороба)»",
            norm: NoticeNorm::law("ПКУ", "п. 295.5"),
            fix: Fix::Informational,
        },
        /// The single tax of the month is not accrued: the mobilization or the month of the
        /// registration.
        SingleTaxExempt = "fop.single_tax_exempt" => NoticeSpec {
            label: "Єдиний податок не нараховано — звільнення",
            kind: NoticeKind::Info,
            condition: "Місяць ФОП групи 1–2 — військова служба під час мобілізації або місяць \
                        державної реєстрації",
            norm: NoticeNorm::law("ПКУ", "п. 294.4; п. 25 підрозд. 10 розд. XX"),
            fix: Fix::Informational,
        },
        /// The monthly rate of groups 1–2 was entered in an earlier year, when the minimum it is a
        /// percent of was another.
        CouncilRateOfEarlierYear = "fop.council_rate_of_earlier_year" => NoticeSpec {
            label: "Ставку єдиного податку груп 1–2 введено за минулий рік",
            kind: NoticeKind::Warning,
            condition: "Ставку на місяць у чинному «Податковому статусі» ФОП груп 1–2 введено в \
                        минулому році, а прожитковий мінімум (група 1) чи мінімальна зарплата \
                        (група 2) на 1 січня року місяця — інші",
            norm: NoticeNorm::law("ПКУ", "п. 293.2"),
            fix: Fix::document(
                "tax_status",
                "Звірте рішення місцевої ради й оформіть «Податковий статус» з підставою «Зміна ставки» з 1 січня: у полі «Ставка за рішенням ради, %» — відсоток, тоді програма щороку рахуватиме суму сама, або нову суму в гривнях",
            ),
        },
        /// The status of groups 1–2 has both the percent and another amount.
        CouncilPercentInForce = "fop.council_percent_in_force" => NoticeSpec {
            label: "Ставка груп 1–2: діє відсоток, а не сума",
            kind: NoticeKind::Warning,
            condition: "У «Податковому статусі» ФОП груп 1–2 вказано і відсоток за рішенням ради, і \
                        суму в гривнях, яка за цим відсотком інша",
            norm: NoticeNorm::law("ПКУ", "п. 293.2"),
            fix: Fix::field(
                "tax_status",
                "fixedRate",
                "Звірте з рішенням ради: якщо правильний відсоток, суму очистьте; якщо правильна сума, очистьте відсоток",
            ),
        },
        /// The rate of the other of groups 1–2 in the status of this group.
        RateOfOtherGroup = "fop.rate_of_other_group" => NoticeSpec {
            label: "Ставка єдиного податку та сама, що в іншій групі",
            kind: NoticeKind::Warning,
            condition: "Після переходу між групами 1 і 2 «Податковий статус» має той самий відсоток, \
                        що й попередній, або проведений раніше з тією самою сумою ставки",
            norm: NoticeNorm::law("ПКУ", "п. 293.2"),
            fix: Fix::document(
                "tax_status",
                "Звірте ставку з рішенням місцевої ради для нової групи й виправте її в «Податковому статусі»",
            ),
        },
        /// The single tax of the quarter to pay and the deadlines.
        SingleTaxDue = "fop.single_tax_due" => NoticeSpec {
            label: "Єдиний податок до сплати за квартал",
            kind: NoticeKind::Info,
            condition: "Закрито останній місяць кварталу ФОП групи 3: податок до сплати за \
                        квартал і строки подання декларації та сплати",
            norm: PKU_295,
            fix: Fix::Informational,
        },
        /// The general system: the net income from the beginning of the year and the taxes.
        GeneralDue = "fop.general_due" => NoticeSpec {
            label: "ПДФО і військовий збір ФОП на загальній системі",
            kind: NoticeKind::Info,
            condition: "Закрито місяць ФОП на загальній системі: чистий оподатковуваний дохід з \
                        початку року, ПДФО і військовий збір, строк авансового платежу",
            norm: NoticeNorm::law("ПКУ", "п. 177.5"),
            fix: Fix::Informational,
        },
        /// The ESV for himself of the month is not accrued or partly: an exemption.
        EsvExempt = "fop.esv_exempt" => NoticeSpec {
            label: "ЄСВ за себе не нараховано — звільнення",
            kind: NoticeKind::Info,
            condition: "Місяць ФОП звільнено від ЄСВ за себе (місяць державної реєстрації, \
                        воєнний стан, мобілізація, пенсіонер, роботодавець сплачує ЄСВ) повністю чи \
                        частину днів",
            norm: ESV_LAW,
            fix: Fix::Informational,
        },
        /// General system: without net income there is no ESV for the entrepreneur.
        EsvNoIncome = "fop.esv_no_income" => NoticeSpec {
            label: "ЄСВ за себе не нараховано — чистого доходу немає",
            kind: NoticeKind::Info,
            condition: "ФОП на загальній системі без звільнення від ЄСВ не має чистого доходу \
                        місяця",
            norm: NoticeNorm::law("Закон № 2464-VI", "ст. 7"),
            fix: Fix::Informational,
        },
        /// The ESV for himself of the quarter: the deadline of the payment.
        EsvDue = "fop.esv_due" => NoticeSpec {
            label: "Строк сплати ЄСВ за себе за квартал",
            kind: NoticeKind::Info,
            condition: "Закрито останній місяць кварталу: строк сплати ЄСВ за себе за квартал",
            norm: NoticeNorm::law("Закон № 2464-VI", "ч. 8 ст. 9"),
            fix: Fix::Informational,
        },
        /// An activity in the status of group 1 that is neither market retail nor a household service.
        GroupOneActivity = "fop.group_1_activity" => NoticeSpec {
            label: "Вид діяльності, не дозволений групі 1",
            kind: NoticeKind::Warning,
            condition: "У статусі групи 1 є КВЕД, який за кодом не належить ні до роздрібного \
                        продажу на ринках, ні до побутових послуг населенню (п. 291.7 ПКУ)",
            norm: NoticeNorm::law("ПКУ", "пп. 1 п. 291.4, п. 291.7"),
            fix: Fix::document(
                "tax_status",
                "Приберіть цей вид діяльності зі статусу або оберіть групу 2 чи 3",
            ),
        },
        /// An activity in the status of groups 1–2 that only group 3 may have.
        GroupThreeOnlyActivity = "fop.group_3_only_activity" => NoticeSpec {
            label: "Вид діяльності, дозволений лише групі 3",
            kind: NoticeKind::Warning,
            condition: "У статусі групи 1 або 2 є КВЕД, який може означати посередництво з \
                        нерухомістю, доступ до Інтернету чи вироби з дорогоцінних металів і каміння",
            norm: NoticeNorm::law("ПКУ", "пп. 2 п. 291.4"),
            fix: Fix::document(
                "tax_status",
                "Якщо ви справді ведете таку діяльність, оберіть групу 3; якщо ні, приберіть цей вид діяльності зі статусу",
            ),
        },
        /// «Податковий статус»: the year's income is over the limit of the group being moved to.
        TransitionOverLimit = "fop.transition_over_limit" => NoticeSpec {
            label: "Дохід з початку року перевищує ліміт групи переходу",
            kind: NoticeKind::Warning,
            condition: "Податковий статус переводить ФОП до групи, ліміт доходу якої менший за \
                        дохід з 1 січня до дати переходу",
            norm: NoticeNorm::law("ПКУ", "пп. 298.1.5, п. 291.4"),
            fix: Fix::field(
                "tax_status",
                "group",
                "Оберіть групу, ліміт якої не менший за дохід з початку року, або перевірте дату переходу",
            ),
        },
        /// A receipt brings the income from 1 January over the limit of the group.
        IncomeLimitExceeded = "fop.income_limit_exceeded" => NoticeSpec {
            label: "Дохід з початку року перевищує ліміт групи",
            kind: NoticeKind::Warning,
            condition: "Проведене надходження доходу доводить дохід з 1 січня понад ліміт групи \
                        єдиного податку",
            norm: PKU_LIMIT,
            fix: TAX_STATUS,
        },
        /// The income over the limit in the months closed before an update, taxed at the rate of the
        /// group.
        ExcessInClosedMonths = "fop.excess_in_closed_months" => NoticeSpec {
            label: "Дохід понад ліміт у закритих місяцях оподатковано за звичайною ставкою",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми, облік почато посеред року, і дохід \
                        року разом зі «Вступними даними єдиного податку» перевищив ліміт групи в \
                        місяцях, закритих до оновлення: надлишок у них оподатковано за звичайною \
                        ставкою",
            norm: PKU_LIMIT,
            fix: Fix::document(
                "manual_operation",
                "Донарахуйте названу суму єдиного податку й пеню «Ручною операцією» в цьому місяці, Кт 641 з податком «Єдиний податок з фізичних осіб» (в юридичної особи — «Єдиний податок з юридичних осіб»). Суму податку внесіть окремим рядком: тоді програма більше не попереджає. Подайте уточнюючу декларацію за названий квартал (п. 50.1 ПКУ), а якщо декларацію ще не подано, покажіть у ній дохід понад ліміт. З наступного кварталу платник переходить на іншу систему чи групу (пп. 298.2.3 ПКУ)",
            ),
        },
        /// A receipt brings the income from 1 January to the share of the limit set by the norm.
        IncomeLimitNear = "fop.income_limit_near" => NoticeSpec {
            label: "Дохід наближається до ліміту групи",
            kind: NoticeKind::Warning,
            condition: "Проведене надходження доходу доводить дохід з 1 січня до частки ліміту \
                        групи, з якої програма попереджає (налаштування «Попереджати про наближення до ліміту доходу, % ліміту»), але не понад ліміт",
            norm: NoticeNorm::law("ПКУ", "п. 291.4"),
            fix: TAX_STATUS,
        },
        /// Group 3: the income of a КВЕД not in the register of the single tax payers.
        KvedOutsideRegister = "fop.kved_outside_register" => NoticeSpec {
            label: "Вид діяльності не зазначено в реєстрі платників єдиного податку",
            kind: NoticeKind::Warning,
            condition: "ФОП групи 3 отримав дохід за видом діяльності, якого немає в податковому \
                        статусі (реєстрі платників єдиного податку)",
            norm: NoticeNorm::law("ПКУ", "пп. 2 п. 293.4, пп. 7 пп. 298.2.3"),
            fix: Fix::document(
                "tax_status",
                "Якщо вид діяльності внесено до реєстру, додайте його в документ «Податковий статус»",
            ),
        },
        /// Setting up a FOP without a taxation system creates no tax status.
        SetupTaxSystemMissing = "fop.setup_tax_system_missing" => NoticeSpec {
            label: "Систему оподаткування ФОП не вказано",
            kind: NoticeKind::Warning,
            condition: "Майстер створює організацію-ФОП без системи оподаткування, тож податковий \
                        статус не створено",
            norm: NoticeNorm::Program {
                reason: "Без податкового статусу програма не нараховує податки ФОП",
            },
            fix: TAX_STATUS,
        },
        /// The setup of group 1–2 without the rate: the maximum of п. 293.2 ПКУ.
        SetupFixedRateDefault = "fop.setup_fixed_rate_default" => NoticeSpec {
            label: "Ставку єдиного податку групи 1–2 взято граничну",
            kind: NoticeKind::Warning,
            condition: "Майстер створює податковий статус групи 1 чи 2 без ставки, тож застосовано \
                        граничну ставку на 1 січня року",
            norm: NoticeNorm::law("ПКУ", "п. 293.2"),
            fix: Fix::field(
                "tax_status",
                "fixedRate",
                "Якщо рішенням місцевої ради встановлено меншу ставку, змініть її в документі «Податковий статус»",
            ),
        },
        /// Setting up a single tax payer through the API without a КВЕД creates no tax status.
        SetupKvedMissing = "fop.setup_kved_missing" => NoticeSpec {
            label: "Податковий статус не створено: не вказано КВЕД",
            kind: NoticeKind::Warning,
            condition: "Організацію платника єдиного податку створено без кроку майстра для ФОП, і КВЕД не вказано",
            norm: NoticeNorm::Program {
                reason: "Без податкового статусу єдиний податок, військовий збір і ЄСВ за себе не нараховуються",
            },
            fix: TAX_STATUS,
        },
        /// Setting up a single tax payer whose books start after 1 January without the opening
        /// data.
        SetupOpeningMissing = "fop.setup_opening_missing" => NoticeSpec {
            label: "Вступні дані єдиного податку не внесено в майстрі",
            kind: NoticeKind::Warning,
            condition: "Облік платника єдиного податку починається не з 1 січня, а майстер не \
                        отримав вступних даних єдиного податку",
            norm: PKU_296,
            fix: OPENING,
        },
        /// Setting up a ФОП on the general system whose books start after 1 January: ПДФО is
        /// counted from the net income of the year, and the program has no part of it before the
        /// start.
        SetupGeneralMidYear = "fop.setup_general_mid_year" => NoticeSpec {
            label: "Доходів і витрат ФОП на загальній системі до початку обліку програма не має",
            kind: NoticeKind::Warning,
            condition: "Облік ФОП на загальній системі починається не з 1 січня й не з державної \
                        реєстрації цього періоду",
            norm: PKU_177,
            fix: Fix::report(
                "fop.income_expense_book",
                "До підсумків книги «Облік доходів і витрат» додайте в річній декларації доходи й витрати з 1 січня до початку обліку",
            ),
        },
        /// The setup filled the ESV of the months before the start with the minimum base.
        SetupEsvMonthsDefault = "fop.setup_esv_months_default" => NoticeSpec {
            label: "ЄСВ за себе до початку обліку записано з мінімальною базою",
            kind: NoticeKind::Warning,
            condition: "Майстер записав у «Вступні дані єдиного податку» місяці ЄСВ за себе до \
                        початку обліку з мінімальною базою кожного місяця",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "fop.opening",
                "esvChecked",
                "Якщо база була більшою або діяло звільнення, виправте місяці в документі й позначте «Бази ЄСВ до початку обліку звірено»",
            ),
        },
        /// «Звільнення від сплати єдиного податку»: the illness started after the 20th.
        IllnessAfter20th = "fop.illness_after_20th" => NoticeSpec {
            label: "Хвороба почалась після 20 числа",
            kind: NoticeKind::Warning,
            condition: "Хвороба почалась після 20 числа місяця і закінчилась в іншому місяці",
            norm: NoticeNorm::law("ПКУ", "п. 295.2, 295.5"),
            fix: Fix::field(
                "fop.tax_holiday",
                "illnessFrom",
                "Уточніть у ДПС, за які місяці нараховано авансові внески, і перевірте дати хвороби",
            ),
        },
        /// «Вступні дані єдиного податку» dated not on the first day of the books.
        OpeningNotOnStart = "fop.opening_not_on_start" => NoticeSpec {
            label: "Дата вступних даних — не перший день обліку",
            kind: NoticeKind::Warning,
            condition: "Дата документа «Вступні дані єдиного податку» відрізняється від першого дня \
                        обліку в програмі",
            norm: NoticeNorm::Program {
                reason: "Дохід до першого дня обліку не повинен бути також у документах програми, інакше його враховано двічі",
            },
            fix: Fix::document(
                "fop.opening",
                "Вкажіть датою документа «Вступні дані єдиного податку» перший день обліку в програмі",
            ),
        },
        /// The books of group 3 start inside a quarter with income, and the tax of that quarter
        /// accrued before the start is not entered.
        StartQuarterTaxMissing = "fop.start_quarter_tax_missing" => NoticeSpec {
            label: "ЄП і ВЗ кварталу початку обліку, нараховані до старту, не внесено",
            kind: NoticeKind::Warning,
            condition: "Облік платника єдиного податку групи 3 починається посеред кварталу, у \
                        «Вступних даних єдиного податку» є дохід місяців цього кварталу, а полів \
                        «ЄП кварталу початку обліку, нарахований до старту» і «ВЗ кварталу початку \
                        обліку, нарахований до старту» не заповнено",
            norm: PKU_296,
            fix: Fix::field(
                "fop.opening",
                "startQuarterSingleTax",
                "Якщо ЄП і ВЗ за ці місяці вже нараховано в попередній програмі (вони у вступних залишках 641 і 642), внесіть їх суми у «Вступні дані єдиного податку»",
            ),
        },
        /// The ESV of the months before the start uses the minimum base and has not been checked.
        OpeningEsvUnchecked = "fop.opening_esv_unchecked" => NoticeSpec {
            label: "ЄСВ за себе до початку обліку не звірено",
            kind: NoticeKind::Warning,
            condition: "У «Вступних даних єдиного податку» є місяць ЄСВ за себе до початку обліку, \
                        як його заповнює програма (без звільнення, з мінімальною базою), а позначку \
                        «Бази ЄСВ до початку обліку звірено» не поставлено",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "fop.opening",
                "esvChecked",
                "Звірте бази й звільнення з поданою звітністю чи карткою платника і позначте «Бази ЄСВ до початку обліку звірено»",
            ),
        },
        /// The advances of groups 1–2 before the start are not at the rate of the tax status.
        OpeningRateDiffers = "fop.opening_rate_differs" => NoticeSpec {
            label: "Ставка єдиного податку у вступних даних — не та, що в податковому статусі",
            kind: NoticeKind::Warning,
            condition: "У «Вступних даних єдиного податку» є місяць груп 1–2 до початку обліку, \
                        авансовий внесок якого не 0 і не дорівнює ставці «Податкового статусу» на \
                        перший день обліку",
            norm: NoticeNorm::law("ПКУ", "п. 293.2, 295.1"),
            fix: Fix::document(
                "fop.opening",
                "Видаліть рядки місяців з іншою ставкою й проведіть документ: програма додасть їх за ставкою статусу",
            ),
        },
        /// The books of a single tax payer start after 1 January without the opening data.
        OpeningMissing = "fop.opening_missing" => NoticeSpec {
            label: "Вступні дані єдиного податку не внесено",
            kind: NoticeKind::Warning,
            condition: "Облік платника єдиного податку починається не з 1 січня року декларації, а \
                        документа «Вступні дані єдиного податку» за рік немає",
            norm: PKU_296,
            fix: OPENING,
        },
        /// The previous declaration was filed and its period changed since.
        DeclarationPreviousChanged = "fop.declaration_previous_changed" => NoticeSpec {
            label: "Дані попереднього періоду змінилися після подання декларації",
            kind: NoticeKind::Warning,
            condition: "Податок чи військовий збір попереднього звітного періоду за даними обліку \
                        відрізняються від поданої декларації за той період",
            norm: NoticeNorm::law("ПКУ", "п. 50.1, пп. 5 п. 292.11"),
            fix: Fix::document(
                "fop.declaration",
                "Подайте уточнюючу декларацію за попередній період, якщо зміна стосується його доходу",
            ),
        },
        /// The books changed after the declaration was saved.
        DeclarationChangedAfterSave = "fop.declaration_changed_after_save" => NoticeSpec {
            label: "Дані обліку змінилися після запису декларації",
            kind: NoticeKind::Warning,
            condition: "Рядки неподаної декларації, записані в документі, відрізняються від рядків \
                        за поточними даними обліку",
            norm: PKU_296,
            fix: DECLARATION,
        },
        /// The filed declaration and the books differ: the correction.
        DeclarationFiledCorrection = "fop.declaration_filed_correction" => NoticeSpec {
            label: "Подана декларація відрізняється від даних обліку",
            kind: NoticeKind::Warning,
            condition: "Декларацію подано, а дані обліку її періоду змінилися: потрібна уточнююча \
                        декларація",
            norm: NoticeNorm::law("ПКУ", "п. 50.1"),
            fix: Fix::document("fop.declaration", "Оформіть уточнюючу декларацію за цей період"),
        },
        /// A posted declaration of groups 1–2 for a period that is not the year.
        DeclarationPeriodOfAnnualGroup = "fop.declaration_period_of_annual_group" => NoticeSpec {
            label: "Група 1–2 подає декларацію за рік, а не за квартал",
            kind: NoticeKind::Warning,
            condition: "Декларацію ФОП групи 1 або 2 за квартал уже проведено з типом, відмінним від \
                        «Довідково», а за рік переходу до групи 2 чи 3 або на загальну систему немає",
            norm: NoticeNorm::law("ПКУ", "п. 296.2, 296.8"),
            fix: Fix::field(
                "fop.declaration",
                "periodType",
                "Якщо декларацію не подано, виберіть «Рік» або тип «Довідково»",
            ),
        },
        /// The rows of the previous period computed by the books: no filed declaration.
        PreviousComputed = "fop.previous_computed" => NoticeSpec {
            label: "Рядки попереднього періоду розраховано за даними обліку",
            kind: NoticeKind::Warning,
            condition: "Поданої декларації за попередній звітний період у програмі немає, тож \
                        рядки нарахованого за попередній період розраховано за даними обліку",
            norm: PKU_296,
            fix: DECLARATION,
        },
        /// The previous period's rows are split into columns from the books.
        ColumnsSplitAssumed = "fop.columns_split_assumed" => NoticeSpec {
            label: "Нараховане за попередній період розкладено за графами за даними обліку",
            kind: NoticeKind::Warning,
            condition: "Подана декларація юридичної особи зберігає лише суму граф 3 і 4 рядків \
                        попереднього періоду, і програма розклала її за графами за поточними даними",
            norm: PKU_296,
            fix: DECLARATION,
        },
    }
}
