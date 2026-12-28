//! Notices of the closing steps of the `closing` module (the frame is `module_sdk_ledger::notice`):
//! the cost of services and the overhead, the reserve for doubtful debts, the closing of 443, the
//! checks of the year's classification, the reclassification of long-term liabilities, deferred
//! taxes and profit tax.

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

/// НП(С)БО 15 «Дохід»: the income earned by the stage of completion.
const NPSBO15_EARNED: NoticeNorm = NoticeNorm::law("НП(С)БО 15 «Дохід»", "п. 10–14");
/// НП(С)БО 8 «Нематеріальні активи»: the criteria of the development costs.
const NPSBO8_CRITERIA: NoticeNorm = NoticeNorm::law("НП(С)БО 8 «Нематеріальні активи»", "п. 7–9");
/// НП(С)БО 16 «Витрати»: the cost of the services is the costs of the services provided.
const NPSBO16: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 7, 11");
/// НП(С)БО 16 «Витрати»: the direct labour costs.
const NPSBO16_LABOR: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 11, 13, 14");
/// НП(С)БО 16 п. 7, 8: an expense paid ahead is spread between the periods it serves.
const NPSBO16_SPREAD: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 7, 8");
/// НП(С)БО 6 п. 4, 6: an error of a past year is corrected through the retained earnings.
const NPSBO6: NoticeNorm = NoticeNorm::law(
    "НП(С)БО 6 «Виправлення помилок і зміни у фінансових звітах»",
    "п. 4, 6",
);
/// НП(С)БО 11 п. 12, 15, 17: the provisions of the future expenses.
const NPSBO11: NoticeNorm = NoticeNorm::law("НП(С)БО 11 «Зобов'язання»", "п. 12, 15, 17");
/// НП(С)БО 16 «Витрати»: the fixed overhead is allocated at the normal capacity.
const NPSBO16_FIXED: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 16 абз. 3");
/// НП(С)БО 10 «Дебіторська заборгованість»: the reserve of the doubtful debts.
const NPSBO10: NoticeNorm = NoticeNorm::law("НП(С)БО 10 «Дебіторська заборгованість»", "п. 7–8");
/// Інструкція № 291, рахунок 44.
const I291: NoticeNorm = NoticeNorm::law(
    "Інструкція про застосування Плану рахунків, наказ Мінфіну від 30.11.1999 № 291",
    "рахунок 44",
);

module_sdk_ledger::notices! {
    /// Notices of the closing steps of the `closing` module.
    pub enum ClosingNotice {
        /// The production module distributes the overhead of 91, not this step.
        OverheadByProduction = "closing.overhead_by_production" => NoticeSpec {
            label: "Розподіл ЗВВ виконав модуль Виробництво",
            kind: NoticeKind::Info,
            condition: "У збірці є модуль Виробництво, і він сам розподіляє загальновиробничі витрати рахунку 91",
            norm: NoticeNorm::Program { reason: "Крок модуля Закриття не розподіляє ЗВВ удруге, коли їх розподіляє модуль Виробництво: бухгалтер бачить, хто виконав розподіл" },
            fix: Fix::Informational,
        },
        /// The labour costs of 23 are allocated by the hours of the time documents.
        LaborAllocated = "closing.labor_allocated" => NoticeSpec {
            label: "Оплату праці розподілено за об'єктами витрат",
            kind: NoticeKind::Info,
            condition: "Облікова політика розподіляє оплату праці за годинами, а в місяці є проведений облік часу за об'єктами витрат",
            norm: NPSBO16_LABOR,
            fix: Fix::Informational,
        },
        /// The production module costs 23 itself.
        LaborByProduction = "closing.labor_by_production" => NoticeSpec {
            label: "Собівартість рахує модуль Виробництво",
            kind: NoticeKind::Info,
            condition: "Облікова політика розподіляє оплату праці за годинами, а собівартість рахує модуль Виробництво",
            norm: NoticeNorm::Program { reason: "Кроки виробництва розподіляють рахунок 23 самі: другий розподіл подвоїв би витрати об'єктів" },
            fix: Fix::Informational,
        },
        /// The labour costs of the piece workers went to the products of their orders.
        PieceWorkAllocated = "closing.piece_work_allocated" => NoticeSpec {
            label: "Оплату праці за нарядами віднесено на вироби",
            kind: NoticeKind::Info,
            condition: "Собівартість рахує модуль Виробництво, а в місяці є зарплата за нарядами на відрядну роботу, у яких названо виріб",
            norm: NPSBO16_LABOR,
            fix: Fix::Informational,
        },
        /// The costs of the piece workers are no longer on 23 without a product.
        PieceWorkOverBalance = "closing.piece_work_over_balance" => NoticeSpec {
            label: "Оплати праці за нарядами на 23 без виробу вже немає",
            kind: NoticeKind::Warning,
            condition: "Оплата праці за нарядами на вироби більша за залишок рахунку 23 без виробу за тією самою статтею й підрозділом",
            norm: NPSBO16_LABOR,
            fix: Fix::document("manual_operation", "Перевірте, чи не віднесено цю зарплату на виріб ручною операцією: якщо так, нічого робити не треба, решту закриття віднесло саме"),
        },
        /// More hours in the time documents than in the timesheet.
        LaborHoursOverTimesheet = "closing.labor_hours_over_timesheet" => NoticeSpec {
            label: "Годин обліку часу більше, ніж у табелі",
            kind: NoticeKind::Warning,
            condition: "Години працівника в обліку часу за об'єктами витрат за місяць перевищують відпрацьовані години табеля",
            norm: NoticeNorm::law("Закон «Про оплату праці»; КЗпП", "ч. 2 ст. 30 Закону; ч. 1 ст. 106 КЗпП"),
            fix: Fix::document_with(module_sdk_ledger::caps::Cap::LaborHours.code(), "Перевірте табель або облік часу за об'єктами витрат і перезакрийте місяць"),
        },
        /// Labour costs on 23 of employees without a time document.
        LaborWithoutHours = "closing.labor_without_hours" => NoticeSpec {
            label: "Оплата праці на рахунку 23 без обліку часу",
            kind: NoticeKind::Warning,
            condition: "Облікова політика розподіляє оплату праці за годинами, а для працівника з витратами на рахунку 23 обліку часу за місяць немає",
            norm: NPSBO16_LABOR,
            fix: Fix::document_with(module_sdk_ledger::caps::Cap::LaborHours.code(), "Додайте години працівника в «Облік часу за об'єктами витрат» і перезакрийте місяць"),
        },
        /// Labour costs of 23 without an object, several cost objects, no allocation by hours.
        LaborNotAllocated = "closing.labor_not_allocated" => NoticeSpec {
            label: "Оплату праці не віднесено до об'єктів витрат",
            kind: NoticeKind::Warning,
            condition: "Витрати місяця мають два й більше об'єктів витрат, на рахунку 23 є оплата праці без об'єкта, а облікова політика її не розподіляє",
            norm: NPSBO16_LABOR,
            fix: Fix::policy("closing.laborByCostObjects.base", "Увімкніть розподіл за годинами або віднесіть оплату на рахунок 91"),
        },
        /// Hours of waiting on 91 without a normal capacity.
        BenchWithoutCapacity = "closing.bench_without_capacity" => NoticeSpec {
            label: "Не вказано нормальної потужності",
            kind: NoticeKind::Warning,
            condition: "В обліку часу є години очікування нового проєкту, їх відносять на рахунок 91, а нормальної потужності в обліковій політиці немає",
            norm: NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 16"),
            fix: Fix::policy("closing.overhead.normalHours", "Вкажіть нормальну потужність: нерозподілені постійні витрати підуть на собівартість періоду, а не у вартість проєктів"),
        },
        /// The overhead of 91 is allocated to 23 in proportion to the direct costs.
        OverheadAllocated = "closing.overhead_allocated" => NoticeSpec {
            label: "Загальновиробничі витрати розподілено",
            kind: NoticeKind::Info,
            condition: "На рахунку 91 є залишок, а прямі витрати місяця на рахунку 23 більші за нуль: ЗВВ розподілено на 23 пропорційно їм",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A stage without a price takes the price of its project.
        ServicesStageWithoutPrice = "closing.services_stage_without_price" => NoticeSpec {
            label: "Етап без власної ціни",
            kind: NoticeKind::Warning,
            condition: "Витрати ведуть за етапом, ціни якого не вказано, а в об'єкта, до якого він належить, ціна є: собівартість етапу визначено за часткою доходу всього об'єкта",
            norm: NPSBO16,
            fix: Fix::catalog("analytic_object", "Вкажіть ціну етапу, якщо замовник приймає його окремо"),
        },
        /// A return or reduced costs give a storno of the cost of services.
        ServicesCostReduced = "closing.services_cost_reduced" => NoticeSpec {
            label: "Собівартість наданих послуг зменшено",
            kind: NoticeKind::Info,
            condition: "У місяці зменшено дохід або витрати об'єкта, собівартість якого вже списано: надлишок повернено на рахунок 23 сторном",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A completed object keeps no work in progress.
        ServicesObjectCompleted = "closing.services_object_completed" => NoticeSpec {
            label: "Об'єкт витрат завершено",
            kind: NoticeKind::Info,
            condition: "Об'єкт витрат завершено, частину доходу за ним визнано, а на рахунку 23 лишався залишок: його списано на собівартість",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// More was written off 23 than the costs were.
        ServicesNegativeBalance = "closing.services_negative_balance" => NoticeSpec {
            label: "Від'ємне сальдо рахунку 23 доведено до нуля",
            kind: NoticeKind::Warning,
            condition: "Кредитове сальдо рахунку 23 за об'єктом витрат на кінець місяця: крок зменшив собівартість наданих послуг",
            norm: NPSBO16,
            fix: Fix::document("manual_operation", "Перевірте картку рахунку 23 за об'єктом: повернення матеріалів чи виправлення витрат минулих місяців"),
        },
        /// The fixed overheads below the normal capacity are a cost of the period.
        OverheadUnallocated = "closing.overhead_unallocated" => NoticeSpec {
            label: "Нерозподілені постійні загальновиробничі витрати",
            kind: NoticeKind::Info,
            condition: "Годин праці за об'єктами витрат за місяць менше, ніж нормальна потужність в обліковій політиці: відповідну частку рахунку 91 віднесено на рахунок 903",
            norm: NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 16"),
            fix: Fix::Informational,
        },
        /// The fallback allocation knows no normal capacity: all the overhead goes to 23.
        OverheadFixedNotSeparated = "closing.overhead_fixed_not_separated" => NoticeSpec {
            label: "Нерозподілені постійні ЗВВ не виділено",
            kind: NoticeKind::Warning,
            condition: "Організація не веде обліку виробництва і не вказала нормальної потужності в обліковій політиці, а закриття розподілило загальновиробничі витрати рахунку 91 на рахунок 23",
            norm: NPSBO16_FIXED,
            fix: Fix::report("account_card", "Якщо фактичний обсяг менший за нормальну потужність, вкажіть нормальну потужність у годинах в обліковій політиці (розділ «Закриття»), віднесіть нерозподілену частину постійних витрат на собівартість реалізації (Дт 901, для послуг — Дт 903, Кт 91) ручною операцією до закриття місяця або ведіть облік виробництва: він робить цей поділ сам."),
        },
        /// The base of the allocation is zero: the overhead is written off to 901.
        OverheadBaseZero = "closing.overhead_base_zero" => NoticeSpec {
            label: "База розподілу ЗВВ дорівнює нулю",
            kind: NoticeKind::Warning,
            condition: "На рахунку 91 на кінець місяця є залишок, а прямих витрат місяця на рахунку 23 немає",
            norm: NPSBO16,
            fix: Fix::report("account_card", "Якщо підприємство не має виробництва, відносьте ці витрати на рахунок 92 «Адміністративні витрати». Якщо виробництво є — відобразіть прямі витрати на рахунку 23 і перезакрийте місяць."),
        },
        /// The cost and the work in progress are kept by the production module.
        ServicesCostByProduction = "closing.services_cost_by_production" => NoticeSpec {
            label: "Собівартість послуг веде модуль Виробництво",
            kind: NoticeKind::Info,
            condition: "У збірці є модуль Виробництво, і він сам розподіляє витрати рахунку 23: крок собівартості послуг не виконується",
            norm: NoticeNorm::Program { reason: "Крок модуля Закриття не списує рахунок 23 удруге, коли собівартість веде модуль Виробництво" },
            fix: Fix::Informational,
        },
        /// The revenue of a priced contract is recognised in part: the cost is its share.
        ServicesPartialRevenue = "closing.services_partial_revenue" => NoticeSpec {
            label: "Дохід за договором визнано частково",
            kind: NoticeKind::Warning,
            condition: "За об'єктом витрат на рахунку 23 у місяці визнано дохід за одним договором з ціною, і цей дохід з початку менший за ціну договору",
            norm: NPSBO16,
            fix: Fix::document("closing.service_wip_count", "Для точного розподілу витрат ведіть облік за етапами або оформіть інвентаризацію незавершених послуг"),
        },
        /// The revenue contract has no price, so the whole balance is written off.
        ServicesContractWithoutPrice = "closing.services_contract_without_price" => NoticeSpec {
            label: "Ціну договору не вказано",
            kind: NoticeKind::Warning,
            condition: "За об'єктом витрат на рахунку 23 у місяці визнано дохід за договором без ціни",
            norm: NPSBO16,
            fix: Fix::catalog("contract", "Вкажіть ціну договору або оформіть інвентаризацію незавершених послуг і перезакрийте місяць"),
        },
        /// The revenue's cost object has no price, so the whole balance is written off (which price
        /// applies depends on the kind of the key).
        ServicesCostObjectWithoutPrice = "closing.services_cost_object_without_price" => NoticeSpec {
            label: "Ціну об'єкта витрат не вказано",
            kind: NoticeKind::Warning,
            condition: "За об'єктом витрат на рахунку 23 у місяці визнано дохід, а ціни об'єкта витрат на дату немає",
            norm: NPSBO16,
            fix: Fix::catalog("analytic_object", "Задайте ціну об'єкта витрат у його картці на вкладці «Ціна й дохід» або оформіть інвентаризацію незавершених послуг і перезакрийте місяць"),
        },
        /// The revenue for one service is recognised under several contracts.
        ServicesSeveralContracts = "closing.services_several_contracts" => NoticeSpec {
            label: "Дохід послуги визнано за кількома договорами",
            kind: NoticeKind::Warning,
            condition: "За об'єктом витрат на рахунку 23 у місяці визнано дохід за двома чи більше договорами",
            norm: NPSBO16,
            fix: Fix::document("closing.service_wip_count", "Ведіть витрати кожного договору окремою послугою (об'єктом витрат) або оформіть інвентаризацію незавершених послуг"),
        },
        /// Costs of an object whose revenue was recognised earlier stay on 23.
        ServicesCostsAfterRevenue = "closing.services_costs_after_revenue" => NoticeSpec {
            label: "Витрати після визнаного доходу лишаються на рахунку 23",
            kind: NoticeKind::Warning,
            condition: "За об'єктом витрат на рахунку 23 є залишок, у місяці доходу за ним немає, а раніше дохід за ним визнавали",
            norm: NPSBO16,
            fix: Fix::document("closing.service_wip_count", "Якщо договір завершено, оформіть «Інвентаризацію незавершених послуг» з позначкою «Договір завершено» — залишок буде списано на собівартість (НП(С)БО 16 п. 7). Якщо роботи тривають — залиште незавершене виробництво"),
        },
        /// The work-in-progress count writes off the whole balance.
        ServicesWrittenOffByCount = "closing.services_written_off_by_count" => NoticeSpec {
            label: "Залишок списано за інвентаризацією незавершених послуг",
            kind: NoticeKind::Info,
            condition: "Проведена інвентаризація незавершених послуг місяця позначає об'єкт «Договір завершено» або «Відшкодування не очікується»",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// The object of the costs is a product: not written off to the cost of the services.
        ServicesObjectProduct = "closing.services_object_product" => NoticeSpec {
            label: "Об'єкт витрат — продукція",
            kind: NoticeKind::Warning,
            condition: "На рахунку 23 є залишок за номенклатурою виду «Готова продукція» чи «Напівфабрикат» або з випуском з 23 на 25, 26",
            norm: NoticeNorm::law("НП(С)БО 9 «Запаси»", "п. 6"),
            fix: Fix::document("manual_operation", "Собівартість продукції формує її випуск на склад (Дт 26 Кт 23) і продаж (Дт 901 Кт 26). Якщо за цією номенклатурою справді надано послугу — вкажіть у витратах послугу"),
        },
        /// The total written off to the month's cost of services.
        ServicesCostWrittenOff = "closing.services_cost_written_off" => NoticeSpec {
            label: "Собівартість наданих послуг списано",
            kind: NoticeKind::Info,
            condition: "Крок списав за місяць на рахунок 903 більше нуля",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// The step accrued (or reversed) a revenue without an act.
        RevenueAccrued = "closing.revenue_accrued" => NoticeSpec {
            label: "Нараховано дохід без акта",
            kind: NoticeKind::Info,
            condition: "Дохід об'єкта витрат, зароблений на кінець місяця за способом визнання з його картки, відрізняється від доходу за актами",
            norm: NPSBO15_EARNED,
            fix: Fix::Informational,
        },
        /// The data of the object is not enough for its way of recognizing the revenue.
        AccruedRevenueIncomplete = "closing.accrued_revenue_incomplete" => NoticeSpec {
            label: "Для доходу без акта бракує даних",
            kind: NoticeKind::Error,
            condition: "Спосіб визнання доходу об'єкта витрат — не за актами, а ціни, очікуваних загальних витрат, замовника чи послуги нарахованого доходу немає",
            norm: NPSBO15_EARNED,
            fix: Fix::catalog("analytic_object", "Доповніть картку об'єкта витрат або оберіть спосіб «За актами» і перезакрийте місяць"),
        },
        /// The contract is in a foreign currency.
        AccruedRevenueCurrency = "closing.accrued_revenue_currency" => NoticeSpec {
            label: "Дохід без акта за договором у валюті не нараховано",
            kind: NoticeKind::Warning,
            condition: "Спосіб визнання доходу об'єкта витрат — не за актами, а валюта його договору не гривня",
            norm: NPSBO15_EARNED,
            fix: Fix::document("manual_operation", "Нарахуйте дохід бухгалтерською довідкою за курсом на кінець місяця, а після акта зробіть сторно"),
        },
        /// The production module costs 23, so the step accrues nothing.
        RevenueNotAccruedByProduction = "closing.revenue_not_accrued_by_production" => NoticeSpec {
            label: "Дохід без акта з модулем «Виробництво» не нараховано",
            kind: NoticeKind::Warning,
            condition: "Спосіб визнання доходу об'єкта витрат — не за актами, зароблене відрізняється від доходу за актами, а собівартість рахує модуль «Виробництво»",
            norm: NPSBO15_EARNED,
            fix: Fix::document("manual_operation", "Нарахуйте зароблений дохід бухгалтерською довідкою: Дт 361 Кт 703 з цим об'єктом витрат, а витрати, що йому відповідають, — Дт 903 Кт 23. Після акта зробіть сторно нарахованого доходу"),
        },
        /// The acts gave more than is earned.
        BilledAheadOfRevenue = "closing.billed_ahead_of_revenue" => NoticeSpec {
            label: "Акти перевищили зароблений дохід",
            kind: NoticeKind::Warning,
            condition: "Дохід за актами об'єкта витрат більший за зароблений на кінець місяця",
            norm: NPSBO15_EARNED,
            fix: Fix::catalog("analytic_object", "Перевірте очікувані загальні витрати, ціну години або спосіб визнання доходу"),
        },
        /// Hours of a contract whose way of recognizing the revenue nobody has chosen.
        RevenueMethodNotChosen = "closing.revenue_method_not_chosen" => NoticeSpec {
            label: "Спосіб визнання доходу не обрано",
            kind: NoticeKind::Warning,
            condition: "За місяць є години за об'єктом витрат із замовником, дохід за актами їх не покрив, а способу визнання доходу об'єкту не задано",
            norm: NPSBO15_EARNED,
            fix: Fix::catalog("analytic_object", "Для погодинного договору оберіть «За годинами» і ціну години, для договору з прийманням результату — «За актами»"),
        },
        /// The works in progress at a balance date with an advance and without revenue.
        RevenueInProgress = "closing.revenue_in_progress" => NoticeSpec {
            label: "За роботами, що тривають, дохід не визнано",
            kind: NoticeKind::Warning,
            condition: "На кінець кварталу на рахунку 23 є витрати за послугою чи об'єктом витрат із замовником, доходу 703 за ними не було, а на рахунку 681 є аванс замовника",
            norm: NoticeNorm::law("НП(С)БО 15 «Дохід», НП(С)БО 18 «Будівельні контракти»", "НП(С)БО 15 п. 10"),
            fix: Fix::document("manual_operation", "Якщо роботи прийнято — введіть акт. Якщо ні, визначте ступінь завершеності й нарахуйте дохід датою балансу: Дт 361 Кт 703 за договором, а витрати цієї частини робіт спишіть на 903. Якщо результат оцінити не можна, залиште як є"),
        },
        /// The costs of the development went to the capital investments.
        CostsCapitalized = "closing.costs_capitalized" => NoticeSpec {
            label: "Витрати на розробку капіталізовано",
            kind: NoticeKind::Info,
            condition: "Об'єкт витрат з режимом «Капіталізується» має витрати на рахунку 23, а критерії визнання виконано",
            norm: NPSBO8_CRITERIA,
            fix: Fix::Informational,
        },
        /// The costs of the development before the criteria are met, or without the asset.
        CapitalizationWaits = "closing.capitalization_waits" => NoticeSpec {
            label: "Витрати на розробку не капіталізовано",
            kind: NoticeKind::Warning,
            condition: "На рахунку 23 є витрати об'єкта «Капіталізується», а критеріїв ще не виконано або об'єкта капітальних інвестицій у картці немає",
            norm: NPSBO8_CRITERIA,
            fix: Fix::catalog("analytic_object", "Заповніть дату виконання критеріїв і об'єкт капітальних інвестицій; витрати до цієї дати віднесіть на рахунок 941"),
        },
        /// An operation took costs off the development without saying which.
        CapitalizedCostsUnnamed = "closing.capitalized_costs_unnamed" => NoticeSpec {
            label: "Не вказано, які витрати на розробку знято",
            kind: NoticeKind::Warning,
            condition: "На об'єкті «Капіталізується» є витрати до дати критеріїв і після неї, а сторно чи перенесення з рахунку 23 не каже, яких витрат стосується: зменшено пізніші, тобто вартість активу",
            norm: NPSBO8_CRITERIA,
            fix: Fix::document("manual_operation", "Перевірте, які витрати знято. Якщо понесені до дати критеріїв — проведіть операцію датою до неї, поки той місяць відкрито, а з інтеграції — вкажіть документ цих витрат підставою операції"),
        },
        /// The costs expensed to 941 were counted as those from before the criteria.
        EarlyCostsExpensed = "closing.early_costs_expensed" => NoticeSpec {
            label: "Віднесене на 941 зараховано як витрати до дати критеріїв",
            kind: NoticeKind::Info,
            condition: "На об'єкті «Капіталізується» є витрати до дати критеріїв, а з рахунку 23 віднесено витрати на рахунок 941",
            norm: NPSBO8_CRITERIA,
            fix: Fix::Informational,
        },
        /// Costs on 23 without an object are written off in a month with revenue.
        ServicesUnassignedWrittenOff = "closing.services_unassigned_written_off" => NoticeSpec {
            label: "Витрати рахунку 23 без об'єкта списано на собівартість",
            kind: NoticeKind::Warning,
            condition: "У місяці є дохід від послуг, на рахунку 23 є витрати без об'єкта, а облікова політика списує їх на собівартість у місяці з доходом",
            norm: NPSBO16,
            fix: Fix::policy("closing.unassignedServiceCosts", "Щоб лишити незавершене виробництво, вкажіть об'єкт витрат або внесіть інвентаризацію незавершених послуг"),
        },
        /// Costs on 23 without a service stay there, because the organization has product output.
        ServicesUnassignedProductOutput = "closing.services_unassigned_product_output" => NoticeSpec {
            label: "Витрати без послуги лишаються: є випуск продукції",
            kind: NoticeKind::Warning,
            condition: "На рахунку 23 є витрати без послуги в аналітиці, а в місяці є випуск продукції з рахунку 23",
            norm: NoticeNorm::law("НП(С)БО 9 «Запаси»", "п. 6"),
            fix: Fix::policy("closing.unassignedServiceCosts", "Вкажіть послугу в аналітиці витрат на рахунку 23 або оберіть в обліковій політиці «Витрати на 23 без об'єкта витрат» — «Лишати незавершеним виробництвом до зазначення об'єкта»; якщо це собівартість послуг — спишіть її ручною операцією (Дт 903 Кт 23)"),
        },
        /// Costs on 23 without an object stay as work in progress.
        ServicesUnassignedKept = "closing.services_unassigned_kept" => NoticeSpec {
            label: "Витрати без об'єкта лишаються на рахунку 23",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця на рахунку 23 є витрати без об'єкта, а в місяці немає доходу від послуг або облікова політика лишає їх незавершеним виробництвом",
            norm: NoticeNorm::law("НП(С)БО 9 «Запаси»", "п. 6"),
            fix: Fix::document("closing.service_wip_count", "Вкажіть послугу чи проєкт в аналітиці витрат або внесіть «Інвентаризацію незавершених послуг». Якщо це не незавершене виробництво — спишіть його ручною операцією (Дт 903 Кт 23) і перезакрийте місяць"),
        },
        /// Costs stay on 23 while the income from services is on 713 or 719.
        ServicesCostOfOtherIncome = "closing.services_cost_of_other_income" => NoticeSpec {
            label: "Дохід послуг на 713 або 719, а витрати лишилися на рахунку 23",
            kind: NoticeKind::Warning,
            condition: "У місяці є дохід від послуг на рахунку 713 або 719, а після закриття на рахунку 23 лишилися витрати, за якими немає ні доходу на 703, ні інвентаризації незавершених послуг",
            norm: NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 7"),
            fix: Fix::document("closing.service_wip_count", "Перевірте, чи це витрати на послугу з доходом на 713 або 719 (оренда, суборенда). Якщо так, віднесіть їх ручною операцією на інші операційні витрати (Дт 949 Кт 23) і перезакрийте місяць, а надалі відносьте одразу на 949. Якщо роботу не закінчено, внесіть «Інвентаризацію незавершених послуг»"),
        },
        /// The policy reviews the reserve at the annual date, the enterprise makes an interim balance.
        DoubtfulDebtsYearPeriodWithoutRight = "closing.doubtful_debts_year_period_without_right" => NoticeSpec {
            label: "Резерв на квартальну дату не обчислено",
            kind: NoticeKind::Warning,
            condition: "Квартальне закриття, в обліковій політиці перегляд резерву — «На річну дату балансу», а підприємство не має права не складати проміжний баланс",
            norm: NPSBO10,
            fix: Fix::method("policy.set", "Оберіть в обліковій політиці «Перегляд резерву» — «На кожну квартальну дату балансу» і перезакрийте квартал"),
        },
        /// An act of the assessment is posted, the policy has no method of the reserve.
        DoubtfulDebtsActWithoutMethod = "closing.doubtful_debts_act_without_method" => NoticeSpec {
            label: "Акт оцінки є, а методу резерву в політиці немає",
            kind: NoticeKind::Warning,
            condition: "На дату балансу проведено акт оцінки сумнівної дебіторської заборгованості, а метод резерву в обліковій політиці не обрано",
            norm: NPSBO10,
            fix: Fix::method("policy.set", "Оберіть метод резерву сумнівних боргів в обліковій політиці (розділ «Закриття періоду», «За абсолютною сумою сумнівної заборгованості (акт оцінки)») і перезакрийте місяць"),
        },
        /// A receivable older than a year and no reserve in the policy.
        DoubtfulDebtsNotConfigured = "closing.doubtful_debts_not_configured" => NoticeSpec {
            label: "Дебіторська заборгованість понад рік без резерву",
            kind: NoticeKind::Info,
            condition: "На кінець року є дебіторська заборгованість, не погашена понад рік, а метод резерву сумнівних боргів в обліковій політиці не обрано",
            norm: NPSBO10,
            fix: Fix::method("policy.set", "Якщо заборгованість сумнівна, оберіть метод резерву в обліковій політиці (розділ «Закриття періоду») і перезакрийте грудень"),
        },
        /// The reserve is set by the act of the assessment.
        DoubtfulDebtsAssessment = "closing.doubtful_debts_assessment" => NoticeSpec {
            label: "Резерв визначено за актом оцінки",
            kind: NoticeKind::Info,
            condition: "Метод резерву — абсолютна сума сумнівної заборгованості, і на дату балансу є проведений акт оцінки",
            norm: NPSBO10,
            fix: Fix::Informational,
        },
        /// The method is the act of the assessment, and there is no act for the date.
        DoubtfulDebtsAssessmentMissing = "closing.doubtful_debts_assessment_missing" => NoticeSpec {
            label: "Немає акта оцінки сумнівної заборгованості",
            kind: NoticeKind::Warning,
            condition: "Метод резерву — абсолютна сума сумнівної заборгованості, а проведеного акта оцінки за період до дати балансу немає",
            norm: NPSBO10,
            fix: Fix::document("closing.doubtful_debt_assessment", "Створіть документ «Оцінка сумнівної дебіторської заборгованості» на дату балансу, проведіть його і перезакрийте місяць. Якщо сумнівних боргів немає, проведіть акт з нульовими сумами"),
        },
        /// The reserve without a counterparty is not changed by the step.
        DoubtfulDebtsKeptWithoutDebtor = "closing.doubtful_debts_kept_without_debtor" => NoticeSpec {
            label: "Резерв без контрагента крок не змінює",
            kind: NoticeKind::Info,
            condition: "Облікова політика називає рахунок резерву, дебітора якого ведуть іншою аналітикою, ніж контрагенти чи працівники, і на рахунку 38 є залишок резерву без контрагента",
            norm: NPSBO10,
            fix: Fix::Informational,
        },
        /// The shares of the deferred expenses and income of the month.
        DeferralsWrittenOff = "closing.deferrals_written_off" => NoticeSpec {
            label: "Витрати й доходи майбутніх періодів розподілено",
            kind: NoticeKind::Info,
            condition: "Крок списав частки витрат майбутніх періодів (рахунок 39) або визнав частки доходів майбутніх періодів (рахунок 69) за графіками об'єктів розподілу в часі",
            norm: NPSBO16_SPREAD,
            fix: Fix::Informational,
        },
        /// A share is due, but the card has no account to take it.
        DeferralWithoutAccount = "closing.deferral_without_account" => NoticeSpec {
            label: "Об'єкт розподілу в часі без рахунку списання",
            kind: NoticeKind::Warning,
            condition: "За графіком об'єкта розподілу в часі за місяць належить частка, а в його картці немає рахунку списання або рахунок не підходить до рахунку 39 чи 69",
            norm: NPSBO16_SPREAD,
            fix: Fix::method("closing.month.close", "Заповніть у картці «Об'єкт розподілу в часі» поле «Рахунок списання» і перезакрийте місяць"),
        },
        /// A balance of an object whose card gives no schedule.
        DeferralWithoutTerm = "closing.deferral_without_term" => NoticeSpec {
            label: "Об'єкт розподілу в часі без строку списання",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця на рахунку 39 чи 69 є залишок за об'єктом розподілу в часі, у картці якого не заповнено «Списання з» або «Строк списання, міс.»: крок не знає, яку частку списати",
            norm: NPSBO16_SPREAD,
            fix: Fix::field("deferral", "writeOffMonths", "Заповніть у картці «Об'єкт розподілу в часі» місяць початку, строк і рахунок списання та перезакрийте місяць"),
        },
        /// A part of the entries of the month belongs to a past year.
        PastYearAmount = "closing.past_year_amount" => NoticeSpec {
            label: "Сума минулого року в проводках місяця",
            kind: NoticeKind::Warning,
            condition: "Крок визнав у відкритому місяці суму, яку за станом на кінець минулого року треба було визнати в тому році: резерв сумнівних боргів без контрагента або частки витрат і доходів майбутніх періодів",
            norm: NPSBO6,
            fix: Fix::method("closing.month.close", "Визнайте суму у своєму році або виправте помилку минулого року бухгалтерською довідкою через рахунок 44"),
        },
        /// The provisions of the month by the accounting policy.
        ProvisionsAccrued = "closing.provisions_accrued" => NoticeSpec {
            label: "Забезпечення нараховано",
            kind: NoticeKind::Info,
            condition: "Крок нарахував забезпечення майбутніх витрат (472–474) за таблицею облікової політики",
            norm: NPSBO11,
            fix: Fix::Informational,
        },
        /// A provision nobody reviewed on 31 December, or an increase without its account.
        ProvisionReview = "closing.provision_review" => NoticeSpec {
            label: "Забезпечення не переглянуто",
            kind: NoticeKind::Warning,
            condition: "На 31 грудня забезпечення (472, 473, 474 або 478) має залишок, а документа «Перегляд забезпечень» за грудень немає; або в документі потрібно більше, ніж є, а рахунку витрат не вказано",
            norm: NPSBO11,
            fix: Fix::document("closing.provision_review", "Створіть документ «Перегляд забезпечень» на дату балансу, вкажіть потрібну суму за кожним рахунком і перезакрийте місяць"),
        },
        /// The reserve at the end of the period: accrued and released.
        DoubtfulDebtsReserved = "closing.doubtful_debts_reserved" => NoticeSpec {
            label: "Резерв сумнівних боргів нараховано",
            kind: NoticeKind::Info,
            condition: "Крок визначив резерв сумнівних боргів на дату балансу",
            norm: NPSBO10,
            fix: Fix::Informational,
        },
        /// The doubtful part of the debt of non-counterparty debtors is left out of the reserve.
        DoubtfulDebtsNotCounterparty = "closing.doubtful_debts_not_counterparty" => NoticeSpec {
            label: "Сумнівна заборгованість не контрагентів поза резервом",
            kind: NoticeKind::Warning,
            condition: "Рахунок резерву з облікової політики веде дебіторів іншою аналітикою, ніж контрагенти чи працівники, і на дату балансу є сумнівна частина їхньої заборгованості",
            norm: NPSBO10,
            fix: Fix::document("manual_operation", "Якщо облікова політика передбачає резерв на цю заборгованість, нарахуйте його ручною операцією Дт 944 Кт 38 без контрагента на дату балансу"),
        },
        /// The doubtful part of receivables without a debtor (blank analytics) is left out of the
        /// reserve.
        DoubtfulDebtsWithoutDebtor = "closing.doubtful_debts_without_debtor" => NoticeSpec {
            label: "Сумнівна заборгованість без дебітора",
            kind: NoticeKind::Warning,
            condition: "На дату балансу є сумнівна частина заборгованості, у проводках якої аналітику дебітора не заповнено (на рахунку 34 вона необов'язкова): за коефіцієнтом сумнівності резерв на неї нараховано без дебітора, за іншим методом — ні",
            norm: NPSBO10,
            fix: Fix::method("closing.month.close", "Заповніть контрагента в документі, яким записано цю заборгованість (для залишків — у документі «Введення залишків»), проведіть його й перезакрийте місяць"),
        },
        /// The opening debts without dates are aged from the day of the balances.
        DoubtfulDebtsUndated = "closing.doubtful_debts_undated" => NoticeSpec {
            label: "Борги із вступних залишків без дати в резерві",
            kind: NoticeKind::Warning,
            condition: "За методом коефіцієнта сумнівності в базі резерву є борг контрагента з документа «Введення залишків», у рядку якого не вказано ні дати виникнення, ні «Оплатити до»",
            norm: NPSBO10,
            fix: Fix::document("opening_balance", "Вкажіть дату виникнення боргу в рядку «Розрахунки з контрагентами» і перезакрийте місяць"),
        },
        /// The account 443 has a credit balance.
        UsedProfitCredit = "closing.used_profit_credit" => NoticeSpec {
            label: "Рахунок 443 має кредитове сальдо",
            kind: NoticeKind::Warning,
            condition: "На кінець року сальдо рахунку 443 «Прибуток, використаний у звітному періоді» кредитове",
            norm: I291,
            fix: Fix::report("account_card", "Перевірте проводки за рахунком 443 і виправте документи"),
        },
        /// The profit used in the year is closed to 441 (or 442).
        UsedProfitClosed = "closing.used_profit_closed" => NoticeSpec {
            label: "Використаний прибуток списано",
            kind: NoticeKind::Info,
            condition: "На кінець року на рахунку 443 є дебетове сальдо, і крок списав його на рахунок 44",
            norm: I291,
            fix: Fix::Informational,
        },
        /// The balance of 44 is netted onto one subaccount.
        RetainedNetted = "closing.retained_netted" => NoticeSpec {
            label: "Сальдо рахунку 44 виведено на один субрахунок",
            kind: NoticeKind::Info,
            condition: "На кінець року на рахунку 441 є прибуток, а на 442 — непокритий збиток, і крок покрив одне одним",
            norm: I291,
            fix: Fix::Informational,
        },
        /// Cash moved in the year without a cash flow item.
        CashFlowItemMissing = "closing.cash_flow_item_missing" => NoticeSpec {
            label: "Рух коштів без статті руху",
            kind: NoticeKind::Warning,
            condition: "За рік є рух грошових коштів без статті руху коштів",
            norm: NoticeNorm::law("НП(С)БО 1 «Загальні вимоги до фінансової звітності»", "розд. IV"),
            fix: Fix::report("account_card", "Відкрийте картку рахунку, заповніть статтю руху коштів у документах оплати або перевірте автоматично визначені рядки форми № 3"),
        },
        /// The item «internal transfer» is used with a non-money account.
        CashFlowInternalMisused = "closing.cash_flow_internal_misused" => NoticeSpec {
            label: "Стаття «внутрішнє переміщення» з негрошовим рахунком",
            kind: NoticeKind::Warning,
            condition: "Стаття руху коштів «внутрішнє переміщення» стоїть у проводці з кореспонденцією не з грошовим рахунком",
            norm: NoticeNorm::law("НП(С)БО 1 «Загальні вимоги до фінансової звітності»", "розд. IV"),
            fix: Fix::report("account_card", "Змініть статтю руху коштів у цих документах на статтю операційної, інвестиційної чи фінансової діяльності"),
        },
        /// Equity changes in the year that have no equity movement item.
        EquityMovementUnclassified = "closing.equity_movement_unclassified" => NoticeSpec {
            label: "Зміни капіталу без статті руху капіталу",
            kind: NoticeKind::Warning,
            condition: "За рік є проводки рахунків 40–46 без аналітики «Стаття руху капіталу»",
            norm: NoticeNorm::law("НП(С)БО 1 «Загальні вимоги до фінансової звітності»", "розд. V"),
            fix: Fix::report("account_card", "Заповніть аналітику «Стаття руху капіталу» в проводках рахунків 40–46 (внески, дивіденди, відрахування до резервного капіталу)"),
        },
        /// The cash flow and the equity of the year are classified.
        YearClassificationOk = "closing.year_classification_ok" => NoticeSpec {
            label: "Рух коштів і капіталу класифіковано",
            kind: NoticeKind::Info,
            condition: "За рік немає руху коштів без статті і змін капіталу без статті",
            norm: NoticeNorm::law("НП(С)БО 1 «Загальні вимоги до фінансової звітності»", "розд. IV, V"),
            fix: Fix::Informational,
        },
        /// The current portion fell by a new schedule: back to the long-term debt.
        LiabilitiesReturned = "closing.liabilities_returned" => NoticeSpec {
            label: "Поточну частину повернуто до довгострокової",
            kind: NoticeKind::Info,
            condition: "За графіком погашення на дату балансу поточна частина менша, ніж перенесено на 611 раніше",
            norm: NoticeNorm::law("НП(С)БО 11 «Зобов'язання»", "п. 7"),
            fix: Fix::Informational,
        },
        /// The current portion of the long-term debt is moved to 611.
        LiabilitiesReclassified = "closing.liabilities_reclassified" => NoticeSpec {
            label: "Поточну частину довгострокової заборгованості перенесено",
            kind: NoticeKind::Info,
            condition: "За графіком погашення частина довгострокового зобов'язання погашається протягом 12 місяців після дати балансу",
            norm: NoticeNorm::law("НП(С)БО 11 «Зобов'язання»", "п. 7"),
            fix: Fix::Informational,
        },
        /// A long-term debt without a schedule of repayment.
        LoanScheduleMissing = "closing.loan_schedule_missing" => NoticeSpec {
            label: "Довгострокова заборгованість без графіка погашення",
            kind: NoticeKind::Warning,
            condition: "На кінець року на рахунку довгострокових зобов'язань є залишок за договором без графіка погашення",
            norm: NoticeNorm::law("НП(С)БО 11 «Зобов'язання»", "п. 7"),
            fix: Fix::document("closing.loan_schedule", "Створіть документ «Графік погашення довгострокової заборгованості» за договором і перезакрийте грудень, або перенесіть поточну частину на 611 ручною операцією"),
        },
        /// A Дія Сіті resident on the special conditions has no deferred taxes.
        DeferredTaxDiiaCitySpecial = "closing.deferred_tax_diia_city_special" => NoticeSpec {
            label: "Відстрочені податки не визнаються",
            kind: NoticeKind::Info,
            condition: "Організація — резидент Дія Сіті на особливих умовах на кінець періоду",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 2"),
            fix: Fix::Informational,
        },
        /// The deferred taxes of the period are computed.
        DeferredTaxComputed = "closing.deferred_tax_computed" => NoticeSpec {
            label: "Відстрочені податки обчислено",
            kind: NoticeKind::Info,
            condition: "Облікова політика визнає відстрочені податки, і крок їх обчислив",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 9–14"),
            fix: Fix::Informational,
        },
        /// The amounts entered for the differences that the program does not compute.
        DeferredTaxOther = "closing.deferred_tax_other" => NoticeSpec {
            label: "Інші тимчасові різниці",
            kind: NoticeKind::Info,
            condition: "Для року або для одного з минулих років введено «Інші тимчасові різниці»",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 3, 7, 8"),
            fix: Fix::method("profitTax.otherDifferences.set", "Якщо різниця зникла чи змінилася, запишіть нові суми у вікні «Податок на прибуток: режим …» до закриття грудня"),
        },
        /// The entered amounts take more than the program computed.
        DeferredTaxOtherBelowZero = "closing.deferred_tax_other_below_zero" => NoticeSpec {
            label: "Інші тимчасові різниці більші за розрахунок",
            kind: NoticeKind::Warning,
            condition: "Від'ємна сума «Інших тимчасових різниць» більша за розрахунок програми за рахунком 17 чи 54",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 7, 8"),
            fix: Fix::method("profitTax.otherDifferences.set", "Перевірте суми «Інших тимчасових різниць»: зменшувати можна лише те, що нарахувала програма"),
        },
        /// The accountant's own entries on the accounts of the deferred tax are replaced.
        DeferredTaxOwnEntriesReplaced = "closing.deferred_tax_own_entries_replaced" => NoticeSpec {
            label: "Ручні проводки відстроченого податку",
            kind: NoticeKind::Warning,
            condition: "У році закриття є проводки на рахунках 17 чи 54, яких не записав крок «Відстрочені податкові активи і зобов'язання» і яких не покривають «Інші тимчасові різниці»",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 3, 7, 8, 15"),
            fix: Fix::method("profitTax.otherDifferences.set", "Якщо ці суми — за різницями, яких програма не рахує, внесіть їх у поля «Інші тимчасові різниці» вікна «Податок на прибуток: режим …» до закриття грудня. Якщо за різницями з розрахунку програми, нічого робити не треба"),
        },
        /// The opening balances of the deferred tax are above the amounts of the last year.
        DeferredTaxOpeningReplaced = "closing.deferred_tax_opening_replaced" => NoticeSpec {
            label: "Торішній залишок відстроченого податку",
            kind: NoticeKind::Warning,
            condition: "На кінець закритого минулого року або у вступних залишках на 31 грудня залишок 17 чи 54 більший за розрахунок програми разом з «Іншими тимчасовими різницями»",
            norm: NoticeNorm::law("НП(С)БО 17 «Податок на прибуток»", "п. 3, 7, 8, 15"),
            fix: Fix::method("profitTax.otherDifferences.set", "Якщо зайва сума — за різницею, якої програма не рахує і яка ще не зникла, внесіть її в поля «Інші тимчасові різниці» вікна «Податок на прибуток: режим …» до закриття грудня"),
        },
        /// A write-down or a revaluation without the card of the asset.
        ProfitTaxWritedownWithoutCard = "closing.profit_tax_writedown_without_card" => NoticeSpec {
            label: "Уцінка чи дооцінка без картки активу",
            kind: NoticeKind::Warning,
            condition: "Є проводки уцінки, дооцінки, втрат чи вигод корисності на рахунках необоротних активів без аналітики «Основні засоби»",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 138.1, 138.2, пп. 14.1.138"),
            fix: Fix::report("account_card", "Укажіть у проводці аналітику «Основні засоби» (картку активу) і перезакрийте період"),
        },
        /// An impairment reversal that exceeds the losses not yet reversed.
        ProfitTaxImpairmentReversalOverLosses = "closing.profit_tax_impairment_reversal_over_losses" => NoticeSpec {
            label: "Відновлення корисності понад невідновлені втрати",
            kind: NoticeKind::Warning,
            condition: "Вигоди від відновлення корисності об'єкта перевищують невідновлені втрати від зменшення його корисності (або втрат немає)",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 138.2"),
            fix: Fix::report("account_card", "Перевірте суму відновлення корисності об'єкта і виправте проводку"),
        },
        /// A revaluation above the earlier write-downs.
        ProfitTaxRevaluationOverWritedowns = "closing.profit_tax_revaluation_over_writedowns" => NoticeSpec {
            label: "Дооцінка понад попередні уцінки",
            kind: NoticeKind::Warning,
            condition: "Дооцінка об'єкта через рахунок 746 перевищує його попередні уцінки й втрати від зменшення корисності, не покриті дооцінками (або їх не було)",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 138.2"),
            fix: Fix::report("account_card", "Перевищення дооцінки над уцінками проводять на рахунок 411: виправте проводку"),
        },
        /// A revaluation within the earlier impairment losses.
        ProfitTaxRevaluationWithinImpairment = "closing.profit_tax_revaluation_within_impairment" => NoticeSpec {
            label: "Дооцінка в межах втрат від зменшення корисності",
            kind: NoticeKind::Info,
            condition: "Дооцінку об'єкта віднесено до доходів у межах попередніх втрат від зменшення корисності, а не уцінок",
            norm: NoticeNorm::Reading,
            fix: Fix::Informational,
        },
        /// A write-down or a revaluation of the investment property through 975 / 746.
        ProfitTaxInvestmentPropertyRevaluation = "closing.profit_tax_investment_property_revaluation" => NoticeSpec {
            label: "Переоцінка інвестиційної нерухомості",
            kind: NoticeKind::Warning,
            condition: "Є уцінка чи дооцінка інвестиційної нерухомості (рахунок 100) через рахунки 975 чи 746",
            norm: NoticeNorm::law("НП(С)БО 32 «Інвестиційна нерухомість»", "п. 18–20"),
            fix: Fix::report("account_card", "Виправте проводки: зміни справедливої вартості інвестиційної нерухомості відображають на рахунках 710 / 940"),
        },
        /// Write-downs and revaluations of assets that are not fixed assets of the Tax Code.
        ProfitTaxWritedownOutside = "closing.profit_tax_writedown_outside" => NoticeSpec {
            label: "Уцінка активів, що не є основними засобами за ПКУ",
            kind: NoticeKind::Info,
            condition: "Є уцінка, дооцінка чи втрати корисності активів, що не є основними засобами за пп. 14.1.138 ПКУ",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 14.1.138, п. 138.1"),
            fix: Fix::Informational,
        },
        /// A resident of Дія Сіті on the special conditions: no tax from the financial result.
        ProfitTaxDiiaCitySpecial = "closing.profit_tax_diia_city_special" => NoticeSpec {
            label: "Податок з фінансового результату не нараховується",
            kind: NoticeKind::Info,
            condition: "Організація — резидент Дія Сіті на особливих умовах на кінець періоду",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 141.10, п. 135.2"),
            fix: Fix::document("closing.capital_withdrawal", "Кожну таку операцію оформіть документом «Операція з виведення капіталу (Дія Сіті)»: податок нараховується датою операції"),
        },
        /// The tax on the withdrawn capital from the start of the year.
        CapitalWithdrawalTaxTotal = "closing.capital_withdrawal_tax_total" => NoticeSpec {
            label: "Податок на виведений капітал з початку року",
            kind: NoticeKind::Info,
            condition: "Організація — резидент Дія Сіті на особливих умовах, крок підсумовує операції з виведення капіталу з початку року",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 141.10, п. 57.1"),
            fix: Fix::Informational,
        },
        /// The profit tax regime changed during the year.
        ProfitTaxDiiaCityRegimeChanged = "closing.profit_tax_diia_city_regime_changed" => NoticeSpec {
            label: "Режим податку на прибуток змінювався протягом року",
            kind: NoticeKind::Info,
            condition: "Протягом року організація переходила між загальними й особливими умовами оподаткування резидента Дія Сіті",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 137.10.8"),
            fix: Fix::Informational,
        },
        /// Returnable financial aid without the operation of the tax on withdrawn capital.
        CapitalFinancialAid = "closing.capital_financial_aid" => NoticeSpec {
            label: "Фінансова допомога без операції з виведення капіталу",
            kind: NoticeKind::Warning,
            condition: "Резидент Дія Сіті на особливих умовах у кварталі видав безпроцентну поворотну допомогу або минуло 12 місяців, а допомогу не повернуто, і документа «Операція з виведення капіталу (Дія Сіті)» на неї немає",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 135.2.1.7, 137.10.4"),
            fix: Fix::document("closing.capital_withdrawal", "Якщо отримувач — пов'язана особа, введіть «Операцію з виведення капіталу (Дія Сіті)» на підставі платежу; якщо не пов'язана — на залишок, не повернутий за 12 місяців. В інших випадках нічого не робіть"),
        },
        /// The base of payments to single tax payers in the books differs from the declared one.
        CapitalSingleTaxPaymentsBaseMismatch = "closing.capital_single_tax_payments_base_mismatch" => NoticeSpec {
            label: "База оплат платникам єдиного податку не збігається з операціями",
            kind: NoticeKind::Warning,
            condition: "На кінець частини року на особливих умовах база оплат платникам єдиного податку понад 20 % витрат попереднього року з обліку відрізняється від задекларованої операціями",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 141.9¹.2.12"),
            fix: Fix::document("closing.capital_withdrawal", "Оформіть або виправте «Операцію з виведення капіталу (Дія Сіті)» виду «Оплата платникам єдиного податку понад 20 % витрат попереднього року» і перезакрийте період"),
        },
        /// The base of payments to single tax payers.
        CapitalSingleTaxPaymentsBase = "closing.capital_single_tax_payments_base" => NoticeSpec {
            label: "База оплат платникам єдиного податку",
            kind: NoticeKind::Info,
            condition: "Резидент Дія Сіті на особливих умовах має оплати платникам єдиного податку чи задекларовані операції цього виду, і вони збігаються або частина року ще не закінчилась",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 141.9¹.2.12"),
            fix: Fix::Informational,
        },
        /// The program does not compute the profit tax before 2015.
        ProfitTaxBefore2015 = "closing.profit_tax_before_2015" => NoticeSpec {
            label: "Податок на прибуток до 2015 року не розраховано",
            kind: NoticeKind::Warning,
            condition: "Період закриття — до 01.01.2015",
            norm: NoticeNorm::law("Податковий кодекс України", "ст. 134 (у ред. Закону № 71-VIII)"),
            fix: Fix::document("manual_operation", "Нарахуйте податок із поданої декларації ручною операцією: Дт 98 Кт 641"),
        },
        /// The policy differs from the regime set by the law by the income of the previous year.
        ProfitTaxRegimeByLaw = "closing.profit_tax_regime_by_law" => NoticeSpec {
            label: "Облікова політика не відповідає режиму за доходом",
            kind: NoticeKind::Warning,
            condition: "Звітний період чи застосування податкових різниць в обліковій політиці не відповідають доходу попереднього року (до чи понад 40 млн грн)",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.4, 137.5, пп. 134.1.1"),
            fix: Fix::policy("closing.profitTaxPeriod", "Приведіть облікову політику у відповідність із доходом попереднього року: «Звітний період з податку на прибуток» і «Застосовувати податкові різниці». Якщо дохід попереднього року визначено неправильно, виправте його на екрані «Закриття періоду» кнопкою «Податок на прибуток: режим …»"),
        },
        /// The first year with the differences has reserves of the years without them.
        ReservesOfYearsWithoutDifferences = "closing.reserves_of_years_without_differences" => NoticeSpec {
            label: "Забезпечення й резерв з років без податкових різниць",
            kind: NoticeKind::Warning,
            condition: "Рік закриття — перший, коли підприємство застосовує податкові різниці, а на 1 січня є залишки забезпечень (472–476, 478) чи резерву сумнівних боргів (38)",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 134.1.1, 139.1.2, 139.2.2"),
            fix: Fix::report("closing.profit_tax_declaration", "Умови про рік створення кодекс не містить, тому програма зменшує прибуток. Обережніший варіант — самому зменшити рядки 2.2.1, 2.2.1.1 і 2.2.2 додатка РІ на цю суму у програмі, якою подаєте декларацію"),
        },
        /// The provision for the restoration of land plots entered the cost of an asset.
        LandRestorationInCost = "closing.land_restoration_in_cost" => NoticeSpec {
            label: "Забезпечення відновлення земельних ділянок у вартості об'єкта",
            kind: NoticeKind::Info,
            condition: "Підприємство застосовує податкові різниці, і за рік забезпечення 478 створено у вартість необоротного активу (Дт 10, 11, 15)",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 139.1.1, 139.1.2"),
            fix: Fix::report("account_card", "Звірте суму за карткою рахунку 478. Якщо податкова служба надала вам інше роз'яснення, виправте рядок 2.1.1 додатка РІ у програмі, якою подаєте декларацію"),
        },
        /// The use of the provision for the restoration of land plots is covered by its opening
        /// balance.
        LandRestorationUsed = "closing.land_restoration_used" => NoticeSpec {
            label: "Використано вступний залишок забезпечення відновлення земельних ділянок",
            kind: NoticeKind::Warning,
            condition: "Підприємство застосовує податкові різниці, і за рік використано забезпечення 478, внесене вступними залишками",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 138.3.1, 139.1.1, 139.1.2"),
            fix: Fix::report("account_card", "Перевірте рядок 2.1.1 декларації за рік, у якому створили забезпечення. Якщо прибуток тоді не збільшували, виправте рядок 2.2.1 додатка РІ у програмі, якою подаєте декларацію"),
        },
        /// The income of the previous year is not entered, though the enterprise worked in it.
        ProfitTaxPriorIncomeUnknown = "closing.profit_tax_prior_income_unknown" => NoticeSpec {
            label: "Дохід минулого року не введено",
            kind: NoticeKind::Warning,
            condition: "Доходу минулого року немає ні в обліку, ні в порівняльних показниках, ні серед введених, а у вступних залишках є нерозподілений прибуток чи збиток минулих років (рахунок 44)",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.4, 137.5, пп. 134.1.1"),
            fix: Fix::method("profitTax.priorYearIncome.set", "Введіть дохід минулого року (рядок 2280 форми № 2-м) на екрані «Закриття періоду» кнопкою «Податок на прибуток: режим …»"),
        },
        /// The profit tax is yearly: it is accrued at the closing of December.
        ProfitTaxYearly = "closing.profit_tax_yearly" => NoticeSpec {
            label: "Податок на прибуток визначається за рік",
            kind: NoticeKind::Info,
            condition: "Звітний період з податку на прибуток — рік, а місяць закриття — не грудень",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.5"),
            fix: Fix::Informational,
        },
        /// The tax differences of the non-current assets are not available.
        TaxDepreciationMissing = "closing.tax_depreciation_missing" => NoticeSpec {
            label: "Податкові різниці за необоротними активами не враховано",
            kind: NoticeKind::Warning,
            condition: "Облікова політика застосовує податкові різниці, а модуля необоротних активів у збірці немає",
            norm: NoticeNorm::law("Податковий кодекс України", "ст. 138"),
            fix: Fix::policy("closing.applyTaxDifferences", "Підключіть модуль ОЗ або вимкніть податкові різниці в обліковій політиці, потім перезакрийте період"),
        },
        /// A receivable written off to the expenses outside the reserve without the document.
        ProfitTaxBadDebtsWriteOff = "closing.profit_tax_bad_debts_write_off" => NoticeSpec {
            label: "Борг списано поза резервом без документа",
            kind: NoticeKind::Warning,
            condition: "Платник застосовує податкові різниці, а в періоді є списання дебіторської заборгованості на витрати (Дт 944) без документа «Списання безнадійної дебіторської заборгованості»",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 139.2.1, 139.2.2"),
            fix: Fix::document("closing.bad_debt_writeoff", "Списання збільшило результат (рядок 2.1.3 додатка РІ). Якщо борг має ознаку пп. 14.1.11 ПКУ, замініть ручну проводку документом «Списання безнадійної дебіторської заборгованості» з цією ознакою — програма зменшить результат на ту саму суму (рядок 2.2.3)"),
        },
        /// A receivable written off against the reserve without the document.
        ProfitTaxBadDebtsReserveManual = "closing.profit_tax_bad_debts_reserve_manual" => NoticeSpec {
            label: "Борг списано за рахунок резерву без документа",
            kind: NoticeKind::Warning,
            condition: "Платник застосовує податкові різниці, а в періоді є списання дебіторської заборгованості за рахунок резерву (Дт 38) без документа «Списання безнадійної дебіторської заборгованості»",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 139.2.2"),
            fix: Fix::document("closing.bad_debt_writeoff", "Якщо заборгованість відповідає ознакам безнадійної (пп. 14.1.11 ПКУ), оформіть списання документом «Списання безнадійної дебіторської заборгованості» з цією ознакою — програма зменшить фінансовий результат (додаток РІ, рядок 2.2.3)"),
        },
        /// The limit of the purchases from the payers of the single tax cannot be computed.
        SingleTaxLimitUnknown = "closing.single_tax_limit_unknown" => NoticeSpec {
            label: "Межу придбань у платників єдиного податку не визначено",
            kind: NoticeKind::Warning,
            condition: "Є придбання в платників єдиного податку, а витрат попереднього року (форма № 2) чи дати державної реєстрації немає",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 140.5.17"),
            fix: Fix::catalog("organization", "Введіть порівняльні показники форми № 2 за попередній рік або дату державної реєстрації в картці організації й перезакрийте період"),
        },
        /// The profit tax of the period, cumulative.
        ProfitTaxComputed = "closing.profit_tax_computed" => NoticeSpec {
            label: "Податок на прибуток нараховано",
            kind: NoticeKind::Info,
            condition: "Крок обчислив податок на прибуток за період наростаючим підсумком",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 134.1.1, п. 136.1, 137.4"),
            fix: Fix::Informational,
        },
        /// The negative object of the previous years reduces the result.
        ProfitTaxPriorLosses = "closing.profit_tax_prior_losses" => NoticeSpec {
            label: "Від'ємне значення об'єкта минулих років",
            kind: NoticeKind::Info,
            condition: "На 1 січня року є від'ємне значення об'єкта оподаткування минулих років",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 3 підрозд. 4 розд. XX"),
            fix: Fix::Informational,
        },
        /// No taxable profit from the start of the year.
        ProfitTaxLoss = "closing.profit_tax_loss" => NoticeSpec {
            label: "Оподатковуваного прибутку немає",
            kind: NoticeKind::Info,
            condition: "Об'єкт оподаткування з початку року від'ємний або нульовий",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 134.1.1"),
            fix: Fix::Informational,
        },
        /// The advance payments at the payment of dividends reduce the tax of the year.
        ProfitTaxDividendAdvance = "closing.profit_tax_dividend_advance" => NoticeSpec {
            label: "Авансові внески з дивідендів зараховано",
            kind: NoticeKind::Info,
            condition: "У році сплачено авансові внески при виплаті дивідендів, і їх зараховано у зменшення податку року",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 57.1-1.2"),
            fix: Fix::Informational,
        },
        /// Objects on the books that no count covers before the annual statements.
        AnnualCountMissing = "closing.annual_count_missing" => NoticeSpec {
            label: "Перед річною звітністю не проведено інвентаризацію",
            kind: NoticeKind::Warning,
            condition: "Під час закриття року юридичної особи є активи чи зобов'язання із залишком, яких не охоплює жодна інвентаризація у строк: три місяці до дати балансу, для каси, коштів у банку й незавершеного виробництва — два, для нерухомості — три роки",
            norm: NoticeNorm::law("Положення про інвентаризацію активів та зобов'язань (наказ Мінфіну № 879)", "розд. I п. 7, 10"),
            fix: Fix::document("closing.count_protocol", "Проведіть інвентаризації, яких бракує, і зведіть їх у протоколі комісії; якщо акти складено поза програмою, нагадування не заважає закрити рік"),
        },
    }
}
