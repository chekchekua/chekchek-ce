//! «Звіт служби доставки» (`retail.delivery_report`, a provisional decision): the parcels that a
//! delivery service handed to the buyers on the report date, and the cash on delivery it collected.
//! The revenue is recognized when the goods are handed to the buyer (П(С)БО 15 п. 8: until then the
//! buyer may refuse the goods and the risks are ours; ЦКУ ст. 664 ч. 1 п. 1 — the obligation to
//! deliver is performed at the handover; one variant of an open question):
//!
//! | Dt | Ct | amount |
//! |---|---|---|
//! | 361 [покупець, договір] | 702 [товар] (the revenue account of the item) | the price with VAT |
//! | 702 [товар] | 643 [покупець, договір] | the VAT booked on 643 by the handover (the first event, `retail.delivery_handover`); the rest goes to Кт 641 |
//! | 902 [товар] | 281 [товар, склад служби доставки] | the cost of the goods (the costing provider) |
//! | 681 | 361 | offset of the buyer's advance |
//! | 377 [служба, договір] (`policy.retail.paymentAgentAccount`) | 361 [покупець, договір] | the cash on delivery collected by the service, a claim on it; the event `AGENT_HELD` (no first event) |
//!
//! The service's transfer to the bank account is «Надходження від платіжного агента»
//! (`retail.agent_settlement`): the shipment was the first event, so there is no new tax invoice.

/// Print forms of the document.
pub mod print {
    pub mod retail_delivery_report_form;
}

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item, Warehouse};
use module_sdk_ledger::links::Executes;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::deal::deal_of;
use module_sdk_ledger::settlements::{
    Balance, SettlementAccounts, SettlementMove, Side, balance, foreign_accounts,
    offset_advance_valued,
};
use module_sdk_ledger::stock::{
    GlSide, StockAccounts, StockPlace, Valuation, ValueExt, item_accounts,
};
use module_sdk_ledger::typed::{
    Account, AnyDocRef, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind,
    Link, Ref, TableSet, TypedRow,
};
use module_sdk_ledger::vat::balance_kind::kind_ref;
use module_sdk_ledger::vat::{Kind643, liability};

use super::common::{path, row_msg};
use super::retail_agent_payment::{
    AGENT_CONTRACTS, Accrued, AgentClaim, Deal, HeldPayment, agent_side, post_held,
};
use super::retail_delivery_handover::{
    GoodsLine, HandoverHeader, RETAIL_DELIVERY_HANDOVER, RetailDeliveryHandover, goods_lines,
};
use crate::model::policy::RetailPolicy;

module_sdk_ledger::document_kind!(
    /// «Звіт служби доставки».
    pub RetailDeliveryReport = "retail.delivery_report"
);
module_sdk_ledger::typed_document!(
    RetailDeliveryReport => header = DeliveryReportHeader, tables = DeliveryReportTables, totals = DeliveryReportTotals
);

/// Code of the document type.
pub const RETAIL_DELIVERY_REPORT: &str = RetailDeliveryReport::CODE;

const PARCELS_LABEL: &str = "Вручені відправлення";

/// The header: the delivery service and the contract with it.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DeliveryReportHeader {
    #[field(
        label = "Служба доставки",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.delivery_service_contract.name()),
        party(role = crate::model::roles::CARRIER, extra)
    )]
    pub delivery_service: Ref<Counterparty>,
    #[field(
        label = "Договір зі службою доставки",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.delivery_service.name(), AGENT_CONTRACTS)
    )]
    pub delivery_service_contract: Ref<Contract>,
}

/// A parcel handed to the buyer.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DeliveredParcel {
    #[field(
        label = "Передача службі доставки",
        meta = super::retail_delivery_handover::handover_choices
    )]
    pub handover: Link<Executes, RetailDeliveryHandover>,
    #[field(
        label = "Отримано накладеним платежем",
        hint = "Сума, яку служба прийняла від покупця; типово — сума відправлення",
        derived(crate::documents::derived::COLLECTED, &["handover"])
    )]
    pub collected: Option<Amount>,
    #[field(label = "Сума з ПДВ", read_only, default)]
    pub total: Amount,
}

/// The tables: the parcels.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct DeliveryReportTables {
    #[table(label = PARCELS_LABEL)]
    pub parcels: Vec<DeliveredParcel>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct DeliveryReportTotals {
    #[field(no_meta)]
    pub collected: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// The posted handover of a parcel (an error on its row otherwise).
pub(crate) fn posted_handover(
    ctx: &dyn PostingReads,
    handover: impl Into<Id>,
) -> Result<Option<Document>> {
    Ok(ctx
        .document_opt(&handover.into())?
        .filter(|d| d.doc_type == RETAIL_DELIVERY_HANDOVER && d.is_posted() && !d.deletion_mark))
}

/// The total with VAT of a handover.
pub(crate) fn handover_total(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Amount> {
    Ok(goods_lines(ctx, doc)?.iter().map(|l| l.gross).sum())
}

/// The documents (other than `except`) that have already taken a handover: posted parcel reports
/// and returns. A parcel is handed to the buyer or returned once.
pub(crate) fn taken_by(
    ctx: &dyn PostingReads,
    org: &Id,
    handover: &AnyDocRef,
    except: &AnyDocRef,
) -> Result<Option<Document>> {
    let returned = super::retail_delivery_return::DeliveryReturnHeader::F.handover;
    for (ty, table, (field, label)) in [
        (
            RETAIL_DELIVERY_REPORT,
            DeliveryReportTables::F.parcels.name(),
            (
                DeliveredParcel::F.handover.name(),
                DeliveredParcel::F.handover.label(),
            ),
        ),
        (
            super::retail_delivery_return::RETAIL_DELIVERY_RETURN,
            "",
            (returned.name(), returned.label()),
        ),
    ] {
        let f = DocFilter {
            org: Some(*org),
            types: Some(vec![ty.into()]),
            status: Some(DocStatus::Posted),
            include_deleted: Some(false),
            ..Default::default()
        };
        for d in ctx.all_documents(&f)? {
            if d.id == except.id() || d.deletion_mark {
                continue;
            }
            let id = handover.id().to_string();
            let takes = if table.is_empty() {
                d.header.text_of(field, label)? == id
            } else {
                let mut takes = false;
                for r in d.rows(table) {
                    takes = takes || r.text_of(field, label)? == id;
                }
                takes
            };
            if takes {
                return Ok(Some(d));
            }
        }
    }
    Ok(None)
}

pub struct RetailDeliveryReportType;

impl DocumentType for RetailDeliveryReportType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            RETAIL_DELIVERY_REPORT,
            "Звіт служби доставки",
            "Звіти служби доставки",
        )
        .total_labels(&[
            ("collected", "Отримано накладеним платежем"),
            module_sdk_ledger::meta::total_labels::TOTAL,
        ])
        .moves(&[
            module_sdk_ledger::stock::register::StockRecord::CODE,
            module_sdk_ledger::settlements::REGISTER,
            module_sdk_ledger::vat::VAT_EVENTS,
        ])
        .number_prefix("ЗСД-")
        .printable()
        .header_of::<DeliveryReportHeader>()
        .tables_of::<DeliveryReportTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = DeliveredParcel::F;
        let table = DeliveryReportTables::F.parcels.name();
        let (mut collected, mut total) = (Amount::ZERO, Amount::ZERO);
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let rows = doc.table_draft(DeliveryReportTables::F.parcels).value;
        for (i, r) in rows.iter().enumerate() {
            let Some(h) = r.handover else { continue };
            let Some(hd) = ctx.document_opt(&h.id())? else {
                continue;
            };
            let sum = handover_total(ctx, &hd)?;
            // saturate: with nothing entered as collected, the service collected the price of the parcel
            let got = r.collected.unwrap_or(sum);
            if let Some(row) = doc.rows_mut(table).get_mut(i) {
                row.write(f.total, sum);
                // «Отримано» is a derived field: the amount of the parcel (`documents::derived`)
            }
            collected += got;
            total += sum;
        }
        let t = DeliveryReportTotals::F;
        doc.totals.write(t.collected, collected);
        doc.totals.write(t.total, total);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let header = DeliveryReportHeader::read(&doc.header)?;
        let parcels = DeliveryReportTables::read(&doc.tables)?.parcels;
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        let account = policy.payment_agent_account();
        let agent = AgentClaim {
            account,
            subs: agent_side(
                ctx,
                account,
                header.delivery_service,
                header.delivery_service_contract,
            )?,
        };

        let mut revenue = Revenue::read(ctx, doc)?;
        let mut held: Vec<HeldPayment> = Vec::new();
        let mut set = MovementSet::new();
        for parcel in &parcels {
            let handover = posted_handover(ctx, parcel.handover)?.ok_or_else(|| {
                Error::business(format!(
                    "Передачу службі доставки {} не проведено",
                    parcel.handover
                ))
            })?;
            let sale = Sale::of(HandoverHeader::read(&handover.header)?, doc);
            let gross = revenue.recognize(&sale, &goods_lines(ctx, &handover)?, &mut set)?;

            // saturate: with nothing entered as collected, the service collected the price of the
            // parcel (the derived field, `documents::derived`)
            let collected = parcel.collected.unwrap_or(gross);
            if collected.is_positive() {
                held.push(HeldPayment {
                    deal: sale.deal,
                    amount: collected,
                    content: format!("накладений платіж, {}", sale.title),
                });
            }
        }
        post_held(ctx, doc, &agent, &held, &revenue.accrued, false, &mut set)?;
        Ok(set)
    }
}

/// The sale of a parcel to its buyer.
struct Sale {
    deal: Deal,
    /// The warehouse of the delivery service, which the goods leave.
    warehouse: Ref<Warehouse>,
    /// «вручено покупцеві за експрес-накладною …», the end of the content of the entries.
    title: String,
}

impl Sale {
    fn of(handover: HandoverHeader, report: &Document) -> Sale {
        Sale {
            deal: Deal {
                counterparty: handover.counterparty,
                contract: handover.contract,
            },
            warehouse: handover.delivery_warehouse,
            title: format!(
                "вручено покупцеві за експрес-накладною {}, {}",
                // saturate: a handover without a tracking number names none
                handover.tracking_number.unwrap_or_default(),
                report.number
            ),
        }
    }
}

/// The VAT on the debit of 643 of a contract, booked ahead of the revenue, that the next parcels
/// may still close (Дт 70х Кт 643). The supply has one first event (п. 187.1 ПКУ): what the
/// handover or the advance of the buyer has charged is not charged again by the revenue.
#[derive(Clone, Copy)]
struct Open643 {
    /// Charged by the handovers («Товари в комісіонера»).
    handed: Amount,
    /// Charged by the advances received («ПДВ авансу»).
    advance: Amount,
}

/// The revenue of the parcels of one report.
struct Revenue<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    accounts: SettlementAccounts,
    stock: StockAccounts,
    chart: Chart,
    policy: AccountingPolicy,
    vat_payer: bool,
    vat_tax: Option<String>,
    /// The kind «Товари в комісіонера» of 643, which the handover booked.
    consignment: Id,
    /// The kind «ПДВ авансу» of 643, which the payment of the buyer booked.
    advance: Id,
    /// The debts that the report accrued, by the contracts.
    accrued: BTreeMap<Deal, Accrued>,
    open_643: BTreeMap<Deal, Open643>,
    /// The advance of a buyer that the next parcels of a contract may still offset.
    open_advance: BTreeMap<Deal, Amount>,
    /// The number of the last line of the goods.
    line: i64,
}

impl<'a, 'c> Revenue<'a, 'c> {
    fn read(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        Ok(Revenue {
            ctx,
            doc,
            accounts: SettlementAccounts::for_org(ctx, &doc.org, doc.date)?,
            stock: StockAccounts::for_posting(ctx)?,
            chart: ctx.chart()?,
            policy: ctx.policy()?,
            vat_payer: ctx.is_vat_payer(&doc.org, doc.date)?,
            vat_tax: liability::vat_tax_id(ctx)?,
            consignment: kind_ref(ctx, Kind643::Consignment)?.id(),
            advance: kind_ref(ctx, Kind643::Advance)?.id(),
            accrued: BTreeMap::new(),
            open_643: BTreeMap::new(),
            open_advance: BTreeMap::new(),
            line: 0,
        })
    }

    /// The revenue of a parcel, its VAT and cost, the offset of the buyer's advance and the
    /// settlements. Returns the price of the parcel.
    fn recognize(
        &mut self,
        sale: &Sale,
        goods: &[GoodsLine],
        set: &mut MovementSet,
    ) -> Result<Amount> {
        let party = foreign_accounts(self.ctx, &sale.deal.counterparty.id())?;
        let receivable = Account::parse(self.accounts.debt(Side::Customer, party), &self.chart)?;
        let mut open_643 = match self.open_643.get(&sale.deal) {
            Some(open) => *open,
            None => Open643 {
                handed: self.booked_643(sale.deal, self.consignment)?,
                advance: self.booked_643(sale.deal, self.advance)?,
            },
        };
        for goods in goods {
            self.line += 1;
            self.goods(sale, goods, &receivable, &mut open_643, set)?;
        }
        self.open_643.insert(sale.deal, open_643);

        let price = Accrued {
            debt: goods.iter().map(|goods| goods.gross).sum(),
            vat: goods.iter().map(|goods| goods.vat).sum(),
        };
        let offset = self.offset_advance(sale.deal, price.debt, set)?;
        set.movement(
            SettlementMove::new(
                Side::Customer,
                sale.deal.counterparty.id(),
                sale.deal.contract.id(),
            )
            .sign(1)
            .valued(Valued::in_uah(price.debt))
            .vat(price.vat)
            .movement(),
        );
        // What the advance offset is settled already, with the VAT in it: the cash on delivery
        // settles the rest.
        let left = price.debt - offset;
        let accrued = self.accrued.entry(sale.deal).or_default();
        accrued.debt += left;
        accrued.vat += Balance::uah(price.debt)
            .with_vat(price.vat)
            .debt_vat_share(left);
        Ok(price.debt)
    }

    /// The VAT of the kind `kind` on 643 of a contract, booked ahead of the revenue.
    fn booked_643(&self, deal: Deal, kind: Id) -> Result<Amount> {
        let query = AccountQuery::new(acc::TAX_LIABILITIES.code())
            .sub(0, deal.counterparty.id())
            .sub(1, deal.contract.id())
            .sub(2, kind);
        let rows = self.ctx.account_balance(&query)?;
        let net: Amount = rows.iter().map(|row| row.net()).sum();
        Ok(net.max_of(Amount::ZERO))
    }

    /// The revenue, the VAT and the cost of one row of goods. The VAT closes what is left of
    /// `open_643`.
    fn goods(
        &self,
        sale: &Sale,
        goods: &GoodsLine,
        receivable: &Account,
        open_643: &mut Open643,
        set: &mut MovementSet,
    ) -> Result<()> {
        let item = goods.item.id();
        let card = self.ctx.catalog_item_of(Item::CODE, &item)?;
        let accounts = item_accounts(&card, &self.policy)?;
        let (buyer, contract) = (
            sale.deal.counterparty.to_string(),
            sale.deal.contract.to_string(),
        );
        let mut revenue = GlEntry::between(
            receivable.clone(),
            Account::clone(&accounts.revenue),
            goods.gross,
        )
        .cr_by_kind(&self.chart, [(Item::CODE, item)])
        .content(format!("Дохід від реалізації: {}", sale.title))
        .line(self.line);
        revenue.dr_sub = [Some(buyer.clone()), Some(contract.clone()), None];
        set.entry(revenue);

        if self.vat_payer && !goods.vat.is_zero() {
            let vat = |amount: Amount, kind: Id| {
                let mut vat = GlEntry::between(
                    Account::clone(&accounts.revenue),
                    acc::TAX_LIABILITIES.account(),
                    amount,
                )
                .dr_by_kind(&self.chart, [(Item::CODE, item)])
                .content(format!(
                    "Податкові зобов'язання з ПДВ у виручці: {}",
                    sale.title
                ))
                .line(self.line);
                vat.cr_sub = [
                    Some(buyer.clone()),
                    Some(contract.clone()),
                    Some(kind.to_string()),
                ];
                vat
            };
            let handed = goods.vat.min_of(open_643.handed);
            if !handed.is_zero() {
                open_643.handed -= handed;
                set.entry(vat(handed, self.consignment));
            }
            let rest = goods.vat - handed;
            if !rest.is_zero() {
                let advance = rest.min_of(open_643.advance);
                open_643.advance -= advance;
                let tax = self.vat_tax.as_deref();
                for entry in liability::supply(vat(rest, self.advance), advance, tax) {
                    set.entry(entry);
                }
            }
        }

        let account = self.stock.of(self.ctx, &item)?;
        set.value(
            &self.chart,
            Valuation::Issue {
                from: StockPlace::stock(sale.warehouse.id(), &account),
                item,
                qty: goods.qty,
                dr: GlSide::new(&accounts.cost).sub(Item::CODE, item),
                content: format!("Собівартість реалізованих товарів: {}", sale.title),
                line: self.line,
            },
        );
        Ok(())
    }

    /// The advance of the buyer covers the revenue first (Інструкція № 291, субрах. 681): what is
    /// left of it after the earlier parcels of the report. Returns the part covered.
    fn offset_advance(
        &mut self,
        deal: Deal,
        gross: Amount,
        set: &mut MovementSet,
    ) -> Result<Amount> {
        let ctx = self.ctx;
        let open = match self.open_advance.get(&deal) {
            Some(open) => *open,
            None => balance(ctx, deal.counterparty, deal.contract, Side::Customer)?
                .offsettable_advance()
                .uah(),
        };
        let offset = gross.min_of(open);
        self.open_advance.insert(deal, open - offset);
        let settled = deal_of(
            ctx,
            deal.counterparty.id(),
            &ctx.catalog_item_of(Contract::CODE, &deal.contract.id())?,
        )?;
        let entry = offset_advance_valued(
            Side::Customer,
            &self.accounts,
            &settled,
            Valued::in_uah(offset),
            format!("Залік авансу покупця, {}", self.doc.number),
        );
        if let Some(entry) = entry {
            set.entry(entry);
        }
        Ok(offset)
    }
}

/// The invariants: the parcels are posted handovers of the same delivery service, each handed over
/// or returned once; the cash collected does not exceed the parcel price.
impl DocInvariants for RetailDeliveryReport {
    type Reading = DocDraft<RetailDeliveryReport>;

    fn check_reads(
        draft: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        draft.strict_problems()?;
        let doc = &draft.doc;
        let table = DeliveryReportTables::F.parcels.name();
        let f = DeliveredParcel::F;
        if draft.tables.parcels.is_empty() {
            errors.push(FieldError::new(table, "Додайте вручені відправлення"));
        }
        let mut seen: Vec<Link<Executes, RetailDeliveryHandover>> = Vec::new();
        for (i, p) in draft.tables.parcels.iter().enumerate() {
            let Some(h) = p.handover else { continue };
            let at = path(table, i, f.handover);
            let msg = |m: &str| row_msg(PARCELS_LABEL, i, m);
            if seen.contains(&h) {
                errors.push(FieldError::new(at, msg("відправлення вже є у звіті")));
                continue;
            }
            seen.push(h);
            let Some(hd) = posted_handover(ctx, h)? else {
                errors.push(FieldError::new(
                    at,
                    msg("передачу службі доставки не проведено"),
                ));
                continue;
            };
            if hd.date > doc.date {
                errors.push(FieldError::new(
                    at,
                    msg("передача службі доставки пізніша за дату звіту"),
                ));
                continue;
            }
            // saturate(input): `check_reads` reads a form, a card or a draft before it is saved;
            // the generic check on save reports a malformed field
            let hh = HandoverHeader::read_draft(&hd.header).value;
            if hh.delivery_service != draft.header.delivery_service {
                errors.push(FieldError::new(
                    at,
                    msg("відправлення передано іншій службі доставки"),
                ));
                continue;
            }
            if let Some(other) = taken_by(ctx, &doc.org, &AnyDocRef(h.id()), &AnyDocRef(doc.id))? {
                errors.push(FieldError::new(
                    at,
                    msg(&format!(
                        "відправлення вже внесено в «{}»",
                        ctx.document_title(&other.id)?
                            .unwrap_or_else(|| other.number.clone())
                    )),
                ));
                continue;
            }
            let total = handover_total(ctx, &hd)?;
            // saturate: with nothing entered as collected, the service collected the price of the parcel
            let collected = p.collected.unwrap_or(total);
            if collected.is_negative() || collected > total {
                errors.push(FieldError::new(
                    path(table, i, f.collected),
                    msg(&format!(
                        "отримана сума має бути від 0 до суми відправлення {}",
                        module_sdk_ledger::kernel::format_amount_ua(total)
                    )),
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    use module_sdk_ledger::stock::MovesStock;
    m.document(RetailDeliveryReportType)
        .place(crate::model::MODULE, 86)
        .moves_stock()
        // The revenue and the cash on delivery settle the buyers.
        .legal_paths(module_sdk_ledger::settlements::register::RULES)
        .typed::<RetailDeliveryReport>()
        .invariants();
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_delivery_report_form::DeliveryReportForm);
}
