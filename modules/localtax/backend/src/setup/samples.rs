//! The module's sample documents for print samples (`ledgerd print-samples`, the server test of
//! every print form on the demo year). The demo year has no local taxes, so the builder adds a
//! community, an emission source, a water source and a field (suffix «(зразок)») and posts the
//! calculations of December. The server runs the builder in a savepoint that it rolls back; every call goes
//! through the RPC methods that clients use.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::core_catalogs::OrganizationData;
use module_sdk_ledger::kernel::{Exact, Katottg, Percent, Year};
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Body, FieldSet, Kind, Ref, TypedRow};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::documents::eco_tax_calc::{EcoTaxCalc, EcoTaxHeader, EcoTaxTables, EmissionLine};
use crate::documents::minimum_tax_calc::{FILL_COMMAND, MinimumTaxCalc, MinimumTaxHeader};
use crate::documents::water_rent_calc::{WaterRentCalc, WaterRentHeader};
use crate::domain::units::{CubicMeters, Hectares, Tonnes, Valuation};
use crate::model::catalogs::common::CardTable;
use crate::model::catalogs::land_plot::{NgoUnit, RightKind};
use crate::model::catalogs::water_source::{LIMITS, LimitRow, PermitKind, WaterKind, WaterRegion};
use crate::model::catalogs::{
    CommunityData, EmissionSource, EmissionSourceData, LandPlot, LandPlotData, Pollutant,
    TerritorialCommunity, WaterSource, WaterSourceData,
};

fn id_of(v: &Value) -> Result<Id> {
    v["id"]
        .as_str()
        // saturate(own_value): demo database: the id in the server's own answer; a missing id is
        // reported just below (ok_or_else)
        .and_then(|s| Id::parse(s).ok())
        .ok_or_else(|| Error::internal("зразок місцевих податків: немає id"))
}

/// A structure written as JSON over an empty row.
fn row_of<S: FieldSet>(s: &S) -> Row {
    let mut row = Row::new();
    s.write(&mut row);
    row
}

/// Puts a card table's rows into `data`.
fn rows_of<R: FieldSet>(table: CardTable<R>, rows: &[R], data: &mut Row) {
    data.insert(
        table.name().to_string(),
        Value::Array(rows.iter().map(|r| Value::Object(row_of(r))).collect()),
    );
}

/// The parameters of `catalog.save`: a new item.
#[derive(Serialize)]
struct CatalogSave<'a> {
    #[serde(rename = "type")]
    catalog_type: &'a str,
    item: NewItem<'a>,
}

/// A new item of `catalog.save`: its name and data.
#[derive(Serialize)]
struct NewItem<'a> {
    name: &'a str,
    data: Row,
}

/// A new document of `doc.save`.
#[derive(Serialize)]
struct NewDoc<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: NaiveDate,
    header: Row,
    tables: Row,
}

/// The parameters of `doc.save`.
#[derive(Serialize)]
struct DocSave<D> {
    doc: D,
    post: bool,
}

/// The parameters of a command that fills a document.
#[derive(Serialize)]
struct DocFill<D> {
    doc: D,
}

/// Saves a card through `catalog.save` (the RPC method of the clients).
fn item<K: Kind>(ctx: &mut WriteCtx<'_>, name: &str, data: Row) -> Result<Ref<K>> {
    let params = CatalogSave {
        catalog_type: K::CODE,
        item: NewItem { name, data },
    };
    Ok(Ref::new(id_of(&ctx.call_method(
        "catalog.save",
        serde_json::to_value(params)?,
    )?)?))
}

/// Saves and posts a document through `doc.save`.
fn post<K: Kind>(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: NaiveDate,
    header: Row,
    tables: Row,
) -> Result<Id> {
    let doc = NewDoc {
        doc_type: K::CODE,
        org,
        date,
        header,
        tables,
    };
    let params = serde_json::to_value(DocSave { doc, post: true })?;
    id_of(&ctx.call_method("doc.save", params)?)
}

fn pollutant(ctx: &mut WriteCtx<'_>, code: &str) -> Result<Ref<Pollutant>> {
    Ok(Ref::new(
        ctx.read()
            .require_catalog_by_code(Pollutant::CODE, code)?
            .id,
    ))
}

/// The card `data` of an org-scoped catalog: its structure, then the organization (`org`).
fn with_org<S: FieldSet>(org: Id, data: &S) -> Row {
    Body::of(data).org(org).into_row()
}

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<&'static str, Id>> {
    let card = ctx
        .read()
        .catalog_item_of(Organization::CODE, &org)?
        .data_draft::<OrganizationData>()
        .strict()?;
    // The card's code is already a `Katottg` (`#[field(xml_tag = "HKATOTTG")]`).
    // saturate: the demo database: the generator's own value, not an accounting fact
    let katottg = card.katottg.unwrap_or(
        Katottg::parse("UA80000000000093317").map_err(|e| Error::internal(e.to_string()))?,
    );
    let community = item::<TerritorialCommunity>(
        ctx,
        "Територіальна громада (зразок)",
        row_of(&CommunityData {
            katottg,
            tax_office: card.tax_office,
            budget_payee: None,
            budget_payee_code: None,
            budget_iban: None,
        }),
    )?;
    let boiler = item::<EmissionSource>(
        ctx,
        "Котельня складу (зразок)",
        with_org(
            org,
            &EmissionSourceData {
                community,
                katottg: Some(katottg),
                permit: Some("Дозвіл на викиди № 0001 (зразок)".into()),
                pond_or_lake: false,
                within_settlement: false,
                dump_without_full_protection: false,
            },
        ),
    )?;
    let well = well(ctx, org, year, katottg)?;

    let date = NaiveDate::from_ymd_opt(year, 12, 31)
        .ok_or_else(|| Error::internal("зразок місцевих податків: дата"))?;
    Ok(BTreeMap::from([
        (EcoTaxCalc::CODE, eco_tax(ctx, org, date, boiler)?),
        (WaterRentCalc::CODE, water_rent(ctx, org, date, well)?),
        (
            MinimumTaxCalc::CODE,
            minimum_tax(ctx, org, date, community)?,
        ),
    ]))
}

/// A well with a permit and a limit for `year`.
fn well(ctx: &mut WriteCtx<'_>, org: Id, year: i32, katottg: Katottg) -> Result<Ref<WaterSource>> {
    let mut data = with_org(
        org,
        &WaterSourceData {
            kind: WaterKind::Underground,
            region: Some(WaterRegion::KyivCity),
            region_part: None,
            river_basin_district: None,
            river_basin_legacy: None,
            water_body_code: Some("1.1.3".into()),
            community: None,
            katottg: Some(katottg),
            permit_kind: Some(PermitKind::SpecialWaterUse),
            permit_issuer: Some("Орган, що видав дозвіл (зразок)".into()),
            permit_number: Some("ДСВ-0001".into()),
            permit_date: NaiveDate::from_ymd_opt(year - 1, 1, 15),
            permit_years: Some(5),
            meter: true,
            meter_installable: true,
        },
    );
    rows_of(
        LIMITS,
        &[LimitRow {
            year: Year::new(year).map_err(|e| Error::internal(e.to_string()))?,
            limit_m3: CubicMeters::new(Exact::new(dec!(3000))),
        }],
        &mut data,
    );
    item::<WaterSource>(ctx, "Свердловина № 1 (зразок)", data)
}

/// The expense account of both samples.
fn administrative_expenses() -> Option<CostAddress> {
    Some(CostAddress::new(
        acc::ADMINISTRATIVE_EXPENSES.account(),
        Analytics::default(),
    ))
}

/// The calculation of the minimum tax liability of a field leased from a private owner, filled by
/// the command of the form.
fn minimum_tax(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: NaiveDate,
    community: Ref<TerritorialCommunity>,
) -> Result<Id> {
    let f = LandPlotData::F;
    let mut field = Row::new();
    field.write(f.community, community);
    field.write(f.cadastral_number, "8000000000:04:004:0001".to_string());
    field.write(f.purpose, "01.01".to_string());
    field.write(f.right_kind, RightKind::PrivateLease);
    field.write(f.right_date, Period::of(date).first_day());
    field.write(f.area_ha, Hectares::new(Exact::new(dec!(12.5))));
    field.write(f.arable_area_ha, Hectares::new(Exact::new(dec!(12.5))));
    field.write(f.ngo_unit, NgoUnit::Ha);
    field.write(f.ngo_per_unit, Valuation::new(Exact::new(dec!(30000))));
    field.write(f.ngo_year, Year::of(date));
    field.insert("org".into(), json!(org));
    item::<LandPlot>(ctx, "Поле № 1 (зразок)", field)?;

    let mut header = Row::new();
    header.write(
        MinimumTaxHeader::F.agricultural_share,
        Percent::from_int(80),
    );
    let draft = NewDoc {
        doc_type: MinimumTaxCalc::CODE,
        org,
        date,
        header,
        tables: Row::new(),
    };
    let doc = ctx.call_method(FILL_COMMAND, serde_json::to_value(DocFill { doc: draft })?)?;
    let params = serde_json::to_value(DocSave { doc, post: true })?;
    id_of(&ctx.call_method("doc.save", params)?)
}

/// The calculation of the environmental tax with two pollutants.
fn eco_tax(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: NaiveDate,
    source: Ref<EmissionSource>,
) -> Result<Id> {
    let nox = pollutant(ctx, "243.1.001")?;
    let co = pollutant(ctx, "243.1.009")?;
    let line = |pollutant, volume| EmissionLine {
        pollutant,
        volume: Tonnes::new(Exact::new(volume)),
        rate: None,
        amount: None,
    };
    let tables = Body::new()
        .rows(
            EcoTaxTables::F.emissions,
            &[line(nox, dec!(0.85)), line(co, dec!(0.4))],
        )
        .into_row();
    let header = row_of(&EcoTaxHeader {
        source,
        expense: administrative_expenses(),
    });
    post::<EcoTaxCalc>(ctx, org, date, header, tables)
}

/// The calculation of the water rent of a quarter over the limit.
fn water_rent(
    ctx: &mut WriteCtx<'_>,
    org: Id,
    date: NaiveDate,
    water_source: Ref<WaterSource>,
) -> Result<Id> {
    let header = row_of(&WaterRentHeader {
        water_source,
        volume: CubicMeters::new(Exact::new(dec!(3400))),
        expense: administrative_expenses(),
        over_limit_account: Some(acc::OTHER_OPERATING_EXPENSE_ITEMS.account()),
        rate: None,
        rate_divisor: None,
        coefficient: None,
        cumulative_volume: None,
        within_limit: None,
        over_limit: None,
        cumulative_amount: None,
        previous_amount: None,
        amount: None,
    });
    post::<WaterRentCalc>(ctx, org, date, header, Row::new())
}
