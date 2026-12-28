//! The warnings of a Z-report whose goods sold without VAT charge no liabilities of п. 198.5 ПКУ,
//! though they may have been bought with it.

use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldSet;
use module_sdk_ledger::vat::VatRates;

use crate::documents::common::store_for_recalc;
use crate::documents::retail_sales_report::lines::read_lines;
use crate::documents::retail_sales_report::meta::{ZReportHeader, ZReportTables};
use crate::documents::retail_sales_report::posting::contract_of;
use crate::documents::retail_sales_report::untaxed_goods::{UntaxedGoods, UntaxedKey};
use crate::documents::store_parts::is_untaxed;
use crate::rules::notices::RetailNotice;

/// The goods sold without VAT that charge no liabilities now: they wait for the tax invoice of the
/// supplier, or the store does not know what it bought them for. It replays the movements of the
/// store, so this is a posting warning, not a form warning.
pub(in crate::documents::retail_sales_report) fn untaxed_sales_warnings(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let header = ZReportHeader::read(&doc.header)?;
    let Some(store) = store_for_recalc(ctx, doc, Some(header.store.store))? else {
        return Ok(Vec::new());
    };
    if !store.at_sale_prices || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(Vec::new());
    }
    let lines = read_lines(ctx, doc, &VatRates::on(ctx, doc.date)?)?;
    if !lines.iter().any(is_untaxed) {
        return Ok(Vec::new());
    }

    let mut goods = UntaxedGoods::new(ctx, doc, store.warehouse, contract_of(ctx, doc, &header)?)?;
    let costs = if store.item_accounting {
        goods.costs(&lines)?
    } else {
        Default::default()
    };
    let (mut waiting, mut before_credit, mut unknown) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines.iter().filter(|line| is_untaxed(line)) {
        let Some(item) = line.item else {
            unknown.push(line.name.as_str());
            continue;
        };
        let key = UntaxedKey {
            day: line.day,
            item,
            rate: line.rate,
        };
        match costs.get(&key) {
            Some(cost) => {
                if cost.waits {
                    waiting.push(line.name.as_str());
                }
                if cost.before_credit {
                    before_credit.push(line.name.as_str());
                }
                if cost.unknown {
                    unknown.push(line.name.as_str());
                }
            }
            None if !store.item_accounting && goods.charged_rate(&key)?.is_some() => {
                unknown.push(line.name.as_str());
            }
            None => {}
        }
    }

    let mut out = Vec::new();
    if let Some(names) = listed(waiting) {
        out.push(on_goods(
            RetailNotice::UntaxedSaleCreditPending,
            format!(
                "Товар продано без ПДВ, а вхідної ПН на його придбання з ПДВ ще немає: {names}. ПЗ за п. 198.5 ПКУ програма нарахує в періоді, коли ПН зареєстровано (облікова політика «ПЗ за п. 198.5 ПКУ до реєстрації ПН»; так само ЗІР 101.06 № 41102). Буква абз. 9 п. 198.5 називає дату використання — перевірка може донарахувати ПЗ за цей місяць. Коли ПН внесено — перепроведіть Z-звіт, а якщо його місяць уже закрито — нарахуйте ПЗ ручною операцією"
            ),
        ));
    }
    if let Some(names) = listed(before_credit) {
        out.push(on_goods(
            RetailNotice::UntaxedSaleCreditPending,
            format!(
                "Товар продано без ПДВ, а вхідної ПН на його придбання з ПДВ у цьому періоді немає: {names}. ПЗ за п. 198.5 ПКУ нараховано датою продажу за буквою абз. 9 пункту (облікова політика «ПЗ за п. 198.5 ПКУ до реєстрації ПН» — «На дату використання»); ДПС вважає, що їх нараховують у періоді, коли ПН зареєстровано в ЄРПН (ЗІР 101.06 № 41102), а якщо ПН так і не зареєстровано — не нараховують"
            ),
        ));
    }
    if let Some(names) = listed(unknown) {
        out.push(on_goods(
            RetailNotice::UntaxedSaleCostUnknown,
            format!(
                "Товар продано без ПДВ, а вартості його придбання програма не знає: {names}. ПЗ за п. 198.5 ПКУ не нараховано. Якщо товар куплено з ПДВ — нарахуйте їх ручною операцією (Дт 949 Кт 641) від вартості придбання й складіть зведену ПН"
            ),
        ));
    }
    Ok(out)
}

fn on_goods(code: RetailNotice, message: String) -> Notice {
    Notice::on(
        code,
        FieldError::new(ZReportTables::F.sales.name(), message),
    )
}

/// The names in the order of the rows, each once.
fn listed(names: Vec<&str>) -> Option<String> {
    let mut once: Vec<&str> = Vec::new();
    for name in names {
        if !once.contains(&name) {
            once.push(name);
        }
    }
    (!once.is_empty()).then(|| once.join(", "))
}
