//! «Земельна ділянка» `localtax.land_plot`: an organization's object of the land payment, which is
//! the land tax of an owner (permanent user, owner of a share) or the rent for state and communal
//! land (ст. 269–289 ПКУ; the lines of J0602008).

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::catalog::Phase;
use module_sdk_ledger::core_catalogs::PURCHASE_CONTRACTS;
use module_sdk_ledger::kernel::{Address, Amount, Katottg, Percent, Year};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    CardDraft, CatalogFields, CatalogInvariants, DocFields, FieldEnum, FieldId, Ref,
};

use super::common::{
    CardTable, KATOTTG_PATTERN, RELIEFS, asset_hint, expense_address, katottg_error, relief_errors,
};
use super::territorial_community::TerritorialCommunity;
use crate::domain::codes::{cadastral_ok, purpose_ok};
use crate::domain::units::{Hectares, SquareMeters, Valuation};
use crate::model::norms;
use crate::model::objects::{Plot, land_tax_rate_for};
use crate::rules::notices::LocaltaxNotice;

pub const LAND_PLOT: &str = "localtax.land_plot";

module_sdk_ledger::catalog_kind!(
    /// «Земельна ділянка».
    pub LandPlot = LAND_PLOT
);
module_sdk_ledger::typed_catalog!(LandPlot => LandPlotData);

/// Kind of the right to a land plot, codes 1–4 of column 3 of section I of J0602008
/// (примітка 11 до форми).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RightKind {
    #[value(code = "OWNERSHIP", label = "Власність")]
    Ownership,
    #[value(code = "PERMANENT_USE", label = "Постійне користування")]
    PermanentUse,
    #[value(
        code = "LEASE",
        label = "Оренда землі державної або комунальної власності"
    )]
    Lease,
    #[value(code = "SHARE", label = "Право на земельну частку (пай)")]
    Share,
    /// The owner pays the land tax (ст. 269 ПКУ); the lessee answers for the minimum tax liability
    /// (п. 38-1.2 ПКУ).
    #[value(
        code = "PRIVATE_LEASE",
        label = "Оренда землі у фізичної або юридичної особи"
    )]
    PrivateLease,
}

impl RightKind {
    /// Code of column 3 of section I of J0602008 (примітка 11).
    /// `None`: the holder does not declare the plot.
    pub fn form_code(self) -> Option<u32> {
        match self {
            RightKind::Ownership => Some(1),
            RightKind::PermanentUse => Some(2),
            RightKind::Lease => Some(3),
            RightKind::Share => Some(4),
            RightKind::PrivateLease => None,
        }
    }

    /// The plot is leased: the right lasts as long as the contract.
    pub fn is_lease(self) -> bool {
        match self {
            RightKind::Lease | RightKind::PrivateLease => true,
            RightKind::Ownership | RightKind::PermanentUse | RightKind::Share => false,
        }
    }
}

/// Kinds of the right to a land plot: the values of [`RightKind`].
pub const RIGHT_KINDS: &[(&str, &str)] = RightKind::OPTIONS;

/// The kinds of the right that rest on a lease contract.
const LEASES: &[&str] = &[RightKind::Lease.code(), RightKind::PrivateLease.code()];

/// The kinds of the right whose holder pays the land tax.
const OWN_RIGHTS: &[&str] = &[
    RightKind::Ownership.code(),
    RightKind::PermanentUse.code(),
    RightKind::Share.code(),
];

/// The unit of area the НГО of the extract is given for.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NgoUnit {
    #[value(code = "SQM", label = "грн за 1 кв. м")]
    Sqm,
    #[value(code = "HA", label = "грн за 1 га")]
    Ha,
}

pub const NGO_UNITS: &[(&str, &str)] = NgoUnit::OPTIONS;

/// The kind of the land of a plot. The purpose names a category of land, and the agricultural land
/// (section 01 of КВЦПЗ, пп. 14.1.76 ПКУ) is wider than «сільськогосподарські угіддя»
/// (пп. 14.1.233): it includes the land under farm buildings and yards, the farm roads, the shelter
/// belts and the land of temporary conservation (пп. 14.1.123).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LandUse {
    #[value(
        code = "AGRICULTURAL",
        label = "Сільськогосподарські угіддя: рілля, багаторічні насадження, сіножаті, пасовища, перелоги"
    )]
    Agricultural,
    #[value(
        code = "NOT_AGRICULTURAL",
        label = "Інші землі: під господарськими будівлями й дворами, шляхи, лісосмуги, консервація"
    )]
    NotAgricultural,
}

/// The section of КВЦПЗ of the agricultural land.
pub const AGRICULTURAL_SECTION: &str = "01";

/// Plots that are not taxed.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LandExemption {
    #[value(code = "ST282", label = "Звільнено від сплати податку (ст. 282 ПКУ)")]
    St282,
    #[value(code = "ST283", label = "Не підлягає оподаткуванню (ст. 283 ПКУ)")]
    St283,
    /// The grounds that take the plot out of the minimum tax liability too (абз. 5, 7, 8
    /// п. 38-1.2, пп. 69.14, 69.15 підрозд. 10 розд. XX ПКУ).
    #[value(
        code = "ST283_WITHOUT_MPZ",
        label = "Консервація, вибухонебезпечні предмети, потенційна загроза, бойові дії, зона відчуження (ст. 283, 283-1 ПКУ)"
    )]
    St283WithoutMpz,
}

pub const LAND_EXEMPTIONS: &[(&str, &str)] = LandExemption::OPTIONS;

/// The card of a land plot (`land_plot.data`).
#[derive(CatalogFields, Debug, Clone, PartialEq)]
pub struct LandPlotData {
    #[field(label = "Територіальна громада")]
    pub community: Ref<TerritorialCommunity>,
    #[field(
        label = "Код АТО за КАТОТТГ",
        hint = "UA і 17 цифр за Кодифікатором КАТОТТГ",
        semantic(FieldSemantic::Code),
        pattern(KATOTTG_PATTERN)
    )]
    pub katottg: Option<Katottg>,
    /// The address: an object of parts or the old line (`Address::Text`).
    #[field(label = "Адреса (за правовстановлюючими документами)")]
    pub address: Option<Address>,
    // Порядок ведення Державного земельного кадастру (постанова КМУ № 1051): 10, 2, 3 and 4
    // digits (unverified)
    #[field(
        label = "Кадастровий номер",
        hint = "хххххххххх:хх:ххх:хххх",
        semantic(FieldSemantic::Code),
        pattern(r"^\d{10}:\d{2}:\d{3}:\d{4}$"),
        summary
    )]
    pub cadastral_number: Option<String>,
    #[field(
        label = "Цільове призначення (КВЦПЗ)",
        hint = "хх.хх, постанова КМУ № 821; 01.xx — землі сільськогосподарського призначення"
    )]
    pub purpose: String,
    #[field(
        label = "Вид угідь",
        hint = "Для призначення 01.xx; порожньо — сільськогосподарські угіддя. За інші землі мінімального податкового зобов'язання немає, а ставка ради може перевищувати 1 % (пп. 14.1.233, 14.1.123, п. 274.1 ПКУ)"
    )]
    pub land_use: Option<LandUse>,
    #[field(label = "Вид права")]
    pub right_kind: RightKind,
    #[field(label = "Документ на право")]
    pub right_document: Option<String>,
    #[field(label = "Серія та номер документа")]
    pub right_doc_number: Option<String>,
    #[field(label = "Дата державної реєстрації права")]
    pub right_date: Date,
    #[field(label = "Номер запису про право")]
    pub right_reg_number: Option<String>,
    #[field(
        label = "Право припинено",
        hint = "Дата припинення права (продаж, закінчення користування): з наступного місяця плати немає"
    )]
    pub right_end_date: Option<Date>,
    #[field(
        label = "У межах населеного пункту",
        hint = "У межах — площа в кв. м, за межами — у га (примітка 15 до форми J0602008)"
    )]
    pub inside_settlement: Option<bool>,
    #[field(label = "Площа, га")]
    pub area_ha: Option<Hectares>,
    #[field(label = "Площа, кв. м")]
    pub area_sqm: Option<SquareMeters>,
    #[field(label = "Одиниця НГО")]
    pub ngo_unit: Option<NgoUnit>,
    #[field(label = "НГО одиниці площі (з витягу)")]
    pub ngo_per_unit: Option<Valuation>,
    #[field(
        label = "Рік проведення НГО",
        ctor = int,
        hint = "Від нього рахується кумулятивний коефіцієнт індексації (ст. 289 ПКУ)"
    )]
    pub ngo_year: Option<Year>,
    #[field(
        label = "У тому числі рілля, га",
        hint = "Частка ріллі не менше 50 % площі — мінімальне податкове зобов'язання не менше 1 400 грн з 1 га, інакше — 700 грн з 1 га (з 2024 року, п. 74 підрозд. 10 розд. XX ПКУ)"
    )]
    pub arable_area_ha: Option<Hectares>,
    #[field(
        label = "На території можливих бойових дій",
        hint = "Ділянка на території можливих бойових дій, включеній до Переліку територій, на яких ведуться (велися) бойові дії або тимчасово окупованих: мінімум 700 / 1 400 грн з 1 га для неї не діє (п. 74 підрозд. 10 розд. XX ПКУ, абз. 2)"
    )]
    pub possible_hostilities: bool,
    #[field(
        label = "НГО 1 га ріллі по області",
        hint = "Якщо НГО ділянки не проведено (ст. 277 ПКУ): значення на рік з урахуванням індексації"
    )]
    pub arable_ngo_per_ha: Option<Valuation>,
    // The lessor is the community council (which manages the land); the contract is with it (ЦКУ
    // ст. 626).
    #[field(
        label = "Орендодавець",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.lease_contract.name()),
        visible_when(Condition::field_in(Self::F.right_kind, LEASES))
    )]
    pub lessor: Option<Ref<Counterparty>>,
    #[field(
        label = "Договір оренди",
        ctor = module_sdk_ledger::core_catalogs::contract_ref(Self::F.lessor.name(), PURCHASE_CONTRACTS),
        visible_when(Condition::field_in(Self::F.right_kind, LEASES))
    )]
    pub lease_contract: Option<Ref<Contract>>,
    #[field(
        label = "Дата договору оренди",
        visible_when(Condition::field_in(Self::F.right_kind, LEASES))
    )]
    pub lease_contract_date: Option<Date>,
    #[field(
        label = "Номер договору оренди",
        visible_when(Condition::field_in(Self::F.right_kind, LEASES))
    )]
    pub lease_contract_number: Option<String>,
    #[field(
        label = "Орендна плата, % НГО",
        ctor = decimal,
        visible_when(Condition::field_in(Self::F.right_kind, &[RightKind::Lease.code()]))
    )]
    pub lease_rate: Option<Percent>,
    #[field(
        label = "Орендна плата за рік, грн",
        visible_when(Condition::field_in(Self::F.right_kind, &[RightKind::Lease.code()]))
    )]
    pub lease_annual: Option<Amount>,
    #[field(
        label = "Договір оренди діє по",
        visible_when(Condition::field_in(Self::F.right_kind, LEASES))
    )]
    pub lease_end_date: Option<Date>,
    #[field(
        label = "Орендаря визначено на конкурентних засадах",
        hint = "Тоді орендна плата може перевищувати 12 % НГО (пп. 288.5.3 ПКУ)",
        visible_when(Condition::field_in(Self::F.right_kind, &[RightKind::Lease.code()]))
    )]
    pub competitive: bool,
    #[field(
        label = "Не оподатковується",
        hint = "Земельний податок не нараховується. Мінімального податкового зобов'язання немає лише за ділянку на консервації, забруднену вибухонебезпечними предметами, з рішенням ради про потенційну загрозу, на території бойових дій або в зоні відчуження чи обов'язкового відселення (п. 38-1.2 ПКУ)"
    )]
    pub exemption: Option<LandExemption>,
    #[field(
        label = "Не у власній діяльності",
        hint = "Здано в оренду чи позичку або не використовується. Платник єдиного податку платить земельний податок лише за такі ділянки (пп. 4 п. 297.1 ПКУ)",
        visible_when(Condition::field_in(Self::F.right_kind, OWN_RIGHTS))
    )]
    pub outside_business: bool,
    #[field(label = "Основний засіб", meta = |f| asset_hint(f, acc::LAND))]
    pub asset: Option<Ref<FixedAsset>>,
    /// «Адреса витрат» of the tax: the account (92 by default), the item of
    /// expenses (the item of the tax by default), the division and the types of the organization.
    #[field(
        label = "Рахунок витрат",
        default_value(module_sdk_ledger::meta::address_default("92")),
        meta = |f| expense_address(f, "Порожньо — стаття «Земельний податок»")
    )]
    pub expense: Option<CostAddress>,
}

/// The НГО of a unit of area from the extract for a year (`ngoByYear`).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct NgoYearRow {
    #[field(label = "Рік", ctor = int)]
    pub year: Year,
    #[field(label = "НГО одиниці площі")]
    pub ngo_per_unit: Valuation,
}

/// The НГО from the extract, by year.
pub const NGO_BY_YEAR: CardTable<NgoYearRow> = CardTable::new("ngoByYear", "НГО з витягу на рік");

pub struct LandPlotCatalog;

impl CatalogType for LandPlotCatalog {
    fn meta(&self) -> CatalogTypeMeta {
        let f = LandPlotData::F;
        CatalogTypeMeta::of(LAND_PLOT, "Земельна ділянка", "Земельні ділянки")
            .search_by(&["code", "name", f.cadastral_number.name(), f.katottg.name()])
            .org_scoped()
            .data_of::<LandPlotData>()
            // Semantic groups of the card: the cadastral number, the purpose and the kind of the
            // right are the plot itself.
            .facet(
                "Місцезнаходження",
                &[f.community.name(), f.katottg.name(), f.address.name()],
            )
            .facet(
                "Підстава",
                &[
                    f.right_document.name(),
                    f.right_doc_number.name(),
                    f.right_date.name(),
                    f.right_reg_number.name(),
                    f.right_end_date.name(),
                ],
            )
            .facet(
                "Характеристики",
                &[
                    f.land_use.name(),
                    f.inside_settlement.name(),
                    f.area_ha.name(),
                    f.area_sqm.name(),
                    f.ngo_unit.name(),
                    f.ngo_per_unit.name(),
                    f.ngo_year.name(),
                    f.arable_ngo_per_ha.name(),
                ],
            )
            .facet(
                "Оренда",
                &[
                    f.lessor.name(),
                    f.lease_contract.name(),
                    f.lease_contract_date.name(),
                    f.lease_contract_number.name(),
                    f.lease_rate.name(),
                    f.lease_annual.name(),
                    f.lease_end_date.name(),
                    f.competitive.name(),
                ],
            )
            .facet(
                "Податки",
                &[
                    f.exemption.name(),
                    f.outside_business.name(),
                    f.arable_area_ha.name(),
                    f.possible_hostilities.name(),
                ],
            )
            .facet("Облік", &[f.asset.name(), f.expense.name()])
            .table(NGO_BY_YEAR.meta())
            .table(RELIEFS.meta())
    }

    fn check(
        &self,
        r: &dyn module_sdk_ledger::BoundedReads,
        item: &CatalogItem,
        phase: Phase,
        out: &mut CardChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let f = LandPlotData::F;
        let d = item.data_draft::<LandPlotData>().strict()?;
        if d.right_kind == Some(RightKind::Lease)
            && let Some(rate) = d.lease_rate
            && let Ok(plot) = Plot::from_item(item)
            // now: a hint while the card is edited; the return compares the rates of its own year
            && let Some(tax) = land_tax_rate_for(r, &plot, r.app().today())?
            && rate < tax
        {
            out.notice(
                Notice::new(
                    LocaltaxNotice::LeaseRateBelowTax,
                    format!(
                        "Орендна плата {} НГО менша за ставку земельного податку {} для цієї ділянки: за пп. 288.5.1 ПКУ вона не може бути меншою за земельний податок",
                        norms::percent_text(rate),
                        norms::percent_text(tax)
                    ),
                )
                .at(format!("data.{}", f.lease_rate.name())),
            );
        }
        Ok(())
    }
}

/// Invariants of the «Земельна ділянка» card, checked on its structure
/// (`module_sdk_ledger::typed::CatalogInvariants`): the cadastral number, the purpose, the КАТОТТГ
/// code, the area and its unit, the year of the valuation, the lease rent and its limit, the dates
/// of the right and the reliefs. `catalog.save` runs them with the generic checks (1001,
/// `data.<поле>`).
impl CatalogInvariants for LandPlot {
    type Reading = CardDraft<LandPlot>;

    fn check(
        card: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        card.strict_problems()?;
        let raw = &card.item.data;
        let data = &card.data;
        identity_errors(data, errors);
        katottg_error(raw, LandPlotData::F.katottg, errors);
        area_errors(data, errors);
        if data.ngo_per_unit.is_some() && data.ngo_year.is_none() {
            errors.push(field_error(
                LandPlotData::F.ngo_year,
                "Вкажіть рік проведення НГО: від нього рахується коефіцієнт індексації (ст. 289 ПКУ)",
            ));
        }
        if data.right_kind == Some(RightKind::Lease) {
            lease_errors(ctx, data, errors)?;
        } else {
            no_lease_errors(data, errors);
        }
        if let (Some(from), Some(to)) = (data.right_date, data.right_end_date)
            && to < from
        {
            errors.push(field_error(
                LandPlotData::F.right_end_date,
                "Дата припинення права раніша за дату його реєстрації",
            ));
        }
        relief_errors(raw, errors)
    }
}

/// An error of a field of the card.
fn field_error<T, S>(field: FieldId<T, S>, message: impl Into<String>) -> FieldError {
    FieldError::new(format!("data.{}", field.name()), message)
}

/// The cadastral number and the purpose are in the format of their registers.
fn identity_errors(data: &LandPlotDataDraft, errors: &mut Vec<FieldError>) {
    let f = LandPlotData::F;
    if let Some(cadastral) = &data.cadastral_number
        && !cadastral.trim().is_empty()
        && !cadastral_ok(cadastral.trim())
    {
        errors.push(field_error(
            f.cadastral_number,
            format!(
                "Кадастровий номер — у форматі хххххххххх:хх:ххх:хххх (10, 2, 3 і 4 цифри), а не «{cadastral}»"
            ),
        ));
    }
    // saturate: the generic check reports a blank purpose too; here it is a wrong code
    let purpose = data.purpose.as_deref().unwrap_or_default();
    if !purpose_ok(purpose.trim(), false) {
        errors.push(field_error(
            f.purpose,
            format!(
                "Цільове призначення — код КВЦПЗ у форматі хх.хх (постанова КМУ № 821), наприклад 03.07, а не «{purpose}»"
            ),
        ));
    }
}

/// The area is in one unit: hectares outside a settlement, square metres inside (примітка 15 до
/// форми J0602008).
fn area_errors(data: &LandPlotDataDraft, errors: &mut Vec<FieldError>) {
    let f = LandPlotData::F;
    match (data.area_ha, data.area_sqm) {
        (Some(_), Some(_)) => errors.push(field_error(
            f.area_sqm,
            "Площу ділянки вказують або в га, або в кв. м, а не обидві (примітка 15 до форми J0602008)",
        )),
        (None, None) => errors.push(field_error(
            f.area_sqm,
            "Вкажіть площу ділянки: у га — за межами населеного пункту, у кв. м — у його межах",
        )),
        (Some(ha), None) => {
            if !ha.is_positive() {
                errors.push(field_error(f.area_ha, AREA_NOT_POSITIVE));
            }
            if data.inside_settlement == Some(true) {
                errors.push(field_error(
                    f.area_ha,
                    "Ділянку в межах населеного пункту декларують у кв. м (примітка 15 до форми J0602008)",
                ));
            }
        }
        (None, Some(sqm)) => {
            if !sqm.is_positive() {
                errors.push(field_error(f.area_sqm, AREA_NOT_POSITIVE));
            }
            if data.inside_settlement == Some(false) {
                errors.push(field_error(
                    f.area_sqm,
                    "Ділянку за межами населеного пункту декларують у га (примітка 15 до форми J0602008)",
                ));
            }
        }
    }
}

const AREA_NOT_POSITIVE: &str = "Площа ділянки має бути більшою за нуль";

/// The rent of a plot that is not leased from the state or a community.
fn no_lease_errors(data: &LandPlotDataDraft, errors: &mut Vec<FieldError>) {
    let f = LandPlotData::F;
    if data.lease_rate.is_some() {
        errors.push(field_error(
            f.lease_rate,
            "Відсоток орендної плати заповнюють лише для оренди землі державної чи комунальної власності",
        ));
    }
    if data.lease_annual.is_some() {
        errors.push(field_error(
            f.lease_annual,
            "Річну орендну плату заповнюють лише для оренди землі державної чи комунальної власності",
        ));
    }
}

/// The rent of a lease: a rate or an annual sum, the rate within the limit of the day the right
/// arose.
fn lease_errors(
    ctx: &dyn PostingReads,
    data: &LandPlotDataDraft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = LandPlotData::F;
    match (data.lease_rate, data.lease_annual) {
        (None, None) => errors.push(field_error(
            f.lease_rate,
            "Для оренди вкажіть орендну плату за договором: % НГО або суму за рік",
        )),
        (Some(_), Some(_)) => errors.push(field_error(
            f.lease_annual,
            "Орендну плату вказують або у % НГО, або сумою за рік",
        )),
        (Some(_), None) | (None, Some(_)) => {}
    }

    // Without the date the limit is unknown; the generic check reports the blank date.
    let (Some(rate), Some(arose)) = (data.lease_rate, data.right_date) else {
        return Ok(());
    };
    let max = norms::LAND_RENT_MAX.get(ctx, arose)?;
    if rate > max && data.competitive != Some(true) {
        errors.push(field_error(
            f.lease_rate,
            format!(
                "Орендна плата не може перевищувати {} НГО (пп. 288.5.2 ПКУ), крім договорів, укладених на конкурентних засадах (пп. 288.5.3)",
                norms::percent_text(max)
            ),
        ));
    }
    Ok(())
}
