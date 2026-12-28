//! «Звіт комітентові» (`consignment.committent_report`): we, the commission agent, report to the
//! committent the goods sold and keep our fee from the proceeds (ЦКУ ст. 1020, 1022), unless the
//! committent pays it by a payment of its own (`feePaidSeparately`).
//!
//! * The fee is our income: Дт 685 Кт 703, and its VAT Дт 703 Кт 641 (`vat_events` OUT SHIPMENT, a
//!   tax invoice to the committent). 685 keeps what is to be transferred to it.
//! * The rows are the goods of `consignment.committent_sales`; a sale is reported once.

/// Print forms of the document.
pub mod print {
    pub mod committent_report_form;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::caps::BasisDeal;
use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::document::{BasedOnCheck, Phase};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kinds::{Contract, Counterparty, Item};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::format;
use module_sdk_ledger::registers::vat_events::{VatDirection, VatEventRecord};
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, FromBasis, Kind, Ref,
    Remainder, TableSet, Taken, TypedRow,
};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::supply::{self, LineChange, SellerCap, SupplyLine};
use module_sdk_ledger::vat::{VatEvent, VatRate, VatRates, liability};

use super::codes::{CommittentReport, GoodsSale};
use super::committent::{
    Committent, Sold, check_tax_system, fee_is_the_income, fee_of, sold_goods,
};
use super::common::{
    G, GOODS_LABEL, GoodsItem, Prices, SHIPMENT, check_goods, check_hryvnia, goods_line_draft,
    path, rate_code, row_msg,
};
use super::consignment_report::fee_rate;
use super::held_stock::Owner;
use super::remainder::{self, TakingRows};
use crate::registers::committent_sales::CommittentSalesRecord;
use crate::rules::notices::ConsignmentNotice;

module_sdk_ledger::typed_document!(
    CommittentReport => header = CommittentReportHeader, tables = CommittentReportTables, totals = CommittentReportTotals
);

/// The header of «Звіт комітентові».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CommittentReportHeader {
    /// The committent, the deal party; filled from the contract while blank.
    #[field(
        label = "Комітент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::COMMITTENT, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір",
        ctor = crate::documents::committent::committent_contract(Self::F.counterparty.name())
    )]
    pub contract: Ref<Contract>,
    #[field(label = "Звітний період з")]
    pub period_from: Option<Date>,
    #[field(label = "Звітний період по")]
    pub period_to: Option<Date>,
    /// Our fee, % of the proceeds (ЦКУ ст. 1013 ч. 1).
    #[field(
        label = "Винагорода, %",
        ctor = decimal,
        hint = "Типово — з договору комісії (ЦКУ ст. 1013 ч. 1)",
        derived(crate::documents::derived::FEE_PERCENT, &["contract"])
    )]
    pub fee_percent: Option<Percent>,
    /// The fee with VAT.
    #[field(
        label = "Сума винагороди (з ПДВ)",
        default,
        hint = "Виручка × % винагороди; позначте «Сума винагороди вручну», щоб змінити"
    )]
    pub fee_amount: Amount,
    #[field(label = "Сума винагороди вручну", default_value(json!(false)))]
    pub fee_manual: bool,
    /// The committent pays the fee by a payment of its own and gets the whole proceeds; blank: we
    /// take the fee from them (ЦКУ ст. 1020).
    #[field(
        label = "Винагорода окремим платежем",
        derived(crate::documents::derived::FEE_PAID_SEPARATELY, &["contract"]),
        hint = "Комітентові перераховують усю виручку, а винагороду він платить окремо. Без позначки винагороду утримано з виручки (ЦКУ ст. 1020)"
    )]
    pub fee_paid_separately: bool,
    /// The service of the commission: the income 703 and the row of our tax invoice.
    #[field(
        label = "Послуга «Комісійна винагорода»",
        meta = |f| crate::documents::common::service_item(f, "Оберіть послугу — рядок податкової накладної на винагороду"),
        hint = "Рядок нашої податкової накладної на винагороду й аналітика доходу 703"
    )]
    pub fee_service: Ref<Item>,
}

/// A row of goods sold for the committent.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CommittentReportLine {
    #[field(flatten)]
    pub goods: GoodsItem,
    #[field(
        label = "Сума з ПДВ",
        default,
        read_only,
        hint = "Скільки заплатили покупці за проведеними документами «Продаж товарів комітента»"
    )]
    pub amount: Amount,
    #[field(
        label = "ПДВ, що зменшує суму комітента",
        default,
        read_only,
        hint = "Податок з ціни продажу, коли комітент — неплатник ПДВ (п. 189.4 ПКУ)"
    )]
    pub withheld_vat: Amount,
}
goods_line_draft!(CommittentReportLineDraft);

/// The tables of «Звіт комітентові».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct CommittentReportTables {
    #[table(label = "Товари")]
    pub goods: Vec<CommittentReportLine>,
}

/// The totals of «Звіт комітентові».
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct CommittentReportTotals {
    #[field(label = "Виручка", default)]
    pub total: Amount,
    #[field(label = "ПДВ, що зменшує суму комітента", default)]
    pub withheld_vat: Amount,
    #[field(label = "Винагорода комісіонера", default)]
    pub fee: Amount,
    #[field(label = "ПДВ у винагороді", default)]
    pub fee_vat: Amount,
    #[field(label = "До перерахування комітенту", default)]
    pub to_pay: Amount,
}

/// «Звіт комітентові».
pub struct CommittentReportType;

impl DocumentType for CommittentReportType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = CommittentReportHeader::F;
        DocumentTypeMeta::of(CommittentReport::CODE, "Звіт комітентові", "Звіти комітентам")
            .moves(&[CommittentSalesRecord::CODE, VatEventRecord::CODE])
            .capability(Cap::VatFirstEvent(Side::Customer))
            .number_prefix("ЗКТ-")
            .printable()
            .based_on_type::<GoodsSale>()
            .base_date(BaseDate::may_precede("the sale only fills the rows: the goods sold and not reported are kept by the committent and the contract, and the posting refuses more than is there on the date"))
            .base_side_none("the sale names the buyer; the report takes its committent and contract of commission, and the goods sold are kept by them")
            .capability(Cap::Basis(BasisDeal::Fills))
            .header_of::<CommittentReportHeader>()
            .facet("Строки", &[f.period_from.name(), f.period_to.name()])
            .facet(
                "Сума",
                &[
                    f.fee_percent.name(),
                    f.fee_amount.name(),
                    f.fee_manual.name(),
                    f.fee_paid_separately.name(),
                ],
            )
            .facet("Облік", &[f.fee_service.name()])
            .command(
                DocumentCommand::new(crate::usecases::GOODS_FILL, "Заповнити проданим без звіту")
                    .hint("Рядки — товари комітента, продані до дати документа й ще не показані у звіті")
                    .needs(&[f.counterparty.name(), f.contract.name()]),
            )
            .tables_of::<CommittentReportTables>()
            .totals_of::<CommittentReportTotals>()
    }

    /// «На підставі» a posted sale: its goods.
    fn based_on_check(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        src: &Document,
    ) -> Result<BasedOnCheck> {
        Ok(if src.is_posted() {
            BasedOnCheck::available()
        } else {
            BasedOnCheck::available()
                .needs_post()
                .reason("Звіт комітентові складається за проведеним продажем його товарів")
        })
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = CommittentReportHeader::F;
        let rows = reported(ctx, doc)?;
        let line = CommittentReportLine::F;
        let (mut total, mut withheld) = (Amount::ZERO, Amount::ZERO);
        for (row, sold) in doc
            .rows_mut(CommittentReportTables::F.goods.name())
            .iter_mut()
            .zip(&rows)
        {
            row.write(line.amount, sold.amount);
            row.write(line.withheld_vat, sold.withheld_vat);
            total += sold.amount;
            withheld += sold.withheld_vat;
        }
        // A blank flag means no: the fee is calculated.
        if !doc.header.read_or_default(f.fee_manual)? {
            let percent = doc.header.read_or_default(f.fee_percent)?;
            doc.header.write(f.fee_amount, fee_of(total, percent));
        }
        let fee = doc.header.read_or_default(f.fee_amount)?;
        let (_, fee_vat) = fee_vat(ctx, doc, fee, doc.header.read(f.fee_service)?)?;
        let t = CommittentReportTotals::F;
        doc.totals.write(t.total, total);
        doc.totals.write(t.withheld_vat, withheld);
        doc.totals.write(t.fee, fee);
        doc.totals.write(t.fee_vat, fee_vat);
        // A blank flag means no: the fee is taken from the proceeds.
        let taken = if doc.header.read_or_default(f.fee_paid_separately)? {
            Amount::ZERO
        } else {
            fee
        };
        doc.totals.write(t.to_pay, total - withheld - taken);
        Ok(())
    }

    /// Warns an entrepreneur on the single tax that takes its fee from the proceeds: the tax
    /// authority may see a settlement that is not in money.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        if let Some(notice) = withheld_on_single_tax(ctx, doc)? {
            out.notice(notice);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        post(ctx, doc)
    }
}

/// The risk of a fee that an entrepreneur on the single tax takes from the proceeds: its goods and
/// services are settled in money only (п. 291.6 ПКУ), another way costs 15 % (пп. 3 п. 293.4) and
/// the single tax itself (пп. 4 пп. 298.2.3). The consultations of the tax authority disagree
/// whether the withholding is another way (unverified: known from publications), so it is a warning.
fn withheld_on_single_tax(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Option<Notice>> {
    let f = CommittentReportHeader::F;
    let fee = doc.header.read_or_default(f.fee_amount)?;
    if !fee.is_positive() || doc.header.read_or_default(f.fee_paid_separately)? {
        return Ok(None);
    }
    if !fee_is_the_income(ctx, &doc.org, doc.date)? {
        return Ok(None);
    }

    let text = format!(
        "Винагороду {} утримано з коштів покупця. ДПС у консультації від 11.12.2026 № 7089 вважає це негрошовим розрахунком: ставка 15 % і перехід на загальну систему. У консультаціях 2021 і 2025 років — навпаки, якщо утримання передбачене договором",
        module_sdk_ledger::format::money(fee)
    );
    Ok(Some(
        Notice::new(ConsignmentNotice::FeeWithheldOnSingleTax, text)
            .at(f.fee_paid_separately.name()),
    ))
}

/// The committent and its contract of the header (`None` while one is blank).
fn owner_of(doc: &Document) -> Result<Option<Owner>> {
    let f = CommittentReportHeader::F;
    Ok(
        match (
            doc.header.read(f.counterparty)?,
            doc.header.read(f.contract)?,
        ) {
            (Some(counterparty), Some(contract)) => Some(Owner {
                counterparty,
                contract,
            }),
            _ => None,
        },
    )
}

/// What every row reports of the goods sold: a share of the proceeds of its item. A row with more
/// goods than are left takes all of them ([`post`] refuses it).
fn reported(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Sold>> {
    let mut sold = match owner_of(doc)? {
        Some(owner) => sold_goods(ctx, doc, owner)?,
        None => Vec::new(),
    };
    doc.rows(CommittentReportTables::F.goods.name())
        .iter()
        .map(|row| {
            let item = row.read(G.item)?;
            let qty = row.read_or_default(G.qty)?;
            Ok(match sold.iter_mut().find(|(i, _)| Some(*i) == item) {
                Some((_, left)) => left.take(qty.min_of(left.qty)),
                None => Sold::default(),
            })
        })
        .collect()
}

/// The rate of the fee and its VAT: none while we are not a VAT payer (ст. 180 ПКУ).
fn fee_vat(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    fee: Amount,
    service: Option<Ref<Item>>,
) -> Result<(Option<VatRate>, Amount)> {
    if !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok((None, Amount::ZERO));
    }
    let rates = VatRates::on(ctx, doc.date)?;
    let rate = Some(fee_rate(ctx, &rates, service)?);
    Ok((rate, Prices::vat_in(&rates, fee, rate)))
}

fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let h = CommittentReportHeader::read(&doc.header)?;
    let goods = CommittentReportTables::read(&doc.tables)?.goods;
    let committent = Committent::on(ctx, &doc.org, doc.date, h.counterparty, h.contract)?;
    let mut set = MovementSet::new();
    let mut messages = Vec::new();
    for (i, (row, sold)) in goods.iter().zip(reported(ctx, doc)?).enumerate() {
        if sold.qty < row.goods.qty {
            messages.push(more_than_sold(ctx, i, &row.goods, sold.qty)?);
            continue;
        }
        set.movement(sold.movement(committent.owner, row.goods.item, -1));
    }
    if !messages.is_empty() {
        return Err(Error::Validation { messages });
    }

    let fee = h.fee_amount;
    if !fee.is_positive() {
        return Ok(set);
    }
    let (rate, vat) = fee_vat(ctx, doc, fee, Some(h.fee_service))?;
    set.entry(
        GlEntry::between(
            acc::OTHER_CREDITORS.account(),
            acc::REVENUE_SERVICES.account(),
            fee,
        )
        .dr_subs(committent.parties())
        .cr_subs([h.fee_service.id()])
        .content(format!("Винагорода комісіонера, {}", doc.number)),
    );
    if let Some(rate) = rate {
        fee_supply(ctx, doc, &committent, (rate, fee, vat), &mut set)?;
    }
    Ok(set)
}

/// The VAT of our fee and the first event of the supply of the service: the report (п. 187.1 «б»
/// ПКУ).
fn fee_supply(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    committent: &Committent,
    (rate, fee, vat): (VatRate, Amount, Amount),
    set: &mut MovementSet,
) -> Result<()> {
    let [counterparty, contract] = committent.parties();
    if !vat.is_zero() {
        let service = CommittentReportHeader::read(&doc.header)?.fee_service;
        set.entry(liability::direct(
            GlEntry::between(
                acc::REVENUE_SERVICES.account(),
                acc::TAX_LIABILITIES.account(),
                vat,
            )
            .dr_subs([service.id()])
            .content(format!(
                "Податкові зобов'язання з ПДВ на винагороду, {}",
                doc.number
            )),
            liability::vat_tax_id(ctx)?.as_deref(),
        ));
    }
    set.movement(
        VatEvent::new(VatDirection::Out.code(), SHIPMENT)
            .party(counterparty, contract)
            .amounts(fee, vat)
            .rate(&VatRates::on(ctx, doc.date)?, rate_code(Some(rate)))
            .attrs(VatEventAttrs {
                vat_rate: Some(rate),
                doc_type: Some(CommittentReport::CODE.to_string()),
                ..Default::default()
            })
            .movement(),
    );
    Ok(())
}

/// The error of a row that reports more goods than were sold and not reported.
fn more_than_sold(
    ctx: &PostingCtx<'_>,
    row: usize,
    goods: &GoodsItem,
    left: Qty,
) -> Result<FieldError> {
    let text = format!(
        "«{}» — у звіті {}, а продано й ще не показано комітентові {}",
        ctx.catalog_item_of(Item::CODE, &goods.item.id())?.name,
        format::qty(goods.qty),
        format::qty(left)
    );
    Ok(FieldError::new(
        path(CommittentReportTables::F.goods, row, G.qty),
        row_msg(GOODS_LABEL, row, &text),
    ))
}

/// Invariants of the report: a contract in hryvnias, at least one row, a fee within the proceeds,
/// an ordered period.
impl DocInvariants for CommittentReport {
    type Reading = DocDraft<CommittentReport>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let h = CommittentReportHeader::F;
        check_hryvnia(ctx, doc.header.contract, h.contract, errors)?;
        check_tax_system(ctx, &doc.doc.org, doc.doc.date, h.contract, errors)?;
        check_goods(
            ctx,
            (&doc.doc.org, doc.doc.date),
            CommittentReportTables::F.goods,
            &doc.tables.goods,
            None,
            errors,
        )?;
        let fee = doc.doc.header.read_or_default(h.fee_amount)?;
        let total = doc
            .doc
            .totals
            .read_or_default(CommittentReportTotals::F.total)?;
        if fee.is_negative() || (total.is_positive() && fee > total) {
            errors.push(FieldError::new(
                h.fee_amount.name(),
                "Винагорода — від нуля до суми виручки",
            ));
        }
        if let (Some(from), Some(to)) = (doc.header.period_from, doc.header.period_to)
            && to < from
        {
            errors.push(FieldError::new(
                h.period_to.name(),
                "Кінець звітного періоду раніше за початок",
            ));
        }
        Ok(())
    }
}

/// The line of the report for our tax invoice: the service of the fee.
impl supply::SupplyLines for CommittentReport {
    fn supply_lines(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
    ) -> Result<Vec<SupplyLine>> {
        let f = CommittentReportHeader::F;
        let Some(service) = doc.header.read(f.fee_service)? else {
            return Ok(Vec::new());
        };
        let fee = doc.header.read_or_default(f.fee_amount)?;
        let (rate, vat) = fee_vat(ctx, doc, fee, Some(service))?;
        let Some(rate) = rate.filter(|_| fee.is_positive()) else {
            return Ok(Vec::new());
        };
        let card = ctx.catalog_item_of(Item::CODE, &service.id())?;
        let one = Qty::from_int(1);
        Ok(vec![SupplyLine {
            table: String::new(),
            row: 0,
            item: Some(service.id()),
            description: card.name.clone(),
            code: supply::item_code(&card)?,
            service: true,
            unit: card.data.read(ItemData::F.unit)?.map(|u| u.id()),
            qty: one,
            net_price: (fee - vat).unit_price(one),
            weight: Exact::from(fee),
            rate: rate.code().to_string(),
            change: LineChange::Supply,
            free: false,
            date: None,
            vat: None,
        }])
    }
}

/// «Звіт комітентові» на підставі «Продажу товарів комітента»: the committent, the contract of
/// commission and the goods of the sale not reported yet.
impl FromBasis<GoodsSale> for CommittentReport {
    fn from_basis(
        basis: &DocDraft<GoodsSale>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let h = CommittentReportHeader::F;
        doc.header
            .write_opt(h.counterparty, basis.header.committent);
        doc.header
            .write_opt(h.contract, basis.header.committent_contract);

        let left = taken.rest(|took| sale_left(ctx, basis, doc, took))?;
        let rows = remainder::rows_left(&basis.tables.goods, left.get(), |line, qty| {
            let mut row = Row::new();
            row.write_opt(G.item, line.goods.item);
            row.write(G.qty, qty);
            row
        });
        *doc.rows_mut(CommittentReportTables::F.goods.name()) = rows;
        Ok(left.map(|_| ()))
    }
}

/// What the report `doc` may still show of every row of the sale `basis`: the sale less what the
/// posted reports on it showed, and no more than the contract has sold and not reported.
fn sale_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    basis: &DocDraft<GoodsSale>,
    doc: &Document,
    took: &[Document],
) -> Result<Vec<Qty>> {
    let taken = remainder::taken_items(
        took,
        &[TakingRows {
            doc_type: CommittentReport::CODE,
            table: CommittentReportTables::F.goods.name(),
            item: G.item.any(),
            qty: &[G.qty.any()],
        }],
    )?;
    let deal = (basis.header.committent, basis.header.committent_contract);
    let held = match deal {
        (Some(counterparty), Some(contract)) => {
            let owner = Owner {
                counterparty,
                contract,
            };
            let sold = sold_goods(ctx, doc, owner)?;
            Some(sold.into_iter().map(|(item, s)| (item, s.qty)).collect())
        }
        _ => None,
    };
    Ok(remainder::left_of_rows(
        basis
            .tables
            .goods
            .iter()
            .map(|r| (r.goods.item, r.goods.qty)),
        taken,
        held,
    ))
}

/// Registers the document type with its print form.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(CommittentReportType)
        .print(print::committent_report_form::CommittentReportForm)
        .typed::<CommittentReport>()
        .supply_lines(&[SellerCap::Sells])
        .invariants()
        .based_on::<GoodsSale>();
}
