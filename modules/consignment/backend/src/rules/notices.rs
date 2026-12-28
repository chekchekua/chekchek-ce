//! The catalogue of the `consignment` module's notices (the frame is `module_sdk_ledger::notice`),
//! registered by [`super::register`]: the remarks of the closing step `consignment.checks` and the
//! warnings of «Списання запасів у комісіонера (переробника)».

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};
use module_sdk_ledger::settlements::Side;

/// The fix for an overdue report: the report of the agent (or a return).
const STOCK_REPORT: Fix = Fix::document(
    "consignment.report",
    "Отримайте звіт контрагента й зареєструйте його документом «Звіт комісіонера» чи «Надходження з переробки» або оформіть повернення",
);

module_sdk_ledger::notices! {
    /// Notices of the `consignment` module.
    pub enum ConsignmentNotice {
        /// The month ends with stock at a commission agent or a processor: how much, by contract.
        AgentStockRemains = "consignment.agent_stock_remains" => NoticeSpec {
            label: "На кінець місяця є запаси в комісіонера чи переробника",
            kind: NoticeKind::Info,
            condition: "На останній день місяця за регістром запасів у контрагентів є ненульовий \
                        залишок за контрагентом і договором",
            norm: NoticeNorm::Program {
                reason: "Запаси в контрагентів лишаються активом організації (субрахунок 283 чи \
                         206): бухгалтер бачить, що й за яким договором ще не повернуто й не звітовано",
            },
            fix: Fix::Informational,
        },
        /// The agent's reporting term (the days in the contract) passed before the end of the month
        /// for the oldest stock held by the agent.
        AgentReportOverdue = "consignment.agent_report_overdue" => NoticeSpec {
            label: "Минув строк звіту комісіонера чи переробника",
            kind: NoticeKind::Warning,
            condition: "У договорі задано строк звіту, запаси передано контрагентові раніше, ніж \
                        за цей строк до кінця місяця, і на кінець місяця вони ще в нього",
            norm: NoticeNorm::law("Цивільний кодекс України", "ч. 1 ст. 1022, ч. 1 ст. 840"),
            fix: STOCK_REPORT,
        },
        /// A write-off of the stock at an agent without the report (act) of the counterparty: the
        /// primary document of the entry (ч. 2 ст. 9 Закону № 996-XIV).
        WriteoffWithoutCounterpartyAct = "consignment.writeoff_without_counterparty_act" => NoticeSpec {
            label: "Не вказано звіт (акт) контрагента про нестачу",
            kind: NoticeKind::Warning,
            condition: "У списанні запасів у комісіонера чи переробника є рядки, а номер чи дату \
                        звіту (акта) контрагента не заповнено",
            norm: NoticeNorm::law("Закон № 996-XIV", "ч. 2 ст. 9"),
            fix: Fix::field(
                "consignment.agent_stock_writeoff",
                "counterpartyActNumber",
                "Вкажіть номер і дату звіту (акта) контрагента про нестачу",
            ),
        },
        /// A shortage of raw material at a processor without the compensating liabilities flag: the
        /// program sets the flag, and the accountant took it off.
        ShortageVatUnmarked = "consignment.shortage_vat_unmarked" => NoticeSpec {
            label: "Нестачу в переробника списано без податкових зобов'язань з ПДВ за п. 198.5 ПКУ",
            kind: NoticeKind::Warning,
            condition: "Платник ПДВ списує нестачу запасів у переробника, а позначку «Нараховувати \
                        ПЗ з ПДВ» знято",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "consignment.agent_stock_writeoff",
                "conditionalSupply",
                "Поставте позначку «Нараховувати ПЗ з ПДВ», якщо ПДВ за цією сировиною включали до податкового кредиту",
            ),
        },
        /// An entrepreneur on the single tax, a commission agent, takes its fee from the proceeds.
        FeeWithheldOnSingleTax = "consignment.fee_withheld_on_single_tax" => NoticeSpec {
            label: "ФОП на єдиному податку утримує винагороду з коштів комітента",
            kind: NoticeKind::Warning,
            condition: "У «Звіті комітентові» ФОП — платника єдиного податку є винагорода, а \
                        позначки «Винагорода окремим платежем» немає",
            norm: NoticeNorm::law("ПКУ", "п. 291.6, пп. 3 п. 293.4, пп. 298.2.3"),
            fix: Fix::field(
                "consignment.committent_report",
                "feePaidSeparately",
                "Безпечніше перерахувати комітентові всю виручку й отримати винагороду окремим платежем: поставте позначку «Винагорода окремим платежем». Якщо утримуєте, закріпіть це умовою договору комісії",
            ),
        },
        /// Goods of a committent are sold and the month ends without a report to it.
        CommittentNotReported = "consignment.committent_not_reported" => NoticeSpec {
            label: "Продані товари комітента не показано у звіті",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця є товари комітента, продані документом «Продаж товарів \
                        комітента», яких немає в жодному «Звіті комітентові»",
            norm: NoticeNorm::law("Цивільний кодекс України", "ч. 1 ст. 1022"),
            fix: Fix::document(
                "consignment.committent_report",
                "Складіть «Звіт комітентові» («Заповнити проданим без звіту»): він нарахує винагороду",
            ),
        },
        /// The VAT credit of a committent's goods does not agree with the goods left unsold.
        CommittentVatDiffers = "consignment.committent_vat_differs" => NoticeSpec {
            label: "ПДВ непроданих товарів комітента не збігається з рахунком 644",
            kind: NoticeKind::Warning,
            condition: "Комітент і організація — платники ПДВ, а кредитове сальдо 644 за договором \
                        на кінець місяця відрізняється від ПДВ у вартості товарів на 024 на 1 грн і \
                        більше",
            norm: NoticeNorm::law("ПКУ", "пп. 14.1.191 «е», п. 192.1, 198.6"),
            fix: Fix::document_with(
                Cap::TaxInvoice(Side::Supplier).code(),
                "Внесіть зареєстровану податкову накладну комітента на передані товари чи його розрахунок коригування",
            ),
        },
        /// A processor's report uses more raw materials of the customer than the norm of the
        /// contract.
        TollingOverNorm = "consignment.tolling_over_norm" => NoticeSpec {
            label: "Сировини замовника використано більше за норму",
            kind: NoticeKind::Warning,
            condition: "У «Звіті переробника» в рядку сировини заповнено «За нормою», а \
                        «Використано» більше за неї",
            norm: NoticeNorm::law("Цивільний кодекс України", "ч. 1, 2 ст. 840"),
            fix: Fix::document(
                "consignment.tolling_report",
                "Звірте використану кількість; якщо перевитрата справжня, узгодьте її із замовником",
            ),
        },
    }
}
