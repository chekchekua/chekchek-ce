//! The module's sample documents for the print samples (`ledgerd print-samples`, the server test
//! `every_print_form_prints_on_the_demo_year`). The demo year has no financial contracts, so the
//! builder adds, in December of the demo year, a finance lease of a truck (fictional lessor,
//! «(зразок)»), recognizes it and posts its schedule of payments, and also an accrual of dividends
//! to two fictional participants. The server runs the builder in a savepoint it rolls back, so the
//! demo database is never changed.

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::{Analytics, CostAddress};
use module_sdk_ledger::assets::{FIXED_ASSET, FixedAsset, FixedAssetData};
use module_sdk_ledger::core_catalogs::{
    CONTRACT_KIND_OTHER, CashFlowActivity, ContractData, CounterpartyData, CounterpartyKind,
};
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, Percent};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::ports::ProfitPeriod;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Body, Kind, Ref};
use serde::Serialize;

use crate::documents::dividends_accrual::{DividendsHeader, DividendsTables, ParticipantRow};
use crate::documents::finance_schedule::{SCHEDULE_DOC, ScheduleHeader};
use crate::documents::lease_recognition::{RECOGNITION, RecognitionHeader};
use crate::documents::lease_return::{RETURN, ReturnHeader};
use crate::domain::dates::PayDay;
use crate::domain::interest::InterestMethod;
use crate::extensions::contract::ContractTerms;
use crate::model::fin_kind::FinKind;
use crate::queries::dividends::DIVIDENDS_DOC;

/// Document types the builder covers.
pub const TYPES: &[&str] = &[SCHEDULE_DOC, RECOGNITION, RETURN, DIVIDENDS_DOC];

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
    comment: &'a str,
    header: Value,
    tables: Value,
}

pub(super) fn post(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    header: Body,
) -> Result<Id> {
    post_with(ctx, ty, org, date, header, Body::new())
}

pub(super) fn post_with(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    header: Body,
    tables: Body,
) -> Result<Id> {
    post_noted(ctx, ty, org, date, "", header, tables)
}

/// Posts a document with a comment (a manual operation is not posted without one).
pub(super) fn post_noted(
    ctx: &mut WriteCtx<'_>,
    ty: &str,
    org: Id,
    date: Date,
    comment: &str,
    header: Body,
    tables: Body,
) -> Result<Id> {
    let params = DocSave {
        doc: Doc {
            doc_type: ty,
            org,
            date,
            comment,
            header: header.into(),
            tables: tables.into(),
        },
        post: true,
    };
    let saved = ctx.call_method("doc.save", serde_json::to_value(params)?)?;
    saved["id"]
        .as_str()
        // saturate(own_value): demo database: the id in the server's own answer; a missing id is
        // reported just below (ok_or_else)
        .and_then(|s| Id::parse(s).ok())
        .ok_or_else(|| Error::internal("зразок фінансових договорів: немає id"))
}

/// Lays `data` over the default values declared by the fields of `catalog_type` (those of other
/// modules' extensions too), as the form of a new card does.
fn with_card_defaults(ctx: &WriteCtx<'_>, catalog_type: &str, data: Value) -> Value {
    let mut row = module_sdk_ledger::Row::new();
    for f in ctx
        .app()
        .catalog_meta(catalog_type)
        .into_iter()
        .flat_map(|m| &m.fields)
    {
        if let Some(d) = &f.default {
            row.insert(f.name.clone(), d.clone());
        }
    }
    if let Value::Object(given) = data {
        row.extend(given);
    }
    Value::Object(row)
}

/// Builds the samples for `org` in December of `year`.
pub fn build(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<BTreeMap<String, Id>> {
    let lease = lease_contract(ctx, org, year)?;

    let recognized = Body::of(&RecognitionHeader {
        contract: lease,
        amount: None,
    });
    let first = december(year, 1)?;
    let recognition = post(ctx, RECOGNITION, org, first, recognized)?;

    let scheduled = Body::of(&ScheduleHeader {
        contract: lease,
        method: None,
        mode: None,
    });
    let schedule = post(ctx, SCHEDULE_DOC, org, first, scheduled)?;

    let returned = returned_office(ctx, org, year)?;
    let dividends = dividends(ctx, org, year)?;

    Ok(BTreeMap::from([
        (RECOGNITION.to_string(), recognition),
        (SCHEDULE_DOC.to_string(), schedule),
        (RETURN.to_string(), returned),
        (DIVIDENDS_DOC.to_string(), dividends),
    ]))
}

pub(super) fn december(year: i32, day: u32) -> Result<Date> {
    Date::from_ymd_opt(year, 12, day)
        .ok_or_else(|| Error::internal("зразок фінансових договорів: некоректна дата"))
}

/// A counterparty card of the samples.
pub(super) fn counterparty(
    ctx: &mut WriteCtx<'_>,
    name: &str,
    card: Body,
) -> Result<Ref<Counterparty>> {
    let item = ctx.create_catalog_item(Counterparty::CODE, "", name, card.into())?;
    Ok(Ref::new(item.id))
}

/// The card of a legal entity that does not pay VAT.
pub(super) fn company(edrpou: &str) -> Body {
    let c = CounterpartyData::F;
    Body::new()
        .set(c.kind, CounterpartyKind::Legal)
        .set(c.edrpou, edrpou.to_string())
        .set(c.vat_payer, false)
}

/// An asset of the samples, not yet in use.
pub(super) struct SampleAsset {
    pub name: &'static str,
    pub number: &'static str,
    pub account: Account,
    /// The account of the depreciation expenses.
    pub expense: Account,
    /// The useful life in months, the same in the books and for the tax.
    pub useful_life: u32,
    pub tax_group: &'static str,
}

impl SampleAsset {
    /// Creates the card. The depreciation fields belong to mod-assets, and this module does not see
    /// their types. So the card takes the values it declares by default (the method), as a new card
    /// in the form would get them, and then those of the sample.
    pub(super) fn create(self, ctx: &mut WriteCtx<'_>, org: Id) -> Result<Ref<FixedAsset>> {
        let f = FixedAssetData::F;
        let mut card = Body::new()
            .org(org)
            .set(f.inventory_number, self.number.to_string())
            .set(f.account, self.account)
            .set(
                f.expense,
                CostAddress::new(self.expense, Analytics::default()),
            )
            .into_row();
        let depreciation = json!({"usefulLife": self.useful_life, "taxGroup": self.tax_group,
                                  "taxUsefulLife": self.useful_life});
        if let Value::Object(fields) = depreciation {
            card.extend(fields);
        }
        let card = with_card_defaults(ctx, FIXED_ASSET, Value::Object(card));
        Ok(Ref::new(
            ctx.create_catalog_item(FIXED_ASSET, "", self.name, card)?
                .id,
        ))
    }
}

/// The truck received on the lease.
fn leased_truck(ctx: &mut WriteCtx<'_>, org: Id) -> Result<Ref<FixedAsset>> {
    let truck = SampleAsset {
        name: "Вантажівка в лізингу (зразок)",
        number: "ЛЗ-З01",
        account: acc::VEHICLES.account(),
        expense: acc::SELLING_EXPENSES.account(),
        useful_life: 60,
        tax_group: "5",
    };
    truck.create(ctx, org)
}

/// The contract of the finance lease: 24 monthly payments of 5 000,00 at 12 % a year.
fn lease_contract(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Ref<Contract>> {
    let lessor = counterparty(ctx, "ТОВ «Лізинг-Сервіс» (зразок)", company("44000000"))?;
    let truck = leased_truck(ctx, org)?;

    let (k, t) = (ContractData::F, ContractTerms::F);
    let uah = |units: i64| CurAmount::uah(Amount::from_int(units));
    // The amounts as the template writes them: `catalog.save` keeps the text of a card's amount.
    let card = Body::new()
        .set(k.org, Ref::new(org))
        .set(k.counterparty, lessor)
        .set(k.kind, CONTRACT_KIND_OTHER.to_string())
        .set(k.activity, CashFlowActivity::Financing)
        .set(t.fin_kind, FinKind::LeaseInFinance)
        .set(t.account, acc::FINANCE_LEASE_LIABILITIES.account())
        .set(t.asset, truck)
        .cur_text(t.fair_value, uah(130_000))
        .cur_text(t.payment_amount, uah(5_000))
        .set(t.payments_count, 24)
        .set(t.rate, Percent::from_int(12))
        .set(t.interest_method, InterestMethod::Periodic)
        .set(t.start_date, december(year, 1)?)
        .set(t.payment_day, PayDay::Last)
        .set(t.first_payment_date, december(year, 31)?)
        .set(t.ownership_transfer, true);
    let item = ctx.create_catalog_item(
        Contract::CODE,
        "",
        "Договір фінансового лізингу № Л-З1 (зразок)",
        card.into(),
    )?;
    Ok(Ref::new(item.id))
}

/// An office in an operating lease (1 500 000,00 by the contract, on account 01) received on 1
/// December and returned to the lessor on the 28th.
fn returned_office(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let lessor = counterparty(ctx, "ТОВ «Орендодавець» (зразок)", company("44000002"))?;
    let (k, t) = (ContractData::F, ContractTerms::F);
    let (received, returned) = (december(year, 1)?, december(year, 28)?);
    let card = Body::new()
        .set(k.org, Ref::new(org))
        .set(k.counterparty, lessor)
        .set(k.kind, CONTRACT_KIND_OTHER.to_string())
        .set(k.activity, CashFlowActivity::Operating)
        .set(t.fin_kind, FinKind::LeaseInOperating)
        .set(t.account, acc::OTHER_CREDITORS.account())
        .set(t.object_value, Amount::from_int(1_500_000))
        .set(t.start_date, received)
        .set(t.maturity_date, returned)
        .set(
            t.expense,
            CostAddress::new(acc::ADMINISTRATIVE_EXPENSES.account(), Analytics::default()),
        );
    let item = ctx.create_catalog_item(
        Contract::CODE,
        "",
        "Договір оренди офісу № О-З1 (зразок)",
        card.into(),
    )?;
    let contract = Ref::new(item.id);
    let recognized = Body::of(&RecognitionHeader {
        contract,
        amount: None,
    });
    post(ctx, RECOGNITION, org, received, recognized)?;
    let back = Body::of(&ReturnHeader {
        contract,
        amount: None,
        asset: None,
        write_off_liability: None,
        liability: None,
    });
    post(ctx, RETURN, org, returned, back)
}

/// The dividends of the previous year accrued to two participants: an individual (fictional РНОКПП
/// with a valid check digit) and a legal entity.
fn dividends(ctx: &mut WriteCtx<'_>, org: Id, year: i32) -> Result<Id> {
    let c = CounterpartyData::F;
    let person = Body::new()
        .set(c.kind, CounterpartyKind::Person)
        .set(c.edrpou, "3066677781".to_string());
    let person = counterparty(ctx, "Учасник Зразковий Іван Петрович (зразок)", person)?;
    let company = counterparty(ctx, "ТОВ «Учасник-Інвест» (зразок)", company("44000001"))?;

    let h = DividendsHeader::F;
    let decided = Body::new()
        .set(
            h.decision,
            "Протокол загальних зборів учасників № 1 (зразок)".to_string(),
        )
        .set(h.profit_period, profit_year(year - 1)?)
        .set(h.distributed, Amount::from_int(100_000));
    let participant = |counterparty: Ref<Counterparty>, share: i64| {
        Body::new()
            .set(ParticipantRow::F.counterparty, counterparty)
            .set(ParticipantRow::F.share, Percent::from_int(share))
    };
    let participants = Body::new().table(
        DividendsTables::F.participants,
        [participant(person, 60), participant(company, 40)],
    );
    post_with(
        ctx,
        DIVIDENDS_DOC,
        org,
        december(year, 20)?,
        decided,
        participants,
    )
}

/// The profit of `year` (the decisions distribute that of the previous year; the demo too).
pub(crate) fn profit_year(year: i32) -> Result<module_sdk_ledger::ports::ProfitPeriod> {
    kernel::Year::new(year)
        .map(ProfitPeriod::of)
        .map_err(|e| Error::internal(e.to_string()))
}
