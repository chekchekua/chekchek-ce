//! The services of a contractor in «Комплектація» (packing): Дт the stock account of the kit
//! Кт 631, their VAT Дт 644 Кт 631, the settlements with the contractor and the VAT event of the
//! incoming supply (п. 198.1, 198.6 ПКУ). The VAT is a tax credit only when both the organization
//! and the contractor are VAT payers; otherwise it is part of the cost of the kit (НП(С)БО 9 п. 9).

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{ContractData, ContractVatMode, ItemData, ItemKind};
use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::kinds::{Item, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventKind};
use module_sdk_ledger::settlements::{
    SettlementAccounts, SettlementMove, Side, load_document_deal,
};
use module_sdk_ledger::typed::{Account, Kind, TypedRow};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::input::VatInput;
use module_sdk_ledger::vat::math::{LinesBase, by_lines};
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates};

use super::{KitAssembly, KitAssemblyHeader, KitAssemblyTables, KitServiceLine};

/// A service row with its VAT.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ServiceAmounts {
    pub rate: Option<VatRate>,
    /// The amount with VAT: the debt to the contractor.
    pub gross: Amount,
    pub vat: Amount,
}

/// The services of a document.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Services {
    /// `None` for a row of a draft without an amount.
    pub rows: Vec<Option<ServiceAmounts>>,
    /// The VAT is a tax credit, not a part of the cost.
    pub recoverable: bool,
}

impl Services {
    /// What a row adds to the cost of the kit.
    fn cost_of(&self, row: &ServiceAmounts) -> Amount {
        if self.recoverable {
            row.gross - row.vat
        } else {
            row.gross
        }
    }

    /// What each row adds to the cost of the kit.
    pub fn costs(&self) -> impl Iterator<Item = Option<Amount>> + '_ {
        self.rows
            .iter()
            .map(|r| r.as_ref().map(|r| self.cost_of(r)))
    }

    /// What the services add to the cost of the kit.
    pub fn cost(&self) -> Amount {
        self.costs().flatten().sum()
    }
}

/// The code of the rate of a row (a supplier that is not a VAT payer has none).
fn rate_code(rate: Option<VatRate>) -> &'static str {
    match rate {
        Some(rate) => rate.code(),
        None => VatRate::NonPayer.code(),
    }
}

/// How the prices of the contractor relate to VAT: those of the contract if it is a VAT payer on
/// the date (`None` without VAT).
fn prices(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Option<LinesBase>> {
    let Some(contract) = doc.header.read(KitAssemblyHeader::F.contract)? else {
        return Ok(None);
    };
    let Some(card) = ctx.catalog_item_opt(&contract.id())? else {
        return Ok(None);
    };
    let payer = match card.data.read(ContractData::F.counterparty)? {
        Some(cp) => match ctx.catalog_item_opt(&cp.id())? {
            Some(c) => module_sdk_ledger::vat::counterparty_vat_payer_on(&c.data, doc.date)?,
            None => false,
        },
        None => false,
    };
    if !payer {
        return Ok(None);
    }
    Ok(match card.data.read(ContractData::F.vat_mode)? {
        Some(ContractVatMode::None) => None,
        Some(ContractVatMode::Excluded) => Some(LinesBase::Net),
        // A service bought in Ukraine: «Експорт» and a blank mode are prices with VAT.
        Some(ContractVatMode::Included | ContractVatMode::Export) | None => Some(LinesBase::Gross),
    })
}

/// The services of the document with their VAT. The VAT of each rate is computed on the total of
/// the rows at that rate and distributed over them.
pub(super) fn services(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Services> {
    let l = KitServiceLine::F;
    let rows = doc.rows(KitAssemblyTables::F.services.name());
    let base = prices(ctx, doc)?;
    let rates = VatRates::on(ctx, doc.date)?;

    let mut out = vec![None; rows.len()];
    let mut lines = Vec::with_capacity(rows.len());
    for (i, row) in rows.iter().enumerate() {
        let Some(amount) = row.read(l.amount)? else {
            continue;
        };
        let rate = match (base, row.read(l.vat_rate)?, row.read(l.item)?) {
            (None, _, _) | (Some(_), None, None) => None,
            (Some(_), Some(own), _) => Some(own),
            (Some(_), None, Some(item)) => {
                Some(module_sdk_ledger::vat::item_rate_of(ctx, item, &rates)?)
            }
        };
        lines.push((i, amount, rate));
    }

    let codes: Vec<(&str, Amount)> = lines
        .iter()
        .map(|(_, amount, rate)| (rate_code(*rate), *amount))
        .collect();
    let vats = match base {
        Some(base) => by_lines(&rates, base, &codes),
        None => vec![Amount::ZERO; lines.len()],
    };
    for ((i, amount, rate), vat) in lines.into_iter().zip(vats) {
        out[i] = Some(ServiceAmounts {
            rate,
            gross: match base {
                Some(LinesBase::Net) => amount + vat,
                Some(LinesBase::Gross) | None => amount,
            },
            vat,
        });
    }
    Ok(Services {
        rows: out,
        recoverable: base.is_some() && ctx.is_vat_payer(&doc.org, doc.date)?,
    })
}

/// Books the services on the kit `kit` kept on `account`; returns what they add to its cost.
pub(super) fn post(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    h: &KitAssemblyHeader,
    account: &Account,
    set: &mut MovementSet,
) -> Result<Amount> {
    let services = services(ctx, doc)?;
    let (Some(counterparty), Some(contract)) = (h.counterparty, h.contract) else {
        return Ok(Amount::ZERO);
    };
    if services.rows.is_empty() {
        return Ok(Amount::ZERO);
    }

    let chart = ctx.chart()?;
    let deal = load_document_deal(ctx, doc, Side::Supplier)?;
    let accounts = SettlementAccounts::from_policy(&ctx.policy()?)?;
    let payable = Account::parse(accounts.supplier_account(deal.foreign_accounts()), &chart)?;
    let parties = [counterparty.id(), contract.id()];

    let (mut total, mut vat_total) = (Amount::ZERO, Amount::ZERO);
    let mut by_rate: Vec<(Option<VatRate>, Amount, Amount)> = Vec::new();
    for row in services.rows.iter().flatten() {
        set.entry(
            GlEntry::between(account.clone(), payable.clone(), services.cost_of(row))
                .dr_by_kind(
                    &chart,
                    [
                        (Item::CODE, h.kit.id()),
                        (Warehouse::CODE, h.warehouse.id()),
                    ],
                )
                .cr_subs(parties)
                .content(format!("Послуги з комплектації, {}", doc.number)),
        );
        if services.recoverable && !row.vat.is_zero() {
            set.entry(
                GlEntry::between(acc::TAX_CREDIT.account(), payable.clone(), row.vat)
                    .dr_subs(parties)
                    .cr_subs(parties)
                    .content(format!("ПДВ у послугах з комплектації, {}", doc.number)),
            );
        }
        match by_rate.iter_mut().find(|(r, _, _)| *r == row.rate) {
            Some(e) => {
                e.1 += row.gross;
                e.2 += row.vat;
            }
            None => by_rate.push((row.rate, row.gross, row.vat)),
        }
        total += row.gross;
        vat_total += row.vat;
    }

    if !total.is_zero() {
        set.movement(
            SettlementMove::of(&deal, Side::Supplier)
                .sign(1)
                .valued(Valued::in_uah(total))
                .vat(vat_total)
                .movement(),
        );
    }
    if services.recoverable {
        let rates = VatRates::on(ctx, doc.date)?;
        for (rate, gross, vat) in by_rate {
            set.movement(
                VatEvent::new(VatDirection::In.code(), VatEventKind::Shipment.code())
                    .party(counterparty.id(), contract.id())
                    .amounts(gross, vat)
                    .rate(&rates, rate_code(rate))
                    .attrs(VatEventAttrs {
                        vat_rate: rate,
                        doc_type: Some(KitAssembly::CODE.to_string()),
                        ..Default::default()
                    })
                    .movement(),
            );
        }
    }
    Ok(services.cost())
}

/// The rows of the incoming tax invoice of the contractor (`module_sdk_ledger::vat::input`).
pub(super) fn input_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<VatInput> {
    let services = services(ctx, doc)?;
    let l = KitServiceLine::F;
    let mut rows = Vec::with_capacity(services.rows.len());
    for (row, amounts) in doc
        .rows(KitAssemblyTables::F.services.name())
        .iter()
        .zip(&services.rows)
    {
        let Some(amounts) = amounts else {
            continue;
        };
        let mut row = row.clone();
        row.write(l.amount, amounts.gross - amounts.vat);
        row.write(l.vat_amount, amounts.vat);
        row.write_opt(l.vat_rate, amounts.rate);
        rows.push(row);
    }
    Ok(VatInput {
        rows,
        gross: services.rows.iter().flatten().map(|r| r.gross).sum(),
        vat: services.rows.iter().flatten().map(|r| r.vat).sum(),
    })
}

/// The service a row of the table offers: services only.
pub(super) fn service_item(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(ItemData::F.kind.name(), &[ItemKind::Service.code()])
            .message("У таблиці «Послуги» — лише послуги; запаси вносьте в «Комплектуючі»"),
    )
}
