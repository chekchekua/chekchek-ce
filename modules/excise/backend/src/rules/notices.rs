//! The notices of the module `excise` (the framework is `module_sdk_ledger::notice`). None refuses
//! anything: what keeps the report from being ready is a table of the report, not a notice.

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

module_sdk_ledger::notices! {
    /// The notices of the module `excise`.
    pub enum ExciseNotice {
        /// An item of the listed codes has no kind of product.
        ItemWithoutKind = "excise.item_without_kind" => NoticeSpec {
            label: "Товар без виду продукції для звіту № 1-ОП",
            kind: NoticeKind::Warning,
            condition: "Код УКТ ЗЕД товару — з переліку підакцизної продукції, вид продукції не вибрано, а в базі є організація з ліцензією на оптову торгівлю",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Коди, одиниці виміру та види продукції"),
            fix: Fix::field("item", "exciseKind", "Виберіть у картці товару вид продукції для звіту № 1-ОП"),
        },
        /// The capacity in the name of the goods is not the one on the card.
        CapacityDiffersFromName = "excise.capacity_differs_from_name" => NoticeSpec {
            label: "Місткість у назві товару не така, як у картці",
            kind: NoticeKind::Warning,
            condition: "У назві товару є місткість (наприклад, «0,7 л»), а в полі «Місткість одиниці, л» — інше число",
            norm: NoticeNorm::Program {
                reason: "Від місткості залежить кожна клітинка звіту, а найчастіша помилка картки — місткість сусідньої пляшки",
            },
            fix: Fix::field("item", "exciseLitres", "Перевірте місткість: якщо товар ведете ящиками, у полі має бути місткість усього ящика"),
        },
        /// The card of an item of a filed report now measures it differently.
        MeasureOfFiledReportChanged = "excise.measure_of_filed_report_changed" => NoticeSpec {
            label: "Змінено вид або місткість товару з поданого звіту",
            kind: NoticeKind::Warning,
            condition: "У картці товару змінено вид продукції, місткість, кількість штук або масу, а товар уже є в поданому звіті № 1-ОП",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. II"),
            fix: Fix::document("excise.turnover_report", "Подайте уточнений звіт за ці місяці або поверніть попереднє значення й створіть для іншої пляшки чи пачки нову картку"),
        },
        /// A month without goods is reported too.
        EmptyReport = "excise.empty_report" => NoticeSpec {
            label: "У звіті № 1-ОП немає операцій і залишків",
            kind: NoticeKind::Info,
            condition: "За місяць немає ні руху, ні залишків підакцизних товарів на оптових складах",
            norm: NoticeNorm::law("Закон № 3817-IX", "ч. 3 ст. 72"),
            fix: Fix::document("excise.turnover_report", "Проведіть і подайте порожній звіт або перевірте, чи вибрано вид продукції в картках товарів"),
        },
        /// Графа 4 (the balance reported before) is not the balance of the warehouses.
        OpeningDiffersFromStock = "excise.opening_differs_from_stock" => NoticeSpec {
            label: "Залишок на початок не такий, як на складах",
            kind: NoticeKind::Warning,
            condition: "Графа 13 попереднього звіту не дорівнює залишку оптових складів на початок місяця",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. III"),
            fix: Fix::document("excise.turnover_report", "Якщо документи попереднього місяця змінено після подання, подайте за нього уточнений звіт"),
        },
        /// Графа 13 by the formula is not the balance of the warehouses.
        ClosingDiffersFromStock = "excise.closing_differs_from_stock" => NoticeSpec {
            label: "Залишок на кінець не такий, як на складах",
            kind: NoticeKind::Warning,
            condition: "Залишок за формулою звіту не дорівнює залишку оптових складів на останній день місяця",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. I п. 5, розд. III"),
            fix: Fix::field("excise.turnover_report", "corrections.corrected", "Перевірте запропоноване виправлення клітинки й підтвердьте його або введіть своє з поясненням"),
        },
        /// The sum of section II is not the cell of section I.
        PartiesDifferFromTurnover = "excise.parties_differ_from_turnover" => NoticeSpec {
            label: "Розділ II не сходиться з розділом I",
            kind: NoticeKind::Warning,
            condition: "Сума обсягів розділу II за видом продукції і графою не дорівнює клітинці розділу I",
            norm: NoticeNorm::Program {
                reason: "Обсяг кожного контрагента й клітинку розділу I округлюють окремо, а виправлення клітинки не змінює розділу II. Чи вимагає електронна форма рівності, порядок не каже, тож чисел програма не змінює",
            },
            fix: Fix::document("excise.turnover_report", "Порівняйте обидва числа з накладними, перш ніж подавати звіт"),
        },
        /// Goods crossed the border and графа 14 names no customs regime.
        CustomsRegimeMissing = "excise.customs_regime_missing" => NoticeSpec {
            label: "Не вказано митний режим",
            kind: NoticeKind::Warning,
            condition: "Графа 5.1, 8.4 чи 11 або повернення нерезидентові у графі 7 більші за нуль, а бухгалтер не написав примітки у графі 14",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. III п. 12"),
            fix: Fix::field("excise.turnover_report", "turnover.rowNote", "Впишіть у примітку митний режим для кожної з цих граф"),
        },
        /// Goods that were not sold wholesale, only passed to the own shops, are in the report.
        GoodsOfOwnShops = "excise.goods_of_own_shops" => NoticeSpec {
            label: "У звіті є товар лише для власних магазинів",
            kind: NoticeKind::Warning,
            condition: "Вид продукції в цьому місяці передано у власні магазини, а оптом не продано",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. III п. 8"),
            fix: Fix::document("excise.turnover_report", "Якщо сумніваєтесь, чи показувати такий товар, отримайте індивідуальну податкову консультацію"),
        },
        /// Section II names the organization itself as the side of its shops.
        OwnShopsAmongParties = "excise.own_shops_among_parties" => NoticeSpec {
            label: "У розділі II показано власні магазини",
            kind: NoticeKind::Warning,
            condition: "У розділі II звіту є рядки товару, переданого у власні магазини або повернутого з них",
            norm: NoticeNorm::law("Наказ Мінфіну № 641", "Порядок, розд. IV"),
            fix: Fix::document("excise.turnover_report", "Якщо сумніваєтесь, чи показувати ці рядки, отримайте індивідуальну податкову консультацію"),
        },
        /// Tobacco goods were sold wholesale to a buyer without a licence.
        TobaccoWithoutLicence = "excise.tobacco_without_licence" => NoticeSpec {
            label: "Тютюнові вироби продано покупцеві без ліцензії",
            kind: NoticeKind::Warning,
            condition: "У графі 8.3 є тютюнові вироби, продані покупцеві, у картці якого вказано, що ліцензії немає",
            norm: NoticeNorm::law("Закон № 3817-IX", "ст. 1, 41"),
            fix: Fix::field("counterparty", "exciseLicence", "Перевірте в картці покупця, чи справді він не має ліцензії"),
        },
        /// A surplus of excisable goods was found on a wholesale warehouse.
        SurplusOnWarehouse = "excise.surplus_on_warehouse" => NoticeSpec {
            label: "Лишки підакцизного товару на оптовому складі",
            kind: NoticeKind::Warning,
            condition: "За місяць на оптовому складі оприбутковано лишки підакцизної продукції",
            norm: NoticeNorm::law("Закон № 3817-IX", "п. 27 ч. 2 ст. 46"),
            fix: Fix::document("excise.turnover_report", "З'ясуйте причину лишків: незаписане надходження чи повернення проведіть тим місяцем, коли товар прийшов"),
        },
        /// The number a correction was confirmed on has changed.
        CorrectionBasisChanged = "excise.correction_basis_changed" => NoticeSpec {
            label: "Змінилося число, яке ви виправляли",
            kind: NoticeKind::Warning,
            condition: "Після підтвердження виправлення клітинки документи змінили, і програма рахує інше число",
            norm: NoticeNorm::Program {
                reason: "Виправлення бухгалтера програма не стирає, тож має сказати, коли воно більше не відповідає документам",
            },
            fix: Fix::field("excise.turnover_report", "corrections.corrected", "Перевірте виправлення: лишіть його, змініть або видаліть"),
        },
        /// The documents of the month were changed after the report was made.
        BooksChanged = "excise.books_changed" => NoticeSpec {
            label: "Документи змінено після складання звіту № 1-ОП",
            kind: NoticeKind::Warning,
            condition: "Останній проведений звіт за місяць відрізняється від того, що дають документи зараз",
            norm: NoticeNorm::law("Закон № 3817-IX", "ст. 72, 73"),
            fix: Fix::document("excise.turnover_report", "Неподаний звіт заповніть і проведіть знову, а за поданий подайте уточнений"),
        },
    }
}
