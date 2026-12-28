//! The signal «Від'ємні залишки» that the module adds to «Потребує уваги» on the «Склад» page.
//!
//! It counts the items with a negative balance in the warehouses today
//! ([`crate::queries::negative_stock`], the same rule as the filter «Лише від'ємні залишки» of
//! «Залишки товарів», which the tile opens). Such a balance is possible only in an organization
//! whose accounting policy allows negative stock: otherwise the register `stock` rejects the
//! document (`engine.batch_nonnegative`, `unless_policy("allowNegativeStock")`) and the count is
//! always zero. So the signal is not shown to such an organization at all (the derived profile flag
//! `negativeStockAllowed`: some version of the policy allows it).
//!
//! The tone is `WARNING` if the balance went negative in the current month: the receipt can still
//! be entered with a date not later than the issue. It is `ERROR` if the position was also negative
//! at the end of the month before: that month has passed with a negative balance on its books. The
//! month is the boundary because the books are closed by months, not because of a norm: Закон
//! № 996-XIV ст. 9 ч. 1, ч. 5 say only that a negative balance means a receipt not reflected or an
//! issue too large, and its reporting period is a year or a quarter (ст. 13). Whether a passed month
//! is «overdue» or «needs an action» is decided by the scale, not by the law. No amount is shown,
//! because how to value a shortage under negative balances is an open question. The signal only
//! reads.

use module_sdk_ledger::Visibility;
use module_sdk_ledger::access::Perm;
use module_sdk_ledger::closing::Severity;
use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::review::{
    ReviewCtx, SignalMeta, SignalScope, SignalSource, SignalValue, target,
};
use module_sdk_ledger::sections::Section;
use module_sdk_ledger::typed::TypedRow;
use serde_json::json;

use crate::queries::negative_stock::{NegativePosition, negative_positions};
use crate::reports::STOCK_BALANCE;

/// The code of the signal.
pub const NEGATIVE_STOCK: &str = "inventory.negative_stock";

/// «Від'ємні залишки» (Ск-1).
struct NegativeStock;

impl SignalSource for NegativeStock {
    fn meta(&self) -> SignalMeta {
        const SUBJECTS: &[Perm] = &[Perm::report(STOCK_BALANCE)];
        SignalMeta::new(
            NEGATIVE_STOCK,
            "Від'ємні залишки",
            "Номенклатура на складах з від'ємним залишком на сьогодні — облікова політика \
             дозволяє від'ємні залишки. Вибуло більше, ніж надійшло: надходження ще не введено \
             або кількість у документі вибуття завелика. Якщо залишок був від'ємним і на кінець \
             минулого місяця, той місяць уже минув з від'ємним залишком в обліку",
            SUBJECTS,
        )
        // 20: after «Непроведені документи» (10) of the core, before the waybills of `fuel` (50)
        .place(Section::Inventory, 20)
        .visible(Visibility::flag(
            module_sdk_ledger::ProfileFlag::NegativeStockAllowed,
        ))
        .today()
    }

    fn count(&self, ctx: &ReviewCtx<'_>, scope: &SignalScope) -> Result<SignalValue> {
        let read = ctx.read();
        let mut now = negative_positions(&read, &scope.org, scope.today)?;
        let names = read.names();
        let name_of = |p: &NegativePosition| {
            (
                names.opt(p.item.map(|i| i.to_string()).as_deref()),
                names.opt(p.warehouse.map(|w| w.to_string()).as_deref()),
            )
        };
        now.sort_by_cached_key(|p| {
            let (item, warehouse) = name_of(p);
            (
                module_sdk_ledger::catalog::uk_sort_key(&item),
                module_sdk_ledger::catalog::uk_sort_key(&warehouse),
            )
        });
        // The end of the month before today: the position negative then too has passed a month.
        let month_end = Period::of(scope.today).prev().last_day();
        let then = negative_positions(&read, &scope.org, month_end)?;
        let carried = now
            .iter()
            .filter(|p| then.iter().any(|t| t.key() == p.key()))
            .count();
        // saturate: a count beyond u32 is shown as its maximum
        let count = u32::try_from(now.len()).unwrap_or(u32::MAX);
        let text = match now.first() {
            None => String::new(),
            Some(first) => {
                let (item, warehouse) = name_of(first);
                let mut t = format!(
                    "«{item}» на складі «{warehouse}»: {} {}",
                    format::qty(first.qty),
                    unit_of(&read, first)?
                );
                if now.len() > 1 {
                    t.push_str(&format!(" та ще {}", now.len() - 1));
                }
                if carried > 0 {
                    t.push_str(&format!(
                        "; від'ємних і на {} — {carried}",
                        module_sdk_ledger::kernel::format_date_ua(month_end)
                    ));
                }
                t
            }
        };
        let severity = if carried > 0 {
            Severity::Error
        } else {
            Severity::Warning
        };
        Ok(SignalValue::new(
            count,
            text,
            severity,
            target::formed_report(
                STOCK_BALANCE,
                vec![
                    ("date".to_string(), json!(scope.today)),
                    ("negativeOnly".to_string(), json!(true)),
                ],
            ),
        ))
    }
}

/// The unit of a position's item («кг»), or «од.» if it has none.
fn unit_of(ctx: &ReadCtx<'_>, p: &NegativePosition) -> Result<String> {
    if let Some(item) = p.item
        && let Some(it) = ctx.catalog_item_opt(&item.id())?
        && let Some(unit) = it.data.read(ItemData::F.unit)?
    {
        let name = ctx.repr(&unit.id().to_string())?;
        if !name.trim().is_empty() {
            return Ok(name);
        }
    }
    Ok("од.".to_string())
}

/// Registers the signal.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.signals(NegativeStock);
}
