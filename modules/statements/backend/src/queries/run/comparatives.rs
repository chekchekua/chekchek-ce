//! The comparative columns of a form: the comparatives entered or imported, or the presented values
//! of the approved statements of the previous year.

use std::collections::BTreeSet;

use super::*;
use crate::domain::formulas::{apply_formulas_around, total_mismatches};
use crate::queries::store;

impl Builder<'_, '_> {
    /// The columns of what was before the period: the comparatives, then what the user learns when
    /// neither they nor the books give the figures.
    pub(super) fn columns_before_the_books(&mut self, run: &mut FormRun) -> Result<()> {
        self.comparatives(run)?;
        year_start_from_opening(run);
        self.previous_year_missing(run)
    }

    /// Comparative columns from the comparatives entered or imported (priority), or the presented
    /// values of the approved statements of the previous year.
    fn comparatives(&self, run: &mut FormRun) -> Result<()> {
        let ed = run.edition;
        let month = run.period.month();
        let all = store::comparatives(self.ctx, &self.org, Some(&ed.form), run.period.year())?;
        for c in &mut run.columns {
            let month = match c.key {
                "begin" => 0,
                "previous" => month,
                _ => continue,
            };
            let lines: Vec<&store::Comparative> = all
                .iter()
                .filter(|x| x.column == c.key && x.month == month)
                .collect();
            if let Some(first) = lines.first() {
                run.diagnostics.extend(other_edition(ed, &first.edition));
                run.diagnostics.extend(take_entered(ed, c, &lines)?);
            }
        }
        self.take_approved(run)
    }

    /// The presented values of the approved statements of the previous year for the column that the
    /// ledger gives.
    fn take_approved(&self, run: &mut FormRun) -> Result<()> {
        let ed = run.edition;
        let period = run.period;
        let Some(col) = run
            .columns
            .iter_mut()
            .find(|c| matches!(c.key, "begin" | "previous") && c.source == ColumnSource::Ledger)
        else {
            return Ok(());
        };
        let Some(before) = period_before(col.key, period) else {
            return Ok(());
        };
        let Some(snap) = store::current_run(self.ctx, &self.org, before)? else {
            return Ok(());
        };
        let Some((snap_edition, presented)) = store::snapshot_presented(&snap, &ed.form) else {
            return Ok(());
        };
        let source_col = if col.key == "begin" { "end" } else { "current" };
        let Some(values) = presented.get(source_col) else {
            return Ok(());
        };

        if snap_edition == ed.edition {
            col.preset = values.clone();
            col.source = ColumnSource::Snapshot;
        } else if !totals_agree(ed, col, &snap_edition, values) {
            // A new edition is recomputed from the ledger, and the snapshot controls the totals.
            run.diagnostics.push(
                    Notice::new(
                        N::ComparativesChanged,
                        "Підсумки порівняльної колонки, перераховані за новим виданням форми, відрізняються від затвердженої звітності попереднього року: перевірте виправлення помилок (НП(С)БО 6)",
                    )
                    .into(),
                );
        }
        Ok(())
    }

    /// Warns about a column of the previous year that the program has no figures for, though the
    /// enterprise already worked then: neither the books, nor the turnovers before their start, nor
    /// the comparatives give them (НП(С)БО 1 розд. III п. 5). Only the statements that are drawn up
    /// have the column: those of a quarter and of the year.
    fn previous_year_missing(&mut self, run: &mut FormRun) -> Result<()> {
        let to = run.period.to;
        let drawn_up = run.period.from == dates::first_day_of_year(to)
            && to == dates::last_day_of_month(to)
            && to.month().is_multiple_of(3);
        let Some(c) = run
            .columns
            .iter()
            .find(|c| drawn_up && c.key == "previous" && c.source == ColumnSource::Ledger)
        else {
            return Ok(());
        };

        let start = YearFrame::of_date(self.ctx, &self.org, c.to)?.accounting_start();
        let shown = match start {
            Some(start) if start <= c.from || start > to => return Ok(()),
            Some(start) if start <= c.to => Some((start, c.to)),
            Some(_) => None,
            // A start the card does not know: an empty ledger of the period is «unknown».
            None if c.exact.values.values().all(|v| v.is_zero()) => None,
            None => return Ok(()),
        };
        if self.registered_after(start, c.to)?
            || self.entered_before_start(run.edition.kind, c.from, c.to)?
            || !self.worked_before(start, run.period)?
        {
            return Ok(());
        }
        let notice = previous_year_notice(run.edition, c, start, shown);
        run.diagnostics.push(notice.into());
        Ok(())
    }

    /// Whether the card says that the enterprise was registered after the period that ends on `to`, or
    /// not before the `start` of the books: they hold all that it had in that period.
    fn registered_after(&self, start: Option<NaiveDate>, to: NaiveDate) -> Result<bool> {
        use module_sdk_ledger::core_catalogs::OrganizationData;
        use module_sdk_ledger::typed::TypedRow as _;
        // Only the date of the state registration is read: another field of the card is not judged.
        let registered = self
            .ctx
            .catalog_item_of(Organization::CODE, &self.org)?
            .data
            .read(OrganizationData::F.state_registration_date)?;
        Ok(registered.is_some_and(|day| day > to || start.is_some_and(|start| day >= start)))
    }

    /// Whether «Обороти до початку обліку» make the column `from..=to` of a form of `kind` whole.
    fn entered_before_start(&self, kind: FormKind, from: NaiveDate, to: NaiveDate) -> Result<bool> {
        let part = match kind {
            FormKind::Income => PreStartPart::Turnovers,
            FormKind::CashFlow => PreStartPart::CashFlows,
            // The indirect method starts from the changes of the balances, which are not entered.
            FormKind::CashFlowIndirect | FormKind::Balance | FormKind::Equity | FormKind::Notes => {
                return Ok(false);
            }
        };
        Ok(compute::pre_start_covering(self.ctx, &self.org, from, to, &part)?.is_some())
    }

    /// Whether the enterprise existed before the books of the program: they start from balances. The
    /// state on 1 January entered as zeros says that it was created in the year of the statements.
    fn worked_before(&mut self, start: Option<NaiveDate>, period: StatementPeriod) -> Result<bool> {
        let opened = match start {
            Some(start) => dates::prev_day(start),
            None => period.begin_date(),
        };
        if opened.year() == period.year() {
            let zeros: Vec<bool> = store::comparatives(self.ctx, &self.org, None, period.year())?
                .iter()
                .filter(|x| x.column == "begin")
                .map(|x| match x.exact {
                    Some(exact) => exact.is_zero(),
                    None => x.presented.is_none_or(|p| p.is_zero()),
                })
                .collect();
            if !zeros.is_empty() && zeros.iter().all(|zero| *zero) {
                return Ok(false);
            }
        }
        let ed = self.edition("1", period.to, None)?;
        let balance = self.balance(ed, opened)?;
        Ok(balance.values.values().any(|v| !v.is_zero()))
    }
}

/// The warning about the column `c` without the figures of the previous year; `shown` are the days
/// that it has, if the books start within its period.
fn previous_year_notice(
    ed: &Edition,
    c: &RunColumn,
    start: Option<NaiveDate>,
    shown: Option<(NaiveDate, NaiveDate)>,
) -> Notice {
    use module_sdk_ledger::kernel::format_date_ua as day;
    let state = match shown {
        Some((from, to)) => format!("показує лише {}–{}", day(from), day(to)),
        None => "порожня".to_string(),
    };
    let books = match start {
        Some(start) => format!("облік у програмі ведеться з {}, а", day(start)),
        None => "обліку за цей період у програмі немає, і".to_string(),
    };
    let advice = match start.filter(|_| shown.is_some()) {
        Some(start) => format!(
            "Якщо підприємство працювало до {}, внесіть показники всього періоду",
            day(start)
        ),
        None => "Внесіть їх".to_string(),
    };
    let zero = match shown {
        // A zero would replace what the books of the program give.
        Some(_) => "",
        None => ". Якщо підприємства тоді ще не було, внесіть 0 в один рядок графи",
    };
    Notice::new(
        N::PreviousYearMissing,
        format!(
            "Графа «{}» форми № {} {state}: {books} порівняльних показників ({}) не внесено. {advice} на вкладці «Порівняльні показники» сторінки «Фінансова звітність» або імпортуйте з XML поданої звітності{zero}",
            c.label,
            ed.form,
            tax_period_of(c.to).label_ua(),
        ),
    )
}

/// The period of the approved statements that a comparative column repeats: the year before, or the
/// same period of that year.
fn period_before(column: &str, period: StatementPeriod) -> Option<TaxPeriod> {
    let year = period.year() - 1;
    if column == "begin" {
        // saturate: a year before the first one the program keeps has no snapshot to compare with
        return Year::new(year).ok().map(TaxPeriod::year);
    }
    // saturate: a month before the first one the program keeps has no snapshot to compare with
    let end = Period::new(year, period.month()).ok()?;
    TaxPeriod::ending(tax_period_of(period.to).kind(), end)
}

/// Whether the totals of the ledger column, as algorithm R presents them, are those of the snapshot
/// of another edition.
fn totals_agree(
    ed: &Edition,
    col: &RunColumn,
    snap_edition: &str,
    values: &BTreeMap<String, i64>,
) -> bool {
    let now = round::round(&col.exact.values, &round_spec(ed), ed.step);
    ["1300", "1900", "2350"].iter().all(|line| {
        values.get(*line).is_none_or(|v| {
            Rounded::filed(
                BTreeMap::from([(line.to_string(), *v)]),
                snap_step(snap_edition, &ed.form),
            )
            .presented(line)
            .within_one(now.presented(line))
        })
    })
}

/// The warning about comparatives entered by another edition of the form.
fn other_edition(ed: &Edition, entered: &str) -> Option<Diagnostic> {
    (entered != ed.edition).then(|| {
        Notice::new(
            N::ComparativesSplitRequired,
            format!(
                "Порівняльні показники форми № {} введено за виданням {entered}, а звітність складається за виданням {}: розкладіть рядки за новим виданням (1410 → 1405 + 1410, 1595 → 1500 + 1520 + 1525, 2180 → 2130 + 2180)",
                ed.form, ed.edition
            ),
        )
        .into()
    })
}

/// Takes the entered or imported comparatives into the column. Returns the warnings: they differ from
/// the ledger, an entered total is not the sum of its lines.
fn take_entered(
    ed: &Edition,
    c: &mut RunColumn,
    lines: &[&store::Comparative],
) -> Result<Vec<Diagnostic>> {
    let mut exact = StatementColumn::default();
    let mut preset = BTreeMap::new();
    for x in lines {
        exact.values.insert(x.line.clone(), x.amount()?);
        if let Some(p) = x.presented {
            preset.insert(x.line.clone(), thousands_to_units(p, ed.step)?);
        }
    }
    let given: BTreeSet<String> = exact.values.keys().cloned().collect();
    for l in ed.value_lines() {
        exact.values.entry(l.code.clone()).or_default();
    }
    apply_formulas_around(&ed.lines, &mut exact.values, &given);
    let mut warnings = Vec::new();
    let ledger_has_data = c.exact.values.values().any(|v| !v.is_zero());
    // The opening balances are the state on the day before the start of the books, and the entered
    // column is the state on 1 January: two dates, so a difference is not a mistake.
    let same_date = c.source != ColumnSource::Opening;
    if ledger_has_data && same_date {
        warnings.extend(differ_from_ledger(c, &exact, lines));
    }
    warnings.extend(totals_without_lines(ed, c, &exact, &given));

    c.exact = exact;
    c.preset = preset;
    c.source = if lines
        .iter()
        .all(|x| x.source == store::ComparativeSource::Import)
    {
        ColumnSource::Import
    } else {
        ColumnSource::Manual
    };
    Ok(warnings)
}

/// The warning about the entered totals that are not the sums of their lines.
fn totals_without_lines(
    ed: &Edition,
    c: &RunColumn,
    exact: &StatementColumn,
    given: &BTreeSet<String>,
) -> Option<Diagnostic> {
    let texts: Vec<String> = total_mismatches(&ed.lines, &exact.values, given, ed.step)
        .into_iter()
        .map(|t| {
            format!(
                "рядок {} — {}, а рядки {} разом дають {}",
                t.code,
                money(t.entered),
                t.parts.join(", "),
                money(t.computed)
            )
        })
        .collect();
    (!texts.is_empty()).then(|| {
        Notice::new(
            N::ComparativesTotalMismatch,
            format!(
                "{}: внесений підсумок не дорівнює сумі своїх рядків: {}. Програма бере підсумок так, як його внесено: доповніть рядки або виправте підсумок",
                c.label,
                texts.join("; ")
            ),
        )
        .into()
    })
}

fn differ_from_ledger(
    c: &RunColumn,
    entered: &StatementColumn,
    lines: &[&store::Comparative],
) -> Option<Diagnostic> {
    let diff: Vec<String> = lines
        .iter()
        .filter_map(|x| {
            let g = c.exact.value(&x.line);
            let m = entered.value(&x.line);
            (x.exact.is_some() && g != m)
                .then(|| format!("{} ({} ≠ {})", x.line, money(m), money(g)))
        })
        .take(5)
        .collect();
    (!diff.is_empty()).then(|| {
        Notice::new(
            N::ComparativesDifferFromLedger,
            format!(
                "{}: введені порівняльні показники відрізняються від даних обліку: {}. Пріоритет мають введені показники",
                c.label,
                diff.join("; ")
            ),
        )
        .into()
    })
}
