//! The module's predefined expense and income items: typed constants resolved by the item's stable
//! code and seeded by [`crate::setup::seed`]. The core's items (`ExpenseItem::SHORTAGE`,
//! `IncomeItem::LOSS_RECOVERY`…) are constants of the core.

use module_sdk_ledger::core_catalogs::{IncomeItem, Predefined, Term};
use module_sdk_ledger::kinds::ExpenseItem;

/// «Матеріали, передані у виробництво» (23) — the reason «Передача у виробництво».
pub const PRODUCTION_MATERIALS: Predefined<ExpenseItem> = Predefined::new("production_materials");
/// «Матеріали на загальновиробничі потреби» (91) — the reason «Загальновиробничі потреби».
pub const OVERHEAD_MATERIALS: Predefined<ExpenseItem> = Predefined::new("overhead_materials");
/// «Гарантійний ремонт» (93) — the reason «Гарантійний ремонт» when no provision covers it
/// (НП(С)БО 16 п. 19).
pub const WARRANTY_REPAIR: Predefined<ExpenseItem> = Predefined::new("warranty_repair");
/// «Втрати внаслідок воєнних дій» (947) — the reason «Знищення (руйнування) внаслідок бойових
/// дій» (п. 32-1 підрозд. 2 розд. XX ПКУ, абз. 2).
pub const MARTIAL_LOSS: Predefined<ExpenseItem> = Predefined::new("martial_loss");
/// «Безоплатна передача для потреб оборони» (949): for the reason «Безоплатна передача для потреб
/// оборони» of «Списання товарів» and for a Defence Forces recipient in «Безоплатна передача
/// запасів» (п. 32-1 підрозд. 2 розд. XX ПКУ, абз. 4).
pub const DEFENSE_TRANSFER: Predefined<ExpenseItem> = Predefined::new("defense_transfer");
/// «Безоплатна передача запасів» (949): for the document «Безоплатна передача запасів» (дарування,
/// благодійна допомога; a supply under пп. 14.1.191 ПКУ).
pub const FREE_TRANSFER: Predefined<ExpenseItem> = Predefined::new("free_transfer");
/// «Безоплатна передача товарів для стимулювання збуту» (93) — bonus goods of «Безоплатна
/// передача запасів» with the purpose «Стимулювання збуту» (НП(С)БО 16 п. 19).
pub const SALES_PROMOTION: Predefined<ExpenseItem> = Predefined::new("sales_promotion");
/// «Безоплатно отримані запаси» (718) — the income of «Безоплатне отримання запасів» (НП(С)БО 9
/// п. 12; Інструкція № 291, субрах. 718).
pub const FREE_RECEIPT: Predefined<IncomeItem> = Predefined::new("free_receipt");
/// «ПДВ повернених безоплатно переданих запасів» (719): the decrease of the liabilities of a free
/// transfer of an earlier year when its goods come back.
pub const RETURNED_FREE_TRANSFER_VAT: Predefined<IncomeItem> =
    Predefined::new("returned_free_transfer_vat");
/// «Повернення безоплатно отриманих запасів» (949): the cost of the returned goods above the income
/// of their receipt, or the whole cost for a receipt of an earlier year.
pub const FREE_RECEIPT_RETURN: Predefined<ExpenseItem> = Predefined::new("free_receipt_return");
/// «Уцінка запасів нижче собівартості» (946) — the write-down to net realisable value (the
/// predefined item of the core).
pub const INVENTORY_WRITEDOWN: Predefined<ExpenseItem> = ExpenseItem::INVENTORY_WRITEDOWN;
/// «Відновлення вартості запасів у межах попередньої уцінки» (719) — the restoration of
/// a write-down.
pub const NRV_RESTORATION: Predefined<IncomeItem> = Predefined::new("nrv_restoration");
/// «Поточні» terms of provisions (the catalog `term` of the core): the term of a write-off to
/// 473 / 474 without one.
pub const CURRENT_TERM: Predefined<Term> = Predefined::new("current");
