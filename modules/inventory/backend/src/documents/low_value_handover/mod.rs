//! «Передача МШП в експлуатацію» (`inventory.low_value_handover`): low-value items leave the
//! warehouse for the use of a responsible person.
//!
//! НП(С)БО 9 п. 23; Інструкція № 291, рахунок 22: their whole cost is written off, Дт 23 / 91 / 92 /
//! 93 / 949 / 809 / 84 Кт 22 (one costing request per row), and from then on the program counts them
//! by quantity: + in the register `inventory.low_value_in_use` for the person and the place.
//!
//! The source «Уже в експлуатації» ([`HandoverSource::InUseBefore`]) enters the items whose cost was
//! written off earlier (before the accounting in the program, or by «Списання товарів» or
//! «Накладна-вимога»): only the register moves, without entries.

/// Print forms of the document.
pub mod print {
    pub mod low_value_handover_act;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{CostAddress, DraftAddress};
use module_sdk_ledger::core_catalogs::{Division, Item, Predefined, Warehouse};
use module_sdk_ledger::document::cost_columns;
use module_sdk_ledger::kinds::{Employee, ExpenseItem};
use module_sdk_ledger::meta::derived::{self, DeriveScope};
use module_sdk_ledger::meta::{Condition, total_labels};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::MovesStock;
use module_sdk_ledger::stock::register::StockRecord;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, FieldEnum, FieldSet, Kind, Ref,
    TypedRow,
};

use super::common::{IssueTotals, estimate_issue_amounts, not_group};
use super::low_value::{self, Holder, ITEMS_LABEL};
use crate::model::accounts::{StockAccounts, refuse_sale_store};
use crate::model::items;
use crate::registers::LowValueRecord;

module_sdk_ledger::document_kind!(
    /// «Передача МШП в експлуатацію».
    pub LowValueHandover = "inventory.low_value_handover"
);
module_sdk_ledger::typed_document!(
    LowValueHandover => header = LowValueHandoverHeader, tables = LowValueHandoverTables,
    totals = IssueTotals
);

/// Where the items come from.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoverSource {
    /// From a warehouse, with their cost written off.
    #[value(code = "WAREHOUSE", label = "Зі складу")]
    Warehouse,
    /// In use already, their cost written off earlier.
    #[value(
        code = "IN_USE_BEFORE",
        label = "Уже в експлуатації (вартість списано раніше)"
    )]
    InUseBefore,
}

/// The account the cost of the items goes to: those that correspond with a credit of 22 in
/// Інструкція № 291 for use in the business.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandoverAccount {
    #[value(code = acc::ADMINISTRATIVE_EXPENSES.code(), label = "92 Адміністративні витрати")]
    Administrative,
    #[value(code = acc::SELLING_EXPENSES.code(), label = "93 Витрати на збут")]
    Selling,
    #[value(code = acc::OVERHEADS.code(), label = "91 Загальновиробничі витрати")]
    Overheads,
    #[value(code = acc::PRODUCTION.code(), label = "23 Виробництво")]
    Production,
    #[value(
        code = acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
        label = "949 Інші витрати операційної діяльності"
    )]
    OtherOperating,
    #[value(code = acc::OTHER_MATERIAL_COSTS.code(), label = "809 Інші матеріальні витрати")]
    OtherMaterial,
    #[value(code = acc::OTHER_OPERATING_COSTS.code(), label = "84 Інші операційні витрати")]
    OtherCosts,
}

impl HandoverAccount {
    /// The expense item the account suggests.
    fn expense_item(self) -> Predefined<ExpenseItem> {
        match self {
            HandoverAccount::Production => items::PRODUCTION_MATERIALS,
            HandoverAccount::Overheads => items::OVERHEAD_MATERIALS,
            HandoverAccount::Administrative
            | HandoverAccount::Selling
            | HandoverAccount::OtherOperating
            | HandoverAccount::OtherMaterial
            | HandoverAccount::OtherCosts => ExpenseItem::MATERIALS,
        }
    }
}

/// The rule of «Рахунок витрат» for items from a warehouse: the account the accountant chose, 92 if
/// none, with the expense item of that account. Items whose cost was written off earlier have none.
pub const ADDRESS_RULE: &str = "inventory.lowValueHandoverAddress";

/// [`ADDRESS_RULE`] for the document of `scope`.
pub(crate) fn derive_address(ctx: &ReadCtx<'_>, scope: &DeriveScope<'_>) -> Result<Option<Value>> {
    let f = LowValueHandoverHeader::F;
    let source = scope
        .value(f.source)
        .and_then(Value::as_str)
        .and_then(HandoverSource::parse);
    if source == Some(HandoverSource::InUseBefore) {
        return Ok(None);
    }
    let account = match chosen_account(scope) {
        Some(chosen) => chosen,
        None => HandoverAccount::Administrative,
    };
    let mut r = Row::new();
    r.set_address_account(f.expense, Some(account.code()));
    if let Some(item) = account.expense_item().find(ctx)? {
        r.set_address_value(f.expense, ExpenseItem::CODE, Some(item.id()));
    }
    // The division and the product the accountant added stay with the address.
    Ok(r.into_iter().next().map(|(_, v)| {
        derived::with_added_analytics(v, scope.value(f.expense), &[ExpenseItem::CODE])
    }))
}

/// The account of the address in the form.
fn chosen_account(scope: &DeriveScope<'_>) -> Option<HandoverAccount> {
    scope
        .header
        .address_account(LowValueHandoverHeader::F.expense)
        .and_then(HandoverAccount::parse)
}

/// [`ADDRESS_RULE`] forced on an address that names an account without its expense item.
pub(crate) fn complete_address(
    ctx: &ReadCtx<'_>,
    scope: &DeriveScope<'_>,
) -> Result<Option<Value>> {
    let item = scope
        .header
        .address_value(LowValueHandoverHeader::F.expense, ExpenseItem::CODE);
    if chosen_account(scope).is_none() || item.is_some() {
        return Ok(None);
    }
    derive_address(ctx, scope)
}

/// The header of «Передача МШП в експлуатацію».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct LowValueHandoverHeader {
    #[field(
        label = "Звідки предмети",
        default_value(json!(HandoverSource::Warehouse.code())),
        hint = "«Уже в експлуатації» — для предметів, вартість яких списано раніше: проводок не буде, лише кількісний облік"
    )]
    pub source: HandoverSource,
    #[field(
        label = "Склад",
        visible_when(Condition::field_in(Self::F.source, &[HandoverSource::Warehouse.code()]))
    )]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(label = "Матеріально відповідальна особа", meta = module_sdk_ledger::people::mvo)]
    pub responsible: Ref<Employee>,
    #[field(
        label = "Місце експлуатації",
        hint = "Підрозділ, де використовують предмети. Програма підставляє підрозділ відповідальної особи",
        meta = low_value::place,
        derived(low_value::PLACE_OF_RECEIVER, &["responsible", "date"])
    )]
    pub division: Option<Ref<Division>>,
    #[field(
        label = "Рахунок витрат",
        hint = "Куди списати вартість предметів: 92, 93, 91, 23, 949 (з класом 8 — 809, 84)",
        meta = handover_address,
        derived(ADDRESS_RULE, &["source"]),
        visible_when(Condition::field_in(Self::F.source, &[HandoverSource::Warehouse.code()]))
    )]
    pub expense: Option<CostAddress>,
}

/// The cost address of the handover: one of [`HandoverAccount`]; the expense item; the division
/// (23, 91) and the product (23).
fn handover_address(f: FieldMeta) -> FieldMeta {
    let accounts: Vec<&str> = HandoverAccount::ALL.iter().map(|a| a.code()).collect();
    f.address_account(|a| {
        a.choice(ChoiceParam::values(module_sdk_ledger::meta::ACCOUNT_PARAM, &accounts).message(
            "Рахунок {value} не підходить для передачі МШП в експлуатацію: оберіть 23, 91, 92, 93, 949, 809 або 84",
        ))
    })
    .address_part::<ExpenseItem>("Стаття витрат", |p| {
        p.required()
            .choice(not_group("«{value}» — група статей витрат, оберіть статтю"))
    })
    .address_part::<Division>("Підрозділ", |p| {
        p.hint("Для рахунків 23 і 91: підрозділ, на який віднесено витрати")
    })
    .address_part::<Item>("Продукція", |p| {
        p.hint("Для рахунку 23: продукція чи робота, на собівартість якої віднесено предмети")
            .choice(not_group("«{value}» — група номенклатури; оберіть продукцію чи роботу"))
    })
}

/// A row of the handover.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct HandoverLine {
    #[field(label = "Номенклатура", meta = low_value::low_value_item)]
    pub item: Ref<Item>,
    #[field(label = "Кількість")]
    pub qty: Qty,
    #[field(
        label = "Сума за собівартістю",
        read_only,
        hint = "Оцінка за даними обліку на дату документа; остаточну собівартість розраховує проведення"
    )]
    pub amount: Option<Amount>,
}

/// The table parts of «Передача МШП в експлуатацію».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct LowValueHandoverTables {
    #[table(label = ITEMS_LABEL)]
    pub items: Vec<HandoverLine>,
}

/// «Передача МШП в експлуатацію».
pub struct LowValueHandoverType;

impl DocumentType for LowValueHandoverType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            LowValueHandover::CODE,
            "Передача МШП в експлуатацію",
            "Передачі МШП в експлуатацію",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&[StockRecord::CODE, LowValueRecord::CODE])
        .number_prefix("МЕ-")
        .printable()
        .header_of::<LowValueHandoverHeader>()
        .tables_of::<LowValueHandoverTables>()
        // The items of a posted handover cost what their entries show.
        .cost_column(
            LowValueHandoverTables::F.items.name(),
            HandoverLine::F.amount.name(),
            IssueTotals::F.total.name(),
            module_sdk_ledger::stock::COSTING,
        )
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = LowValueHandoverHeader::F;
        let from_stock = doc.header.read(f.source)? != Some(HandoverSource::InUseBefore);
        let warehouse = match from_stock {
            true => doc.header.read(f.warehouse)?,
            false => None,
        };
        let total = estimate_issue_amounts(
            ctx,
            doc,
            LowValueHandoverTables::F.items,
            HandoverLine::F.amount,
            warehouse,
        )?;
        doc.totals.write(IssueTotals::F.total, total.estimate());
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = LowValueHandoverHeader::read(&doc.header)?;
        let rows = doc.table(LowValueHandoverTables::F.items)?;
        let holder = Holder {
            responsible: h.responsible,
            division: h.division,
        };
        let mut set = MovementSet::new();
        if h.source == HandoverSource::Warehouse {
            write_off(ctx, doc, &h, &rows, holder, &mut set)?;
        }
        for row in &rows {
            set.movement(holder.movement(1, row.item, row.qty));
        }
        Ok(set)
    }
}

/// The costing requests of items from the warehouse: Дт the expense account Кт 22 at cost.
fn write_off(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    h: &LowValueHandoverHeader,
    rows: &[HandoverLine],
    holder: Holder,
    set: &mut MovementSet,
) -> Result<()> {
    let f = LowValueHandoverHeader::F;
    let warehouse = h
        .warehouse
        .ok_or_else(|| Error::field(f.warehouse.name(), NO_WAREHOUSE))?;
    let expense = h
        .expense
        .as_ref()
        .ok_or_else(|| Error::field(f.expense.name(), NO_ACCOUNT))?;
    let chart = ctx.chart()?;
    let stock = StockAccounts::for_posting(ctx)?;
    let content = format!(
        "Передача МШП в експлуатацію {}: {}",
        doc.number,
        holder.text(ctx)?
    );
    for (i, row) in rows.iter().enumerate() {
        set.cost(
            CostingRequest::of_stock(
                warehouse,
                row.item,
                row.qty,
                Account::parse(expense.account.code(), &chart)?,
            )
            .dr_analytics(&chart, &expense.analytics)
            .cr_account(&stock.of(ctx, &row.item.id())?)
            .content(content.clone())
            .line(cost_columns::cost_line(rows.len(), i, 0)?),
        );
    }
    Ok(())
}

const NO_WAREHOUSE: &str = "Оберіть склад, з якого передають предмети";
const NO_ACCOUNT: &str = "Оберіть рахунок витрат, на який списати вартість предметів";

/// The invariants: a warehouse and an account for items from stock, neither for items in use
/// already; the rows.
impl DocInvariants for LowValueHandover {
    type Reading = DocDraft<LowValueHandover>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = LowValueHandoverHeader::F;
        let h = &doc.header;
        match h.source {
            Some(HandoverSource::InUseBefore) => {
                if h.warehouse.is_some() {
                    errors.push(f.warehouse.error(
                        "Предмети вже в експлуатації, їх вартість списано раніше: приберіть склад або оберіть «Зі складу»",
                    ));
                }
            }
            Some(HandoverSource::Warehouse) | None => {
                if h.warehouse.is_none() {
                    errors.push(f.warehouse.error(NO_WAREHOUSE));
                }
                if h.expense.is_none() {
                    errors.push(f.expense.error(NO_ACCOUNT));
                }
                refuse_sale_store(ctx, &doc.doc.org, f.warehouse, h.warehouse, errors)?;
            }
        }
        let rows: Vec<_> = doc.tables.items.iter().map(|r| (r.item, r.qty)).collect();
        low_value::check_rows(&rows, errors);
        Ok(())
    }
}

/// Registers the document type with its print form and invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(LowValueHandoverType)
        .print(print::low_value_handover_act::LowValueHandoverAct)
        .moves_stock()
        .typed::<LowValueHandover>()
        .invariants();
}
