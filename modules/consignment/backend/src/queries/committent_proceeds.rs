//! We are the commission agent: the money of the buyers for the goods of committents, the reports
//! and the money handed over, with their dates and sums
//! (`module_sdk_ledger::ports::CommittentProceeds`). The sales and the reports come from
//! `consignment.committent_sales`, the money of the buyers from `settlements`, the money of the
//! committents from the entries on 685.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use module_sdk_ledger::acc;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::ports::{
    CommissionDeal, CommittentMoney, CommittentReportFee, ProceedsPart,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DimValue, FieldSet, Kind, Ref, RegisterRecord, TypedRow};

use super::buyer_account::{self, BuyerAccount, BuyerDeal, moves_money};
use super::proceeds_match::{self, GoodsMove, ReportedPart};
use crate::documents::codes::{CommittentReport, GoodsSale};
use crate::documents::committent_report::{CommittentReportHeader, CommittentReportTotals};
use crate::documents::goods_sale::GoodsSaleHeader;
use crate::documents::held_stock::Owner;
use crate::model::contract::AgentContractData;
use crate::registers::committent_sales::{COMMITTENT_SALES, CommittentSalesRecord};

/// The goods of one contract of commission sold and reported, in time order.
type Moves = Vec<(StoredMovement, GoodsMove)>;

/// A committent and its contract of commission.
type CommittentDeal = (Ref<Counterparty>, Ref<Contract>);

/// The contracts of commission under which `org` has sold goods, over their whole history.
pub fn deals(ctx: &dyn PostingReads, org: &Id) -> Result<Vec<CommissionDeal>> {
    if ctx.first_movement_date(COMMITTENT_SALES, org)?.is_none() {
        return Ok(Vec::new());
    }
    let goods = goods_moves(ctx, org)?;
    let mut paid = PaidSales::read(ctx, org, goods.values().flatten())?;
    let mut out = Vec::with_capacity(goods.len());
    for ((counterparty, contract), moves) in goods {
        let owner = Owner {
            counterparty,
            contract,
        };
        let card = ctx.catalog_item_of(Contract::CODE, &contract.id())?;
        let terms = AgentContractData::of(&card)?;
        let (transfers, received) = money_of_committent(ctx, org, owner)?;
        out.push(CommissionDeal {
            committent: owner.counterparty,
            contract: owner.contract,
            fee_percent: terms.fee_percent(),
            fee_withheld: !terms.fee_paid_separately,
            proceeds: paid.of(&moves),
            reports: reports(ctx, &moves)?,
            transfers,
            received,
        });
    }
    Ok(out)
}

/// The goods sold and reported, by committent and contract.
fn goods_moves(ctx: &dyn PostingReads, org: &Id) -> Result<BTreeMap<CommittentDeal, Moves>> {
    let mut out: BTreeMap<CommittentDeal, Moves> = BTreeMap::new();
    for m in ctx.movements(&MovementQuery::new(COMMITTENT_SALES, *org))? {
        let r = CommittentSalesRecord::from_movement(&m)?;
        let (Some(counterparty), Some(contract), Some(item)) = (r.counterparty, r.contract, r.item)
        else {
            continue;
        };
        let goods = GoodsMove {
            document: m.recorder_id,
            item,
            amount: r.amount,
            sold: m.sign > 0,
        };
        out.entry((counterparty, contract))
            .or_default()
            .push((m, goods));
    }
    Ok(out)
}

/// The reports among the movements of a contract, with their fees.
fn reports(ctx: &dyn PostingReads, moves: &Moves) -> Result<Vec<CommittentReportFee>> {
    let mut out: Vec<CommittentReportFee> = Vec::new();
    for (m, goods) in moves {
        if goods.sold || out.iter().any(|r| r.document == goods.document) {
            continue;
        }
        let doc = ctx.document(&goods.document)?;
        if doc.doc_type != CommittentReport::CODE {
            continue;
        }
        let (h, t) = (CommittentReportHeader::F, CommittentReportTotals::F);
        out.push(CommittentReportFee {
            document: doc.id,
            moment: m.moment,
            proceeds: doc.totals.read_or_default(t.total)?,
            fee: doc.totals.read_or_default(t.fee)?,
            fee_vat: doc.totals.read_or_default(t.fee_vat)?,
            // A blank flag means no: the fee is taken from the proceeds.
            withheld: !doc.header.read_or_default(h.fee_paid_separately)?,
        });
    }
    Ok(out)
}

/// The payments of the buyers for the sales of the goods of committents, by sale.
struct PaidSales {
    by_sale: BTreeMap<Id, Vec<ProceedsPart>>,
}

impl PaidSales {
    fn read<'m>(
        ctx: &dyn PostingReads,
        org: &Id,
        moves: impl Iterator<Item = &'m (StoredMovement, GoodsMove)>,
    ) -> Result<Self> {
        let sales: HashSet<Id> = moves
            .filter(|(_, g)| g.sold)
            .map(|(_, g)| g.document)
            .collect();
        let mut buyers: BTreeSet<BuyerDeal> = BTreeSet::new();
        for sale in &sales {
            let doc = ctx.document(sale)?;
            if doc.doc_type != GoodsSale::CODE {
                continue;
            }
            let h = GoodsSaleHeader::read(&doc.header)?;
            buyers.insert((h.counterparty, h.contract));
        }

        let mut by_sale: BTreeMap<Id, Vec<ProceedsPart>> = BTreeMap::new();
        for buyer in buyers {
            for account in buyer_account::read(ctx, org, Some(buyer))? {
                for part in paid_by(ctx, &account)? {
                    by_sale.entry(part.sale).or_default().push(part);
                }
            }
        }
        Ok(PaidSales { by_sale })
    }

    /// The payments for the sales of one contract of commission, split by its reports, in time
    /// order.
    fn of(&mut self, moves: &Moves) -> Vec<ProceedsPart> {
        let goods: Vec<GoodsMove> = moves.iter().map(|(_, g)| *g).collect();
        let mut out = Vec::new();
        for (sale, mut parts) in proceeds_match::reported(&goods) {
            let Some(payments) = self.by_sale.remove(&sale) else {
                continue;
            };
            for paid in payments {
                split_by_report(&paid, &mut parts, &mut out);
            }
        }
        out.sort_by_key(|p: &ProceedsPart| (p.moment, p.document));
        out
    }
}

/// The payment `paid` of a sale by the reports that show the sale.
fn split_by_report(
    paid: &ProceedsPart,
    parts: &mut VecDeque<ReportedPart>,
    out: &mut Vec<ProceedsPart>,
) {
    for (report, amount) in proceeds_match::take(parts, paid.amount) {
        out.push(ProceedsPart {
            report,
            amount,
            ..paid.clone()
        });
    }
}

/// What a buyer paid for the goods of committents; its payments for our own goods are left out.
fn paid_by(ctx: &dyn PostingReads, account: &BuyerAccount) -> Result<Vec<ProceedsPart>> {
    let mut out = Vec::new();
    for paid in proceeds_match::matches(&account.events).paid {
        let Some(sale) = paid.sale else {
            continue;
        };
        let settled = account.payment(ctx, paid.settled, paid.amount)?;
        out.push(ProceedsPart {
            document: settled.document,
            moment: settled.moment,
            matched: account.moment(paid.matched),
            money: settled.money,
            buyer: settled.buyer,
            sale,
            report: None,
            amount: settled.amount,
        });
    }
    Ok(out)
}

/// The money handed over to the committent and the money it paid us, by the entries on 685 of the
/// contract.
fn money_of_committent(
    ctx: &dyn PostingReads,
    org: &Id,
    owner: Owner,
) -> Result<(Vec<CommittentMoney>, Vec<CommittentMoney>)> {
    let account = acc::OTHER_CREDITORS.code();
    let parties = [
        Some(owner.counterparty.dim_text()),
        Some(owner.contract.dim_text()),
        None,
    ];
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        account: Some(account.into()),
        sub_filter: parties,
        ..Default::default()
    })?;
    let (mut transfers, mut received) = (Vec::new(), Vec::new());
    for e in entries {
        if !moves_money(ctx, &e.recorder_id)? {
            continue;
        }
        let money = CommittentMoney {
            document: e.recorder_id,
            moment: e.moment,
            amount: e.entry.amount,
        };
        if e.entry.dr.as_str().starts_with(account) {
            transfers.push(money);
        } else {
            received.push(money);
        }
    }
    Ok((transfers, received))
}
