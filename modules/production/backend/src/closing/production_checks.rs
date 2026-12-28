//! Step `production.checks` (32): prerequisites and diagnostics of the production closing.

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::Names;
use module_sdk_ledger::closing::applicability::module_runs;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::RegisterRecord;

use super::{codes_from_final_check, level_codes_from, money, step};
use crate::domain::calc::Sub;
use crate::model::divisions::{DivisionSettings, NO_DIVISION, WipMethod};
use crate::queries::month_data::{MonthData, module_documents};
use crate::registers::{IssueRecord, OutputRecord, ReleaseKind};
use crate::rules::notices::ProductionNotice;

/// Step 32: prerequisites of the production closing.
pub struct ProductionChecks;

impl ClosingStep for ProductionChecks {
    fn version(&self) -> u32 {
        1
    }
    fn code(&self) -> &str {
        step::CHECKS
    }

    fn label(&self) -> &str {
        "Виробництво: перевірка передумов"
    }

    fn order(&self) -> u32 {
        32
    }

    fn scope(&self) -> StepScope {
        StepScope::EveryMonth
    }

    fn run(&self, cx: &mut StepCtx<'_, '_>, org: &Id, period: Period) -> Result<StepOutcome> {
        let read = cx.read();
        if !module_runs(&read, crate::model::MODULE, org, period)? {
            return Ok(StepOutcome::skipped());
        }

        let mut out = StepOutcome::default();
        drafts(&read, org, period, &mut out)?;
        let mut exclude = codes_from_final_check(read.app());
        exclude.extend(level_codes_from(1));
        let data = MonthData::load(&read, org, period, &exclude)?;
        let month = Month {
            read: &read,
            names: read.names(),
            data: &data,
        };
        month.entries_without_division(&mut out);
        month.output_without_plan(&mut out);
        month.defects_without_plan(&mut out)?;
        month.level_order(&mut out)?;
        for (division, settings) in data.all_settings() {
            month.division(division, settings, &mut out);
        }

        if out.diagnostics.is_empty() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::Ready,
                format!("Виробничі документи за {} перевірено", period.label_ua()),
            )));
        }
        Ok(out)
    }
}

/// The production documents of the month that are not posted.
fn drafts(read: &ReadCtx<'_>, org: &Id, period: Period, out: &mut StepOutcome) -> Result<()> {
    for draft in module_documents(read, org, period, DocStatus::Draft)? {
        let title = read
            .document_title(&draft.id)?
            .unwrap_or_else(|| draft.number.clone());
        out.diagnostics.push(Diagnostic::from(
            Notice::new(
                ProductionNotice::Drafts,
                format!("Документ «{title}» не проведено"),
            )
            .cause("Непроведені виробничі документи не потрапляють у калькуляцію собівартості")
            .link(Link::Document { id: draft.id }),
        ));
    }
    Ok(())
}

/// The data of the month that the checks read.
struct Month<'a, 'c> {
    read: &'a ReadCtx<'c>,
    names: Names<'a>,
    data: &'a MonthData,
}

/// A division that supplies another one with a semi-finished product or a service.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Supply {
    producer: Sub,
    consumer: Sub,
    item: String,
}

impl Month<'_, '_> {
    /// The entries on 23 and 91 without a division.
    fn entries_without_division(&self, out: &mut StepOutcome) {
        let count = self.data.ledger.without_division;
        if count == 0 {
            return;
        }
        let msg = format!("Проводок на рахунках 23 / 91 без підрозділу: {count}");
        let notice = match &self.data.default_division {
            Some(division) => Notice::new(
                ProductionNotice::NoDivisionDefault,
                format!(
                    "{msg} — віднесено на типовий підрозділ «{}»",
                    self.names.get(division)
                ),
            ),
            None => Notice::new(
                ProductionNotice::NoDivision,
                format!("{msg} — їх закрито як окремий «{NO_DIVISION}»"),
            ),
        };
        out.diagnostics.push(Diagnostic::from(notice));
    }

    /// The products that went to stock without a planned cost.
    fn output_without_plan(&self, out: &mut StepOutcome) {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for output in &self.data.outputs {
            if output.kind.is_stock() && output.planned.is_zero() && seen.insert(&output.item) {
                out.diagnostics.push(Diagnostic::from(Notice::new(
                    ProductionNotice::PlannedMissing,
                    format!(
                        "Випуск «{}» без планової собівартості: до закриття місяця він оцінений нулем, закриття оцінить його за фактичною",
                        self.names.get(&output.item)
                    ),
                )));
            }
        }
    }

    /// The defect acts of the shop posted without a planned cost: the level step values them.
    fn defects_without_plan(&self, out: &mut StepOutcome) -> Result<()> {
        for ((division, product), acts) in &self.data.defect_acts {
            for act in acts.iter().filter(|act| act.at_closing()) {
                let settings = self.data.settings(division)?;
                out.diagnostics.push(Diagnostic::from(
                    Notice::new(
                        ProductionNotice::DefectAtActual,
                        format!(
                            "Акт про брак {}: «{}» без планової собівартості — брак оцінить закриття підрозділу «{}» за фактичною собівартістю одиниці місяця",
                            act.number,
                            product
                                .as_deref()
                                .map(|product| self.names.get(product))
                                // saturate: a key without a product shows blank
                                .unwrap_or_default(),
                            settings.name
                        ),
                    )
                    .link(Link::Document { id: act.id }),
                ));
            }
        }
        Ok(())
    }

    /// The semis and the services must flow from the lower closing levels to the higher ones.
    fn level_order(&self, out: &mut StepOutcome) -> Result<()> {
        for supply in self.supplies()? {
            let item = self.names.get(&supply.item);
            let producer = self.data.settings(&supply.producer)?;
            let consumer = self.data.settings(&supply.consumer)?;
            if supply.producer == supply.consumer {
                out.diagnostics.push(Diagnostic::from(Notice::new(
                    ProductionNotice::SelfConsumption,
                    format!(
                        "Підрозділ «{}» споживає власний напівфабрикат «{item}»: закриття спершу доводить його собівартість до фактичної, потім закриває продукти, що його споживають. Взаємне споживання (напівфабрикат із продукції, до якої він входить) не підтримується",
                        producer.name,
                    ),
                )));
            } else if producer.closing_level >= consumer.closing_level {
                out.diagnostics.push(Diagnostic::from(
                    Notice::new(
                        ProductionNotice::LevelOrder,
                        format!(
                            "Підрозділ «{}» (рівень {}) отримує «{item}» від «{}» (рівень {}). Встановіть рівень «{}» менший за {}",
                            consumer.name,
                            consumer.closing_level,
                            producer.name,
                            producer.closing_level,
                            producer.name,
                            consumer.closing_level
                        ),
                    )
                    .cause("Підрозділ-постачальник має закриватися раніше за споживача: собівартість напівфабрикатів і послуг має бути остаточною до закриття споживача"),
                ));
            }
        }
        Ok(())
    }

    /// The supplies between the divisions in the month.
    fn supplies(&self) -> Result<BTreeSet<Supply>> {
        let data = self.data;
        let producers = semi_producers(self.read, data)?;
        let mut supplies: BTreeSet<Supply> = BTreeSet::new();
        for movement in self.read.movements(
            &MovementQuery::new(IssueRecord::CODE, data.org)
                .after(MomentBound::start_of_day(data.period.first_day()))
                .through(MomentBound::end_of_day(data.period.last_day())),
        )? {
            let issue = IssueRecord::from_reg_row(&movement.row)?;
            let Some(item) = issue.item.map(|item| item.to_string()) else {
                continue;
            };
            let consumer = data.division(&issue.division.map(|division| division.to_string()));
            for producer in producers.get(&item).into_iter().flatten() {
                supplies.insert(Supply {
                    producer: producer.clone(),
                    consumer: consumer.clone(),
                    item: item.clone(),
                });
            }
        }
        for aux in &data.aux {
            let consumer = &aux.consumer.division;
            if consumer.is_some() {
                supplies.insert(Supply {
                    producer: aux.division.clone(),
                    consumer: consumer.clone(),
                    item: aux.service.clone(),
                });
            }
        }
        Ok(supplies)
    }

    /// The checks of a division: a missing count of WIP, costs without output and overhead without a
    /// base.
    fn division(&self, division: &Sub, settings: &DivisionSettings, out: &mut StepOutcome) {
        let data = self.data;
        let costed = data.costed_products(division);
        let with_output = data.output_products(division);
        let has_costs = data
            .ledger
            .bal23
            .iter()
            .any(|((of, _, _), amount)| of == division && !amount.is_zero());
        if settings.wip_method != WipMethod::None
            && has_costs
            && !data.wip_counts.contains_key(division)
        {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::WipCountMissing,
                format!(
                    "{}: метод оцінки НЗВ потребує інвентаризації, а опису за місяць немає",
                    settings.name
                ),
            )));
        }
        for product in costed
            .iter()
            .filter(|product| !with_output.contains(*product))
        {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::CostsWithoutOutput,
                format!(
                    "{}: на «{}» є витрати місяця, але випуску немає — витрати залишаться в незавершеному виробництві",
                    settings.name,
                    self.names.get(product)
                ),
            )));
        }
        let overhead: Amount = data
            .ledger
            .bal91
            .iter()
            .filter(|((of, _), _)| of == division)
            .map(|(_, amount)| *amount)
            .sum();
        // The overhead of a division that serves workshops goes to their products.
        let served = !settings.serves.is_empty();
        if !overhead.is_zero() && !served && costed.is_empty() && with_output.is_empty() {
            out.diagnostics.push(Diagnostic::from(Notice::new(
                ProductionNotice::OverheadWithoutDivisionProducts,
                format!(
                    "{}: загальновиробничі витрати {} без продукції і прямих витрат підрозділу — їх буде віднесено на собівартість реалізації",
                    settings.name,
                    money(overhead)
                ),
            )));
        }
    }
}

/// The divisions that produce each semi-finished product (from the month's output, otherwise from
/// any earlier output).
fn semi_producers(ctx: &ReadCtx<'_>, data: &MonthData) -> Result<BTreeMap<String, BTreeSet<Sub>>> {
    let mut out: BTreeMap<String, BTreeSet<Sub>> = BTreeMap::new();
    for o in &data.outputs {
        if o.kind == ReleaseKind::Semi {
            out.entry(o.item.clone())
                .or_default()
                .insert(o.division.clone());
        }
    }
    for m in ctx.movements(&MovementQuery::new(OutputRecord::CODE, data.org).through(
        MomentBound::Before(Moment::start_of(data.period.first_day())),
    ))? {
        let o = OutputRecord::from_reg_row(&m.row)?;
        if o.kind == Some(ReleaseKind::Semi)
            && let Some(item) = o.item.map(|i| i.to_string())
            && !out.contains_key(&item)
        {
            out.entry(item)
                .or_default()
                .insert(data.division(&o.division.map(|d| d.to_string())));
        }
    }
    Ok(out)
}
