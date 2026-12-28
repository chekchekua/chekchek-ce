//! Posting of «Додаткові витрати на придбання» (see the documentation of the type). Per row: Дт
//! <the stock account of the item> [item, warehouse] Кт 631 / 632 (the supplier of the service, in
//! the currency of the contract) or Кт 377 (the customs) for the share of the costs, which also goes
//! into the amount of the batch of its receipt (`stock`). The advance paid to the supplier by a
//! contract in a currency is offset: Дт 632 Кт 371 (in hryvnias the core calculator does it). The VAT of the services: Дт 644 Кт 631, with the settlements with
//! the supplier and the supply event of the tax credit (the first event of the supplier's tax invoice,
//! п. 198.2 ПКУ). The VAT on import of a correction sheet of a declaration: Дт 641 Кт 377 and its
//! row of `trade.customs_vat` (rows 11 of the VAT return, п. 187.8, 201.12 ПКУ). For the share of
//! the goods of a batch already gone or moved, the core calculator «Частка ТЗВ вибулих запасів»
//! writes rows ([`batch_cost_rows`], [`module_sdk_ledger::stock::batch_split`]).

use module_sdk_ledger::kernel::{CurAmount, Exact};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::StockMove;
use module_sdk_ledger::stock::{batch_split, batch_split::BatchCostLine};
use module_sdk_ledger::typed::{Account, Currencies, Kind, Ref, RegisterRecord, TypedRow, doc_in};
use module_sdk_ledger::vat::VatRates;

use super::model::{AdditionalCosts, AdditionalCostsHeader, AdditionalCostsTables, CostKind};
use super::valuation::{self, Valuation};
use super::{H, R, kind_of, vat_is_credit, writes_events};
use crate::documents::codes::ADDITIONAL_COSTS;
use crate::documents::common::{Deal, SettlementMove, Side, line_no, load_deal, with_cur};
use crate::documents::customs_declaration::DEFAULT_CUSTOMS_ACCOUNT;
use crate::model::accounts::TradeAccounts;
use crate::model::items::Resolver;
use crate::registers::customs_vat::CustomsVatMove;
use module_sdk_ledger::kinds::Tax;

/// Code of the VAT in the `tax` catalog (subconto of 641).
const VAT_TAX: &str = "vat";

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    match kind_of(doc)? {
        CostKind::Services => services(ctx, doc),
        CostKind::Customs => customs(ctx, doc),
    }
}

/// The services of a supplier: the cost of the goods, the tax credit, the debt less the advance.
fn services(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let valued = valuation::of(ctx, doc)?;
    let deal = &valued.deal;
    let acc = TradeAccounts::from_policy(&ctx.policy()?)?;
    let payable = Account::parse(acc.supplier_account(deal.foreign_accounts()), &ctx.chart()?)?;

    let mut set = MovementSet::new();
    goods_cost(
        ctx,
        doc,
        "Додаткові витрати на придбання (ТЗВ)",
        (&payable, deal, valued.cost_cur()),
        &mut set,
    )?;
    if !valued.credit_uah().is_zero() {
        set.entry(with_cur(
            GlEntry::between(acc.vat_credit.clone(), payable, valued.credit_uah())
                .dr_subs(deal.parties())
                .cr_subs(deal.parties())
                .content(format!("Податковий кредит з ПДВ, {}", doc.number)),
            false,
            valued.header.vat,
        ));
    }
    // In hryvnias the core calculator «Уточнення розрахунків» offsets the advance; in a currency the
    // part paid in advance has its own rate, so the document does.
    if valuation::in_currency(ctx, doc)?
        && let Some(e) = module_sdk_ledger::settlements::offset_advance_valued(
            Side::Supplier,
            &acc.settlements,
            deal,
            valued.v.offset,
            format!("Залік авансу, виданого постачальнику, {}", doc.number),
        )
    {
        set.entry(e);
    }
    service_supply(ctx, doc, &valued, &mut set)?;
    Ok(set)
}

/// The customs payments of a correction sheet, in hryvnias.
fn customs(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let costs = doc_in::<AdditionalCosts>(doc.clone(), &Currencies::of(ctx))?.header;
    let deal = load_deal(
        ctx,
        doc,
        Side::Supplier,
        H.counterparty.name(),
        H.contract.name(),
    )?;
    let payable = Account::parse(DEFAULT_CUSTOMS_ACCOUNT, &ctx.chart()?)?;
    let credit = vat_is_credit(ctx, doc, costs.kind)?;

    let mut set = MovementSet::new();
    let cost = if credit {
        costs.amount.amount()
    } else {
        costs.amount.amount() + costs.vat.amount()
    };
    goods_cost(
        ctx,
        doc,
        "Доплата ввізного мита за аркушем коригування МД",
        (&payable, &deal, CurAmount::uah(cost)),
        &mut set,
    )?;
    if credit {
        import_vat(ctx, &costs, &deal, &payable, &mut set)?;
    }
    Ok(set)
}

/// The share of the costs of every row in the cost of the goods and of the batch of its receipt.
/// The debt is the account, the deal and the cost in the currency of the contract, which the rows
/// share as they share its hryvnias.
fn goods_cost(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    what: &str,
    (payable, deal, cost): (&Account, &Deal, CurAmount),
    set: &mut MovementSet,
) -> Result<()> {
    let chart = ctx.chart()?;
    let lines = cost_lines(ctx, doc)?;
    let weights: Vec<Exact> = lines.iter().map(|(_, l)| Exact::from(l.amount)).collect();
    let in_cur = batch_split::allocate(&weights, cost.amount());
    for ((i, line), cur) in lines.into_iter().zip(in_cur) {
        let stock = Account::parse(&line.stock, &chart)?;
        let mut entry = GlEntry::between(stock, payable.clone(), line.amount)
            .cr_subs(deal.parties())
            .content(format!("{what}, {}", doc.number));
        entry.dr_sub = line.subs;
        set.entry(with_cur(entry, false, CurAmount::new(cur, cost.currency())));
        set.movement(
            StockMove::receipt(line.warehouse, line.item)
                .batch(line.batch)
                .amount(line.amount)
                .movement()
                .line(line_no(i)),
        );
    }
    Ok(())
}

/// The settlements with the supplier of the services and the supply event of the tax credit.
fn service_supply(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    valued: &Valuation,
    set: &mut MovementSet,
) -> Result<()> {
    let events = writes_events(ctx, doc)?;
    if !valued.v.total.is_zero() {
        set.movement(
            SettlementMove::of(&valued.deal, Side::Supplier)
                .sign(1)
                .valued(valued.v.valued())
                .vat(if events { valued.uah.vat } else { Amount::ZERO })
                .movement(),
        );
    }
    if events {
        valuation::supply_event(valued).emit(
            &VatRates::on(ctx, doc.date)?,
            set,
            &valued.deal,
            "IN",
            "SHIPMENT",
            ADDITIONAL_COSTS,
        )?;
    }
    Ok(())
}

/// The VAT on import of a correction sheet of a declaration: Дт 641 Кт 377 and its row of
/// `trade.customs_vat`.
fn import_vat(
    ctx: &PostingCtx<'_>,
    costs: &AdditionalCostsHeader,
    deal: &Deal,
    payable: &Account,
    set: &mut MovementSet,
) -> Result<()> {
    let Some(rate) = costs.vat_rate.filter(|_| !costs.vat.is_zero()) else {
        return Ok(());
    };

    // The checks of the commit require both the number and the base for a correction sheet of a
    // declaration with VAT.
    let number = costs
        .declaration_number
        .as_deref()
        .map(str::trim)
        .ok_or_else(|| {
            Error::field(
                "declarationNumber",
                "Вкажіть номер митної декларації, до якої складено аркуш коригування",
            )
        })?;
    let vat_tax = ctx.require_catalog_by_code(Tax::CODE, VAT_TAX)?;
    set.entry(
        GlEntry::between(
            module_sdk_ledger::acc::TAXES.account(),
            payable.clone(),
            costs.vat.amount(),
        )
        .dr_subs([vat_tax.id])
        .cr_subs(deal.parties())
        .content(format!("ПДВ при ввезенні товарів (доплата), МД {number}")),
    );

    let base = costs.vat_base.ok_or_else(|| {
        Error::field("vatBase", "Вкажіть базу ПДВ доплати за аркушем коригування")
    })?;
    set.movement(
        CustomsVatMove {
            customs: Ref::new(deal.counterparty),
            declaration: number.to_string(),
            rate: rate.code().to_string(),
            customs_value: base - costs.amount.amount(),
            duty: costs.amount.amount(),
            base,
            vat: costs.vat.amount(),
        }
        .receipt(),
    );
    Ok(())
}

/// The rows of the document as amounts entered against batches ([`BatchCostLine`]), each with its
/// row index: every row's share of the costs with its receipt, item and warehouse, on the stock
/// account of the item (subconto by its kind).
pub(super) fn cost_lines(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<Vec<(usize, BatchCostLine)>> {
    let chart = ctx.chart()?;
    let policy = ctx.policy(&doc.org, doc.date)?;
    let res = Resolver::new(ctx, policy)?;
    let acc = res.trade();
    let mut out = Vec::new();
    for (i, row) in doc
        .rows(AdditionalCostsTables::F.goods.name())
        .iter()
        .enumerate()
    {
        let (Some(receipt), Some(item), Some(wh)) = (
            row.read(R.receipt)?,
            row.read(R.item)?,
            row.read(R.warehouse)?,
        ) else {
            continue;
        };
        let Some(amount) = row.read(R.cost_share)?.filter(|a| !a.is_zero()) else {
            continue;
        };
        let item = item.id();
        let stock_account = match res.accounts(ctx, &item)?.stock {
            Some(code) => Account::parse(&code, &chart)?,
            None => acc.goods_stock.clone(),
        };
        let stock = stock_account.to_string();
        let subs = module_sdk_ledger::analytics::resolve::slots_of(
            &chart,
            &stock,
            &[("item", item), ("warehouse", wh.id())],
        );
        out.push((
            i,
            BatchCostLine {
                batch: receipt.id(),
                warehouse: wh.id(),
                item,
                stock,
                subs,
                amount,
                content: Some(doc.number.clone()),
            },
        ));
    }
    Ok(out)
}

/// Takes the shares that the posting has booked: the hryvnias of a document in a currency follow the
/// advance it offsets, so while a posting runs again after the advance has changed, the stored rows
/// still hold the shares of the previous one.
fn as_booked(
    ctx: &dyn PostingReads,
    doc: &Document,
    lines: &mut [(usize, BatchCostLine)],
) -> Result<()> {
    let f = module_sdk_ledger::stock::register::StockRecord::F;
    let booked = ctx.recorder_movements(&doc.id)?;
    for (_, line) in lines {
        let (batch, item) = (line.batch.to_string(), line.item.to_string());
        let primary = booked.iter().find(|m| {
            m.source.is_primary()
                && m.register == module_sdk_ledger::stock::STOCK
                && m.row.dim(f.batch.name()) == Some(batch.as_str())
                && m.row.dim(f.item.name()) == Some(item.as_str())
        });
        if let Some(m) = primary {
            line.amount = m.row.amount(f.amount.name())?;
        }
    }
    Ok(())
}

/// The rows that the core calculator «Частка ТЗВ вибулих запасів» writes on behalf of the document
/// (`module_sdk_ledger::stock::batch_split::BatchCosts`): the share of every row whose goods are
/// gone or moved goes where they went ([`batch_split::share_rows`]), and the batch of the row loses
/// it. A share of services bought with VAT that left through a shortage bearing VAT liabilities (a
/// conditional supply of пп. «г» п. 198.5 ПКУ) bears them too (the cost of such a delivery is in
/// the base), on the date of the document (for a carrier's act of a later month, its share in the
/// month of the act, unverified).
pub(super) fn batch_cost_rows(
    ctx: &dyn PostingReads,
    doc: &Document,
) -> Result<(Vec<GlEntry>, Vec<RegMovement>)> {
    let accounts =
        module_sdk_ledger::register_side::RegisterAccounts::load(ctx, &doc.org, doc.date)?;
    let mut lines = cost_lines(ctx, doc)?;
    if valuation::in_currency(ctx, doc)? {
        as_booked(ctx, doc, &mut lines)?;
    }
    // The VAT of the services is a tax credit: their share gone by a shortage bears liabilities.
    let vat_tax = if writes_events(ctx, doc)? {
        Some(ctx.require_catalog_by_code(Tax::CODE, VAT_TAX)?.id)
    } else {
        None
    };
    let rates = VatRates::on(ctx, doc.date)?;
    let chart = ctx.chart()?;
    let (mut entries, mut movements) = (Vec::new(), Vec::new());
    for (_, line) in &lines {
        let Some(parts) = batch_split::cost_parts(ctx, doc, &accounts, line)? else {
            continue;
        };
        if let Some(tax) = vat_tax {
            let (e, m) = shortage_liabilities(&rates, doc, &parts, tax, &chart)?;
            entries.extend(e);
            movements.extend(m);
        }
        let mut source = |net: Amount, _debit: &str| -> Result<Vec<RegMovement>> {
            let mv = if net.is_negative() {
                StockMove::issue(line.warehouse, line.item).amount(-net)
            } else {
                StockMove::receipt(line.warehouse, line.item).amount(net)
            };
            Ok(vec![mv.batch(line.batch).movement()])
        };
        let (e, m) = batch_split::share_rows(&parts, line, &mut source)?;
        entries.extend(e);
        movements.extend(m);
    }
    Ok((entries, movements))
}

/// The VAT liabilities on the shares of `parts` that left through an issue bearing them (its
/// costing request is marked as a conditional supply of п. 198.5 ПКУ, of the use kind: a shortage
/// beyond the norms): Дт <the debit of the issue or of its mark> Кт 641 at the rate of the item on
/// the share, and the event of the consolidated tax invoice.
fn shortage_liabilities(
    rates: &module_sdk_ledger::vat::VatRates,
    doc: &Document,
    parts: &[batch_split::Lies],
    vat_tax: Id,
    chart: &module_sdk_ledger::Chart,
) -> Result<(Vec<GlEntry>, Vec<RegMovement>)> {
    use module_sdk_ledger::vat::conditional::{
        ConditionalLine, ConditionalTarget, event_of, liability,
    };
    let (mut entries, mut movements) = (Vec::new(), Vec::new());
    for part in parts {
        let batch_split::Lies::Account {
            account,
            sub,
            amount,
            mark: Some(mark),
        } = part
        else {
            continue;
        };
        if !matches!(mark.target, ConditionalTarget::Use(_)) {
            continue;
        }
        // The share is the cost of a service bought with VAT, so no base of the row applies to it.
        let line = ConditionalLine {
            rate: mark.line.rate,
            min_base: None,
        };
        let Some((base, vat)) = liability(rates, &line, *amount) else {
            continue;
        };
        let (dr, dr_sub) = match &mark.debit {
            Some((account, subs)) => {
                let mut sub: [Option<String>; 3] = [None, None, None];
                for (slot, s) in sub.iter_mut().zip(subs) {
                    *slot = Some(s.clone());
                }
                (account.clone(), sub)
            }
            None => (account.clone(), sub.clone()),
        };
        let mut e = GlEntry::between(Account::parse(&dr, chart)?, module_sdk_ledger::acc::TAXES.account(), vat).cr_subs([vat_tax]).content(format!(
            "ПЗ з частки доставки, придбаної з ПДВ, що припадає на нестачу (пп. «г» п. 198.5 ПКУ), {}",
            doc.number
        ));
        e.dr_sub = dr_sub;
        entries.push(e);
        movements.push(event_of(
            mark.target,
            rates,
            line.rate,
            base,
            vat,
            ADDITIONAL_COSTS,
        ));
    }
    Ok((entries, movements))
}
