//! Helpers shared by several of the module's print forms: the common Typst blocks
//! (`templates/inventory.typ`, `/inventory.typ`), items and warehouses as printed, the cost of
//! issued rows, quantities in words, the signatories and the basis of an act (the shared
//! `module_sdk_ledger::print::commission` reads the commission).
//!
//! The forms follow the mandatory details of a primary document (Art. 9 of Law 996-XIV) and the
//! inventory count rules of «Положення про інвентаризацію активів та зобов'язань» (наказ Мінфіну
//! від 02.09.2014 № 879): the commission signs the inventory list and the acts, the materially
//! responsible person gives receipts before and after the count, and the list ends with the number
//! of its lines, the quantity and the value in words.

use module_sdk_ledger::core_catalogs::{Item, ItemData, Warehouse, WarehouseData};
use module_sdk_ledger::kinds::Employee;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::signers::ActSigners;
use module_sdk_ledger::print::{commission, format};
use module_sdk_ledger::print::{data, data::PersonLine};
use module_sdk_ledger::print::{words, words::Gender};
use module_sdk_ledger::typed::{FieldSet, Kind, Ref, TypedRow};
use module_sdk_ledger::{people, people::Signatory};
use serde::Serialize;

use crate::documents::inventory_count::print::inventory_list;
use crate::documents::inventory_count::{
    InventoryCount, InventoryCountHeader, InventoryCountTables,
};

/// Shared blocks of the module's templates.
pub(crate) const INVENTORY_TYP: &str = include_str!("../../templates/inventory.typ");
/// Virtual path the templates import the shared blocks from.
pub(crate) const INVENTORY_TYP_PATH: &str = "/inventory.typ";

/// Builds a [`PrintSource`] from a form's data (a structure), with the module's shared blocks.
pub(crate) fn source(
    template: &'static str,
    data: &impl Serialize,
    file_name: String,
) -> Result<PrintSource> {
    Ok(data::source(template, data, file_name)?.with_file(INVENTORY_TYP_PATH, INVENTORY_TYP))
}

/// The document a form prints (forms of this module print documents only).
pub(crate) fn document<'a>(input: PrintInput<'a>, title: &str) -> Result<&'a Document> {
    match input {
        PrintInput::Document(doc) => Ok(doc),
        PrintInput::Report { .. } | PrintInput::CatalogItem(_) => {
            Err(Error::internal(format!("«{title}» друкується з документа")))
        }
    }
}

/// A cell of a value that a draft may lack: `text` of it, or a blank for the hand.
pub(crate) fn cell<T>(value: Option<T>, text: impl FnOnce(T) -> String) -> String {
    match value {
        Some(value) => text(value),
        None => String::new(),
    }
}

/// An item as printed: name, item number (code of the catalog item) and unit.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ItemText {
    pub name: String,
    pub code: String,
    pub unit: String,
}

pub(crate) fn item_text(ctx: &PrintCtx<'_>, item: Option<Ref<Item>>) -> Result<ItemText> {
    let Some(id) = item.map(|i| i.id()) else {
        return Ok(ItemText::default());
    };
    let Some(it) = ctx.catalog_item_opt(&id)? else {
        return Ok(ItemText {
            name: ctx.repr(&id.to_string())?,
            ..Default::default()
        });
    };
    let unit = match it.data.read(ItemData::F.unit)? {
        Some(u) => ctx.repr(&u.id().to_string())?,
        None => String::new(),
    };
    Ok(ItemText {
        name: it.name,
        code: it.code,
        unit,
    })
}

/// A warehouse as printed: its name (with the address) and its materially responsible person (the
/// employee on the card, as of the document date).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WarehouseText {
    pub name: String,
    pub address: String,
    pub responsible: Option<Signatory>,
}

impl WarehouseText {
    /// «Основний склад (м. Київ, вул. Складська, 5)».
    pub fn with_address(&self) -> String {
        if self.address.trim().is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.address.trim())
        }
    }

    /// «Основний склад (адреса), матеріально відповідальна особа — Мельник О. С., комірник».
    pub fn with_responsible(&self) -> String {
        match &self.responsible {
            None => self.with_address(),
            Some(mvo) => format!(
                "{}, матеріально відповідальна особа — {}",
                self.with_address(),
                PersonLine::of(Some(mvo))
            ),
        }
    }
}

/// The address is the single line of the card: an address made of parts is shown by its
/// presentation (`module_sdk_ledger::kernel::Address`), and an old line as it is. The materially
/// responsible person is taken as of `on`.
pub(crate) fn warehouse_text(
    ctx: &PrintCtx<'_>,
    warehouse: Option<Ref<Warehouse>>,
    on: Date,
) -> Result<WarehouseText> {
    let Some(id) = warehouse.map(|w| w.id()) else {
        return Ok(WarehouseText::default());
    };
    Ok(match ctx.catalog_item_opt(&id)? {
        Some(w) => {
            let card = w.data_draft::<WarehouseData>().strict()?;
            WarehouseText {
                name: w.name,
                // saturate: a warehouse without an address prints blank
                address: card.address.map(|a| a.presentation()).unwrap_or_default(),
                responsible: people::signatory_of(ctx, card.responsible, on)?,
            }
        }
        None => WarehouseText {
            name: ctx.repr(&id.to_string())?,
            ..Default::default()
        },
    })
}

/// Unit cost of a line (`amount / qty`, 4 decimals → printed with 2–4).
pub(crate) fn unit_price(amount: Amount, qty: Qty) -> Price {
    // saturate: a line of zero quantity prints no unit cost (zero)
    amount.unit_price(qty).unwrap_or_default()
}

/// A quantity in words for the totals of inventory lists: `230` → `двісті тридцять`, `12.5` →
/// `дванадцять цілих п'ять десятих`, `1.25` → `одна ціла двадцять п'ять сотих`.
pub(crate) fn qty_in_words(qty: Qty) -> String {
    let scaled = qty.to_scaled();
    let sign = if scaled < 0 { "мінус " } else { "" };
    let abs = scaled.unsigned_abs();
    let whole = abs / 1000;
    let mut frac = abs % 1000;
    if frac == 0 {
        return format!("{sign}{}", words::number_in_words(whole, Gender::Feminine));
    }
    // Drop trailing zeros: 0.500 → 5 tenths, 0.250 → 25 hundredths.
    let mut denominator = ["десята", "десятих", "десятих"];
    let mut digits = 3;
    while frac.is_multiple_of(10) {
        frac /= 10;
        digits -= 1;
    }
    if digits == 2 {
        denominator = ["сота", "сотих", "сотих"];
    } else if digits == 3 {
        denominator = ["тисячна", "тисячних", "тисячних"];
    }
    format!(
        "{sign}{} {} {} {}",
        words::number_in_words(whole, Gender::Feminine),
        words::plural(whole, ["ціла", "цілих", "цілих"]),
        words::number_in_words(frac, Gender::Feminine),
        words::plural(frac, denominator),
    )
}

/// A quantity in figures and words: `230 (двісті тридцять)`.
pub(crate) fn qty_with_words(qty: Qty) -> String {
    format!("{} ({})", format::qty(qty), qty_in_words(qty))
}

/// The «ЗАТВЕРДЖУЮ» block of the organization's director.
#[derive(Debug, Clone, Serialize)]
pub(crate) struct Approval {
    pub position: String,
    pub name: module_sdk_ledger::kernel::SignatoryName,
    pub org: String,
}

/// Builds the «ЗАТВЕРДЖУЮ» block of the head of the organization. An entrepreneur approves in person,
/// so the organization («ФОП …») is not repeated after the position.
pub(crate) fn approval(org: &Party) -> Approval {
    Approval {
        position: data::head_position(org).to_string(),
        name: org.director_name.clone(),
        org: if data::is_entrepreneur(org) {
            String::new()
        } else {
            org.name.clone()
        },
    }
}

/// The commission and the materially responsible person of an act entered «на підставі» an
/// inventory count; empty for an act entered by hand.
#[derive(Debug, Clone, Default)]
pub(crate) struct CountBasis {
    /// `Інвентаризаційний опис № ІН-000001 від 30.06.2026`.
    pub text: String,
    /// The commission of the count (`module_sdk_ledger::people::CommissionMember`); if empty, the
    /// places are left blank.
    pub commission: Vec<people::CommissionMember>,
    /// The order of the count that appointed the commission («наказом № 15-І від 20.12.2026»);
    /// if empty, the place is left blank.
    pub order: String,
    /// The materially responsible person named in the inventory count; if that field is blank, the
    /// warehouse's person applies.
    pub responsible: Option<Ref<Employee>>,
}

pub(crate) fn count_basis(ctx: &PrintCtx<'_>, doc: &Document) -> Result<CountBasis> {
    let Some(id) = doc.based_on else {
        return Ok(CountBasis::default());
    };
    let Some(basis) = ctx.document_opt(&id)? else {
        return Ok(CountBasis::default());
    };
    if basis.doc_type != InventoryCount::CODE {
        return Ok(CountBasis {
            text: ctx.repr(&id.to_string())?,
            ..Default::default()
        });
    }
    let count = InventoryCountHeader::read_draft(&basis.header).strict()?;
    Ok(CountBasis {
        text: data::document_caption(inventory_list::TITLE, &basis),
        commission: basis.table(InventoryCountTables::F.commission)?,
        order: commission::order(count.order_number.as_deref(), count.order_date),
        responsible: count.responsible,
    })
}

/// The approval of an act drawn up by `signers`: the one of [`approval`], and none when the
/// entrepreneur signs the act alone.
pub(crate) fn act_approval(org: &Party, signers: &ActSigners) -> Option<Approval> {
    signers.has_commission().then(|| approval(org))
}

/// The label of the conclusion of an act: of the commission, if there is one.
pub(crate) fn conclusion_label(signers: &ActSigners) -> &'static str {
    if signers.has_commission() {
        "Висновок комісії"
    } else {
        "Висновок"
    }
}

/// The materially responsible person for a warehouse's act, as of the act date: the one from its
/// inventory count, else the one on the warehouse card.
pub(crate) fn act_responsible(
    ctx: &PrintCtx<'_>,
    basis: &CountBasis,
    warehouse: &WarehouseText,
    on: Date,
) -> Result<Option<Signatory>> {
    Ok(match people::signatory_of(ctx, basis.responsible, on)? {
        Some(own) => Some(own),
        None => warehouse.responsible.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn q(s: &str) -> Qty {
        s.parse().unwrap()
    }

    #[test]
    fn quantities_in_words() {
        assert_eq!(qty_in_words(q("0")), "нуль");
        assert_eq!(qty_in_words(q("1")), "одна");
        assert_eq!(qty_in_words(q("21")), "двадцять одна");
        assert_eq!(qty_in_words(q("230")), "двісті тридцять");
        assert_eq!(qty_in_words(q("12.5")), "дванадцять цілих п'ять десятих");
        assert_eq!(qty_in_words(q("1.25")), "одна ціла двадцять п'ять сотих");
        assert_eq!(qty_in_words(q("2.002")), "дві цілих дві тисячних");
        assert_eq!(qty_in_words(q("0.001")), "нуль цілих одна тисячна");
        assert_eq!(qty_in_words(q("-5")), "мінус п'ять");
        assert_eq!(
            qty_with_words(q("1200.5")),
            "1 200,5 (одна тисяча двісті цілих п'ять десятих)"
        );
    }
}
