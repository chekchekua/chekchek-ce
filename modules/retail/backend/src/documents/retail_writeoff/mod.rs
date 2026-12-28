//! «Списання товарів у роздробі (нестача, природний убуток, псування)» (`retail.writeoff`).
//!
//! The sale value of a row (accounting price × quantity, or entered for a store without item
//! accounting) is split into the markup `round2(Σsale × K_t)` (allocated between the rows by sale
//! value) and the cost `sale − markup`. Entries by row kind:
//!
//! | kind | entries |
//! |---|---|
//! | `natural_loss` | Dt 947 [natural_loss] Ct 282 = cost (qty); Dt 285 Ct 282 = markup |
//! | `unknown` | Dt 947 [shortage] Ct 282 = cost; Dt 285 Ct 282 = markup; Dt 072 = cost, until the culprits are found (П(С)БО 9 п. 27) |
//! | `culpable` | Dt 947 [shortage] Ct 282 = cost; Dt 285 Ct 282 = markup; Dt 375 [person] Ct 716 [loss_recovery] = amount to recover (КМУ № 116, entered) |
//! | `spoilage` | as `unknown` (Dt 072 = cost until the culprits are found: П(С)БО 9 п. 27, Положення № 879 розд. IV п. 4 абз. 5); with a culpable person, Dt 375 Ct 716 = the amount to recover instead of 072 |
//!
//! Natural loss (наказ Мінторгу СРСР від 02.04.1987 № 88 та Інструкція до нього) applies only to a
//! shortage found by an inventory count (п. 5), on the turnover between two adjacent counts (п. 6,
//! 9), and not to piece or packaged goods (п. 7); it is written off at cost, with the rest charged
//! to the markup (п. 5). The norm is a percentage of the item group's turnover (a card of the
//! «Склад» catalog `inventory.natural_loss_norm` with the base «% до товарообороту», read through
//! the port `module_sdk_ledger::ports::NaturalLossNorms` and referred to by the capability
//! `Cap::NaturalLossNorms`); the allowed loss is `round2(turnover × percent / 100)` and never
//! exceeds the group's actual shortage. The norm is one for the whole count: the group's natural
//! loss already written off by other posted write-offs of the same count is subtracted from what is
//! allowed (п. 5, 6 Інструкції: the loss is determined once per inventory period), so splitting the
//! shortage over several documents never writes off more than the norm.
//! `retail.writeoff.fillNaturalLoss` fills the calculation and splits the rows at the boundary.
//!
//! VAT of a conditional supply (п. 198.5 ПКУ): the flag is a row property ([`CONDITIONAL_FIELD`])
//! derived from the row kind ([`loss_kind::vat_mark`]). A shortage without culprits is use outside the
//! business activity (пп. «г» п. 198.5, пп. 14.1.36 ПКУ; абз. 10 п. 198.5 by analogy) and is
//! flagged; a shortage charged to a culpable person is flagged like one without (a provisional
//! decision); spoilage is not flagged (a warning states the tax service's position, ЗІР 101.04
//! № 31344); natural loss within the norms never is. The accountant may change the flag on any row
//! except natural loss. Posting reads the stored flag: Dt 947 Ct 641 = the purchase cost of the missing
//! units bought with VAT ([`super::shortage_vat`]) × the item's rate, and
//! the event of the consolidated tax invoice of type 13, whose rows are the flagged rows
//! ([`conditional_rows`]).
//!
//! Beer and alcohol that count as sold (ПКУ пп. 14.1.212) bear the retail excise: Dt 949 Ct 641
//! (`excise.rs`).

/// Print forms of the document.
pub mod print {
    pub mod retail_writeoff_act;
}

mod excise;
pub(super) mod loss_kind;
mod natural_loss;
mod posting;
mod validate;

pub use excise::lacks_excise;
pub use natural_loss::{NormCalc, apply_natural_loss, natural_loss};

use std::collections::BTreeMap;

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Percent;
use module_sdk_ledger::kinds::{Counterparty, Item};
use module_sdk_ledger::links::Executes;
use module_sdk_ledger::meta::PartyRole;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocTables, DocTotals, FieldEnum, FieldId, FieldSet, FromBasis, Kind, Link,
    Ref, Remainder, Taken, TypedRow,
};

use super::common::{GOODS_LABEL, rate_before, scope_of, store_field_name, store_for_recalc};
use super::fields::{StoreField, inventory_choices, store_item};
use super::retail_inventory::{InventoryHeader, InventoryTables, RetailInventory, count_rows};
use super::shortage_vat::{ShortageGoods, reduced_rate_warnings};
use crate::domain::markup::no_rate_error;
use crate::model::catalogs::Store;
use crate::model::policy::{RetailPolicy, ShortageVat};
use crate::model::scope::Scope;
use crate::queries::prices::fallback_price;
use crate::queries::stock::{doc_moment, stock_balances};
use crate::registers::{RetailExciseRecord, RetailStockRecord};
use crate::rules::notices::RetailNotice;
use module_sdk_ledger::caps::refs::NaturalLossNorm;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::natural_loss::LOSS_NORM_OF_ITEM_PARAM;
use module_sdk_ledger::typed::CapRef;
use module_sdk_ledger::vat::compensated::LossRow;
use natural_loss::fill_calc_table;

module_sdk_ledger::document_kind!(
    /// «Списання товарів у роздробі».
    pub RetailWriteoff = "retail.writeoff"
);
module_sdk_ledger::typed_document!(
    RetailWriteoff => header = WriteoffHeader, tables = WriteoffTables, totals = WriteoffTotals
);

/// Code of the document type.
pub const RETAIL_WRITEOFF: &str = RetailWriteoff::CODE;

const NATURAL_LOSS_LABEL: &str = "Розрахунок природного убутку";

/// RPC method of the form command «Розрахувати природний убуток».
pub const CALC_NATURAL_LOSS: &str = "retail.writeoff.fillNaturalLoss";

/// The reason of a write-off (`reason`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Reason {
    #[value(code = "SHORTAGE", label = "Нестача")]
    Shortage,
    #[value(code = "SPOILAGE", label = "Псування")]
    Spoilage,
}

/// Values of `reason`.
pub const REASONS: &[(&str, &str)] = Reason::OPTIONS;

/// Kind of a written-off row (`kind`).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LossKind {
    #[value(code = "NATURAL_LOSS", label = "Природний убуток у межах норм")]
    NaturalLoss,
    #[value(
        code = "CULPABLE",
        label = "Нестача з вини матеріально відповідальної особи"
    )]
    Culpable,
    #[value(code = "UNKNOWN", label = "Нестача, винних не встановлено")]
    Unknown,
    #[value(code = "SPOILAGE", label = "Псування")]
    Spoilage,
}

/// Values of `kind` of a row.
pub const KINDS: &[(&str, &str)] = LossKind::OPTIONS;

impl LossKind {
    /// The kind of a draft row: a blank (or unknown) kind is «винних не встановлено».
    pub fn of(kind: Option<LossKind>) -> LossKind {
        // saturate: a blank or unknown kind in a draft is no kind (the row check asks for it)
        kind.unwrap_or(LossKind::Unknown)
    }

    /// A shortage (subject to natural loss) rather than spoilage.
    pub fn is_shortage(self) -> bool {
        self != LossKind::Spoilage
    }

    /// Whether a row of this kind gets the conditional supply flag automatically under the policy
    /// option; natural loss within the norms never does.
    pub fn marked_by(self, option: ShortageVat) -> bool {
        match (self, option) {
            (LossKind::NaturalLoss, _) | (_, ShortageVat::None) => false,
            (_, ShortageVat::ConditionalSupply) => true,
            (LossKind::Unknown | LossKind::Culpable, ShortageVat::ByKind) => true,
            (LossKind::Spoilage, ShortageVat::ByKind) => false,
        }
    }
}

/// The header: the store, the count the shortage was found by and the reason.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WriteoffHeader {
    #[field(flatten)]
    pub store: StoreField,
    #[field(
        label = "Інвентаризація",
        meta = |f| inventory_choices(
            f,
            "Інвентаризацію проведено в іншому магазині",
            "Інвентаризація пізніша за дату списання",
        ),
        hint = "Обов'язкова для природного убутку (п. 5 Інструкції № 88)"
    )]
    pub inventory: Option<Link<Executes, RetailInventory>>,
    #[field(label = "Причина", default_value(json!(Reason::Shortage.code())))]
    pub reason: Reason,
    /// The write-off is kept by the rule of the retail excise (`excise::write_mark`).
    #[field(label = "Роздрібний акциз враховано", read_only, hidden)]
    pub retail_excise: bool,
}

/// The table parts: the goods written off and the calculation of the natural loss.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct WriteoffTables {
    #[table(label = GOODS_LABEL)]
    pub goods: Vec<WriteoffLine>,
    #[table(label = NATURAL_LOSS_LABEL)]
    pub natural_loss: Vec<NaturalLossLine>,
    /// The commission that draws the act up and signs it; on the basis of a count, the count's.
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The person who covers a shortage: a natural person or an entrepreneur (soft).
fn culpable_person(f: FieldMeta) -> FieldMeta {
    let kind = <module_sdk_ledger::core_catalogs::CounterpartyData as FieldSet>::F
        .kind
        .name();
    f.choice(
        ChoiceParam::values(kind, &["PERSON", "FOP"])
            .soft()
            .message("Винна особа «{value}» — не фізична особа: збиток зазвичай відшкодовує працівник чи інша фізична особа"),
    )
}

/// A row written off.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WriteoffLine {
    #[field(
        label = "Номенклатура",
        meta = store_item,
        hint = "Для магазину без обліку за номенклатурою (НТТ) не заповнюється"
    )]
    pub item: Option<Ref<Item>>,
    #[field(label = "Кількість", default)]
    pub qty: Qty,
    #[field(
        label = "Сума в цінах продажу",
        hint = "Для АТТ — кількість × облікова ціна; для НТТ вводиться",
        default
    )]
    pub sale: Amount,
    /// Taken from the reason of the header (`loss_kind::of_reason`).
    #[field(
        label = "Вид списання",
        hint = "Береться з причини в шапці, доки не виберете інший",
        derived(crate::documents::derived::LOSS_KIND, &["reason"])
    )]
    pub kind: LossKind,
    /// An additional party of the document: «винна особа», the role of the core
    /// shared by the write-offs of the modules; the field keeps its name.
    #[field(
        label = "Винна особа",
        meta = culpable_person,
        hint = "Контрагент виду «Фізична особа»; на працівника створіть таку картку в довіднику «Контрагенти». З цієї особи стягують збиток (Дт 375)",
        party(role = PartyRole::CULPABLE_PERSON, extra)
    )]
    pub culpable_person: Option<Ref<Counterparty>>,
    #[field(
        label = "Сума до відшкодування",
        hint = "За розрахунком згідно з постановою КМУ від 22.01.1996 № 116",
        default
    )]
    pub recovery_amount: Amount,
    /// The flag for the VAT liabilities of a conditional supply (п. 198.5 ПКУ).
    #[field(
        label = "ПЗ з ПДВ (п. 198.5 ПКУ)",
        applies = module_sdk_ledger::Visibility::flag(module_sdk_ledger::ProfileFlag::VatPayer),
        hint = "П. 198.5 ПКУ: ПЗ з ПДВ (Дт 947 Кт 641) від вартості придбання товару, купленого з ПДВ; на куплений без ПДВ — не нараховуються; у магазині без обліку за номенклатурою — від собівартості рядка; і зведена ПН типу 13 останнім днем місяця. Нестача без винних і з винною особою — позначка стоїть сама, її можна зняти; псування — без позначки (поставте, якщо дотримуєтеся позиції ДПС); природний убуток у межах норм — без ПЗ",
        derived(crate::documents::derived::LOSS_VAT_MARK, &["kind"])
    )]
    pub conditional_supply: bool,
    /// The goods do not count as sold (п. 216.3 ПКУ).
    #[field(
        label = "Без акцизу (п. 216.3 ПКУ)",
        hint = "Пиво й алкоголь, втрачені через аварію, пожежу, повінь чи інші форс-мажорні обставини з документальним підтвердженням: акцизний податок з роздрібного продажу не нараховується. Інші зіпсовані, знищені й відсутні пиво й алкоголь вважаються проданими (пп. 14.1.212 ПКУ)"
    )]
    pub no_excise: bool,
    #[field(
        label = "Норма природного убутку",
        choice(
            ChoiceParam::field(LOSS_NORM_OF_ITEM_PARAM, Self::F.item.name())
                .soft()
                .message("Норму «{value}» встановлено для іншої групи товарів")
        ),
        auto_fill
    )]
    pub norm: Option<CapRef<NaturalLossNorm>>,
    #[field(label = "Торгова націнка", read_only, default)]
    pub markup: Amount,
    #[field(label = "Собівартість", read_only, default)]
    pub cost: Amount,
    /// The retail excise of beer and alcohol that count as sold.
    #[field(label = "Акцизний податок", read_only)]
    pub excise: Option<Amount>,
}

/// A row of «Розрахунок природного убутку» (`fill`, the form command).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct NaturalLossLine {
    #[field(label = "Норма", read_only)]
    pub norm: Option<CapRef<NaturalLossNorm>>,
    #[field(label = "Товарооборот", read_only)]
    pub turnover: Option<Amount>,
    #[field(label = "Норма, %", ctor = decimal, read_only)]
    pub percent: Option<Percent>,
    #[field(label = "Природний убуток за нормою", read_only)]
    pub allowed: Option<Amount>,
    #[field(label = "Фактична нестача", read_only)]
    pub shortage_of_group: Option<Amount>,
    #[field(
        label = "Списано іншими документами за цією інвентаризацією",
        read_only
    )]
    pub used_elsewhere: Option<Amount>,
    #[field(label = "Списано в межах норми", read_only)]
    pub applied: Option<Amount>,
}

/// The totals (`fill`).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct WriteoffTotals {
    #[field(no_meta)]
    pub sale: Option<Amount>,
    #[field(no_meta)]
    pub markup: Option<Amount>,
    #[field(no_meta)]
    pub cost: Option<Amount>,
    #[field(no_meta)]
    pub excise: Option<Amount>,
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// Row field: the flag for the VAT liabilities of a conditional supply (п. 198.5 ПКУ).
pub const CONDITIONAL_FIELD: FieldId<bool, WriteoffLine> = WriteoffLine::F.conditional_supply;

/// A row as it is written off.
#[derive(Debug, Clone, PartialEq)]
pub struct OffLine {
    pub row: usize,
    pub item: Option<Ref<Item>>,
    pub kind: LossKind,
    pub qty: Qty,
    pub sale: Amount,
    pub markup: Amount,
    pub cost: Amount,
    pub person: Option<Ref<Counterparty>>,
    pub recovery: Amount,
    pub norm: Option<CapRef<NaturalLossNorm>>,
    /// The row carries the VAT liabilities of a conditional supply (its flag).
    pub conditional: bool,
}

/// The rows with sale value, markup and cost at the document's moment.
pub fn off_lines(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    store: &Store,
    policy: &RetailPolicy,
) -> Result<Vec<OffLine>> {
    let at = MomentBound::Before(doc_moment(doc));
    let mut balances = stock_balances(ctx, &doc.org, store.warehouse, at)?;
    let mut lines = Vec::new();
    for (i, row) in doc
        .table_draft(WriteoffTables::F.goods)
        .strict()?
        .into_iter()
        .enumerate()
    {
        let item = row.item.filter(|_| store.item_accounting);
        if store.item_accounting && item.is_none() {
            continue;
        }
        // saturate: a blank quantity is rejected by the row check (validate: not positive)
        let qty = row.qty.unwrap_or_default();
        let sale = match item {
            Some(it) => {
                let fallback = fallback_price(ctx, &doc.org, store.warehouse, it, doc.date)?;
                balances.entry(Some(it)).or_default().issue(qty, fallback).0
            }
            // saturate: a blank sales value is rejected by the row check (validate: not positive)
            None => row.sale.unwrap_or_default(),
        };
        lines.push(OffLine {
            row: i,
            item,
            kind: LossKind::of(row.kind),
            qty,
            sale,
            markup: Amount::ZERO,
            cost: Amount::ZERO,
            person: row.culpable_person,
            // saturate: a blank amount to recover means none: posting writes Дт 375 only for a
            // positive one
            recovery: row.recovery_amount.unwrap_or_default(),
            norm: row.norm,
            // saturate: a blank flag is no conditional supply
            conditional: row.conditional_supply.unwrap_or(false),
        });
    }
    // Markup by scope: computed from the total of the scope and allocated by sale value, so that
    // the rows add up to the markup of the whole shortage.
    let mut by_scope: BTreeMap<Scope, Vec<usize>> = BTreeMap::new();
    for (k, l) in lines.iter().enumerate() {
        by_scope
            .entry(scope_of(store, policy, l.item))
            .or_default()
            .push(k);
    }
    for (scope, idx) in by_scope {
        let total: Amount = idx.iter().map(|&k| lines[k].sale).sum();
        if total.is_zero() {
            continue;
        }
        let rate = rate_before(ctx, doc, policy, &scope)?
            .rate
            .ok_or_else(|| no_rate_error(&store.name))?;
        let markup = rate.markup_of(total);
        // The rows' sale values are the allocation weights.
        let weights: Vec<_> = idx.iter().map(|&k| lines[k].sale.decimal()).collect();
        let shares =
            Amount::allocate(markup, &weights).map_err(|e| Error::internal(e.to_string()))?;
        for (k, share) in idx.into_iter().zip(shares) {
            lines[k].markup = share;
            lines[k].cost = lines[k].sale - share;
        }
    }
    Ok(lines)
}

pub struct RetailWriteoffType;

impl DocumentType for RetailWriteoffType {
    fn meta(&self) -> DocumentTypeMeta {
        let h = WriteoffHeader::F;
        DocumentTypeMeta::of(
            RETAIL_WRITEOFF,
            "Списання товарів у роздробі",
            "Списання товарів у роздробі")
.total_labels(&[("sale", "У цінах продажу"), ("markup", "Торгова націнка"), ("cost", "Собівартість"), ("excise", "Акцизний податок"), module_sdk_ledger::meta::total_labels::TOTAL])
        .moves(&[module_sdk_ledger::vat::VAT_EVENTS, RetailStockRecord::CODE, RetailExciseRecord::CODE])
        .number_prefix("СПР-")
        .based_on_type::<RetailInventory>()
        // The shortage and the natural loss are written off after the count found them. The error
        // goes to the field «Інвентаризація», where another count is picked.
        .base_date(
            BaseDate::consumes("списують нестачу, виявлену цією інвентаризацією")
                .field(h.inventory.name())
                .message("Інвентаризація «{base}» пізніша за дату списання {date}: {reason}. Оберіть інвентаризацію не пізніше {date} або змініть дату списання"),
        )
        // The count only fills the store, the field «Інвентаризація» and the rows. That field is
        // checked against the store and is what the accounting reads, not the base.
        .base_side_none("the count only fills the store, the field «Інвентаризація» and the rows; that field is checked against the store and is what the accounting reads")
        // The count only fills the store: it names no deal.
        .capability(module_sdk_ledger::Cap::Basis(module_sdk_ledger::caps::BasisDeal::Fills))
        .command(
            DocumentCommand::new(CALC_NATURAL_LOSS, "Розрахувати природний убуток")
                .hint("Розраховує природний убуток за нормами від товарообороту між інвентаризаціями і ділить нестачу на природний убуток у межах норм і решту")
                .needs(&[store_field_name(), h.inventory.name()]),
        )
        .header_of::<WriteoffHeader>()
        .tables_of::<WriteoffTables>()
    }

    /// Changing a row's kind clears its conditional supply flag, also one set by hand: it is derived
    /// from the new kind.
    fn fields_changed(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
        changed: &[String],
    ) -> Result<()> {
        let goods = WriteoffTables::F.goods.name();
        let prefix = format!("{goods}[");
        let suffix = format!("].{}", WriteoffLine::F.kind.name());
        for c in changed {
            let Some(i) = c
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(suffix.as_str()))
                // saturate: a changed path that is not a row index is no row of the table
                .and_then(|i| i.parse::<usize>().ok())
            else {
                continue;
            };
            if let Some(row) = doc.rows_mut(goods).get_mut(i) {
                // Sets it to blank, as the form clears it (the key stays in its place).
                row.insert(CONDITIONAL_FIELD.name().to_string(), Value::Null);
            }
        }
        Ok(())
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // saturate(input): `fill` reads a form, a card or a draft before it is saved; the generic
        // check on save reports a malformed field
        let h = WriteoffHeader::read_draft(&doc.header).value;
        let Some(store) = store_for_recalc(ctx, doc, h.store.store)? else {
            return Ok(());
        };
        if !store.at_sale_prices {
            return Ok(());
        }
        let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
        // A data error (no sale value at 282 for the average percentage) leaves the rows and totals
        // unchanged and is shown by `check(Edit)`; posting rejects the document with it.
        let lines = match off_lines(ctx, doc, &store, &policy) {
            Ok(lines) => lines,
            Err(e) if super::common::is_data_error(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        excise::write_mark(ctx, doc, &lines)?;
        let excises = excise::of_lines(ctx, doc, &lines)?;
        let (mut sale, mut markup, mut cost) = (Amount::ZERO, Amount::ZERO, Amount::ZERO);
        let f = WriteoffLine::F;
        let goods = WriteoffTables::F.goods.name();
        for l in &lines {
            if let Some(row) = doc.rows_mut(goods).get_mut(l.row) {
                if store.item_accounting {
                    row.write(f.sale, l.sale);
                }
                row.write(f.markup, l.markup);
                row.write(f.cost, l.cost);
                let of_row = excises.iter().find(|excise| excise.row == l.row);
                row.write_opt(f.excise, of_row.map(|of_row| of_row.excise));
            }
            sale += l.sale;
            markup += l.markup;
            cost += l.cost;
        }
        let t = WriteoffTotals::F;
        doc.totals.write(t.sale, sale);
        doc.totals.write(t.markup, markup);
        doc.totals.write(t.cost, cost);
        let excise = excises.iter().map(|of_row| of_row.excise).sum();
        doc.totals
            .write_opt(t.excise, (!excises.is_empty()).then_some(excise));
        doc.totals.write(t.total, sale);
        // The natural loss calculation is shown whenever the write-off has a count.
        match natural_loss(ctx, doc, &store, &lines)? {
            Some(calcs) => fill_calc_table(doc, &calcs),
            None => doc.rows_mut(WriteoffTables::F.natural_loss.name()).clear(),
        }
        Ok(())
    }

    /// Warns about rows without the conditional supply flag ([`mark_warnings`], [`Phase::Edit`]);
    /// it reads only the document's rows.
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
        out.notices(loss_kind::warnings(doc)?);
        out.notices(mark_warnings(ctx, doc)?);
        Ok(())
    }

    /// The rates of the purchases are in the documents that brought the goods, so their warning comes
    /// with the posting.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase == Phase::Commit && out.shows_warnings() && ctx.is_vat_payer(&doc.org, doc.date)? {
            let lost = lost_rows(ctx, doc)?;
            let goods = WriteoffTables::F.goods.name();
            out.notices(reduced_rate_warnings(ctx, doc, &lost, goods)?);
        }
        Ok(())
    }

    fn judges(&self) -> bool {
        true
    }

    /// The refusal of the rows (the average markup of the store without its sale value): the
    /// form of the stored document warns with it by the verdict of the document.
    fn judge(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
    ) -> Result<module_sdk_ledger::DocJudgement> {
        let h = WriteoffHeader::read_draft(&doc.header).strict()?;
        let refusal = match store_for_recalc(ctx, doc, h.store.store)? {
            Some(store) if store.at_sale_prices => {
                let policy = RetailPolicy::for_org(ctx, &doc.org, doc.date)?;
                super::common::calc_refusal(off_lines(ctx, doc, &store, &policy))
            }
            _ => None,
        };
        Ok(module_sdk_ledger::DocJudgement {
            posting_refusal: refusal,
            ..Default::default()
        })
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        posting::post(ctx, doc)
    }
}

/// Warns about a shortage or spoilage row without the conditional supply flag.
fn mark_warnings(ctx: &dyn module_sdk_ledger::BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    if !ctx.is_vat_payer(&doc.org, doc.date)? {
        return Ok(out);
    }
    let goods = WriteoffTables::F.goods;
    // saturate(input): `mark_warnings` reads the input of a form, a card or a draft before it is
    // saved; the generic check on save reports a malformed field
    for (i, row) in doc.table_draft(goods).value.iter().enumerate() {
        let kind = LossKind::of(row.kind);
        // saturate: a blank flag is no conditional supply
        if kind == LossKind::NaturalLoss || row.conditional_supply.unwrap_or(false) {
            continue;
        }
        let code = if kind == LossKind::Spoilage {
            RetailNotice::SpoilageWithoutVatMark
        } else {
            RetailNotice::ShortageWithoutVatMark
        };
        out.push(Notice::on(
            code,
            FieldError::new(
                super::common::path(goods, i, CONDITIONAL_FIELD),
                format!(
                    "Рядок {}: {}",
                    i + 1,
                    unmarked_warning(kind != LossKind::Spoilage)
                ),
            ),
        ));
    }
    Ok(out)
}

/// The warning for a row without the flag: for a shortage, that the accountant removed the flag;
/// for spoilage, the tax service's position (ЗІР, категорія 101.04, № 31344: liabilities on spoiled
/// goods too).
fn unmarked_warning(shortage: bool) -> &'static str {
    if shortage {
        "позначку «ПЗ з ПДВ» знято. Нестача понад норми природного убутку без документів про знищення, крадіжку чи форс-мажор — використання не в господарській діяльності (пп. «г» п. 198.5 ПКУ): ПЗ з ПДВ і зведена ПН типу 13. Без позначки — лише якщо причину нестачі підтверджено документами"
    } else {
        "псування списується без ПЗ з ПДВ. ДПС вважає, що ПЗ за п. 198.5 ПКУ нараховуються і на зіпсовані товари (ЗІР, категорія 101.04, № 31344): щоб дотриматися цієї позиції, позначте «ПЗ з ПДВ»"
    }
}

/// The goods of a write-off's consolidated tax invoice of type 13: its flagged rows other than
/// natural loss (`module_sdk_ledger::vat::conditional::supply_rows`), not every row of the table.
/// A row has the units bought with VAT and their purchase cost, which is what it is charged on; the
/// tax invoice shares the liabilities in proportion to it (графа 10, п. 16 Порядку № 1307), and a row
/// for each rate it was bought at.
fn conditional_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Row>> {
    let lost = lost_rows(ctx, doc)?;
    Ok(lost.iter().flat_map(LossRow::supply_rows).collect())
}

/// The rows of a write-off that charge the liabilities.
fn lost_rows(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<LossRow>> {
    let header = WriteoffHeader::read_draft(&doc.header).strict()?;
    let Some(store) = store_for_recalc(ctx, doc, header.store.store)? else {
        return Ok(Vec::new());
    };
    let mut missing = ShortageGoods::new(ctx, doc, &store)?;
    let mut out = Vec::new();
    for row in doc.rows(WriteoffTables::F.goods.name()) {
        let line = WriteoffLine::read_draft(row).strict()?;
        let item = line.item.filter(|_| store.item_accounting);
        let qty = row.read_or_default(WriteoffLine::F.qty)?;
        let cost = row.read_or_default(WriteoffLine::F.cost)?;
        let bought = missing.take(item, qty, cost)?;
        // saturate: a blank flag is no conditional supply
        let marked = line.conditional_supply.unwrap_or(false);
        if !marked || line.kind == Some(LossKind::NaturalLoss) || !bought.base.is_positive() {
            continue;
        }
        // A store that keeps its goods by the sum names no item for the tax invoice.
        if let Some(item) = item {
            let parts = missing.by_rate(Some(item), bought)?;
            out.push(LossRow { item, parts });
        }
    }
    Ok(out)
}

/// «Списання товарів у роздробі» на підставі «Інвентаризації товарів у магазині»: fills the store,
/// the count, the reason «Нестача» and a row for every shortage the count found (the quantity of an
/// item less what the offsets of the regrading of the count took; the sale value for an amount-only
/// store). The kind of loss of every row is `LossKind::Unknown`.
impl FromBasis<RetailInventory> for RetailWriteoff {
    fn from_basis(
        basis: &DocDraft<RetailInventory>,
        taken: &Taken,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        // The header of the count is read strictly: its store is the store of the document.
        let keys = InventoryHeader::key_list();
        Error::check(
            basis
                .problems
                .iter()
                .filter(|p| keys.contains(&p.field.as_str()))
                .cloned()
                .collect(),
        )?;
        let Some(store_ref) = basis.header.store.store else {
            return Ok(taken.whole());
        };
        let store = Store::load(ctx, &doc.org, &store_ref, store_field_name())?;
        let h = WriteoffHeader::F;
        doc.header.write(StoreField::F.store, store.id);
        doc.header.write(h.inventory, Link::new(basis.doc.id));
        doc.header.write(h.reason, Reason::Shortage);
        // The commission of the count draws up the act of its shortages.
        let commission = basis.doc.table(InventoryTables::F.commission)?;
        doc.set_table(WriteoffTables::F.commission, &commission);
        let f = WriteoffLine::F;
        // Computes what the regrading offsets of the count left.
        let left = taken.rest(|took| {
            crate::documents::retail_regrading_offset::shortage_left(ctx, &basis.doc, &store, took)
        })?;
        let rows = doc.rows_mut(WriteoffTables::F.goods.name());
        rows.clear();
        for c in count_rows(ctx, &basis.doc, &store)? {
            if !c.diff_sale.is_negative() {
                continue;
            }
            let mut r = Row::new();
            if let Some(item) = c.item {
                // saturate: an item no offset took keeps its whole shortage
                let qty = left.get().get(&item).map_or(-c.diff_qty, |l| l.rest);
                if !qty.is_positive() {
                    continue;
                }
                r.write(f.item, item);
                r.write(f.qty, qty);
            } else {
                r.write(f.sale, -c.diff_sale);
            }
            r.write(f.kind, LossKind::Unknown);
            rows.push(r);
        }
        Ok(left.map(|_| ()))
    }
}

/// Registers the document type.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(RetailWriteoffType)
        .place(crate::model::MODULE, 60)
        .typed::<RetailWriteoff>()
        .invariants()
        .based_on::<RetailInventory>();
    // The goods of the conditional supply of a write-off (its rows over the norm), for the VAT
    // module.
    let rows: module_sdk_ledger::vat::conditional::SupplyRows = conditional_rows;
    m.contribute::<module_sdk_ledger::vat::conditional::ConditionalSupplyRows>(
        module_sdk_ledger::app::ByDocType::of::<RetailWriteoff>(rows),
    );
}

/// Registers the print forms of the document.
pub(super) fn register_print_forms(m: &mut ModuleBuilder<'_>) {
    m.print_form(print::retail_writeoff_act::WriteoffAct);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row gets the conditional supply flag according to its kind and the policy option; natural
    /// loss within the norms never does.
    #[test]
    fn the_kind_of_a_row_and_the_option_give_the_mark() {
        use LossKind::{Culpable, NaturalLoss, Spoilage, Unknown};
        assert!(Unknown.marked_by(ShortageVat::ByKind));
        assert!(Culpable.marked_by(ShortageVat::ByKind));
        assert!(!Spoilage.marked_by(ShortageVat::ByKind));
        assert!(!Unknown.marked_by(ShortageVat::None));
        assert!(Spoilage.marked_by(ShortageVat::ConditionalSupply));
        assert!(Unknown.marked_by(ShortageVat::ConditionalSupply));
        for option in [
            ShortageVat::ByKind,
            ShortageVat::None,
            ShortageVat::ConditionalSupply,
        ] {
            assert!(!NaturalLoss.marked_by(option));
        }
    }
}
