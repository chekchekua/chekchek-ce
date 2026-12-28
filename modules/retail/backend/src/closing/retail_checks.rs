//! `retail.checks` (order 26): checks Z-reports and stores: drafts, duplicate fiscal numbers, cash
//! without a cash order, days without a Z-report and gaps in shift numbers (the registry rule
//! `retail.z_complete`), `retail.stock` = 282 (the registry rule
//! `retail.store_stock_matches_ledger`), negative 282, sales below the purchase price (п. 188.1
//! ПКУ), documents valued at an outdated average percentage, and Z-reports valued at an outdated
//! accounting price.

use std::collections::{BTreeMap, HashMap};

use module_sdk_ledger::kernel::format_amount_ua;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::FieldSet;
use module_sdk_ledger::{Gate, RuleScope};

use super::doc_link;
use crate::documents::codes::{RATE_DEPENDENT, RETAIL_SALES_REPORT, RETAIL_WRITEOFF};
use crate::documents::common::scope_of;
use crate::documents::retail_sales_report::{
    LineKind, ZReportHeader, compute_at, without_cash_order,
};
use crate::documents::{retail_sales_report, retail_writeoff};
use crate::domain::markup::MarkupRate;
use crate::model::catalogs::Store;
use crate::model::policy::RetailPolicy;
use crate::model::scope::Scope;
use crate::queries::markup::{MonthRates, own_entries};
use crate::queries::stock::{MonthStock, doc_moment};
use crate::rules::notices::RetailNotice;
use crate::rules::store_stock::CODE as STORE_STOCK_MATCHES_LEDGER;
use crate::rules::z_complete::CODE as Z_COMPLETE;

module_sdk_ledger::closing_step_kind!(
    /// `retail.checks`: the checks of the Z-reports and the stores.
    pub RetailChecksStep = "retail.checks"
);

/// Code of the checks step.
pub const CHECKS_STEP: &str = <RetailChecksStep as module_sdk_ledger::closing::StepKind>::CODE;

/// How many Z-reports a message lists before summarizing.
const MAX_LISTED: usize = 10;

fn title(tx: &ReadCtx<'_>, d: &Document) -> Result<String> {
    Ok(tx
        .document_title(&d.id)?
        .unwrap_or_else(|| d.number.clone()))
}

fn month_docs(tx: &ReadCtx<'_>, org: &Id, period: Period, types: &[&str]) -> Result<Vec<Document>> {
    tx.all_documents(&DocFilter {
        org: Some(*org),
        types: Some(types.iter().map(|s| s.to_string()).collect()),
        from: Some(period.first_day()),
        to: Some(period.last_day()),
        include_deleted: Some(false),
        ascending: true,
        ..Default::default()
    })
}

/// `retail.checks` (order 26).
pub struct RetailChecks;

impl ClosingStep for RetailChecks {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        CHECKS_STEP
    }

    fn label(&self) -> &str {
        "Перевірка роздрібних продажів і залишків магазинів"
    }

    fn order(&self) -> u32 {
        26
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        if Store::of_org(&cx.read(), org)?.is_empty() {
            return Ok(StepOutcome::skipped());
        }
        let rules = cx.check_rules(
            org,
            period,
            &RuleScope::rules(&[STORE_STOCK_MATCHES_LEDGER, Z_COMPLETE]),
            Gate::Close,
        )?;
        let read = cx.read();
        let month = Month {
            read: &read,
            org,
            period,
            stores: Store::of_org(&read, org)?,
            z_reports: month_docs(&read, org, period, &[RETAIL_SALES_REPORT])?,
        };

        let mut out = StepOutcome::default();
        month.drafts(&mut out)?;
        month.duplicates(&mut out)?;
        month.without_cash_orders(&mut out)?;
        month.without_excise(&mut out)?;
        month.negative_stock(&mut out)?;
        // One check, one rule: the Z-reports are complete (working days without a Z-report, shift
        // numbers without gaps); the goods of a store at sale prices equal 282 of its warehouse,
        // and 282 has no balance without a store.
        out.diagnostics.extend(rules);
        month.below_cost(&mut out)?;
        month.outdated_rates(&mut out)?;
        month.outdated_sale_values(&mut out)?;
        out.skipped = out.diagnostics.is_empty();
        Ok(out)
    }
}

/// The month under the checks.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    org: &'a Id,
    period: Period,
    stores: Vec<Store>,
    /// The Z-reports of the month, posted and drafts.
    z_reports: Vec<Document>,
}

impl Month<'_, '_> {
    /// The Z-reports left as drafts.
    fn drafts(&self, out: &mut StepOutcome) -> Result<()> {
        for d in self
            .z_reports
            .iter()
            .filter(|d| !d.is_posted() && !d.deletion_mark)
        {
            out.diagnostics.push(Diagnostic::from(
                Notice::new(
                    RetailNotice::ZDraft,
                    format!("«{}» не проведено", title(self.read, d)?),
                )
                .cause(
                    "Z-звіт збережено як чернетку: виручка й списання товарів не потрапили в облік",
                )
                .link(doc_link(d.id)),
            ));
        }
        Ok(())
    }

    /// The same fiscal report entered twice.
    fn duplicates(&self, out: &mut StepOutcome) -> Result<()> {
        // By the fiscal numbers of the PRRO and of the report.
        let mut by_number: BTreeMap<(String, String), Vec<&Document>> = BTreeMap::new();
        for d in self.z_reports.iter().filter(|d| !d.deletion_mark) {
            let h = ZReportHeader::read_draft(&d.header).strict()?;
            // saturate: a Z-report without fiscal numbers is grouped under blank ones (posting
            // rejects such a Z-report)
            let prro = h.prro_fiscal_number.unwrap_or_default();
            // saturate: the same as for the number of the PRRO
            let z = h.z_fiscal_number.unwrap_or_default();
            by_number.entry((prro, z)).or_default().push(d);
        }

        for ((prro, z), docs) in &by_number {
            let [_, second, ..] = docs.as_slice() else {
                continue;
            };
            let titles: Vec<String> = docs
                .iter()
                .map(|d| title(self.read, d))
                .collect::<Result<_>>()?;
            out.diagnostics.push(Diagnostic::from(
                Notice::new(
                    RetailNotice::ZDuplicate,
                    format!(
                        "Z-звіт № {z} ПРРО {prro} введено двічі: {}",
                        titles.join("; ")
                    ),
                )
                .cause("Один фіскальний звітний чек має відповідати одному документу")
                .link(doc_link(second.id)),
            ));
        }
        Ok(())
    }

    /// The posted Z-reports whose cash has no cash order: one message for the month.
    fn without_cash_orders(&self, out: &mut StepOutcome) -> Result<()> {
        let mut without = Vec::new();
        for d in self.z_reports.iter().filter(|d| d.is_posted()) {
            if without_cash_order(self.read, d)?.is_some() {
                without.push(d);
            }
        }
        let Some(first) = without.first() else {
            return Ok(());
        };
        out.diagnostics.push(Diagnostic::from(
            Notice::new(
                RetailNotice::CashWithoutOrder,
                format!(
                    "Готівку Z-звітів не оформлено касовими ордерами: {}",
                    self.listed(&without)?
                ),
            )
            .cause("У касову книгу готівку записують за касовим ордером, а номера ордера в Z-звіті немає. Магазину — відокремленому підрозділу без касової книги ордер не потрібен")
            .link(doc_link(first.id)),
        ));
        Ok(())
    }

    /// The posted Z-reports and write-offs of beer and alcohol without the retail excise, saved
    /// before the program accrued it: one message for the month.
    fn without_excise(&self, out: &mut StepOutcome) -> Result<()> {
        let mut without = Vec::new();
        for d in self.z_reports.iter().filter(|d| d.is_posted()) {
            if retail_sales_report::lacks_excise(self.read, d)? {
                without.push(d);
            }
        }
        let writeoffs = month_docs(self.read, self.org, self.period, &[RETAIL_WRITEOFF])?;
        for d in writeoffs.iter().filter(|d| d.is_posted()) {
            if retail_writeoff::lacks_excise(self.read, d)? {
                without.push(d);
            }
        }
        let Some(first) = without.first() else {
            return Ok(());
        };
        out.diagnostics.push(Diagnostic::from(
            Notice::new(
                RetailNotice::RetailExciseNotAccrued,
                format!(
                    "Акцизний податок з роздрібного продажу не нараховано: {}",
                    self.listed(&without)?
                ),
            )
            .cause("Документи з пивом чи алкогольними напоями збережено до того, як програма почала нараховувати цей податок. Відкрийте кожен і проведіть знову: програма нарахує акциз і зменшить на нього дохід і базу ПДВ")
            .link(doc_link(first.id)),
        ));
        Ok(())
    }

    /// The titles of the first [`MAX_LISTED`] documents and how many more there are.
    fn listed(&self, documents: &[&Document]) -> Result<String> {
        let mut titles = documents
            .iter()
            .take(MAX_LISTED)
            .map(|d| title(self.read, d))
            .collect::<Result<Vec<_>>>()?;
        if documents.len() > MAX_LISTED {
            titles.push(format!("ще {}", documents.len() - MAX_LISTED));
        }
        Ok(titles.join("; "))
    }

    /// The negative balances of 282 by item.
    fn negative_stock(&self, out: &mut StepOutcome) -> Result<()> {
        let end = MomentBound::end_of_day(self.period.last_day());
        for store in self
            .stores
            .iter()
            .filter(|s| s.at_sale_prices && s.item_accounting)
        {
            let goods = Scope::store(store.warehouse).stock_query().by_subconto(1);
            for row in self.read.account_balance(self.org, &goods, end)? {
                if !row.net().is_negative() && !row.qty.is_negative() {
                    continue;
                }
                // saturate: the sales register always writes the item subconto of 702; a missing
                // one is blank
                let item = row.sub[0].clone().unwrap_or_default();
                out.diagnostics.push(Diagnostic::from(
                    Notice::new(
                        RetailNotice::NegativeStock,
                        format!(
                            "Магазин «{}», товар «{}»: від'ємний залишок на 282 ({}, к-сть {})",
                            store.name,
                            self.read.repr(&item)?,
                            format_amount_ua(row.net()),
                            row.qty
                        ),
                    )
                    .cause("Продано або списано більше, ніж надійшло в магазин"),
                ));
            }
        }
        Ok(())
    }

    /// Sales below the purchase price (п. 188.1 ПКУ: the tax base is not below the purchase price).
    ///
    /// The books are read once for the month: the step's own entries, the balances of 282 and 285 at
    /// its start ([`MonthRates`]) and the goods of a store just before each Z-report
    /// ([`MonthStock`]). Otherwise every sale line would read them again, 600 reads of the whole
    /// ledger of a full database.
    fn below_cost(&self, out: &mut StepOutcome) -> Result<()> {
        let own = own_entries(self.read, self.org, self.period)?;
        let mut rates = MonthRates::new(self.read, self.org, self.period, &own)?;
        let mut stock = MonthStock::new(self.read, self.org, self.period);
        for d in self.z_reports.iter().filter(|d| d.is_posted()) {
            let store_ref = ZReportHeader::read_draft(&d.header).strict()?.store.store;
            let Some(store) = self
                .stores
                .iter()
                .find(|s| store_ref == Some(s.id) && s.at_sale_prices)
            else {
                continue;
            };
            let below = self.lines_below_cost(d, store, &mut rates, &mut stock)?;
            if below.is_empty() {
                continue;
            }
            out.diagnostics.push(Diagnostic::from(
                Notice::new(
                    RetailNotice::BelowCost,
                    format!(
                        "«{}»: продаж нижче ціни придбання: {}",
                        title(self.read, d)?,
                        below.join("; ")
                    ),
                )
                .cause(if self.read.is_vat_payer(self.org, d.date)? {
                    "За п. 188.1 ПКУ база оподаткування не може бути нижчою за ціну придбання (крім звільнених від ПДВ товарів і товарів, ціни на які регулює держава). Перевірте ціну придбання за документами й донарахуйте ПДВ на різницю між нею і виручкою без ПДВ ручною операцією Дт 949 Кт 641, а на цю різницю складіть податкову накладну з типом причини 15"
                } else {
                    "За п. 188.1 ПКУ база оподаткування не може бути нижчою за ціну придбання"
                })
                .link(doc_link(d.id)),
            ));
        }
        Ok(())
    }

    /// The sales of a Z-report whose revenue without VAT is below their cost at K(t).
    fn lines_below_cost(
        &self,
        d: &Document,
        store: &Store,
        rates: &mut MonthRates<'_>,
        stock: &mut MonthStock<'_>,
    ) -> Result<Vec<String>> {
        let before = MomentBound::Before(doc_moment(d));
        // The VAT payer status on the day of the Z-report (the dated tax profile).
        let vat_payer = self.read.is_vat_payer(self.org, d.date)?;
        let policy = RetailPolicy::for_org(self.read, self.org, d.date)?;
        let balances = if store.item_accounting {
            Some(stock.balances_at(store.warehouse, d.date, before)?)
        } else {
            None
        };

        // K(t) once per scope: the lines of a store without item accounting share it.
        let mut of_scope: HashMap<Scope, Option<MarkupRate>> = HashMap::new();
        let mut below = Vec::new();
        for line in compute_at(self.read, d, Some(store), vat_payer, balances)?
            .iter()
            .filter(|l| l.kind == LineKind::Sale && !l.service)
        {
            let scope = scope_of(store, &policy, line.item);
            let rate = match of_scope.get(&scope) {
                Some(rate) => *rate,
                None => {
                    let rate = rates
                        .rate_at(&scope, d.date, before, policy.avg_percent_rounding)?
                        .rate;
                    of_scope.insert(scope, rate);
                    rate
                }
            };
            let Some(rate) = rate else { continue };
            let revenue = line.net().amount();
            let cost = line.sale - rate.markup_of(line.sale);
            if revenue < cost {
                below.push(format!(
                    "{} (виручка без ПДВ {}, оцінка собівартості {})",
                    line.name,
                    format_amount_ua(revenue),
                    format_amount_ua(cost)
                ));
            }
        }
        Ok(below)
    }

    /// The documents valued at the average percentage of a moment that has changed since.
    fn outdated_rates(&self, out: &mut StepOutcome) -> Result<()> {
        let docs = month_docs(self.read, self.org, self.period, RATE_DEPENDENT)?;
        for d in docs.iter().filter(|d| d.is_posted()) {
            if outdated(self.read, d)? {
                out.diagnostics.push(
                    Diagnostic::from(Notice::new(RetailNotice::RateChanged, format!("«{}» розраховано за середньою націнкою, яка відтоді змінилася", title(self.read, d)?),
                    )
                    .cause("Після проведення документа змінилися залишки 282/285 або продажі до нього (наприклад, закрито попередній місяць або введено документ заднім числом)")
                    .link(doc_link(d.id))),
                );
            }
        }
        Ok(())
    }

    /// The Z-reports whose sale value (the accounting price of their moment) has changed since they
    /// were posted, e.g. a price act or a receipt entered later with an earlier date: the goods left
    /// in the store would otherwise be carried at a distorted price.
    fn outdated_sale_values(&self, out: &mut StepOutcome) -> Result<()> {
        for d in self
            .z_reports
            .iter()
            .filter(|d| d.is_posted() && !d.deletion_mark)
        {
            if outdated(self.read, d)? {
                out.diagnostics.push(
                    Diagnostic::from(Notice::new(RetailNotice::SaleValueChanged, format!(
                            "«{}» списав товари за обліковою ціною, яка відтоді змінилася",
                            title(self.read, d)?
                        ),
                    )
                    .cause("Після проведення Z-звіту заднім числом введено або змінено документ, що змінює облікову ціну товару в магазині (акт переоцінки, передачу, списання)")
                    .link(doc_link(d.id))),
                );
            }
        }
        Ok(())
    }
}

type EntryKey = (
    String,
    String,
    Amount,
    [Option<String>; 3],
    [Option<String>; 3],
);

fn key_of(e: &GlEntry) -> EntryKey {
    (
        e.dr.to_string(),
        e.cr.to_string(),
        e.amount,
        e.dr_sub.clone(),
        e.cr_sub.clone(),
    )
}

/// Whether posting a document again would give other primary entries (its average percentage
/// changed after it was posted).
fn outdated(read: &ReadCtx<'_>, doc: &Document) -> Result<bool> {
    let ty = read.app().document_type(&doc.doc_type)?;
    // A document whose posting is now rejected is outdated: the check asks for it to be reposted,
    // which shows the rejection.
    let Some(fresh) = module_sdk_ledger::unless_refused(PostingCtx::new(*read, doc).build(ty))?
    else {
        return Ok(true);
    };
    let mut a: Vec<EntryKey> = fresh
        .gl
        .iter()
        .filter(|e| !e.is_empty())
        .map(key_of)
        .collect();
    let mut b: Vec<EntryKey> = read
        .recorder_entries(&doc.id)?
        .into_iter()
        .filter(|e| e.source == "primary")
        .map(|e| key_of(&e.entry))
        .collect();
    a.sort();
    b.sort();
    Ok(a != b)
}
