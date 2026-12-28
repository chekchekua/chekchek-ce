//! Sample documents of the module for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`).
//!
//! The demo year has no intangible assets, no improvements of fixed assets, no pause of the
//! depreciation and no valuation of the assets held for sale, so the forms НА-1, ОЗ-2, the act of
//! the change of the state and the calculation of the valuation have nothing to print on. In
//! December of the demo year the builder adds: a software licence (127), received and put into use;
//! a lathe, received, put into use, improved by a contractor, accepted after the modernization and
//! put into conservation; a printer, received, put into use, reclassified to held for sale and
//! valued on 31 December (НП(С)БО 27 розд. II п. 9); and a crusher depreciated by the production
//! method, with its output of December. Catalog items get the suffix «(зразок)». The
//! server runs the builder in a savepoint that it rolls back, so the demo database never changes.
//! Every call goes through the RPC methods that the clients use.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::assets::{FixedAsset, FixedAssetData};
use module_sdk_ledger::core_catalogs::{
    CONTRACT_KIND_PURCHASE, CashFlowActivity, ContractData, CounterpartyData, CounterpartyKind,
};
use module_sdk_ledger::kinds::{Contract, Counterparty, Division};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::samples;
use module_sdk_ledger::typed::{Body, FieldSet, Kind, NoFields, Ref, TableSet, Tables, TypedRow};
use module_sdk_ledger::vat::VatRate;
use serde::Serialize;

use crate::documents::asset_commissioning::{
    CommissioningHeader, CommissioningLine, CommissioningTables,
};
use crate::documents::asset_count::{
    CountHeader, CountLine, CountResult, CountTables, SurplusLine, SurplusOrigin,
};
use crate::documents::asset_disposal::InputVat;
use crate::documents::asset_disposal::{
    DisposalHeader, DisposalLine, DisposalOpKind, DisposalTables,
};
use crate::documents::asset_held_for_sale::{
    HeldForSaleHeader, HeldForSaleLine, HeldForSaleTables, HoldPurpose,
};
use crate::documents::asset_held_for_sale_valuation::{
    ValuationHeader, ValuationLine, ValuationTables,
};
use crate::documents::asset_improvement::{
    ImprovementHeader, ImprovementKind, ImprovementLine, ImprovementTables,
};
use crate::documents::asset_output::{OutputLine, OutputTables};
use crate::documents::asset_receipt::{ReceiptHeader, ReceiptLine, ReceiptTables};
use crate::documents::asset_state_change::{
    StateChangeHeader, StateChangeKind, StateChangeLine, StateChangeTables,
};
use crate::documents::asset_surplus::{SurplusHeader, SurplusReceiptLine, SurplusTables};
use crate::documents::asset_transfer::{TransferHeader, TransferLine, TransferTables};
use crate::documents::asset_untaxed_use::{
    UntaxedKind, UntaxedUseHeader, UntaxedUseLine, UntaxedUseTables,
};
use crate::documents::{
    COMMISSIONING, COUNT, DISPOSAL, HELD_FOR_SALE, HELD_FOR_SALE_VALUATION, IMPROVEMENT, OUTPUT,
    RECEIPT, STATE_CHANGE, SURPLUS, TRANSFER, UNTAXED_USE,
};
use crate::domain::method::Method;
use crate::model::CATALOG;
use crate::model::catalogs::fixed_asset::DepreciationFields;

/// Document types the builder covers.
pub const TYPES: &[&str] = &[
    IMPROVEMENT,
    COMMISSIONING,
    STATE_CHANGE,
    UNTAXED_USE,
    HELD_FOR_SALE,
    HELD_FOR_SALE_VALUATION,
    TRANSFER,
    COUNT,
    SURPLUS,
    OUTPUT,
];

pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<samples::Samples>(samples::sample(TYPES, build));
}

/// The params of `doc.save` (the RPC method the clients call): the document, posted.
#[derive(Serialize)]
struct DocSave<'a> {
    doc: Doc<'a>,
    post: bool,
}

/// The document of [`DocSave`].
#[derive(Serialize)]
struct Doc<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: Date,
    header: Row,
    tables: Tables,
}

fn id_of(v: &Value) -> Result<Id> {
    v["id"]
        .as_str()
        // saturate(own_value): demo database: the id in the server's own answer; a missing id is
        // reported just below (ok_or_else)
        .and_then(|s| Id::parse(s).ok())
        .ok_or_else(|| Error::internal("зразок необоротних активів: немає id"))
}

/// A posted document of `ty` on `date` with the header and the table parts of its structures.
fn post<H: FieldSet, T: TableSet>(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    header: &H,
    tables: &T,
) -> Result<Id> {
    save(ctx, (ty, true), org, date, header, tables)
}

/// A document of the type, posted if so.
fn save<H: FieldSet, T: TableSet>(
    ctx: &mut WriteCtx<'_>,
    (ty, post): (&str, bool),
    org: Id,
    date: Date,
    header: &H,
    tables: &T,
) -> Result<Id> {
    let mut h = Row::new();
    header.write(&mut h);
    let mut t = Tables::new();
    tables.write(&mut t);
    let params = DocSave {
        doc: Doc {
            doc_type: ty,
            org,
            date,
            header: h,
            tables: t,
        },
        post,
    };
    let saved = ctx.call_method("doc.save", serde_json::to_value(params)?)?;
    id_of(&saved)
}

/// A row of a receipt at 20 % VAT.
fn bought(asset: Ref<FixedAsset>, amount: i64) -> ReceiptLine {
    ReceiptLine {
        asset,
        amount: Amount::from_int(amount),
        vat_rate: VatRate::Twenty,
        vat: None,
        total: None,
    }
}

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<String, Id>> {
    let d = |day: u32| -> Result<Date> {
        Date::from_ymd_opt(year, 12, day)
            .ok_or_else(|| Error::internal("зразок необоротних активів: некоректна дата"))
    };
    let c = CounterpartyData::F;
    let vendor_card = Body::new()
        .set(c.kind, CounterpartyKind::Legal)
        .set(c.edrpou, "43000009".to_string())
        .set(c.ipn, "430000090001".to_string())
        .set(c.vat_payer, true);
    let vendor = ctx
        .create_catalog_item(
            Counterparty::CODE,
            "",
            "ТОВ «Техносервіс» (зразок)",
            vendor_card.into(),
        )?
        .id;
    let k = ContractData::F;
    let contract_card = Body::new()
        .set(k.org, Ref::new(org))
        .set(k.counterparty, Ref::new(vendor))
        .set(k.kind, CONTRACT_KIND_PURCHASE.to_string())
        .set(k.activity, CashFlowActivity::Investing);
    let contract = ctx
        .create_catalog_item(
            Contract::CODE,
            "",
            "Договір поставки і підряду № ТС-1 (зразок)",
            contract_card.into(),
        )?
        .id;
    // A card has the base fields and straight-line depreciation over `life` months in both records.
    let card = |number: &str,
                account: acc::AnyAccount,
                expense: acc::AnyAccount,
                life: i64,
                group: &str| {
        let (f, d) = (FixedAssetData::F, DepreciationFields::F);
        Body::new()
            .org(org)
            .set(f.inventory_number, number.to_string())
            .set(f.account, account.account())
            .set(
                f.expense,
                CostAddress::new(expense.account(), Analytics::default()),
            )
            .set(d.method, Method::StraightLine)
            .set(d.useful_life, life)
            .set(d.tax_group, group.to_string())
            .set(d.tax_useful_life, life)
    };
    let licence_card = card(
        "НМА-З01",
        acc::OTHER_INTANGIBLE_ASSETS.any(),
        acc::ADMINISTRATIVE_EXPENSES.any(),
        36,
        "NMA5",
    )
    .set(DepreciationFields::F.legal_term_months, 36)
    .set(
        FixedAssetData::F.description,
        "Невиключна ліцензія на програму, ліцензійний договір № Л-7 на 3 роки".to_string(),
    );
    let licence = ctx
        .create_catalog_item(
            CATALOG,
            "",
            "Програмний комплекс обліку складу (зразок)",
            licence_card.into(),
        )?
        .id;
    let lathe_card = card(
        "ОЗ-З01",
        acc::MACHINERY.any(),
        acc::OVERHEADS.any(),
        120,
        "4",
    )
    .set(FixedAssetData::F.serial_number, "TV-2024-118".to_string());
    let lathe = ctx
        .create_catalog_item(CATALOG, "", "Верстат токарний (зразок)", lathe_card.into())?
        .id;
    let (licence, lathe) = (
        Ref::<FixedAsset>::new(licence),
        Ref::<FixedAsset>::new(lathe),
    );
    let parties = ReceiptHeader {
        counterparty: Ref::new(vendor),
        contract: Ref::new(contract),
        incoming_number: None,
        incoming_date: None,
        person_sale: Default::default(),
        currency: Default::default(),
    };
    post(
        ctx,
        RECEIPT,
        org,
        d(1)?,
        &parties,
        &ReceiptTables {
            assets: vec![bought(licence, 36_000), bought(lathe, 180_000)],
        },
    )?;
    let commissioning = post(
        ctx,
        COMMISSIONING,
        org,
        d(2)?,
        &CommissioningHeader {
            location: None,
            responsible: None,
        },
        &CommissioningTables {
            assets: vec![
                CommissioningLine {
                    asset: licence,
                    cost: None,
                },
                CommissioningLine {
                    asset: lathe,
                    cost: None,
                },
            ],
        },
    )?;
    post(
        ctx,
        RECEIPT,
        org,
        d(10)?,
        &parties,
        &ReceiptTables {
            assets: vec![bought(lathe, 24_000)],
        },
    )?;
    let improvement = post(
        ctx,
        IMPROVEMENT,
        org,
        d(15)?,
        &ImprovementHeader {
            kind: ImprovementKind::Modernization,
            reason: Some(
                "Договір підряду № ТС-1, акт виконаних робіт з встановлення системи ЧПК"
                    .to_string(),
            ),
        },
        &ImprovementTables {
            assets: vec![ImprovementLine {
                asset: lathe,
                amount: None,
                cost_before: None,
                cost_after: None,
            }],
        },
    )?;
    let transfer = transfer(ctx, org, d(16)?, lathe)?;
    let state_change = post(
        ctx,
        STATE_CHANGE,
        org,
        d(20)?,
        &StateChangeHeader {
            kind: StateChangeKind::Conservation,
            reason: Some(
                "Наказ директора № 41 про консервацію верстата на зимовий період".to_string(),
            ),
        },
        &StateChangeTables {
            assets: vec![StateChangeLine { asset: lathe }],
        },
    )?;
    // The lathe, bought with VAT, used only in supplies outside the object (п. 198.5 «а» ПКУ).
    let untaxed_use = post(
        ctx,
        UNTAXED_USE,
        org,
        d(21)?,
        &UntaxedUseHeader {
            kind: UntaxedKind::NotObject,
            reason: Some(
                "Наказ директора № 42 про використання верстата лише для робіт за кордоном"
                    .to_string(),
            ),
            vat_benefit_code: None,
        },
        &UntaxedUseTables {
            assets: vec![UntaxedUseLine {
                asset: lathe,
                base: None,
                input_vat: Some(InputVat::Vat20),
                credit_share: None,
                vat: None,
                acquisition_invoice: None,
            }],
        },
    )?;
    // A printer held for sale and valued at the balance sheet date.
    let printer_card = card(
        "ОЗ-З02",
        acc::MACHINERY.any(),
        acc::ADMINISTRATIVE_EXPENSES.any(),
        60,
        "4",
    );
    let printer = Ref::<FixedAsset>::new(
        ctx.create_catalog_item(
            CATALOG,
            "",
            "Принтер широкоформатний (зразок)",
            printer_card.into(),
        )?
        .id,
    );
    post(
        ctx,
        RECEIPT,
        org,
        d(3)?,
        &parties,
        &ReceiptTables {
            assets: vec![bought(printer, 48_000)],
        },
    )?;
    post(
        ctx,
        COMMISSIONING,
        org,
        d(4)?,
        &CommissioningHeader {
            location: None,
            responsible: None,
        },
        &CommissioningTables {
            assets: vec![CommissioningLine {
                asset: printer,
                cost: None,
            }],
        },
    )?;
    let held = post(
        ctx,
        HELD_FOR_SALE,
        org,
        d(26)?,
        &HeldForSaleHeader {
            accrue_depreciation: Some(false),
            purpose: Some(HoldPurpose::Sale),
            reason: Some("Наказ директора № 44 про продаж принтера".to_string()),
        },
        &HeldForSaleTables {
            assets: vec![HeldForSaleLine {
                asset: printer,
                cost: None,
                accumulated: None,
                residual: None,
            }],
        },
    )?;
    let valuation = post(
        ctx,
        HELD_FOR_SALE_VALUATION,
        org,
        d(31)?,
        &ValuationHeader {
            reason: Some("Комерційна пропозиція покупця від 28 грудня".to_string()),
        },
        &ValuationTables {
            assets: vec![ValuationLine {
                asset: printer,
                expected_price: Amount::from_int(42_000),
                costs_to_sell: Some(Amount::from_int(1_500)),
                book_value: None,
                net_realizable_value: None,
                markdowns: None,
                adjustment: None,
            }],
        },
    )?;
    let count = count(ctx, org, d(30)?, [licence, lathe])?;
    let surplus = surplus(ctx, org, d(30)?)?;
    let output = output(ctx, org, year, &parties)?;
    Ok(BTreeMap::from([
        (COMMISSIONING.to_string(), commissioning),
        (IMPROVEMENT.to_string(), improvement),
        (STATE_CHANGE.to_string(), state_change),
        (UNTAXED_USE.to_string(), untaxed_use),
        (HELD_FOR_SALE.to_string(), held),
        (HELD_FOR_SALE_VALUATION.to_string(), valuation),
        (TRANSFER.to_string(), transfer),
        (COUNT.to_string(), count),
        (SURPLUS.to_string(), surplus),
        (OUTPUT.to_string(), output),
    ]))
}

/// The lathe goes to another division.
fn transfer(ctx: &mut WriteCtx<'_>, org: Id, date: Date, asset: Ref<FixedAsset>) -> Result<Id> {
    let shop = ctx
        .create_catalog_item(
            Division::CODE,
            "",
            "Механічна дільниця (зразок)",
            Body::new().org(org).into(),
        )?
        .id;
    post(
        ctx,
        TRANSFER,
        org,
        date,
        &TransferHeader {
            division: Some(Ref::new(shop)),
            responsible: None,
            reason: Some("Наказ директора № 40 про переміщення верстата".to_string()),
        },
        &TransferTables {
            assets: vec![TransferLine {
                asset,
                from_division: None,
                from_responsible: None,
            }],
        },
    )
}

/// A count of two assets, the second of which is missing, with an asset found that is not on the
/// books. A count is not posted.
fn count(ctx: &mut WriteCtx<'_>, org: Id, date: Date, assets: [Ref<FixedAsset>; 2]) -> Result<Id> {
    let results = [CountResult::Present, CountResult::Shortage];
    save(
        ctx,
        (COUNT, false),
        org,
        date,
        &CountHeader {
            division: None,
            responsible: None,
            reason: Some("Наказ директора № 38 про річну інвентаризацію".to_string()),
        },
        &CountTables {
            assets: assets
                .into_iter()
                .zip(results)
                .map(|(asset, result)| CountLine {
                    asset,
                    cost: None,
                    accumulated: None,
                    residual: None,
                    check_result: Some(result),
                    note: None,
                })
                .collect(),
            surpluses: vec![SurplusLine {
                name: "Компресор повітряний (зразок)".to_string(),
                marks: Some("Заводський № 5512".to_string()),
                fair_value: Amount::from_int(6_500),
                surplus_origin: Some(SurplusOrigin::Unknown),
            }],
            commission: Vec::new(),
        },
    )
}

/// The compressor the count found is received at its fair value.
fn surplus(ctx: &mut WriteCtx<'_>, org: Id, date: Date) -> Result<Id> {
    let (f, d) = (FixedAssetData::F, DepreciationFields::F);
    let compressor = Ref::<FixedAsset>::new(
        ctx.create_catalog_item(
            CATALOG,
            "",
            "Компресор повітряний (зразок)",
            Body::new()
                .org(org)
                .set(f.inventory_number, "ЗР-9".to_string())
                .set(f.serial_number, "5512".to_string())
                .set(f.account, acc::LOW_VALUE_TANGIBLE_ASSETS.account())
                .set(
                    f.expense,
                    CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::default()),
                )
                .set(d.method, Method::StraightLine)
                .set(d.tax_group, "11".to_string())
                .into(),
        )?
        .id,
    );
    post(
        ctx,
        SURPLUS,
        org,
        date,
        &SurplusHeader {
            reason: "Протокол інвентаризаційної комісії № 4".to_string(),
        },
        &SurplusTables {
            assets: vec![SurplusReceiptLine {
                asset: compressor,
                fair_value: Amount::from_int(6_500),
                found: None,
            }],
        },
    )
}

/// The output of December of a crusher depreciated by the production method: 6 000 tonnes expected
/// over its life, 100 in the month.
fn output(ctx: &mut WriteCtx<'_>, org: Id, year: i32, parties: &ReceiptHeader) -> Result<Id> {
    let d = |day: u32| -> Result<Date> {
        Date::from_ymd_opt(year, 12, day)
            .ok_or_else(|| Error::internal("зразок виробітку: некоректна дата"))
    };
    let (f, k) = (FixedAssetData::F, DepreciationFields::F);
    let card = Body::new()
        .org(org)
        .set(f.inventory_number, "ОЗ-З03".to_string())
        .set(f.account, acc::MACHINERY.account())
        .set(
            f.expense,
            CostAddress::new(acc::OVERHEADS.account(), Analytics::default()),
        )
        .set(k.method, Method::Production)
        .set(k.useful_life, 60)
        .set(k.expected_output, Qty::from_int(6_000))
        .set(k.tax_group, "4".to_string())
        .set(k.tax_method, Method::StraightLine)
        .set(k.tax_useful_life, 60);

    let crusher = ctx.create_catalog_item(CATALOG, "", "Дробарка щокова (зразок)", card.into())?;
    let crusher = Ref::<FixedAsset>::new(crusher.id);
    let bought = ReceiptTables {
        assets: vec![bought(crusher, 60_000)],
    };
    post(ctx, RECEIPT, org, d(5)?, parties, &bought)?;
    let in_use = CommissioningTables {
        assets: vec![CommissioningLine {
            asset: crusher,
            cost: None,
        }],
    };
    let nowhere = CommissioningHeader {
        location: None,
        responsible: None,
    };
    post(ctx, COMMISSIONING, org, d(6)?, &nowhere, &in_use)?;
    let output = OutputTables {
        assets: vec![OutputLine {
            asset: crusher,
            qty: Qty::from_int(100),
            unit: Some("т".to_string()),
        }],
    };
    post(ctx, OUTPUT, org, d(31)?, &NoFields, &output)
}

// ---- on demand: a liquidation ----------------------------------------------------------------

/// The builder of the sample of «Вибуття необоротних активів» by liquidation (to
/// `module_sdk_ledger::print::samples::Samples`, on demand): the demo year sells an asset but
/// liquidates none, so the act of the write-off (ОЗ-3) has nothing to print on. The asset with the
/// least residual value (a fully depreciated one) of the first commissioning of the year is written
/// off on 20 December.
pub(crate) fn disposal_sample() -> module_sdk_ledger::print::samples::SampleSet {
    samples::on_demand(&[DISPOSAL], |ctx, org, year| {
        Ok(match liquidation(ctx, org, year)? {
            Some(id) => BTreeMap::from([(DISPOSAL, id)]),
            None => BTreeMap::new(),
        })
    })
}

/// The params of `doc.new` «на підставі».
#[derive(Serialize)]
struct DocNewBasedOn<'a> {
    #[serde(rename = "type")]
    doc_type: &'a str,
    org: Id,
    date: Date,
    #[serde(rename = "basedOn")]
    based_on: &'a Value,
}

/// The params of `doc.save` of a document as `doc.new` gave it.
#[derive(Serialize)]
struct SaveDraft<'a> {
    doc: &'a Value,
    post: bool,
}

fn liquidation(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Option<Id>> {
    let Some(commissioning) = samples::first_posted(ctx, org, COMMISSIONING)? else {
        return Ok(None);
    };
    let date = Date::from_ymd_opt(year, 12, 20)
        .ok_or_else(|| Error::internal("зразок вибуття: некоректна дата"))?;
    let new = DocNewBasedOn {
        doc_type: DISPOSAL,
        org,
        date,
        based_on: &commissioning["id"],
    };
    let mut d = ctx.call_method("doc.new", serde_json::to_value(new)?)?;
    let h = DisposalHeader::F;
    let header = d["header"]
        .as_object_mut()
        .ok_or_else(|| Error::internal("зразок вибуття: doc.new без шапки"))?;
    header.insert(
        h.kind.name().to_string(),
        Value::String(DisposalOpKind::Liquidation.code().to_string()),
    );
    header.write(
        h.reason,
        "Фізичний знос, непридатний до подальшого використання (акт технічного стану)".to_string(),
    );
    // Takes the asset with the least residual value (a fully depreciated one); a row without a
    // residual value counts as nothing left.
    let assets = DisposalTables::F.assets.name();
    let l = DisposalLine::F;
    let mut least: Option<(Amount, Value)> = None;
    for row in d["tables"][assets].as_array().into_iter().flatten() {
        let fields = row
            .as_object()
            .ok_or_else(|| Error::internal("зразок вибуття: некоректний рядок"))?;
        let residual = match fields.read(l.residual)? {
            Some(a) => a,
            None => Amount::ZERO,
        };
        if least.as_ref().is_none_or(|(r, _)| residual < *r) {
            least = Some((residual, row.clone()));
        }
    }
    let Some((_, row)) = least else {
        return Ok(None);
    };
    let mut rows = vec![row];
    // The same act writes off the intangible asset of the samples (the licence put into use in
    // December): НА-3 prints it, and ОЗ-3 prints the tangible one (наказ Мінфіну № 732).
    if let Some(licence) = sample_licence(ctx, org)? {
        rows.push(licence);
    }
    d["tables"][assets] = Value::Array(rows);
    let saved = ctx.call_method(
        "doc.save",
        serde_json::to_value(SaveDraft {
            doc: &d,
            post: true,
        })?,
    )?;
    Ok(Some(samples::id_of(&saved)?))
}

/// A disposal row with the intangible asset of the samples in use (the licence of [`build`]), if
/// there is one: it comes from the latest posted commissioning with a row on 127.
fn sample_licence(ctx: &mut WriteCtx<'_>, org: Id) -> Result<Option<Value>> {
    let commissionings = samples::posted(ctx, org, COMMISSIONING, Some(false), 5)?;
    for c in commissionings {
        let doc = samples::document(ctx, &c["id"])?;
        for row in doc["tables"][CommissioningTables::F.assets.name()]
            .as_array()
            .into_iter()
            .flatten()
        {
            let Some(fields) = row.as_object() else {
                continue;
            };
            let Some(asset) = fields.read(CommissioningLine::F.asset)? else {
                continue;
            };
            let card = samples::catalog_item(ctx, CATALOG, &serde_json::to_value(asset)?)?;
            if card["data"][FixedAssetData::F.account.name()].as_str()
                == Some(acc::OTHER_INTANGIBLE_ASSETS.code())
            {
                let mut out = Row::new();
                out.write(DisposalLine::F.asset, asset);
                return Ok(Some(Value::Object(out)));
            }
        }
    }
    Ok(None)
}
