//! «Розподіл послуг допоміжних виробництв» (`production.aux_services_report`): for every auxiliary
//! division and service of the period, the quantity rendered, its actual cost, the tariff per unit
//! and the consumers (account, division, product, quantity, amount). A consumer's amount is
//! everything credited to it from 23 of the service: the planned cost posted by the auxiliary
//! service report and the closing's correction (step C-aux).

use std::collections::BTreeMap;

use module_sdk_ledger::Names;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{FieldSet, RegisterRecord};

use super::{RangeParams, card, name_of, org_range, read_params};
use crate::domain::calc::Sub;
use crate::model::divisions;
use crate::queries::month_data::Consumer;
use crate::registers::AuxRecord;
use module_sdk_ledger::acc;

static NAME: ColumnKey<String> = ColumnKey::flow("name");
static ACCOUNT: ColumnKey<String> = ColumnKey::flow("account");
static DIVISION: ColumnKey<String> = ColumnKey::flow("division");
static PRODUCT: ColumnKey<String> = ColumnKey::flow("product");
static QTY: ColumnKey<Qty> = ColumnKey::flow("qty");
static AMOUNT: ColumnKey<Amount> = ColumnKey::flow("amount");
static TARIFF: ColumnKey<Price> = ColumnKey::flow("tariff");

pub struct AuxServicesReport;

/// A service of an auxiliary division.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Rendered {
    division: Sub,
    service: String,
}

/// What a consumer took of a service.
#[derive(Clone, Copy, Default)]
struct Taken {
    qty: Qty,
    amount: Amount,
}

/// The services of the period by their consumers.
type Services = BTreeMap<Rendered, BTreeMap<Consumer, Taken>>;

/// The quantities by the register and the amounts credited to the consumers from 23.
fn services(ctx: &ReadCtx<'_>, org: Id, from: Date, to: Date) -> Result<Services> {
    let mut services = Services::new();
    for movement in ctx.movements(
        &MovementQuery::new(AuxRecord::CODE, org)
            .after(MomentBound::start_of_day(from))
            .through(MomentBound::end_of_day(to)),
    )? {
        let record = AuxRecord::from_movement(&movement)?;
        let Some(service) = record.service else {
            continue;
        };
        let rendered = Rendered {
            division: record.aux_division.map(|x| x.to_string()),
            service: service.to_string(),
        };
        services
            .entry(rendered)
            .or_default()
            .entry(Consumer::of_record(&record))
            .or_default()
            .qty += record.qty;
    }

    let chart = ctx.chart()?;
    for entry in ctx.gl_entries(&EntryQuery {
        org: Some(org),
        from: Some(from),
        to: Some(to),
        cr: Some(acc::PRODUCTION.to_string()),
        ..Default::default()
    })? {
        let g = &entry.entry;
        let Some(service) = g.cr_sub[2].clone() else {
            continue;
        };
        let rendered = Rendered {
            division: g.cr_sub[1].clone(),
            service,
        };
        let taken = services
            .get_mut(&rendered)
            .and_then(|consumers| consumers.get_mut(&Consumer::of_debit(&chart, g)));
        if let Some(taken) = taken {
            taken.amount += g.amount;
        }
    }
    Ok(services)
}

impl Taken {
    /// The quantity, the amount and the tariff per unit.
    fn put(&self, row: ReportRow) -> ReportRow {
        let row = row.put(&QTY, &self.qty).put(&AMOUNT, &self.amount);
        let tariff = self.amount.unit_price(self.qty);
        match tariff.filter(|_| self.qty.is_positive()) {
            Some(tariff) => row.put(&TARIFF, &tariff),
            None => row,
        }
    }
}

fn consumer_row(names: &Names<'_>, consumer: &Consumer, taken: &Taken) -> ReportRow {
    // The name is the object of capital investments (151–153) if there is one, otherwise the
    // expense item.
    let title = match &consumer.asset {
        Some(_) => name_of(names, &consumer.asset, ""),
        None => name_of(names, &consumer.article, "Без статті"),
    };
    taken.put(
        ReportRow::new(1)
            .put(&NAME, &title)
            .put(&ACCOUNT, &consumer.account)
            .put(&DIVISION, &name_of(names, &consumer.division, ""))
            .put(&PRODUCT, &name_of(names, &consumer.product, "")),
    )
}

impl Report for AuxServicesReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "production.aux_services_report",
            "Розподіл послуг допоміжних виробництв",
        )
        .params(RangeParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let (org, from, to) = org_range(&read_params(params)?)?;
        let services = services(ctx, org, from, to)?;
        let names = ctx.names();
        let mut r = ReportResult::new(
            "Розподіл послуг допоміжних виробництв",
            module_sdk_ledger::report::period_subtitle(from, to),
            vec![
                NAME.column("Підрозділ · послуга / споживач"),
                ACCOUNT.column("Рахунок"),
                DIVISION.column("Підрозділ-споживач"),
                PRODUCT.column("Продукт"),
                QTY.column("Кількість"),
                AMOUNT.column("Сума"),
                TARIFF.column("Тариф за одиницю"),
            ],
        );
        let mut total = Amount::ZERO;
        for (rendered, consumers) in &services {
            let sum = Taken {
                qty: consumers.values().map(|taken| taken.qty).sum(),
                amount: consumers.values().map(|taken| taken.amount).sum(),
            };
            let title = format!(
                "{} · {}",
                name_of(&names, &rendered.division, divisions::NO_DIVISION),
                names.get(&rendered.service)
            );
            let subs = [&None, &rendered.division, &Some(rendered.service.clone())];
            let group = ReportRow::new(0).style(RowStyle::Group).put(&NAME, &title);
            let mut group = sum.put(group).drill(
                &AMOUNT,
                card(&org, from, to, acc::PRODUCTION.code(), &subs)?,
            );
            for (consumer, taken) in consumers {
                group = group.child(consumer_row(&names, consumer, taken));
            }
            total += sum.amount;
            r.rows.push(group);
        }
        r.totals.put(AMOUNT.key(), total);
        Ok(r)
    }
}
