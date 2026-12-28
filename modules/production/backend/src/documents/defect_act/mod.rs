//! «Акт про брак» (`production.defect_act`; Інструкція № 291, рахунок 24 «Брак у виробництві»).
//!
//! * A final (невиправний) defect found in the shop: the planned cost of the defective units is
//!   posted by articles as Дт 24 [division, product] Кт 23 [article, division, product]. For a
//!   product without a planned cost (an enterprise that costs only at the actual cost) the act is
//!   posted without a valuation: the closing values the defect at the month's actual cost of a unit
//!   and posts Дт 24 Кт 23 by articles itself (the step of the division's level), as it values
//!   output without a plan.
//! * A final defect found in the finished goods warehouse: written off at cost, Дт 24 Кт 26 (25).
//! * A fixable defect gets no entries from the act: the costs of fixing come by requisitions on 24.
//! * Returnable materials of the defect: Дт 209 (20x) Кт 24 at the price of possible use.
//! * Recovery from the culpable person: Дт 375 Кт 24; a claim to the supplier: Дт 374 Кт 24.
//!
//! Closing step 33 writes off the balance of 24: within the norms to the cost of the product (Дт 23
//! \[defects\]), above the norms to the cost of sales (Дт 901 / 903), as НП(С)БО 16 п. 11 requires
//! for above-normal production costs.
//!
//! **External defect** (Інструкція № 291, рахунок 24: «Брак продукції поділяється на зовнішній,
//! тобто виявлений споживачем і пред'явлений для відшкодування збитків, та внутрішній»): an act
//! «Виявлено покупцем» is entered on the basis of the return from the buyer («Повернення товарів
//! від покупця», which has already posted Дт 26 Кт 901 at the cost of the return), with the number
//! and date of the claim. The returned units are written off at that cost, Дт 24 Кт 26 (25), but no
//! more than the buyer returned. An external defect is never within the norms (the technological
//! norms are those of the internal defect, НП(С)БО 16 п. 14), so its loss always goes to the cost
//! of sales at the closing. The materials of the defect are goods used outside the business
//! activity. With the conditional supply mark (set automatically for a VAT payer), the act charges
//! VAT liabilities on what was bought with VAT for the units ([`crate::queries::loss_base`]), Дт 949
//! Кт 641, and the consolidated tax invoice of type 13 (пп. «г» п. 198.5, п. 189.1 ПКУ; a provisional decision,
//! the question is open). A final defect above the norms found in the shop or in the warehouse is
//! treated the same way: the mark is set automatically for a VAT payer, and if it is removed, a
//! warning names the position of ДПС. Within the norms there are no liabilities. The warranty repair of a sold product is not recorded
//! by this act but by «Списання товарів»: on 473 within the provision and on 93 beyond it.

mod repaired;
mod valuation;

/// Print forms of the document.
pub mod print {
    pub mod defect_act_form;
}

pub(crate) use repaired::{RepairedAct, fixable_acts, read_act, repaired_act};
pub(crate) use valuation::{
    closing_correction, closing_valuation, over_compensated, valued_by_closing,
};

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::{CounterpartyData, CounterpartyKind};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Counterparty, Division, Employee, ExpenseItem, Item, Warehouse};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventRecord;
use module_sdk_ledger::rule_start::acts_on;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::stock::MovesStock;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldId,
    FieldSet, Kind, Ref, RegisterRecord, TableId, TypedRow,
};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::compensated::{LossNature, LossRow, PRODUCT_BASE_BY_PURCHASES};
use module_sdk_ledger::{App, BaseDate, Cap};

use super::common::{
    check_division, check_product, item, path, row_msg, stock_account, stock_receipt,
};
use crate::domain::calc::sub_ids;
use crate::model::SECTION;
use crate::model::catalogs::prod_bom::spec_for;
use crate::model::fields;
use crate::model::plan::planned;
use crate::queries::loss_base::{Loss, LossBase, base_by_norms, loss_base};
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::notice::Notice;

module_sdk_ledger::document_kind!(
    /// «Акт про брак».
    pub DefectAct = "production.defect_act"
);
module_sdk_ledger::typed_document!(
    DefectAct => header = DefectActHeader, tables = DefectActTables, totals = DefectActTotals
);

/// Code of the document type.
pub const DEFECT_ACT: &str = DefectAct::CODE;

/// The kind of a defect.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefectKind {
    #[value(code = "FINAL", label = "Невиправний (остаточний)")]
    Final,
    #[value(code = "FIXABLE", label = "Виправний")]
    Fixable,
}

/// Where a defect was found.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefectSource {
    #[value(
        code = "PRODUCTION",
        label = "Виявлено у виробництві (оцінка — з рахунку 23)"
    )]
    Production,
    #[value(
        code = "WAREHOUSE",
        label = "Виявлено на складі готової продукції (оцінка — з рахунку 26/25)"
    )]
    Warehouse,
    /// The external defect (Інструкція № 291, рахунок 24), on the basis of the return from the
    /// buyer.
    #[value(
        code = "CUSTOMER",
        label = "Виявлено покупцем (зовнішній брак, на підставі повернення; оцінка — з рахунку 26/25)"
    )]
    Customer,
}

impl DefectSource {
    /// Whether the defective units are written off from the stock at cost (Дт 24 Кт 26 / 25): the
    /// defect of the finished goods warehouse and the external defect the buyer returned.
    pub fn from_stock(self) -> bool {
        match self {
            DefectSource::Warehouse | DefectSource::Customer => true,
            DefectSource::Production => false,
        }
    }
}

/// The basis of an external defect: a return of goods supplied to a customer. It is a document type
/// of another module that declares this capability (`mod-trade`, «Повернення товарів від покупця»);
/// this module does not depend on it.
fn customer_return() -> Cap {
    Cap::SupplyReturn(Side::Customer)
}

/// Whether `doc` is a return from the buyer (the type declares [`customer_return`]).
fn is_customer_return(app: &App, doc: &Document) -> bool {
    app.documents_with(customer_return())
        .contains(&doc.doc_type)
}

/// The goods table of a return that the act reads (the rows of a supply document).
const RETURN_GOODS: &str = "goods";

/// The header of a buyer return as the act reads it: its warehouse.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct ReturnHeaderView {
    #[field(no_meta)]
    warehouse: Option<Ref<Warehouse>>,
}

/// A goods row of a return as the act reads it: the item and its quantity.
#[derive(DocFields, Debug, Clone, PartialEq)]
struct ReturnGoodsView {
    #[field(no_meta)]
    item: Option<Ref<Item>>,
    #[field(no_meta, default)]
    qty: Qty,
}

pub const DEFECT_KINDS: &[(&str, &str)] = DefectKind::OPTIONS;
pub const DEFECT_SOURCES: &[(&str, &str)] = DefectSource::OPTIONS;

/// The header of «Акт про брак».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DefectActHeader {
    #[field(key, label = "Підрозділ", meta = fields::division_choices)]
    pub division: Ref<Division>,
    #[field(
        label = "Продукт",
        hint = "Брак у виробництві оцінюється за плановою собівартістю продукту; без неї — при закритті місяця за фактичною собівартістю одиниці",
        meta = fields::stock_product
    )]
    pub product: Ref<Item>,
    #[field(label = "Кількість бракованої продукції")]
    pub qty: Qty,
    #[field(
        key,
        label = "Вид браку",
        derived(crate::documents::derived::DEFECT, &["date"])
    )]
    pub defect_kind: DefectKind,
    #[field(
        label = "У межах норм (технологічний)",
        default_value(json!(true)),
        hint = "У межах норм — втрати входять у собівартість продукту (Дт 23); понад норми — у собівартість реалізації (Дт 901/903, НП(С)БО 16 п. 11)",
        facet = "Облік"
    )]
    pub within_norm: bool,
    #[field(
        label = "Де виявлено",
        derived(crate::documents::derived::DEFECT, &["date"])
    )]
    pub source: DefectSource,
    #[field(
        label = "Склад",
        hint = "Склад готової продукції (брак, виявлений на складі) і склад матеріалів від браку",
        facet = "Облік"
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(label = "Причина браку", ctor = text)]
    pub reason: Option<String>,
    /// The buyer's claim for an external defect.
    #[field(
        label = "Претензія покупця №",
        hint = "Для браку, виявленого покупцем: претензія, з якою покупець повернув продукцію",
        facet = "Підстава"
    )]
    pub customer_claim_number: Option<String>,
    #[field(label = "Дата претензії", facet = "Підстава")]
    pub customer_claim_date: Option<NaiveDate>,
    /// The conditional supply mark (п. 198.5 ПКУ) of an external defect and of a final defect above
    /// the norms: blank until the recalculation sets it for a VAT payer, then whatever the
    /// accountant chose.
    #[field(
        label = "Нараховувати ПЗ з ПДВ (п. 198.5 ПКУ)",
        hint = "Остаточний брак понад норми і брак, виявлений покупцем (він завжди понад норми): матеріали бракованої продукції використано не в господарській діяльності (пп. «г» п. 198.5 ПКУ). ПЗ — від вартості придбання матеріалів у браку (п. 189.1 ПКУ): Дт 949 Кт 641 (ПДВ) і зведена податкова накладна типу 13. Позначка стоїть сама, її можна зняти; у межах норм ПЗ немає",
        facet = "Облік",
        derived(
            crate::documents::derived::DEFECT_CONDITIONAL_SUPPLY,
            &["source", "defectKind", "withinNorm"]
        )
    )]
    pub conditional_supply: Option<bool>,
    /// The base of the liabilities instead of the calculated one.
    #[field(
        label = "База ПЗ з ПДВ",
        hint = "Порожньо — програма рахує сама: матеріали з планової собівартості браку (без неї — за специфікацією і вимогами місяця), куплені з ПДВ. Впишіть суму, якщо вартість придбання відома точніше",
        facet = "Облік",
        min(0),
        visible_when(Condition::field_in(DefectActHeader::F.conditional_supply, &["true"]))
    )]
    pub conditional_base: Option<Amount>,
    #[field(
        label = "Винна особа",
        hint = "Контрагент виду «Фізична особа»; на працівника створіть таку картку в довіднику «Контрагенти». З цієї особи утримують вартість браку (Дт 375)",
        facet = "Розрахунки",
        meta = |f: FieldMeta| f.choice(
            ChoiceParam::values(
                CounterpartyData::F.kind.name(),
                &[CounterpartyKind::Person.code(), CounterpartyKind::Fop.code()]
            )
            .soft()
            .message("Винна особа «{value}» — не фізична особа")
        ),
        party(role = CULPABLE_PERSON, extra)
    )]
    pub culpable_person: Option<Ref<Counterparty>>,
    #[field(label = "Сума до утримання з винної особи", facet = "Розрахунки")]
    pub recovery_amount: Option<Amount>,
    #[field(
        label = "Претензія постачальнику",
        facet = "Розрахунки",
        party(role = SUPPLIER, extra)
    )]
    pub supplier: Option<Ref<Counterparty>>,
    #[field(label = "Сума претензії", facet = "Розрахунки")]
    pub claim_amount: Option<Amount>,
    /// The head of the shop: an employee record working on the date of the act.
    #[field(label = "Начальник цеху", facet = "Керівництво", meta = module_sdk_ledger::people::signer)]
    pub shop_head: Option<Ref<Employee>>,
}

/// A row of «Матеріали від браку»: returnable materials of the defect at the price of their
/// possible use.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DefectWasteLine {
    #[field(label = "Матеріал", meta = fields::waste_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(label = "Ціна можливого використання")]
    pub price: Price,
    #[field(label = "Сума", read_only)]
    pub amount: Option<Amount>,
}

/// The table parts of «Акт про брак»: the materials of the defect and the commission that signs the
/// act (the organization's employee records, `module_sdk_ledger::people::CommissionMember`).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct DefectActTables {
    #[table(label = "Матеріали від браку")]
    pub waste: Vec<DefectWasteLine>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals: the cost of the defect (its planned cost; without one the closing values it),
/// the materials of the defect.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct DefectActTotals {
    #[field(no_meta)]
    pub defect_cost: Option<Amount>,
    #[field(no_meta)]
    pub waste: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

const H: <DefectActHeader as FieldSet>::Ids = DefectActHeader::F;
pub(crate) const WASTE: TableId<DefectWasteLine, DefectActTables> = DefectActTables::F.waste;

/// «Акт про брак».
pub struct DefectActType;

impl DocumentType for DefectActType {
    fn meta(&self) -> DocumentTypeMeta {
        let w = DefectWasteLine::F;
        DocumentTypeMeta::of(DEFECT_ACT, "Акт про брак", "Акти про брак")
            .total_labels(&[
                ("defectCost", "Собівартість браку"),
                ("waste", "Відходи"),
                module_sdk_ledger::meta::total_labels::TOTAL,
            ])
            .number_prefix("АБ-")
            // A defect from the warehouse or from the buyer leaves the stock at cost.
            .header_cost(
                &[
                    DefectActTotals::F.defect_cost.name(),
                    DefectActTotals::F.total.name(),
                ],
                module_sdk_ledger::stock::COSTING,
            )
            // The totals are sums of the lines (`engine.document_lines_equal_totals`).
            .lines_total(
                DefectActTotals::F.waste.name(),
                WASTE.name(),
                w.amount.name(),
            )
            // Semantic groups: the act itself (the division, the product, the quantity, the kind,
            // where it was found and why) has no group.
            .header_of::<DefectActHeader>()
            .tables_of::<DefectActTables>()
            // The external defect is entered on the basis of the return from the buyer.
            .based_on_capability(customer_return())
            .base_date(BaseDate::consumes(
                "зовнішній брак оформлюють за поверненою покупцем продукцією",
            ))
            .base_side_none("the return only fills the product, the quantity and the warehouse of the act; the act has no counterparty, and the validation checks the quantity against the return")
            // The return only fills the product: the act names no deal.
            .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
            .moves(&[module_sdk_ledger::stock::STOCK, module_sdk_ledger::vat::VAT_EVENTS])
    }

    /// «На підставі» a buyer return: fills in an external defect of the return's first product, in
    /// its returned quantity, from the warehouse of the return.
    fn new_draft(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        based_on: Option<&Document>,
    ) -> Result<()> {
        let Some(ret) = based_on.filter(|b| is_customer_return(ctx.app(), b)) else {
            return Ok(());
        };
        // The base document gives the source: the buyer found the defect (a value taken from it).
        module_sdk_ledger::meta::derived::set_taken_value(
            &mut doc.header,
            H.source.name(),
            serde_json::json!(DefectSource::Customer.code()),
        );
        doc.header.write(H.within_norm, false);
        // saturate(input): `new_draft` reads the input of a form, card or draft before it is saved;
        // the generic save check names a malformed field
        if let Some(wh) = ReturnHeaderView::read_draft(&ret.header).value.warehouse {
            doc.header.write(H.warehouse, wh);
        }
        let first = ret
            .rows(RETURN_GOODS)
            .first()
            // saturate(input): `new_draft` reads the input of a form, card or draft before it is
            // saved; the generic save check names a malformed field
            .and_then(|r| ReturnGoodsView::read_draft(r).value.item);
        if let Some(item) = first {
            doc.header.write(H.product, item);
            doc.header.write(H.qty, returned_qty(ret, item)?);
        }
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // The kind, the place and the conditional supply mark are derived fields
        // (`documents::derived`). An external defect is never within the norms (НП(С)БО 16 п. 14:
        // the norms are the technological losses of the shop).
        let external = doc.header.read(H.source)? == Some(DefectSource::Customer);
        if external {
            doc.header.write(H.within_norm, false);
        } else if !doc.header.contains_key(H.within_norm.name()) {
            doc.header.write(H.within_norm, true);
        }
        let w = DefectWasteLine::F;
        let mut waste = Amount::ZERO;
        for row in doc.rows_mut(WASTE.name()) {
            let a =
                // saturate: waste without its price or quantity yet has no amount
                row.read(w.price)?.unwrap_or(Price::ZERO) * row.read(w.qty)?.unwrap_or(Qty::ZERO);
            row.write(w.amount, a);
            waste += a;
        }
        let h = DefectActHeader::read_draft(&doc.header).strict()?;
        let cost = if h.defect_kind == Some(DefectKind::Final)
            && !h.source.is_some_and(DefectSource::from_stock)
            && let Some(p) = h.product
            && let Some(plan) = planned(ctx, &doc.org, p, doc.date)?
        {
            // saturate: a quantity not typed yet counts as zero in the fill
            plan.amounts(h.qty.unwrap_or(Qty::ZERO))
                .iter()
                .map(|(_, a)| *a)
                .sum()
        } else {
            Amount::ZERO
        };
        // Without a planned cost the defect is valued at the actual cost by the closing.
        DefectActTotals {
            defect_cost: Some(cost),
            waste: Some(waste),
            total: Some(cost),
        }
        .write(&mut doc.totals);
        Ok(())
    }

    /// The warnings of an external defect, and of a final defect above the norms: a VAT payer
    /// has taken off the mark of the conditional supply, or the product has no planned cost (so
    /// there is no base for the liabilities).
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
        // saturate(input): `check` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = DefectActHeader::read_draft(&doc.header).value;

        let own = above_norm(&h);
        if (h.source != Some(DefectSource::Customer) && !own)
            || !ctx.is_vat_payer(&doc.org, doc.date)?
        {
            return Ok(());
        }

        if h.conditional_supply != Some(true) {
            out.notice(Notice::on(
                if own {
                    ProductionNotice::DefectAboveNormNoVat
                } else {
                    ProductionNotice::DefectCustomerNoVat
                },
                FieldError::new(
                H.conditional_supply.name(),
                if own {
                    // A provisional decision: every position of ДПС found is in favor of charging
                    // the liabilities.
                    "Позначку «Нараховувати ПЗ з ПДВ» знято: акт проведено без податкових зобов'язань. Позиція ДПС (ЗІР 101.07 № 43739, 101.04 № 31344): на матеріали, з яких виготовлено остаточний брак понад норми і які не можна використати за призначенням, нараховують ПЗ за п. 198.5 ПКУ від вартості їх придбання (п. 189.1) — зведена ПН типу 13. Зняття позначки — ризик донарахування й штрафу"
                } else {
                    "Позначку «Нараховувати ПЗ з ПДВ» знято. Матеріали продукції, повернутої покупцем як брак, використано не в господарській діяльності (пп. «г» п. 198.5 ПКУ): ПЗ з ПДВ від вартості матеріалів і зведена ПН типу 13"
                },
            )));
        } else if h.conditional_base.is_none()
            && let Some(p) = h.product
            && planned(ctx, &doc.org, p, doc.date)?.is_none()
            && !has_norms(ctx, doc, p)?
        {
            out.notice(Notice::on(
                ProductionNotice::DefectVatNoPlanned,
                FieldError::new(
                H.product.name(),
                "Продукт не має ні планової собівартості, ні специфікації з матеріалами: вартість матеріалів у браку невідома, ПЗ з ПДВ (п. 198.5 ПКУ) акт не нарахує. Складіть специфікацію, задайте планову собівартість документом «Встановлення планової собівартості» або впишіть суму в поле «База ПЗ з ПДВ»",
            )));
        }
        Ok(())
    }

    /// What the calculated base of the liabilities did not know ([`super::conditional`]).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let h = DefectActHeader::read_draft(&doc.header).strict()?;
        if let Some((product, base)) = materials_base(ctx, doc, &h)? {
            let at = H.conditional_base.name();
            out.notices(super::conditional::base_notices(ctx, product, &base, at)?);
        } else if let Some((product, _)) = charged_units(ctx, doc, &h)?
            && has_norms(ctx, doc, product)?
        {
            let text = if acts_on(ctx, &doc.org, &PRODUCT_BASE_BY_PURCHASES, doc.date)? {
                "Продукт не має планової собівартості, а матеріалів за його специфікацією на нього в місяці ще не відпущено: вартість матеріалів у браку невідома, ПЗ з ПДВ (п. 198.5 ПКУ) акт не нарахував. Проведіть вимоги й перепроведіть акт, задайте планову собівартість або впишіть суму в поле «База ПЗ з ПДВ»"
            } else {
                "Продукт не має планової собівартості: вартість матеріалів у браку невідома, ПЗ з ПДВ (п. 198.5 ПКУ) акт не нарахував. За специфікацією і вимогами програма рахує базу лише після місяців, які до оновлення закрито або за які подано декларацію з ПДВ. Задайте планову собівартість документом «Встановлення планової собівартості» або впишіть суму в поле «База ПЗ з ПДВ»"
            };
            out.notice(Notice::on(
                ProductionNotice::DefectVatNoPlanned,
                FieldError::new(H.product.name(), text),
            ));
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let act = Act {
            ctx,
            doc,
            chart: ctx.chart()?,
            header: DefectActHeader::read(&doc.header)?,
        };

        let mut set = MovementSet::new();
        match (act.header.defect_kind, act.header.source) {
            (DefectKind::Final, DefectSource::Warehouse | DefectSource::Customer) => {
                act.write_off_stock(&mut set)?;
            }
            (DefectKind::Final, DefectSource::Production) => act.write_off_in_shop(&mut set)?,
            // A fixable defect has no entries itself: the costs of fixing come by requisitions.
            (
                DefectKind::Fixable,
                DefectSource::Production | DefectSource::Warehouse | DefectSource::Customer,
            ) => {}
        }
        act.returnable_materials(&mut set)?;
        act.recovery(&mut set)?;
        Ok(set)
    }
}

/// A defect act being posted.
struct Act<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    chart: Chart,
    header: DefectActHeader,
}

impl Act<'_, '_> {
    /// The subconto of 24: the division and the product.
    fn defect_subs(&self) -> Result<Vec<(&'static str, Id)>> {
        sub_ids(&[
            (Division::CODE, self.header.division.to_string()),
            (Item::CODE, self.header.product.to_string()),
        ])
    }

    fn warehouse(&self) -> Result<Ref<Warehouse>> {
        self.header
            .warehouse
            .ok_or_else(|| Error::field(H.warehouse.name(), "Не заповнено поле «Склад»"))
    }

    /// The stock account of an item; `missing` is the error of an item without a card.
    fn stock_account(&self, id: Ref<Item>, missing: &str) -> Result<Account> {
        let card = item(self.ctx, Some(id))?.ok_or_else(|| Error::validation(missing))?;
        stock_account(self.ctx, &self.doc.org, &card, self.doc.date)
    }

    /// The defective units leave the warehouse at cost: found there, or returned by the buyer.
    fn write_off_stock(&self, set: &mut MovementSet) -> Result<()> {
        let (header, number) = (&self.header, &self.doc.number);
        let warehouse = self.warehouse()?;
        let credit = self.stock_account(
            header.product,
            "Продукт не знайдено в довіднику «Номенклатура»",
        )?;
        let content = match header.source {
            DefectSource::Customer => format!("Зовнішній брак, повернутий покупцем, {number}"),
            DefectSource::Warehouse | DefectSource::Production => {
                format!("Брак готової продукції на складі, {number}")
            }
        };
        set.cost(
            CostingRequest::of_stock(
                warehouse,
                header.product,
                header.qty,
                acc::PRODUCTION_DEFECTS.account(),
            )
            .dr_by_kind(&self.chart, self.defect_subs()?)
            .cr_account(&credit)
            .content(content),
        );
        materials_supply(self.ctx, self.doc, set)
    }

    /// The defective units leave the shop at the planned cost by articles; without a plan the
    /// closing values them.
    fn write_off_in_shop(&self, set: &mut MovementSet) -> Result<()> {
        let header = &self.header;
        materials_supply(self.ctx, self.doc, set)?;
        let Some(plan) = planned(self.ctx, &self.doc.org, header.product, self.doc.date)? else {
            return Ok(());
        };
        for (article, amount) in plan.amounts(header.qty) {
            let production = [
                (ExpenseItem::CODE, article.to_string()),
                (Division::CODE, header.division.to_string()),
                (Item::CODE, header.product.to_string()),
            ];
            set.entry(
                GlEntry::between(
                    acc::PRODUCTION_DEFECTS.account(),
                    acc::PRODUCTION.account(),
                    amount,
                )
                .dr_by_kind(&self.chart, self.defect_subs()?)
                .cr_by_kind(&self.chart, sub_ids(&production)?)
                .content(format!("Брак продукції, {}", self.doc.number)),
            );
        }
        Ok(())
    }

    /// The materials of the defect at the price of possible use.
    fn returnable_materials(&self, set: &mut MovementSet) -> Result<()> {
        for row in self.doc.table(WASTE)? {
            let amount = row.price * row.qty;
            let warehouse = self.warehouse()?;
            let account =
                self.stock_account(row.item, "Матеріал не знайдено в довіднику «Номенклатура»")?;
            set.entry(
                GlEntry::between(account, acc::PRODUCTION_DEFECTS.account(), amount)
                    .dr_subs([row.item.to_string(), warehouse.to_string()])
                    .dr_qty(row.qty)
                    .cr_by_kind(&self.chart, self.defect_subs()?)
                    .content(format!(
                        "Оприбуткування матеріалів від браку, {}",
                        self.doc.number
                    )),
            );
            set.movement(stock_receipt(
                warehouse,
                row.item,
                self.doc.id,
                row.qty,
                amount,
            ));
        }
        Ok(())
    }

    /// What the culpable person and the supplier compensate.
    fn recovery(&self, set: &mut MovementSet) -> Result<()> {
        let (header, number) = (&self.header, &self.doc.number);
        if let Some(culprit) = header.culpable_person {
            set.entry(
                GlEntry::between(
                    acc::DAMAGES_RECEIVABLE.account(),
                    acc::PRODUCTION_DEFECTS.account(),
                    // saturate: a blank recovery amount is zero
                    header.recovery_amount.unwrap_or(Amount::ZERO),
                )
                .dr_subs([culprit.to_string()])
                .cr_by_kind(&self.chart, self.defect_subs()?)
                .content(format!(
                    "Вартість браку до утримання з винної особи, {number}"
                )),
            );
        }
        if let Some(supplier) = header.supplier {
            set.entry(
                GlEntry::between(
                    acc::CLAIMS.account(),
                    acc::PRODUCTION_DEFECTS.account(),
                    // saturate: a blank claim amount is zero
                    header.claim_amount.unwrap_or(Amount::ZERO),
                )
                .dr_subs([supplier.to_string()])
                .cr_by_kind(&self.chart, self.defect_subs()?)
                .content(format!("Претензія постачальнику за брак, {number}")),
            );
        }
        Ok(())
    }
}

/// A person and an amount go together: both or neither, the amount positive.
fn pair(
    (who, person): (
        FieldId<Ref<Counterparty>, DefectActHeader>,
        Option<Ref<Counterparty>>,
    ),
    (amount, sum): (FieldId<Amount, DefectActHeader>, Option<Amount>),
    who_label: &str,
    amount_label: &str,
    errors: &mut Vec<FieldError>,
) {
    // saturate: no sum means zero
    let sum = sum.unwrap_or(Amount::ZERO);
    match person {
        Some(_) if !sum.is_positive() => errors.push(FieldError::new(
            amount.name(),
            format!("Вкажіть {amount_label}: вона має бути більшою за нуль"),
        )),
        None if !sum.is_zero() => {
            errors.push(FieldError::new(who.name(), format!("Вкажіть {who_label}")))
        }
        _ => {}
    }
}

/// The invariants of «Акт про брак» (`module_sdk_ledger::typed::DocInvariants`): they check the
/// division, the product and its quantity, the warehouse, the materials from the defect, and the
/// culpable person and the supplier with their amounts.
impl DocInvariants for DefectAct {
    type Reading = DocDraft<DefectAct>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            DefectActTables::F.commission,
            &doc.tables.commission,
            // The document has no materially responsible person.
            None,
            errors,
        );
        let h = &doc.header;
        let rows = &doc.tables.waste;
        let w = DefectWasteLine::F;

        check_division(ctx, &doc.doc, H.division.name(), h.division, errors)?;
        check_product(
            ctx,
            H.product.name(),
            None,
            h.product,
            fields::PRODUCT_KINDS,
            errors,
        )?;
        if !h.qty.is_some_and(|v| v.is_positive()) {
            errors.push(FieldError::new(
                H.qty.name(),
                "Кількість бракованої продукції має бути більшою за нуль",
            ));
        }
        if h.source == Some(DefectSource::Warehouse) {
            if h.defect_kind != Some(DefectKind::Final) {
                errors.push(FieldError::new(
                    H.defect_kind.name(),
                    "Брак, виявлений на складі, оформлюють як невиправний; виправлення продукції — окремими вимогами на рахунок 24",
                ));
            }
            if h.warehouse.is_none() {
                errors.push(FieldError::new(
                    H.warehouse.name(),
                    "Вкажіть склад, на якому виявлено брак",
                ));
            }
        }
        if h.source == Some(DefectSource::Customer) {
            check_external(ctx, doc, errors)?;
        }
        if !rows.is_empty() && h.warehouse.is_none() {
            errors.push(FieldError::new(
                H.warehouse.name(),
                "Вкажіть склад, на який оприбутковуються матеріали від браку",
            ));
        }

        let (name, label) = (WASTE.name(), WASTE.label());
        for (i, row) in rows.iter().enumerate() {
            check_product(
                ctx,
                &path(name, i, w.item.name()),
                Some((label, i)),
                row.item,
                fields::WASTE_KINDS,
                errors,
            )?;
            if !row.qty.is_some_and(|v| v.is_positive()) {
                errors.push(FieldError::new(
                    path(name, i, w.qty.name()),
                    row_msg(label, i, "кількість має бути більшою за нуль"),
                ));
            }
            if row.price.is_some_and(|p| p.is_negative()) {
                errors.push(FieldError::new(
                    path(name, i, w.price.name()),
                    row_msg(label, i, "ціна не може бути від'ємною"),
                ));
            }
        }

        pair(
            (H.culpable_person, h.culpable_person),
            (H.recovery_amount, h.recovery_amount),
            "винну особу",
            "суму до утримання",
            errors,
        );
        pair(
            (H.supplier, h.supplier),
            (H.claim_amount, h.claim_amount),
            "постачальника",
            "суму претензії",
            errors,
        );
        Ok(())
    }
}

/// The quantity of `product` in the goods of a buyer return.
fn returned_qty(ret: &Document, product: Ref<Item>) -> Result<Qty> {
    let mut qty = Qty::ZERO;
    for r in ret.rows(RETURN_GOODS) {
        let r = ReturnGoodsView::read_draft(r).strict()?;
        if r.item == Some(product)
            && let Some(q) = r.qty
        {
            qty += q;
        }
    }
    Ok(qty)
}

/// Checks an external defect: it is final, it has a warehouse, its basis is a buyer return (of the
/// product), and its quantity does not exceed the returned one less the external defects in other
/// acts on the same return.
fn check_external(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &DocDraft<DefectAct>,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let h = &doc.header;
    if h.defect_kind != Some(DefectKind::Final) {
        errors.push(FieldError::new(
            H.defect_kind.name(),
            "Брак, виявлений покупцем, оформлюють як невиправний; гарантійний ремонт проданої продукції — «Списанням товарів» на 473 (у межах забезпечення) або 93",
        ));
    }
    if h.warehouse.is_none() {
        errors.push(FieldError::new(
            H.warehouse.name(),
            "Вкажіть склад, на який покупець повернув браковану продукцію",
        ));
    }

    let base = match doc.doc.based_on {
        Some(id) => ctx
            .document_opt(&id)?
            .filter(|b| is_customer_return(ctx.app(), b)),
        None => None,
    };
    let Some(ret) = base else {
        errors.push(FieldError::new(
            H.source.name(),
            "Брак, виявлений покупцем (зовнішній), оформлюють на підставі документа «Повернення товарів від покупця»: введіть акт на підставі повернення",
        ));
        return Ok(());
    };
    let Some(product) = h.product else {
        return Ok(());
    };
    let returned = returned_qty(&ret, product)?;

    // Counts the external defects of the same return in other acts.
    let mut declared = Qty::ZERO;
    for other in ctx.documents_based_on(&ret.id)? {
        if other.id == doc.doc.id || other.doc_type != DEFECT_ACT || other.deletion_mark {
            continue;
        }
        // saturate(input): `check_external` reads the input of a form, card or draft before it is
        // saved; the generic save check names a malformed field
        let o = DefectActHeader::read_draft(&other.header).value;
        if o.source == Some(DefectSource::Customer)
            && o.product == Some(product)
            && let Some(q) = o.qty
        {
            declared += q;
        }
    }

    // A blank quantity is reported as an error on the quantity field.
    let Some(qty) = h.qty else {
        return Ok(());
    };
    let unit = match item(ctx, Some(product))?.and_then(|it| {
        it.data_draft::<module_sdk_ledger::core_catalogs::ItemData>()
            // saturate(input): `check_external` reads the input of a form, card or draft before it
            // is saved; the generic save check names a malformed field
            .value
            .unit
    }) {
        Some(u) => ctx.repr(&u.to_string())?,
        None => String::new(),
    };
    if qty > returned - declared {
        let rest = if declared.is_zero() {
            String::new()
        } else {
            format!(
                " (з неї {} {unit} уже оформлено іншими актами)",
                module_sdk_ledger::kernel::format_qty_ua(declared)
            )
        };
        errors.push(FieldError::new(
            H.qty.name(),
            format!(
                "Зовнішній брак оформлюється на підставі повернення від покупця: кількість браку {} {unit} більша за повернену {} {unit}{rest}",
                module_sdk_ledger::kernel::format_qty_ua(qty),
                module_sdk_ledger::kernel::format_qty_ua(returned),
            ),
        ));
    }
    Ok(())
}

/// Whether the act is a final defect above the norms, found in the shop or in the warehouse: its
/// materials are used outside the business activity like those of an external defect.
fn above_norm(h: &<DefectActHeader as FieldSet>::Draft) -> bool {
    h.defect_kind == Some(DefectKind::Final)
        && matches!(
            h.source,
            Some(DefectSource::Production | DefectSource::Warehouse)
        )
        && h.within_norm == Some(false)
}

/// Whether the materials of the defect are used outside the business activity (пп. «г» п. 198.5
/// ПКУ): an external defect, or a final defect above the norms.
fn outside_business(h: &<DefectActHeader as FieldSet>::Draft) -> bool {
    h.source == Some(DefectSource::Customer) || above_norm(h)
}

/// The product and the quantity whose materials the act charges the liabilities on.
fn charged_units(
    ctx: &dyn PostingReads,
    doc: &Document,
    h: &<DefectActHeader as FieldSet>::Draft,
) -> Result<Option<(Ref<Item>, Qty)>> {
    let (Some(true), Some(product), Some(qty)) = (h.conditional_supply, h.product, h.qty) else {
        return Ok(None);
    };
    if !outside_business(h) || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(None);
    }
    Ok(Some((product, qty)))
}

/// Whether the specification of the product in force on the date of the act names its materials.
fn has_norms(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    product: Ref<Item>,
) -> Result<bool> {
    let spec = spec_for(ctx, &doc.org, product, doc.date)?;
    Ok(spec.is_some_and(|spec| !spec.materials.is_empty()))
}

/// The base of the liabilities on the materials of the act's product: with the mark set, for a VAT
/// payer and a defect [`outside_business`]. A product without a planned cost takes the materials of
/// its specification; without them it has no base (the act's warning says so).
fn materials_base(
    ctx: &dyn PostingReads,
    doc: &Document,
    h: &<DefectActHeader as FieldSet>::Draft,
) -> Result<Option<(Ref<Item>, LossBase)>> {
    let Some((product, qty)) = charged_units(ctx, doc, h)? else {
        return Ok(None);
    };
    let amounts = match planned(ctx, &doc.org, product, doc.date)? {
        Some(plan) => plan.amounts(qty),
        None if h.conditional_base.is_some() => Vec::new(),
        None => {
            let base = base_by_norms(ctx, &doc.org, product, qty, doc.date)?;
            return Ok(base.map(|base| (product, base)));
        }
    };
    let loss = Loss {
        org: &doc.org,
        date: doc.date,
        product,
        amounts: &amounts,
        stated: h.conditional_base,
    };
    Ok(Some((product, loss_base(ctx, &loss)?)))
}

/// The base of the liabilities of an act and the VAT on it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Liabilities {
    pub base: Amount,
    pub vat: Amount,
}

/// What a posted act charged and what it would charge on the cost of the defect by the articles in
/// `amounts`: п. 189.1 ПКУ takes the purchase cost of the materials used, and the planned cost of the
/// act is only its estimate. None when the act charges nothing, or the accountant stated the base.
pub(crate) fn liabilities_at(
    ctx: &dyn PostingReads,
    act: &Id,
    amounts: &[(Ref<ExpenseItem>, Amount)],
) -> Result<Option<(Liabilities, Liabilities)>> {
    let doc = ctx.document(act)?;
    let h = DefectActHeader::read_draft(&doc.header).strict()?;
    let (Some(true), Some(product), None) = (h.conditional_supply, h.product, h.conditional_base)
    else {
        return Ok(None);
    };
    if !outside_business(&h) || !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(None);
    }
    let mut charged = Liabilities::default();
    for movement in ctx.recorder_movements(act)? {
        if movement.register == VatEventRecord::CODE {
            let event = VatEventRecord::from_reg_row(&movement.row)?;
            charged.vat += event.vat_amount;
            if let Some(base) = movement.attrs_as::<VatEventAttrs>()?.base {
                charged.base += base;
            }
        }
    }
    let loss = Loss {
        org: &doc.org,
        date: doc.date,
        product,
        amounts,
        stated: None,
    };
    let supplies = super::conditional::of_loss(ctx, doc.date, &loss_base(ctx, &loss)?)?;
    let actual = Liabilities {
        base: supplies.iter().map(|supply| supply.base).sum(),
        vat: supplies.iter().map(|supply| supply.vat).sum(),
    };
    Ok(Some((charged, actual)))
}

/// The conditional supply of the materials of a defect: the VAT on the base ([`materials_base`]).
fn materials_supply(ctx: &PostingCtx<'_>, doc: &Document, set: &mut MovementSet) -> Result<()> {
    let h = DefectActHeader::read_draft(&doc.header).strict()?;
    let Some((_, base)) = materials_base(ctx, doc, &h)? else {
        return Ok(());
    };
    let supplies = super::conditional::of_loss(ctx, doc.date, &base)?;
    let expense = (LossNature::Defect, ExpenseItem::OTHER.find(ctx)?);
    super::conditional::book(ctx, set, &supplies, expense, doc)
}

/// The goods of an act's consolidated tax invoice of type 13: the defective product of an external
/// defect or of a final defect above the norms that has the mark, not the materials of its
/// «Матеріали від браку» table.
fn supply_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Row>> {
    let h = DefectActHeader::read_draft(&doc.header).strict()?;
    let (Some(qty), Some((product, base))) = (h.qty, materials_base(ctx, doc, &h)?) else {
        return Ok(Vec::new());
    };
    Ok(LossRow::of_product(product, qty, &base.by_rate)?.supply_rows())
}

/// Registers the document type with its print forms and invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(DefectActType)
        .place(SECTION, 40)
        .print(print::defect_act_form::DefectActForm)
        .typed::<DefectAct>()
        .invariants()
        // An act without a written-off defect records nothing, so it is legally posted without
        // records: `engine.posted_has_movements`.
        .legal_path("engine.posted_has_movements")
        .moves_stock();
    // The goods of the consolidated tax invoice of type 13 of an external defect.
    let rows: module_sdk_ledger::vat::conditional::SupplyRows = supply_rows;
    m.contribute::<module_sdk_ledger::vat::conditional::ConditionalSupplyRows>(
        module_sdk_ledger::app::ByDocType::of::<DefectAct>(rows),
    );
}
