//! The output of a product at its actual cost: the output received at the planned cost is corrected
//! to it (Дт 26 / 25 Кт 23; a negative correction is a red storno), with corrections of the batches
//! in `stock`. Services go to Дт 903, and the services of an auxiliary division go to their
//! consumers (step C-aux).

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::kinds::{Division as DivisionKind, ExpenseItem, Item};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::{ADJUSTS_RECORDER, StockMove, item_accounts};
use module_sdk_ledger::typed::{Account, Kind};

use super::actual_cost::ProductCost;
use super::division::Division;
use crate::domain::calc::{
    ArticleCorrection, ServiceRecipient, StockOutput, correct_stock_output, distribute_services,
    sub_ids,
};
use crate::queries::month_data::{AuxRec, Consumer, OutputRec};

impl Division<'_> {
    /// Corrects the output received to the warehouses, and its batches, to the actual cost.
    pub(super) fn correct_stock(
        &self,
        ctx: &ReadCtx<'_>,
        chart: &Chart,
        cost: &mut ProductCost,
        outputs: &[&OutputRec],
        out: &mut StepOutcome,
    ) -> Result<()> {
        let product = Id::parse(&cost.id).map_err(|e| Error::internal(e.to_string()))?;
        let card = ctx.catalog_item(&product)?;
        let policy = ctx.policy(&self.data.org, self.data.period.last_day())?;
        let stock_account = item_accounts(&card, &policy)?
            .stock
            .map_or_else(|| acc::FINISHED_GOODS.account(), |a| a.into_account());

        let correction = correct_stock_output(&cost.actual, &stock_outputs(cost, outputs)?)?;
        for ArticleCorrection {
            warehouse,
            article,
            amount,
        } in &correction.entries
        {
            out.movements.entry(
                GlEntry::between(stock_account.clone(), acc::PRODUCTION.account(), *amount)
                    .dr_subs([cost.id.clone(), warehouse.to_string()])
                    .cr_by_kind(chart, sub_ids(&self.subs23(article, &cost.sub()))?)
                    .content(format!(
                        "Коригування собівартості випуску «{}» до фактичної",
                        cost.name
                    )),
            );
            *cost.corrections.entry(article.clone()).or_default() += *amount;
        }
        for batch in &correction.batches {
            out.movements.movement(
                StockMove::receipt(batch.warehouse, product)
                    .batch(batch.doc)
                    .qty(Qty::ZERO)
                    .amount(batch.amount)
                    .movement()
                    .attrs(adjusts(&batch.doc))
                    .at(batch.moment),
            );
        }
        Ok(())
    }

    /// Distributes the actual cost of the services among the consumers and the customers.
    pub(super) fn distribute_services(
        &self,
        chart: &Chart,
        cost: &mut ProductCost,
        sold: Qty,
        consumed: &[&AuxRec],
        out: &mut StepOutcome,
    ) -> Result<()> {
        let recipients = recipients(cost, sold, consumed);
        for (consumer, article, amount) in distribute_services(&cost.actual, &recipients)? {
            let entry = match &consumer {
                Some(consumer) => consumed_service(chart, consumer, amount, &cost.name)?,
                None => GlEntry::between(
                    acc::COST_OF_SERVICES.account(),
                    acc::PRODUCTION.account(),
                    amount,
                )
                .dr_subs([cost.id.clone()])
                .content(format!(
                    "Собівартість виконаних робіт, наданих послуг «{}»",
                    cost.name
                )),
            };
            // A service to a division on 23 is a turnover of 23 between its keys.
            out.movements.entry(
                entry
                    .cr_by_kind(chart, sub_ids(&self.subs23(&article, &cost.sub()))?)
                    .internal_turnover(),
            );
            *cost.corrections.entry(article).or_default() += amount;
        }
        Ok(())
    }
}

/// The output of a product by documents and warehouses, with the planned cost of each.
fn stock_outputs(cost: &ProductCost, outputs: &[&OutputRec]) -> Result<Vec<StockOutput>> {
    let mut merged: Vec<StockOutput> = Vec::new();
    for output in outputs {
        let warehouse = output.warehouse.ok_or_else(|| {
            Error::internal(format!(
                "the output of {} by the document {} has no warehouse",
                cost.id, output.doc
            ))
        })?;
        let same = merged
            .iter_mut()
            .find(|m| m.doc == output.doc && m.warehouse == warehouse);
        if let Some(same) = same {
            same.qty += output.qty;
            continue;
        }
        merged.push(StockOutput {
            doc: output.doc,
            moment: output.moment,
            warehouse,
            qty: output.qty,
            planned: planned_for(&cost.planned_stock, &output.doc),
        });
    }
    Ok(merged)
}

/// The consumers of the services in the order of their reports, then the customers (`None`).
fn recipients(
    cost: &ProductCost,
    sold: Qty,
    consumed: &[&AuxRec],
) -> Vec<ServiceRecipient<Option<Consumer>>> {
    let mut recipients: Vec<ServiceRecipient<Option<Consumer>>> = Vec::new();
    for service in consumed {
        let same = recipients
            .iter_mut()
            .find(|r| r.key.as_ref() == Some(&service.consumer));
        if let Some(same) = same {
            same.qty += service.qty;
            continue;
        }
        recipients.push(ServiceRecipient {
            key: Some(service.consumer.clone()),
            qty: service.qty,
            planned: planned_for(&cost.planned_services, &service.consumer),
        });
    }
    if !sold.is_zero() {
        recipients.push(ServiceRecipient {
            key: None,
            qty: sold,
            planned: BTreeMap::new(),
        });
    }
    recipients
}

/// The planned credits of one receiver by the articles.
fn planned_for<K: Ord, A: Ord + Clone>(
    planned: &BTreeMap<A, BTreeMap<K, Amount>>,
    receiver: &K,
) -> BTreeMap<A, Amount> {
    planned
        .iter()
        .filter_map(|(article, by_receiver)| {
            by_receiver
                .get(receiver)
                .map(|amount| (article.clone(), *amount))
        })
        .collect()
}

/// The entry of a service of an auxiliary division to its consumer, without its credit subconto.
fn consumed_service(
    chart: &Chart,
    consumer: &Consumer,
    amount: Amount,
    service: &str,
) -> Result<GlEntry> {
    let subs: Vec<(&str, String)> = [
        (ExpenseItem::CODE, &consumer.article),
        // 151–153: the actual cost of the services goes into the capital investment object
        // (НП(С)БО 7 п. 8).
        (FixedAsset::CODE, &consumer.asset),
        (DivisionKind::CODE, &consumer.division),
        (Item::CODE, &consumer.product),
    ]
    .into_iter()
    .filter_map(|(kind, value)| value.clone().map(|value| (kind, value)))
    .collect();

    Ok(GlEntry::between(
        Account::parse(&consumer.account, chart)?,
        acc::PRODUCTION.account(),
        amount,
    )
    .dr_by_kind(chart, sub_ids(&subs)?)
    .content(format!(
        "Послуги допоміжного виробництва «{service}» за фактичною собівартістю"
    )))
}

/// The attributes of a correction of a batch: the receipt document it adjusts
/// (`module_sdk_ledger::stock::ADJUSTS_RECORDER`).
fn adjusts(doc: &Id) -> Value {
    let mut attrs = serde_json::Map::new();
    attrs.insert(ADJUSTS_RECORDER.to_string(), Value::String(doc.to_string()));
    Value::Object(attrs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registers::prod_output::ReleaseKind;

    fn output(doc: Id, warehouse: Option<Id>, qty: i64) -> OutputRec {
        let moment = Moment::new("2026-11-10".parse().unwrap(), 1);
        OutputRec {
            object: None,
            doc,
            moment,
            recorder: module_sdk_ledger::testing::recorder(
                module_sdk_ledger::typed::AnyDocRef(doc),
                Id::new(),
                moment,
            ),
            division: None,
            item: "bread".into(),
            warehouse,
            kind: ReleaseKind::Product,
            qty: Qty::from_int(qty),
            planned: Amount::ZERO,
        }
    }

    #[test]
    fn the_rows_of_a_document_make_one_output() {
        let (doc, warehouse) = (Id::new(), Id::new());
        let rows = [
            output(doc, Some(warehouse), 8),
            output(doc, Some(warehouse), 12),
        ];
        let merged =
            stock_outputs(&ProductCost::default(), &rows.iter().collect::<Vec<_>>()).unwrap();
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].qty, Qty::from_int(20));
    }

    #[test]
    fn an_output_without_a_warehouse_stops_the_closing() {
        let row = output(Id::new(), None, 8);
        let error = stock_outputs(&ProductCost::default(), &[&row]).unwrap_err();
        assert!(error.to_string().contains("has no warehouse"), "{error}");
    }
}
