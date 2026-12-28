//! «Налаштування виробничого підрозділу» (`production.division_setup`): from the document date the
//! division closes on its set level with its WIP method, allocation bases and normal capacity.
//! Posting writes the periodic register `production.division_settings`; the closing reads the
//! settings valid at the end of the month.
//!
//! The normal capacity is the expected average output under normal conditions (НП(С)БО 16 п. 16):
//! the fixed overhead within it is allocated to the products, and the rest goes to the cost of
//! sales.

use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kinds::{Division, Warehouse};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, FieldSet, Kind, Ref, TypedRow,
};

use super::common::{check_division, path};
use crate::domain::calc::Capacity;
use crate::model::SECTION;
use crate::model::divisions::{
    CapacityMeasure, DirectBase, OutputKind, OverheadBase, ServedWorkshop, SettingsValue, WipMethod,
};
use crate::model::fields;
use crate::model::policy::FixedOverheadMethod;
use crate::registers::DIVISION_SETTINGS;
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::notice::Notice;

module_sdk_ledger::document_kind!(
    /// «Налаштування виробничого підрозділу».
    pub DivisionSetup = "production.division_setup"
);
module_sdk_ledger::typed_document!(
    DivisionSetup => header = DivisionSetupHeader, tables = DivisionSetupTables
);

/// Code of the document type.
pub const DIVISION_SETUP: &str = DivisionSetup::CODE;

/// The header of «Налаштування виробничого підрозділу»: the settings of the division from the
/// document date. The value of `production.division_settings` has the same keys.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct DivisionSetupHeader {
    #[field(label = "Підрозділ", meta = fields::division_choices)]
    pub division: Ref<Division>,
    #[field(
        label = "Рівень закриття (1–5)",
        hint = "Допоміжні — 1, основні — 2; цех напівфабрикатів ставлять на рівень нижче за цех-споживач",
        facet = "Облік",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"])
    )]
    pub closing_level: i64,
    #[field(label = "Комора цеху", facet = "Облік")]
    pub warehouse: Option<Ref<Warehouse>>,
    #[field(
        label = "Метод оцінки НЗВ",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"]), facet = "Облік")]
    pub wip_method: WipMethod,
    #[field(
        label = "База розподілу прямих витрат без продукту",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"]), facet = "Облік")]
    pub direct_base: DirectBase,
    #[field(
        label = "База розподілу ЗВВ між продуктами",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"]), facet = "Облік")]
    pub overhead_base: OverheadBase,
    #[field(
        label = "Вимірник потужності",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"]), facet = "Потужність")]
    pub capacity_measure: CapacityMeasure,
    #[field(
        label = "Нормальна потужність на місяць",
        hint = "Порожньо — усі постійні ЗВВ розподіляються на продукцію (з попередженням під час закриття)",
        facet = "Потужність"
    )]
    pub normal_capacity: Option<Capacity>,
    #[field(
        label = "Нормативні постійні ЗВВ на місяць",
        hint = "Лише для розподілу постійних ЗВВ «За нормативною ставкою» облікової політики",
        facet = "Потужність"
    )]
    pub fixed_overhead_norm: Option<Amount>,
    #[field(
        label = "Що випускає підрозділ",
        derived(crate::documents::derived::DIVISION_SETUP, &["division"])
    )]
    pub output_kind: OutputKind,
}

/// A row of «Обслуговує цехи»: a workshop whose products bear the overhead of the division.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ServedWorkshopRow {
    #[field(label = "Підрозділ", meta = fields::division_choices)]
    pub division: Ref<Division>,
    #[field(
        label = "База при нормальній потужності",
        hint = "Порожньо — програма ділить фактичну базу цеху на його завантаження; вкажіть для цеху, який місяць простояв"
    )]
    pub normal_base: Option<Amount>,
}

/// The table parts of «Налаштування виробничого підрозділу».
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct DivisionSetupTables {
    /// Filled for a division that makes no products itself (a design office, a quality
    /// laboratory): its overhead goes to the products of these workshops (НП(С)БО 16 п. 16).
    #[table(label = "Обслуговує цехи")]
    pub serves: Vec<ServedWorkshopRow>,
}

const F: <DivisionSetupHeader as FieldSet>::Ids = DivisionSetupHeader::F;
const S: <ServedWorkshopRow as FieldSet>::Ids = ServedWorkshopRow::F;

/// «Налаштування виробничого підрозділу».
pub struct DivisionSetupType;

impl DocumentType for DivisionSetupType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            DIVISION_SETUP,
            "Налаштування виробничого підрозділу",
            "Налаштування виробничих підрозділів",
        )
        .number_prefix("НВП-")
        // Semantic groups: the division and what it outputs have no group
        .header_of::<DivisionSetupHeader>()
        .tables_of::<DivisionSetupTables>()
    }

    // The typical settings of the division are derived fields (`documents::derived`), so the type
    // computes nothing.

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
        let policy = crate::model::policy::production_policy(ctx, &doc.org, doc.date)?;
        let capacity = doc.header.read(F.normal_capacity)?.filter(|c| !c.is_zero());
        // A division that serves workshops makes no products: the capacity of the workshops counts.
        let serves = !doc.rows(DivisionSetupTables::F.serves.name()).is_empty();
        if capacity.is_none() && !serves {
            out.notice(Notice::on(
                ProductionNotice::SetupCapacityMissing,
                FieldError::new(
                F.normal_capacity.name(),
                "Нормальну потужність не задано: постійні ЗВВ розподілятимуться повністю, без віднесення на собівартість реалізації (НП(С)БО 16 п. 16)",
            )));
        }
        if policy.fixed_overhead_method == FixedOverheadMethod::NormativeRate
            && doc
                .header
                .read(F.fixed_overhead_norm)?
                .is_none_or(|a| a.is_zero())
        {
            out.notice(Notice::on(
                ProductionNotice::SetupOverheadNormMissing,
                FieldError::new(
                F.fixed_overhead_norm.name(),
                "Облікова політика розподіляє постійні ЗВВ за нормативною ставкою: задайте нормативні постійні ЗВВ на місяць",
            )));
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let h = DivisionSetupHeader::read(&doc.header)?;
        let value = SettingsValue {
            // `validate` keeps the level within 1…`max_level`
            closing_level: u8::try_from(h.closing_level).map_err(|_| {
                Error::internal(format!("рівень закриття {} поза 1…5", h.closing_level))
            })?,
            warehouse: h.warehouse,
            wip_method: h.wip_method,
            direct_base: h.direct_base,
            overhead_base: h.overhead_base,
            capacity_measure: h.capacity_measure,
            normal_capacity: h.normal_capacity.map(SettingsValue::capacity_text),
            fixed_overhead_norm: h.fixed_overhead_norm,
            output_kind: h.output_kind,
            serves: doc
                .table(DivisionSetupTables::F.serves)?
                .into_iter()
                .map(|row| ServedWorkshop {
                    division: row.division,
                    normal_base: row.normal_base,
                })
                .collect(),
        };
        let mut set = MovementSet::new();
        set.info(InfoWrite {
            register: DIVISION_SETTINGS.into(),
            org: Some(doc.org),
            period: doc.date,
            dims: vec![h.division.to_string()],
            value: value.to_value()?,
        });
        Ok(set)
    }
}

/// The invariants of «Налаштування виробничого підрозділу»
/// (`module_sdk_ledger::typed::DocInvariants`): the division, the closing level within the policy,
/// the codes of the enumerations, no negative capacity or fixed overhead norm.
impl DocInvariants for DivisionSetup {
    type Reading = DocDraft<DivisionSetup>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        // A code that is not in an enumeration's list is an error of the field; a malformed number
        // or reference stops the checks.
        let enums = [
            F.wip_method.name(),
            F.direct_base.name(),
            F.overhead_base.name(),
            F.capacity_measure.name(),
            F.output_kind.name(),
        ];
        let (invalid, malformed): (Vec<FieldError>, Vec<FieldError>) = doc
            .problems
            .iter()
            .cloned()
            .partition(|p| enums.contains(&p.field.as_str()));
        Error::check(malformed)?;
        let h = &doc.header;
        check_division(ctx, &doc.doc, F.division.name(), h.division, errors)?;
        let policy = crate::model::policy::production_policy(ctx, &doc.doc.org, doc.doc.date)?;
        if let Some(level) = h.closing_level
            && !(1..=policy.max_level).contains(&level)
        {
            errors.push(FieldError::new(
                F.closing_level.name(),
                format!("Рівень закриття — від 1 до {}", policy.max_level),
            ));
        }
        for p in invalid {
            errors.push(FieldError::new(p.field, "Оберіть значення з переліку"));
        }
        if h.normal_capacity.is_some_and(|c| c < Capacity::ZERO) {
            errors.push(FieldError::new(
                F.normal_capacity.name(),
                "Нормальна потужність не може бути від'ємною",
            ));
        }
        if h.fixed_overhead_norm.is_some_and(|a| a.is_negative()) {
            errors.push(FieldError::new(
                F.fixed_overhead_norm.name(),
                "Нормативні постійні ЗВВ не можуть бути від'ємними",
            ));
        }
        check_served(doc, ctx, errors)?;
        Ok(())
    }
}

/// The workshops the division serves: each once, not the division itself, closed on a higher level
/// (the overhead must reach their products before they are closed), no negative base.
fn check_served(
    doc: &DocDraft<DivisionSetup>,
    ctx: &dyn module_sdk_ledger::PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let table = DivisionSetupTables::F.serves.name();
    let mut seen: Vec<Ref<Division>> = Vec::new();
    for (i, row) in doc.tables.serves.iter().enumerate() {
        let at = |field: &str| path(table, i, field);
        if row.normal_base.is_some_and(|a| a.is_negative()) {
            errors.push(FieldError::new(
                at(S.normal_base.name()),
                "База при нормальній потужності не може бути від'ємною",
            ));
        }
        let Some(workshop) = row.division else {
            errors.push(FieldError::new(
                at(S.division.name()),
                "Оберіть цех, який обслуговує підрозділ",
            ));
            continue;
        };
        if doc.header.division == Some(workshop) {
            errors.push(FieldError::new(
                at(S.division.name()),
                "Підрозділ не може обслуговувати сам себе: оберіть інший цех",
            ));
            continue;
        }
        if seen.contains(&workshop) {
            errors.push(FieldError::new(
                at(S.division.name()),
                "Цех уже є в списку: залиште один рядок",
            ));
            continue;
        }
        seen.push(workshop);
        check_division(
            ctx,
            &doc.doc,
            &at(S.division.name()),
            Some(workshop),
            errors,
        )?;
        let served =
            crate::model::divisions::settings(ctx, &doc.doc.org, Some(workshop), doc.doc.date)?;
        if let Some(level) = doc.header.closing_level
            && level >= i64::from(served.closing_level)
        {
            errors.push(FieldError::new(
                F.closing_level.name(),
                format!(
                    "Рівень закриття має бути нижчим за рівень цеху «{}» ({}): спершу закривається підрозділ, що обслуговує цех",
                    served.name, served.closing_level
                ),
            ));
        }
    }
    Ok(())
}

/// Registers the document type with its invariants.
pub(super) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(DivisionSetupType)
        .place(SECTION, 80)
        .typed::<DivisionSetup>()
        .invariants();
}
