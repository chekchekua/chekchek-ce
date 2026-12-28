//! The notice catalogue of the module `production` (the framework is `module_sdk_ledger::notice`),
//! registered by [`super::register`]: the diagnostics of the closing steps `production.checks`,
//! `production.level_<N>`, `production.defects` and `production.final_check`.

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

/// НП(С)БО 16: the actual cost of the production and the overhead.
const NPSBO16: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 11–16");
/// НП(С)БО 9: the work in progress is a stock at its initial cost; НП(С)БО 16: what the cost of the
/// output consists of.
const WIP_VALUATION: NoticeNorm = NoticeNorm::law(
    "НП(С)БО 9 «Запаси»; НП(С)БО 16 «Витрати»",
    "п. 6, 10, 24; п. 11",
);
/// НП(С)БО 16 п. 16: the overhead by the normal capacity.
const NPSBO16_CAPACITY: NoticeNorm = NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 16");
/// КЗпП ст. 133, 135-3: the employee is liable for the damage, by the actual losses.
const DAMAGE: NoticeNorm = NoticeNorm::law("КЗпП", "ст. 133, 135-3");
/// п. 189.1 ПКУ: the base is the purchase cost.
const PURCHASE_BASE: NoticeNorm = NoticeNorm::law("Податковий кодекс", "п. 189.1, 198.5");
/// The closing of the production reads the posted documents and the settings of the divisions.
const PROGRAM: NoticeNorm = NoticeNorm::Program {
    reason: "Собівартість продукції калькулює закриття місяця: воно бере лише проведені \
             документи й налаштування виробничих підрозділів",
};
/// Положення № 879: what a count of the WIP states.
const COUNT_NORM: NoticeNorm = NoticeNorm::law(
    "Положення про інвентаризацію, наказ Мінфіну від 02.09.2014 № 879",
    "розд. III п. 4.6",
);
/// What gives «Витрати матеріалів проти норм» the products in progress.
const COUNT_FIX: Fix = Fix::document(
    "production.wip_count",
    "Якщо вироби ще в роботі, проведіть «Інвентаризацію незавершеного виробництва» на кінець місяця і сформуйте звіт знову",
);
/// What fixes a setting of a division.
const SETUP_FIX: Fix = Fix::document(
    "production.division_setup",
    "Змініть налаштування підрозділу документом «Налаштування виробничого підрозділу» і перезакрийте місяць",
);
/// The fix for the liabilities of a defect: the flag of the act.
const CONDITIONAL_FIX: Fix = Fix::field(
    "production.defect_act",
    "conditionalSupply",
    "Поставте позначку «Нараховувати ПЗ з ПДВ», якщо підстав для зняття немає",
);
/// What fixes a defect without its valuation.
const DEFECT_FIX: Fix = Fix::document(
    "production.planned_cost_setting",
    "Задайте планову собівартість продукту і перепроведіть акт про брак, або проведіть звіт виробництва чи інвентаризацію НЗВ за місяць",
);

module_sdk_ledger::notices! {
    /// The notices of the module `production`.
    pub enum ProductionNotice {
        /// A production document of the month is a draft: the closing is refused.
        Drafts = "production.drafts" => NoticeSpec {
            label: "Виробничий документ місяця не проведено",
            kind: NoticeKind::Error,
            condition: "Виробничий документ з датою в місяці закриття збережено, але не проведено \
                        і не позначено на вилучення",
            norm: PROGRAM,
            fix: Fix::method("doc.post", "Проведіть документ або позначте його на вилучення"),
        },
        /// Costs of the month without a division.
        NoDivision = "production.no_division" => NoticeSpec {
            label: "Витрати без підрозділу",
            kind: NoticeKind::Warning,
            condition: "Витрати місяця на рахунках виробництва не мають підрозділу, а типового \
                        підрозділу в обліковій політиці немає: їх закрито як окремий підрозділ",
            norm: PROGRAM,
            fix: Fix::policy(
                "production.defaultDivision",
                "Вкажіть підрозділ у працівника, ОЗ або документі, або типовий підрозділ в обліковій політиці",
            ),
        },
        /// Costs of the month without a division, attributed to the default division of the policy.
        NoDivisionDefault = "production.no_division_default" => NoticeSpec {
            label: "Витрати без підрозділу віднесено на типовий підрозділ",
            kind: NoticeKind::Info,
            condition: "Витрати місяця на рахунках виробництва не мають підрозділу, а в обліковій \
                        політиці задано типовий підрозділ: їх віднесено на нього",
            norm: PROGRAM,
            fix: Fix::Informational,
        },
        /// The output of a product without a planned cost.
        PlannedMissing = "production.planned_missing" => NoticeSpec {
            label: "Випуск без планової собівартості",
            kind: NoticeKind::Info,
            condition: "Звіт виробництва місяця випускає продукт, для якого на дату випуску немає \
                        планової собівартості: до закриття випуск оцінено нулем",
            norm: NPSBO16,
            fix: Fix::document(
                "production.planned_cost_setting",
                "Задайте планову собівартість продукту, якщо випуск має оцінюватися до закриття місяця",
            ),
        },
        /// A defect act of a product without a planned cost.
        DefectAtActual = "production.defect_at_actual" => NoticeSpec {
            label: "Брак без планової собівартості оцінить закриття",
            kind: NoticeKind::Info,
            condition: "Акт про брак місяця має продукт без планової собівартості",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A division consumes a semi of its own output.
        SelfConsumption = "production.self_consumption" => NoticeSpec {
            label: "Підрозділ споживає власний напівфабрикат",
            kind: NoticeKind::Info,
            condition: "Підрозділ у місяці споживає напівфабрикат власного випуску",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A division receives a semi or a service from a division not closed before it.
        LevelOrder = "production.level_order" => NoticeSpec {
            label: "Порядок закриття підрозділів порушено",
            kind: NoticeKind::Error,
            condition: "Підрозділ отримує напівфабрикат чи послугу від підрозділу, рівень закриття \
                        якого не менший за його власний",
            norm: PROGRAM,
            fix: SETUP_FIX,
        },
        /// The WIP valuation method needs a count, but the month has none.
        WipCountMissing = "production.wip_count_missing" => NoticeSpec {
            label: "Немає інвентаризації незавершеного виробництва",
            kind: NoticeKind::Warning,
            condition: "Метод оцінки НЗВ підрозділу потребує інвентаризації, а інвентаризації НЗВ \
                        за місяць немає",
            norm: NPSBO16,
            fix: Fix::document(
                "production.wip_count",
                "Проведіть «Інвентаризацію незавершеного виробництва» на кінець місяця і перезакрийте місяць",
            ),
        },
        /// Costs of a product without its output.
        CostsWithoutOutput = "production.costs_without_output" => NoticeSpec {
            label: "Витрати на продукт без випуску",
            kind: NoticeKind::Info,
            condition: "На продукт підрозділу є витрати місяця, а випуску продукту в місяці немає",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// Overhead of a division that has no products and no direct costs.
        OverheadWithoutDivisionProducts = "production.overhead_without_division_products" => NoticeSpec {
            label: "Загальновиробничі витрати без продукції підрозділу",
            kind: NoticeKind::Warning,
            condition: "Підрозділ має загальновиробничі витрати місяця, а продукції і прямих витрат \
                        на продукти немає",
            norm: NPSBO16,
            fix: Fix::document(
                "production.output",
                "Якщо виробництво було, проведіть звіти виробництва та вимоги з продуктами і перезакрийте місяць",
            ),
        },
        /// The costs of a defect without a defect act are written off as above the norm.
        DefectWithoutAct = "production.defect_without_act" => NoticeSpec {
            label: "Витрати на брак без акта про брак",
            kind: NoticeKind::Warning,
            condition: "На рахунку 24 є витрати на брак продукту, а акта про брак у місяці немає",
            norm: NPSBO16,
            fix: Fix::document(
                "production.defect_act",
                "Складіть «Акт про брак» з ознакою «У межах норм», якщо втрати технологічні, і перезакрийте місяць",
            ),
        },
        /// The costs of the repairs without an act, divided by the quantity of the repaired units.
        RepairsByQuantity = "production.repairs_by_quantity" => NoticeSpec {
            label: "Витрати на виправлення браку поділено за кількістю",
            kind: NoticeKind::Warning,
            condition: "У місяці є акти на виправний брак продукту і в межах норм, і понад норми, а \
                        документ витрат на рахунку 24 не називає акта: поділ — розрахунковий",
            norm: NPSBO16,
            fix: Fix::field(
                "production.material_issue",
                "defectAct",
                "Укажіть «Акт про брак» у вимогах на виправлення й закрийте місяць знову; зарплату й інші витрати, документ яких такого поля не має, програма ділить за кількістю",
            ),
        },
        /// A recovery for a defect whose costs of the repairs are only estimated.
        RecoveryByQuantity = "production.recovery_by_quantity" => NoticeSpec {
            label: "Шкоду за актом про брак підтверджено лише розрахунково",
            kind: NoticeKind::Warning,
            condition: "За актом на виправний брак понад норми є утримання з винного чи претензія, а \
                        витрати на виправлення припадають на акт лише за кількістю виробів",
            norm: DAMAGE,
            fix: Fix::field(
                "production.material_issue",
                "defectAct",
                "Укажіть «Акт про брак» у вимогах на виправлення: шкоду визначають за фактичними втратами за даними обліку. Зарплату й інші витрати без такого поля програма ділить за кількістю",
            ),
        },
        /// Recoveries for a defect exceed its cost.
        DefectNegative = "production.defect_negative" => NoticeSpec {
            label: "Утримання, претензії й відходи більші за вартість браку",
            kind: NoticeKind::Error,
            condition: "Утримання з винних, претензії й відходи за браком продукту (на рахунку 24 \
                        чи за актом про брак) більші за вартість браку",
            norm: NPSBO16,
            fix: Fix::document(
                "production.defect_act",
                "Перевірте суми утримань з винних осіб, претензій і оцінку відходів в актах про брак",
            ),
        },
        /// A product with no output in the month: its costs stay in the WIP.
        WipNoOutput = "production.wip_no_output" => NoticeSpec {
            label: "Витрати залишено в незавершеному виробництві",
            kind: NoticeKind::Info,
            condition: "Продукт підрозділу в місяці не випускали, а витрати на нього є",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// The output of the month took the materials of an order that is not finished.
        OrderCostsInOutput = "production.order_costs_in_output" => NoticeSpec {
            label: "Витрати незавершеного замовлення увійшли в собівартість випуску",
            kind: NoticeKind::Warning,
            condition: "Підрозділ не оцінює незавершеного виробництва, за відкритим виробничим \
                        замовленням видано матеріали, його виконано не повністю, а такий самий \
                        виріб у місяці випущено",
            norm: NPSBO16,
            fix: Fix::document(
                "production.division_setup",
                "Задайте підрозділу метод оцінки незавершеного виробництва, проведіть «Інвентаризацію незавершеного виробництва» на кінець місяця і перезакрийте місяць",
            ),
        },
        /// The WIP valuation exceeds the costs of the product.
        WipExceedsCosts = "production.wip_exceeds_costs" => NoticeSpec {
            label: "Оцінка незавершеного виробництва більша за витрати",
            kind: NoticeKind::Warning,
            condition: "Оцінка НЗВ продукту за статтями більша за витрати місяця на продукт: НЗВ \
                        обмежено сумою витрат",
            norm: NPSBO16,
            fix: Fix::document(
                "production.wip_count",
                "Перевірте кількість і ступінь готовності в інвентаризації НЗВ та планову калькуляцію",
            ),
        },
        /// The materials of the WIP at the planned price, not at the actual one.
        WipMaterialsAtPlan = "production.wip_materials_at_plan" => NoticeSpec {
            label: "Матеріали в НЗВ оцінено за плановою ціною",
            kind: NoticeKind::Warning,
            condition: "НЗВ підрозділу оцінено за плановою калькуляцією, а матеріали, комплектуючі \
                        чи напівфабрикати відпущено на вироби в місяці за іншою, фактичною ціною: \
                        різниця залишається в собівартості випуску",
            norm: WIP_VALUATION,
            fix: Fix::document(
                "production.planned_cost_setting",
                "Перегляньте планову собівартість напівфабрикатів і виробів за всіма матеріальними статтями і перезакрийте місяць",
            ),
        },
        /// A negative actual cost of a product.
        NegativeActualCost = "production.negative_actual_cost" => NoticeSpec {
            label: "Фактична собівартість продукту від'ємна",
            kind: NoticeKind::Error,
            condition: "Зворотні відходи, супутня продукція і брак, списані з рахунку 23 за \
                        продуктом, більші за його витрати місяця",
            norm: NPSBO16,
            fix: Fix::document(
                "production.output",
                "Перевірте ціну відходів і вартість супутньої продукції у звітах виробництва, акти про брак, а також вимоги й нарахування",
            ),
        },
        /// Costs of a work without a cost object, while the work has costs of several.
        CostsWithoutObject = "production.costs_without_object" => NoticeSpec {
            label: "Витрати роботи проведено без об'єкта витрат",
            kind: NoticeKind::Warning,
            condition: "Витрати роботи чи послуги ведуть за кількома об'єктами витрат, а частина \
                        витрат на рахунку 23 об'єкта не має",
            norm: NPSBO16,
            fix: Fix::report(
                "wip_by_cost_object",
                "Вкажіть об'єкт витрат у документах, якими проведено ці витрати (рядок «Без об'єкта витрат» звіту), і закрийте місяць знову",
            ),
        },
        /// A work handed over without its cost object, while the service has costs of several.
        WorkObjectMissing = "production.work_object_missing" => NoticeSpec {
            label: "Не вказано, роботу за яким об'єктом витрат здано",
            kind: NoticeKind::Error,
            condition: "Витрати роботи чи послуги на рахунку 23 ведуть за кількома об'єктами \
                        витрат, а рядок звіту виробництва об'єкта не називає",
            norm: NPSBO16,
            fix: Fix::document(
                "production.output",
                "Відкрийте звіт виробництва, вкажіть «Об'єкт витрат» у рядку роботи й проведіть звіт знову",
            ),
        },
        /// A defect found at the warehouse within the norms in the cost of the output.
        DefectWarehouseInCost = "production.defect_warehouse_in_cost" => NoticeSpec {
            label: "Втрати від браку зі складу включено до собівартості випуску",
            kind: NoticeKind::Info,
            condition: "Брак продукту, виявлений на складі, у межах норм, а підрозділ у місяці \
                        випускав продукт",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A defect is not valued: the product has no output in the month.
        DefectNoOutput = "production.defect_no_output" => NoticeSpec {
            label: "Брак не оцінено — немає випуску продукту",
            kind: NoticeKind::Warning,
            condition: "Брак продукту без планової собівартості, а у місяці немає випуску продукту, \
                        тож фактичну собівартість одиниці не визначити",
            norm: NPSBO16,
            fix: DEFECT_FIX,
        },
        /// A defect valued at the actual cost of a unit.
        DefectValuedAtActual = "production.defect_valued_at_actual" => NoticeSpec {
            label: "Брак оцінено за фактичною собівартістю одиниці",
            kind: NoticeKind::Info,
            condition: "Остаточний брак, виявлений у цеху, закриття довело до фактичної \
                        собівартості одиниці випуску місяця",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// The act withheld less than the damage at the actual cost.
        DefectRecoveryBelowDamage = "production.defect_recovery_below_damage" => NoticeSpec {
            label: "Утримано менше, ніж шкода за фактичною собівартістю",
            kind: NoticeKind::Warning,
            condition: "Закриття довело брак до фактичної собівартості, і шкода вийшла більшою, ніж \
                        утримано з винного за актом",
            norm: DAMAGE,
            fix: Fix::field(
                "production.defect_act",
                "recoveryAmount",
                "Якщо працівник відповідає за всю шкоду, збільште утримання в акті й закрийте місяць знову; за відповідальності в межах середнього заробітку різниця лишається витратами",
            ),
        },
        /// The act took off the loss more than the damage at the actual cost.
        DefectOverCompensated = "production.defect_over_compensated" => NoticeSpec {
            label: "Утримано більше, ніж шкода за фактичною собівартістю",
            kind: NoticeKind::Warning,
            condition: "Закриття довело брак до фактичної собівартості, і вона вийшла меншою, ніж \
                        відходи, утримання й претензії за актом: брак оцінено на рівні цих сум",
            norm: DAMAGE,
            fix: Fix::field(
                "production.defect_act",
                "recoveryAmount",
                "Зменште утримання новим розпорядженням на суму різниці; якщо утримання немає, перевірте претензію й оцінку відходів",
            ),
        },
        /// The act charged the liabilities on less than the materials of the actual cost.
        DefectVatBaseLow = "production.defect_vat_base_low" => NoticeSpec {
            label: "ПЗ з ПДВ на брак занижено проти фактичних матеріалів",
            kind: NoticeKind::Warning,
            condition: "Акт нарахував ПЗ від планових матеріалів, а за фактичною собівартістю \
                        матеріалів у браку більше",
            norm: PURCHASE_BASE,
            fix: Fix::field(
                "production.defect_act",
                "conditionalBase",
                "Зведену накладну ще не зареєстровано — впишіть фактичну базу в акт, переформуйте накладну останнім днем місяця й закрийте місяць знову; уже зареєстровано — складіть розрахунок коригування",
            ),
        },
        /// The act charged the liabilities on more than the materials of the actual cost.
        DefectVatBaseHigh = "production.defect_vat_base_high" => NoticeSpec {
            label: "ПЗ з ПДВ на брак завищено проти фактичних матеріалів",
            kind: NoticeKind::Info,
            condition: "Акт нарахував ПЗ від планових матеріалів, а за фактичною собівартістю \
                        матеріалів у браку менше",
            norm: PURCHASE_BASE,
            fix: Fix::field(
                "production.defect_act",
                "conditionalBase",
                "Щоб не переплатити, впишіть фактичну базу в акт і переформуйте зведену накладну; якщо її зареєстровано — складіть розрахунок коригування",
            ),
        },
        /// Direct costs without a product stay in the WIP.
        DirectUnassignedWip = "production.direct_unassigned_wip" => NoticeSpec {
            label: "Прямі витрати без продукту залишено в незавершеному виробництві",
            kind: NoticeKind::Warning,
            condition: "Підрозділ має прямі витрати без продукту, а в місяці немає випуску і \
                        витрат на конкретні продукти — бази розподілу",
            norm: NPSBO16,
            fix: Fix::document(
                "production.material_issue",
                "Вкажіть продукт у вимогах і нарахуваннях або проведіть звіт виробництва",
            ),
        },
        /// Overhead with no allocation base goes to the cost of sales.
        OverheadBaseZero = "production.overhead_base_zero" => NoticeSpec {
            label: "Загальновиробничі витрати без бази розподілу",
            kind: NoticeKind::Warning,
            condition: "Підрозділ у місяці не випускав продукції і не мав прямих витрат на продукти \
                        — база розподілу загальновиробничих витрат дорівнює нулю",
            norm: NPSBO16_CAPACITY,
            fix: Fix::document(
                "production.output",
                "Якщо виробництво було, проведіть звіти виробництва та вимоги з продуктами і перезакрийте місяць",
            ),
        },
        /// The normal capacity of a division is not set.
        NormalCapacityMissing = "production.normal_capacity_missing" => NoticeSpec {
            label: "Нормальну потужність підрозділу не задано",
            kind: NoticeKind::Warning,
            condition: "Підрозділ має постійні загальновиробничі витрати, а нормальну потужність \
                        не задано: їх розподілено повністю",
            norm: NPSBO16_CAPACITY,
            fix: SETUP_FIX,
        },
        /// A division that serves workshops closes no earlier than one of them.
        ServiceLevelOrder = "production.service_level_order" => NoticeSpec {
            label: "Підрозділ закривається пізніше за цех, який обслуговує",
            kind: NoticeKind::Error,
            condition: "Рівень закриття підрозділу з заповненою таблицею «Обслуговує цехи» не \
                        нижчий за рівень одного з цих цехів",
            norm: PROGRAM,
            fix: SETUP_FIX,
        },
        /// A served workshop stood idle and its base at the normal capacity is not entered.
        ServiceNormalBaseMissing = "production.service_normal_base_missing" => NoticeSpec {
            label: "Для цеху, що простояв, не задано базу при нормальній потужності",
            kind: NoticeKind::Warning,
            condition: "Цех, який обслуговує підрозділ, не має в місяці бази розподілу, а базу при \
                        нормальній потужності в налаштуванні підрозділу не вказано",
            norm: NPSBO16_CAPACITY,
            fix: SETUP_FIX,
        },
        /// The actual capacity counted in pieces of different products.
        CapacityMixedProducts = "production.capacity_mixed_products" => NoticeSpec {
            label: "Потужність пораховано в штуках різних виробів",
            kind: NoticeKind::Info,
            condition: "Вимірник потужності підрозділу — кількість випуску, а в місяці випущено \
                        кілька різних виробів чи послуг",
            norm: NPSBO16_CAPACITY,
            fix: SETUP_FIX,
        },
        /// The month's overhead has been allocated.
        OverheadAllocated = "production.overhead_allocated" => NoticeSpec {
            label: "Загальновиробничі витрати розподілено",
            kind: NoticeKind::Info,
            condition: "Закриття підрозділу розподілило загальновиробничі витрати місяця",
            norm: NPSBO16_CAPACITY,
            fix: Fix::Informational,
        },
        /// The closing checks found nothing to report.
        Ready = "production.production_ready" => NoticeSpec {
            label: "Виробничі документи місяця перевірено",
            kind: NoticeKind::Info,
            condition: "Перевірка виробничих документів місяця перед калькуляцією не знайшла \
                        зауважень",
            norm: PROGRAM,
            fix: Fix::Informational,
        },
        /// The final check of the production closed 91 and 24.
        Closed = "production.production_closed" => NoticeSpec {
            label: "Рахунки 91 і 24 закрито",
            kind: NoticeKind::Info,
            condition: "Підсумкова перевірка закриття виробництва: рахунки 91 і 24 закрито, \
                        правила цілісності виробництва місяця не порушено",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// The overhead allocation base is zero, so the output quantity is used instead.
        OverheadBaseFallback = "production.overhead_base_fallback" => NoticeSpec {
            label: "ЗВВ розподілено пропорційно кількості випуску",
            kind: NoticeKind::Info,
            condition: "База розподілу загальновиробничих витрат підрозділу (не кількість випуску) \
                        у місяці дорівнює нулю, а випуск є",
            norm: NoticeNorm::law("НП(С)БО 16 «Витрати»", "п. 15, 16"),
            fix: SETUP_FIX,
        },
        /// The normative rate without the normative fixed overhead or the normal capacity.
        OverheadNormMissing = "production.overhead_norm_missing" => NoticeSpec {
            label: "Немає нормативу для розподілу постійних ЗВВ",
            kind: NoticeKind::Warning,
            condition: "Облікова політика розподіляє постійні ЗВВ за нормативною ставкою, а в \
                        налаштуваннях підрозділу немає нормативних постійних ЗВВ або нормальної \
                        потужності: застосовано коефіцієнт потужності",
            norm: NPSBO16_CAPACITY,
            fix: Fix::field(
                "production.division_setup",
                "fixedOverheadNorm",
                "Задайте нормативні постійні ЗВВ і нормальну потужність підрозділу",
            ),
        },
        /// The WIP counted by the planned cost without a planned cost.
        WipPlanMissing = "production.wip_plan_missing" => NoticeSpec {
            label: "НЗВ не оцінено — немає планової собівартості",
            kind: NoticeKind::Warning,
            condition: "Підрозділ оцінює незавершене виробництво за плановою собівартістю, а для \
                        продукту з інвентаризації НЗВ немає планової собівартості на дату опису",
            norm: NPSBO16,
            fix: Fix::document(
                "production.planned_cost_setting",
                "Задайте планову собівартість продукту або змініть метод оцінки НЗВ підрозділу",
            ),
        },
        /// «Витрати матеріалів проти норм»: the work in progress is not known, the deviation is not
        /// shown.
        NormsWipUnknown = "production.norms_wip_unknown" => NoticeSpec {
            label: "Відхилення від норм не показано: немає опису незавершеного виробництва",
            kind: NoticeKind::Warning,
            condition: "Метод оцінки НЗВ підрозділу потребує інвентаризації, а опису на початок чи \
                        кінець періоду немає або після нього в підрозділі був рух: видача чи \
                        повернення матеріалів, випуск, брак, переміщення; на початок періоду є сальдо 23 за продуктом, а опису з кількістю \
                        немає; виробництво розпочато, а випуску й опису НЗВ немає",
            norm: COUNT_NORM,
            fix: Fix::document(
                "production.wip_count",
                "Проведіть «Інвентаризацію незавершеного виробництва» підрозділу на дату із \
                 зауваження і сформуйте звіт знову",
            ),
        },
        /// «Витрати матеріалів проти норм»: the materials of the products in progress are an
        /// assumption.
        NormsWipFull = "production.norms_wip_full" => NoticeSpec {
            label: "Матеріали виробів у роботі — за повною нормою",
            kind: NoticeKind::Info,
            condition: "На початок чи кінець періоду за описом НЗВ є вироби в роботі: ступеня \
                        готовності за матеріалами опис не має",
            norm: COUNT_NORM,
            fix: Fix::Informational,
        },
        /// «Витрати матеріалів проти норм»: an overuse of a division without a count.
        NormsWipNotCounted = "production.norms_wip_not_counted" => NoticeSpec {
            label: "Перевитрата може бути матеріалами виробів у роботі",
            kind: NoticeKind::Info,
            condition: "Списано більше за норму, а опису НЗВ підрозділу за місяць, на який припадає \
                        кінець періоду, немає",
            norm: COUNT_NORM,
            fix: COUNT_FIX,
        },
        /// The losses of a defect from the warehouse stay in the WIP: the product has no output.
        DefectWarehouseWip = "production.defect_warehouse_wip" => NoticeSpec {
            label: "Втрати від браку залишено в незавершеному виробництві",
            kind: NoticeKind::Info,
            condition: "Брак, виявлений на складі: у місяці підрозділ не випускав продукту, тож \
                        втрати в межах норм лишаються в незавершеному виробництві до випуску",
            norm: NPSBO16,
            fix: Fix::Informational,
        },
        /// A final defect valued at the actual cost with no actual costs.
        DefectNoCosts = "production.defect_no_costs" => NoticeSpec {
            label: "Брак оцінено нулем — немає фактичних витрат",
            kind: NoticeKind::Warning,
            condition: "Остаточний брак без планової собівартості оцінюється за фактичною \
                        собівартістю місяця, а фактичних витрат на продукт у місяці немає",
            norm: NPSBO16,
            fix: DEFECT_FIX,
        },
        /// «Звіт виробництва»: the specification of a product names another division.
        BomOtherDivision = "production.bom_other_division" => NoticeSpec {
            label: "Специфікацію передбачено для іншого підрозділу",
            kind: NoticeKind::Warning,
            condition: "Рядок випуску має специфікацію, підрозділ виготовлення якої не той, що в \
                        звіті виробництва",
            norm: NoticeNorm::Program {
                reason: "Списання матеріалів за специфікацією й собівартість випуску рахуються за \
                         підрозділом звіту: специфікація іншого цеху може дати не ті матеріали",
            },
            fix: Fix::field(
                "production.output",
                "division",
                "Перевірте підрозділ звіту або оберіть специфікацію цього підрозділу",
            ),
        },
        /// «Налаштування виробничого підрозділу» without the normal capacity.
        SetupCapacityMissing = "production.setup_normal_capacity_missing" => NoticeSpec {
            label: "У налаштуваннях підрозділу не задано нормальну потужність",
            kind: NoticeKind::Warning,
            condition: "Налаштування виробничого підрозділу без нормальної потужності (порожня \
                        або нульова)",
            norm: NPSBO16_CAPACITY,
            fix: Fix::field(
                "production.division_setup",
                "normalCapacity",
                "Задайте нормальну потужність підрозділу",
            ),
        },
        /// «Налаштування виробничого підрозділу» without the normative fixed overhead.
        SetupOverheadNormMissing = "production.setup_fixed_overhead_norm_missing" => NoticeSpec {
            label: "Не задано нормативні постійні ЗВВ",
            kind: NoticeKind::Warning,
            condition: "Облікова політика розподіляє постійні ЗВВ за нормативною ставкою, а в \
                        налаштуваннях підрозділу нормативних постійних ЗВВ на місяць немає",
            norm: NPSBO16_CAPACITY,
            fix: Fix::field(
                "production.division_setup",
                "fixedOverheadNorm",
                "Задайте нормативні постійні ЗВВ на місяць",
            ),
        },
        /// «Акт про брак»: a final defect above the norms without the liabilities.
        DefectAboveNormNoVat = "production.defect_above_norm_no_vat" => NoticeSpec {
            label: "Брак понад норми без податкових зобов'язань",
            kind: NoticeKind::Warning,
            condition: "Остаточний брак понад норми, виявлений у цеху чи на складі, у платника ПДВ, \
                        а позначку «Нараховувати ПЗ з ПДВ» знято",
            norm: NoticeNorm::Reading,
            fix: CONDITIONAL_FIX,
        },
        /// «Акт про брак»: a product returned by the customer as a defect without the liabilities.
        DefectCustomerNoVat = "production.defect_customer_return_no_vat" => NoticeSpec {
            label: "Брак, повернутий покупцем, без податкових зобов'язань",
            kind: NoticeKind::Warning,
            condition: "Акт про брак продукції, повернутої покупцем, у платника ПДВ, а позначку \
                        «Нараховувати ПЗ з ПДВ» знято",
            norm: NoticeNorm::law("ПКУ", "пп. «г» п. 198.5"),
            fix: CONDITIONAL_FIX,
        },
        /// «Акт про брак»: the liabilities of a defect whose materials nothing tells: neither the
        /// planned cost of the product nor the materials issued by its specification.
        DefectVatNoPlanned = "production.defect_vat_no_planned_cost" => NoticeSpec {
            label: "ПЗ з браку не нараховано — вартість матеріалів невідома",
            kind: NoticeKind::Warning,
            condition: "Акт про брак з позначкою «Нараховувати ПЗ з ПДВ», а продукт не має \
                        планової собівартості на дату акта і програма не знає вартості матеріалів \
                        за його специфікацією",
            norm: NoticeNorm::law("ПКУ", "п. 189.1, 198.5"),
            fix: Fix::document(
                "production.planned_cost_setting",
                "Складіть специфікацію і проведіть вимоги на її матеріали, або задайте планову собівартість продукту документом «Встановлення планової собівартості», і перепроведіть акт. Або впишіть суму в поле «База ПЗ з ПДВ»",
            ),
        },
        /// A lost product: its own semi-finished products are in the base whole.
        LossSemisWhole = "production.loss_semis_whole" => NoticeSpec {
            label: "Напівфабрикати в базі ПЗ узято цілою статтею",
            kind: NoticeKind::Warning,
            condition: "ПЗ з ПДВ на брак чи нестачу НЗВ рахуються за плановою калькуляцією, у ній є \
                        стаття «Напівфабрикати власного виробництва», а специфікація не називає \
                        напівфабрикатів з плановою собівартістю",
            norm: NoticeNorm::law("ПКУ", "п. 189.1, 198.5"),
            fix: Fix::catalog(
                "production.bom",
                "Складіть специфікацію продукту з його напівфабрикатами і перепроведіть документ, або впишіть суму в поле «База ПЗ з ПДВ»",
            ),
        },
        /// A lost product: the base is that of the planned cost.
        LossBaseByPlan = "production.loss_base_by_plan" => NoticeSpec {
            label: "База ПЗ на брак чи нестачу — за плановою калькуляцією",
            kind: NoticeKind::Info,
            condition: "ПЗ з ПДВ на брак чи нестачу НЗВ нараховано, а матеріалів, витрачених на \
                        випуск продукту, в обліку ще немає: куплене без ПДВ не відокремлено",
            norm: NoticeNorm::law("ПКУ", "п. 189.1, 198.5"),
            fix: Fix::method(
                "doc.post",
                "Проведіть вимоги й випуск продукту і перепроведіть документ, або впишіть суму в поле «База ПЗ з ПДВ»",
            ),
        },
        /// A lost product: materials bought at a reduced rate are in the base.
        LossReducedRate = "production.loss_reduced_rate" => NoticeSpec {
            label: "ПЗ на брак чи нестачу за зниженою ставкою",
            kind: NoticeKind::Warning,
            condition: "У базі ПЗ з ПДВ на брак чи нестачу НЗВ є матеріали, куплені за ставкою 7 \
                        або 14 %",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "production.defect_act",
                "conditionalSupply",
                "Якщо керуєтеся роз'ясненням ДПС, зніміть позначку «Нараховувати ПЗ з ПДВ» і нарахуйте ПЗ за основною ставкою самі",
            ),
        },
        /// «Накладна-вимога»: a material used above the norms, for a VAT payer. Any reason may have
        /// spoiled it: an operator's error and a breach of the technology no less than a defect.
        AboveNormMaterialVat = "production.above_norm_material_vat" => NoticeSpec {
            label: "Матеріал витрачено понад норму — перевірте ПЗ з ПДВ",
            kind: NoticeKind::Warning,
            condition: "Рядок накладної-вимоги платника ПДВ має позначку «понад норму» з будь-якою \
                        причиною",
            norm: NoticeNorm::law("ПКУ", "п. 189.1, пп. «г» п. 198.5"),
            fix: Fix::field(
                "production.material_issue",
                "materials.aboveNormReason",
                "Якщо матеріал придбано з податковим кредитом, він зіпсований чи втрачений і це не господарська діяльність, нарахуйте ПЗ зведеною податковою накладною типу 13",
            ),
        },
        /// «Інвентаризація НЗВ» dated before the end of the month.
        WipCountEarly = "production.wip_count_early_date" => NoticeSpec {
            label: "Інвентаризацію НЗВ складено не на кінець місяця",
            kind: NoticeKind::Warning,
            condition: "Дата інвентаризації незавершеного виробництва — раніше 25 числа місяця",
            norm: NoticeNorm::Program {
                reason: "Закриття бере останній опис підрозділу в місяці, а витрати після дати \
                         опису його не змінюють: опис середини місяця не відповідає НЗВ на кінець",
            },
            fix: Fix::document(
                "production.wip_count",
                "Складіть інвентаризацію НЗВ на кінець місяця",
            ),
        },
        /// «Інвентаризація НЗВ»: a shortage without the liabilities flag.
        WipShortageNoVat = "production.wip_shortage_no_vat" => NoticeSpec {
            label: "Нестача НЗВ без податкових зобов'язань",
            kind: NoticeKind::Warning,
            condition: "Інвентаризація НЗВ платника ПДВ має нестачу, а позначку «Нараховувати ПЗ \
                        з ПДВ на нестачу» знято",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "production.wip_count",
                "conditionalSupply",
                "Поставте позначку «Нараховувати ПЗ з ПДВ на нестачу», якщо причину нестачі не підтверджено документами",
            ),
        },
        /// The policy: the default division is an auxiliary one.
        DefaultDivisionAuxiliary = "production.default_division_auxiliary" => NoticeSpec {
            label: "Типовий підрозділ — допоміжний",
            kind: NoticeKind::Warning,
            condition: "Типовий підрозділ облікової політики виробництва — допоміжний підрозділ",
            norm: NoticeNorm::Program {
                reason: "Проводки без підрозділу — витрати основного виробництва: віднесені на \
                         допоміжний підрозділ, вони стануть витратами допоміжного виробництва",
            },
            fix: Fix::policy(
                "production.defaultDivision",
                "Оберіть основний підрозділ типовим",
            ),
        },
    }
}
