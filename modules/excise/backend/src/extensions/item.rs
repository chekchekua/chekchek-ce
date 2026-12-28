//! The part of an item card for the report № 1-ОП: the kind of product (наказ Мінфіну № 641, «Коди,
//! одиниці виміру та види продукції») and what one unit of the item holds, which turns bottles and
//! packs into decalitres, millions of pieces and tonnes (Порядок, розд. III п. 2).
//!
//! The fields stay hidden on the card of goods that the report does not take. The program fills
//! none of them itself: it names the kind that the code of УКТ ЗЕД points to, and the accountant
//! chooses it.

use std::collections::BTreeMap;

use module_sdk_ledger::core_catalogs::ItemData;
use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read, States};
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kinds::Item;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{CatalogFields, FieldSet, Kind, NoTables, Ref, TypedRow};

use crate::domain::uktzed;
use crate::domain::volume::{Content, VolumeUnit, capacity_in};
use crate::model::catalogs::{ProductKind, ProductKindData};
use crate::queries::filed;
use crate::queries::licensees::any_wholesaler;
use crate::rules::notices::ExciseNotice;

/// The fields the module adds to the card of an item.
#[derive(CatalogFields, Debug, Clone, PartialEq)]
#[fields(classified)]
pub struct ExciseOfItem {
    // protected: only the report № 1-ОП reads the four fields, and it posts nothing.
    #[field(
        protected,
        label = "Вид продукції для звіту № 1-ОП",
        hint = "Рядок звіту оптового продавця алкоголю, тютюну чи рідин для електронних сигарет"
    )]
    pub excise_kind: Option<Ref<ProductKind>>,
    #[field(
        protected,
        label = "Місткість одиниці, л",
        hint = "Скільки літрів в одиниці, у якій ведете цей товар: пляшка 0,5 л — 0,5; ящик із 20 таких пляшок — 10"
    )]
    pub excise_litres: Option<Exact>,
    #[field(
        protected,
        label = "Штук в одиниці",
        hint = "Скільки сигарет, сигарил чи виробів для нагрівання в одиниці, у якій ведете цей товар: пачка — 20, блок — 200"
    )]
    pub excise_pieces: Option<i64>,
    #[field(
        protected,
        label = "Маса нетто одиниці, кг",
        hint = "Маса тютюну без упаковки в одиниці, у якій ведете цей товар"
    )]
    pub excise_net_kg: Option<Exact>,
}

/// The fields of the card by what they measure.
type Drafted = <ExciseOfItem as FieldSet>::Draft;

/// What the card says one unit holds.
pub fn content(card: &Drafted, unit: VolumeUnit) -> Option<Exact> {
    match unit.content() {
        Content::Litres => card.excise_litres,
        Content::Pieces => card.excise_pieces.map(|n| Exact::new(n.into())),
        Content::NetKilograms => card.excise_net_kg,
    }
    .filter(|c| !c.is_zero() && !c.decimal().is_sign_negative())
}

/// What the card lacks to measure the item in `unit`.
fn lacks(unit: VolumeUnit) -> &'static str {
    match unit.content() {
        Content::Litres => {
            "Вкажіть місткість одиниці в літрах. Без неї програма не переведе штуки в декалітри для звіту № 1-ОП"
        }
        Content::Pieces => {
            "Вкажіть, скільки штук в одиниці. Звіт № 1-ОП рахує сигарети в мільйонах штук"
        }
        Content::NetKilograms => {
            "Вкажіть масу нетто в кілограмах. Звіт № 1-ОП рахує цей тютюн у тоннах"
        }
    }
}

/// How the report takes an item.
#[derive(Debug, Clone, PartialEq)]
pub enum Measure {
    /// By its kind; one unit holds `content`.
    Of {
        kind: Ref<ProductKind>,
        unit: VolumeUnit,
        content: Exact,
    },
    /// The card lacks the kind or the content: what to fill in.
    Missing(String),
    /// Not a product of the list.
    Outside,
}

/// How the report takes the item on `card`; `kinds` are the kinds of the list.
pub fn measure(card: &CatalogItem, kinds: &Kinds) -> Result<Measure> {
    let own = card.data_draft::<ExciseOfItem>().strict()?;
    let code = card.data.read_or_default(ItemData::F.uktzed)?;
    let Some(kind) = own.excise_kind else {
        return Ok(if uktzed::is_reported(&code) {
            Measure::Missing(kinds.advice(&code))
        } else {
            Measure::Outside
        });
    };
    let Some(data) = kinds.data(kind) else {
        return Ok(Measure::Missing(
            "Вибраного виду продукції немає в переліку на цей місяць. Виберіть інший".into(),
        ));
    };
    Ok(match content(&own, data.unit) {
        Some(content) => Measure::Of {
            kind,
            unit: data.unit,
            content,
        },
        None => Measure::Missing(lacks(data.unit).into()),
    })
}

/// The kinds of product in force on a day, by their id.
pub struct Kinds {
    by_id: BTreeMap<Id, (String, String, ProductKindData)>,
}

impl Kinds {
    /// Reads the catalog.
    pub fn on(ctx: &dyn PostingReads, date: Date) -> Result<Kinds> {
        let mut by_id = BTreeMap::new();
        for card in ctx.catalog_items(ProductKind::CODE, None)? {
            let data = card.data::<ProductKindData>()?;
            if data.is_in_force(date) {
                by_id.insert(card.id, (card.code, card.name, data));
            }
        }
        Ok(Kinds { by_id })
    }

    /// Whether the list was not in force: the month of an earlier form.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn data(&self, kind: Ref<ProductKind>) -> Option<&ProductKindData> {
        self.by_id.get(&kind.id()).map(|(_, _, data)| data)
    }

    /// The code of the kind, the first column of the report.
    pub fn code(&self, kind: Ref<ProductKind>) -> String {
        match self.by_id.get(&kind.id()) {
            Some((code, _, _)) => code.clone(),
            None => String::new(),
        }
    }

    /// «59 Горілка та горілка особлива».
    pub fn title(&self, kind: Ref<ProductKind>) -> String {
        match self.by_id.get(&kind.id()) {
            Some((code, name, _)) => format!("{code} {name}"),
            None => String::new(),
        }
    }

    /// The kind that a kind is a part of («у тому числі»).
    pub fn general(&self, kind: Ref<ProductKind>) -> Option<Ref<ProductKind>> {
        self.data(kind).and_then(|data| data.general_kind)
    }

    /// Whether other kinds are parts of this one.
    pub fn is_general(&self, kind: Ref<ProductKind>) -> bool {
        self.by_id
            .values()
            .any(|(_, _, data)| data.general_kind == Some(kind))
    }

    /// What to say on a card whose code of УКТ ЗЕД is of the list and whose kind is blank.
    pub fn advice(&self, code: &str) -> String {
        let kinds: Vec<(String, String)> = self
            .by_id
            .values()
            .filter(|(_, _, data)| uktzed::fit(&data.uktzed_codes, code).is_some())
            .map(|(kind, name, data)| (format!("{kind} {name}"), data.uktzed_codes.clone()))
            .collect();

        if let Some(only) = uktzed::only(&kinds, code) {
            return format!(
                "Виберіть вид продукції для звіту № 1-ОП. Код УКТ ЗЕД {code} відповідає виду «{only}»"
            );
        }
        if kinds.is_empty() {
            return format!(
                "Виберіть вид продукції для звіту № 1-ОП: для коду УКТ ЗЕД {code} програма його не підкаже"
            );
        }
        format!(
            "Виберіть вид продукції для звіту № 1-ОП. Код УКТ ЗЕД {code} підходить до кількох: {}",
            kinds
                .into_iter()
                .map(|(title, _)| title)
                .collect::<Vec<_>>()
                .join("; ")
        )
    }
}

impl Extension for ExciseOfItem {
    type On = Of<Item>;
    type Fields = Self;
    type Tables = NoTables;

    fn check(
        r: &dyn BoundedReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        let Some(kind) = ext.excise_kind else {
            return Ok(());
        };
        let Some(card) = r.catalog_item_opt(&kind.id())? else {
            return Ok(());
        };
        let data = card.data::<ProductKindData>()?;
        match phase {
            Phase::Commit => check_kind(on, ext, (&card.name, &data), out),
            Phase::Edit => check_name(&on.item.name, ext, data.unit, out),
            Phase::Withdraw => Ok(()),
        }
    }

    fn check_books(
        r: &dyn PostingReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => {}
            Phase::Edit | Phase::Withdraw => return Ok(()),
        }
        let code = on.item.data.read_or_default(ItemData::F.uktzed)?;
        if ext.excise_kind.is_none() && uktzed::is_reported(&code) && any_wholesaler(r)? {
            // now: a card has no date of its own; the advice names the kinds in force today. The
            // report asks on the last day of its month.
            let advice = Kinds::on(r, r.app().today())?.advice(&code);
            out.notice(
                Notice::new(ExciseNotice::ItemWithoutKind, advice)
                    .at(format!("data.{}", Self::F.excise_kind.name())),
            );
        }
        // Goods the report never takes do not read the filed reports on every save.
        let outside =
            ext.excise_kind.is_none() && !code.is_empty() && !uktzed::may_be_reported(&code);
        if !outside && let Some(notice) = filed::measure_changed(r, &on.item, ext)? {
            out.notice(notice);
        }
        Ok(())
    }

    /// Only the fields the item needs: none on the card of other goods, one content by the unit.
    fn states(
        r: &dyn BoundedReads,
        on: &Read<Self>,
        ext: &Draft<Self>,
        out: &mut States<Self>,
    ) -> Result<()> {
        let f = Self::F;
        let code = on.item.data.read_or_default(ItemData::F.uktzed)?;
        let unit = match ext.excise_kind {
            Some(kind) => match r.catalog_item_opt(&kind.id())? {
                Some(card) => Some(card.data::<ProductKindData>()?.unit),
                None => None,
            },
            None => None,
        };
        if ext.excise_kind.is_none() && !uktzed::may_be_reported(&code) {
            out.state(f.excise_kind.name(), FieldState::hidden());
        }
        for (content, name) in [
            (Content::Litres, f.excise_litres.name()),
            (Content::Pieces, f.excise_pieces.name()),
            (Content::NetKilograms, f.excise_net_kg.name()),
        ] {
            let needed = unit.is_some_and(|u| u.content() == content);
            out.state(
                name,
                if needed {
                    FieldState::required()
                } else {
                    FieldState::hidden()
                },
            );
        }
        Ok(())
    }
}

/// The kind fits the code of УКТ ЗЕД, and the content of its unit is given.
fn check_kind(
    on: &Read<ExciseOfItem>,
    ext: &Drafted,
    (name, data): (&str, &ProductKindData),
    out: &mut Checks<ExciseOfItem>,
) -> Result<()> {
    let f = ExciseOfItem::F;
    let code = on.item.data.read_or_default(ItemData::F.uktzed)?;
    if !code.is_empty() && uktzed::fit(&data.uktzed_codes, &code).is_none() {
        out.error(
            f.excise_kind,
            format!("Вид продукції «{name}» не відповідає коду УКТ ЗЕД {code} цього товару"),
        );
    }
    if content(ext, data.unit).is_none() {
        let text = lacks(data.unit);
        match data.unit.content() {
            Content::Litres => out.error(f.excise_litres, text),
            Content::Pieces => out.error(f.excise_pieces, text),
            Content::NetKilograms => out.error(f.excise_net_kg, text),
        };
    }
    Ok(())
}

/// The capacity in the name of the goods against the one on the card.
fn check_name(
    name: &str,
    ext: &Drafted,
    unit: VolumeUnit,
    out: &mut Checks<ExciseOfItem>,
) -> Result<()> {
    if unit.content() != Content::Litres {
        return Ok(());
    }
    let (Some(named), Some(entered)) = (capacity_in(name), content(ext, unit)) else {
        return Ok(());
    };
    if named != entered {
        let text = |v: Exact| v.decimal().normalize().to_string().replace('.', ",");
        out.notice(
            Notice::new(
                ExciseNotice::CapacityDiffersFromName,
                format!(
                    "У назві товару — {} л, а в полі «Місткість одиниці, л» — {}. Перевірте",
                    text(named),
                    text(entered)
                ),
            )
            .at(format!("data.{}", ExciseOfItem::F.excise_litres.name())),
        );
    }
    Ok(())
}
