//! «Витрати матеріалів проти норм» (`production.material_norms_report`): for every product of a
//! division, the norm of each material for the products started in the period ([`started`]: the
//! output and the change of the work in progress, each part by the specification in force on its
//! date), the quantity actually issued (requisitions and backflush, register `production.issues`),
//! the deviation in quantity and per cent, and its value at the actual cost of the issues.
//!
//! Where the work in progress is not known, the materials of the products still in progress would
//! look like an overuse, so the deviation is not shown and a notice says why ([`Unknown`]).

mod started;

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::kernel::dates::prev_day;
use module_sdk_ledger::kernel::{Exact, Rounding};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::report::ColumnKey;
use module_sdk_ledger::typed::{FieldSet, Ref, RegisterRecord, ReportParams};

use super::{
    DivisionProductFilter, RangeParams, matches, name_of, org_range, percent, read_params,
};
use crate::domain::calc::Sub;
use crate::model::catalogs::prod_bom;
use crate::model::divisions;
use crate::registers::{IssueRecord, OutputRecord, ReleaseKind};
use crate::rules::notices::ProductionNotice;
use module_sdk_ledger::acc;
use started::{Norm, OnProduction, Part, Started, WipOn};

static NAME: ColumnKey<String> = ColumnKey::flow("name");
static OUTPUT: ColumnKey<Qty> = ColumnKey::flow("output");
static WIP_OPEN: ColumnKey<Qty> = ColumnKey::flow("wipOpen");
static WIP_CLOSE: ColumnKey<Qty> = ColumnKey::flow("wipClose");
static NORM: ColumnKey<Qty> = ColumnKey::flow("norm");
static ACTUAL: ColumnKey<Qty> = ColumnKey::flow("actual");
static DEVIATION: ColumnKey<Qty> = ColumnKey::flow("deviation");
static DEVIATION_PCT: ColumnKey<String> = ColumnKey::flow("deviationPct");
static DEVIATION_AMOUNT: ColumnKey<Amount> = ColumnKey::flow("deviationAmount");

/// The parameters: the period, the division and the product.
#[derive(ReportParams, Debug, Clone, PartialEq)]
struct NormsParams {
    #[field(flatten)]
    range: RangeParams,
    #[field(flatten)]
    filter: DivisionProductFilter,
}

pub struct MaterialNormsReport;

/// A product of a division.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Made {
    division: Sub,
    product: String,
}

impl Made {
    fn admitted(&self, filter: &DivisionProductFilter) -> bool {
        matches(&filter.division, &self.division)
            && matches(&filter.product, &Some(self.product.clone()))
    }
}

/// What the requisitions and the backflush issued of a material.
#[derive(Default, Clone, Copy)]
struct Issued {
    qty: Qty,
    cost: Amount,
    /// The quantity of the entries with a cost.
    cost_qty: Qty,
}

/// The issues of the materials by the products.
type Issues = BTreeMap<Made, BTreeMap<String, Issued>>;

impl Issued {
    /// The deviation in quantity at the actual unit cost of the issues.
    fn at_cost(&self, deviation: Qty) -> Amount {
        match Exact::from(self.cost).checked_div(Exact::from(self.cost_qty)) {
            Some(unit) if self.cost_qty.is_positive() => {
                (Exact::from(deviation) * unit).round(Rounding::Kopeck)
            }
            _ => Amount::ZERO,
        }
    }
}

/// The organization and the period of the report.
struct Norms<'a, 'c> {
    ctx: &'a ReadCtx<'c>,
    org: Id,
    from: Date,
    to: Date,
}

impl Norms<'_, '_> {
    fn movements(&self, register: &str) -> Result<Vec<StoredMovement>> {
        self.ctx.movements(
            &MovementQuery::new(register, self.org)
                .after(MomentBound::start_of_day(self.from))
                .through(MomentBound::end_of_day(self.to)),
        )
    }

    /// The products of the period that the filter admits: with an output, in progress at an end of
    /// the period, or issued materials.
    fn products(
        &self,
        filter: &DivisionProductFilter,
        issues: &Issues,
        (open, close): (&WipOn, &WipOn),
    ) -> Result<BTreeMap<Made, Started>> {
        let mut products: BTreeMap<Made, Started> = BTreeMap::new();
        for (made, part) in self.output()? {
            products.entry(made).or_default().add_output(part);
        }
        for (made, part) in open.products() {
            products.entry(made).or_default().set_open(part);
        }
        for (made, part) in close.products() {
            products.entry(made).or_default().set_close(part);
        }
        for made in issues.keys() {
            products.entry(made.clone()).or_default();
        }

        products.retain(|made, _| made.admitted(filter));
        Ok(products)
    }

    /// The output of the products; a by-product has no norms.
    fn output(&self) -> Result<Vec<(Made, Part)>> {
        let mut output = Vec::new();
        for movement in self.movements(OutputRecord::CODE)? {
            let record = OutputRecord::from_reg_row(&movement.row)?;
            if record.kind == Some(ReleaseKind::ByProduct) {
                continue;
            }
            let Some(product) = record.item else {
                continue;
            };
            let made = Made {
                division: record.division.map(|x| x.to_string()),
                product: product.to_string(),
            };
            output.push((made, Part::new(movement.moment.date, record.qty)));
        }
        Ok(output)
    }

    fn issues(&self) -> Result<Issues> {
        let mut issues = Issues::new();
        for movement in self.movements(IssueRecord::CODE)? {
            let record = IssueRecord::from_reg_row(&movement.row)?;
            let (Some(product), Some(material)) = (record.product, record.item) else {
                continue;
            };
            let made = Made {
                division: record.division.map(|x| x.to_string()),
                product: product.to_string(),
            };
            issues
                .entry(made)
                .or_default()
                .entry(material.to_string())
                .or_default()
                .qty += record.qty;
        }
        self.add_costs(&mut issues)?;
        Ok(issues)
    }

    /// The cost of an issue is the credit of the stock. By the scheme «Класи 8 і 9» its debit is
    /// 801, and the position on 23 is the origin of the entry.
    fn add_costs(&self, issues: &mut Issues) -> Result<()> {
        let production = acc::PRODUCTION.code();
        let mut entries = Vec::new();
        for dr in [production, acc::MATERIAL_COSTS.code()] {
            entries.extend(self.ctx.gl_entries(&EntryQuery {
                org: Some(self.org),
                from: Some(self.from),
                to: Some(self.to),
                dr: Some(dr.to_string()),
                source: Some(module_sdk_ledger::stock::COSTING.into()),
                ..Default::default()
            })?);
        }
        for entry in &entries {
            let g = &entry.entry;
            let to_23 = match &g.origin {
                Some(origin) if origin.account.code().starts_with(production) => &origin.sub,
                Some(_) => continue,
                None if g.dr.starts_with(production) => &g.dr_sub,
                None => continue,
            };
            let (Some(product), Some(material)) = (to_23[2].clone(), g.cr_sub[0].clone()) else {
                continue;
            };
            let made = Made {
                division: to_23[1].clone(),
                product,
            };
            let issued = issues.entry(made).or_default().entry(material).or_default();
            issued.cost += g.amount;
            if let Some(qty) = g.cr_qty {
                issued.cost_qty += qty;
            }
        }
        Ok(())
    }
}

/// Why the work in progress of a product is not known, so its deviation is not shown.
enum Unknown {
    /// There is no count on the date, though the division values its work in progress by one or
    /// the product has a balance on 23.
    NoCount(Date),
    /// The product was started, but there is neither an output nor a count.
    NoOutput,
}

/// The work in progress of the divisions at both ends of the period.
struct Ends {
    open: WipOn,
    close: WipOn,
    on_production: OnProduction,
}

impl Ends {
    fn read(norms: &Norms<'_, '_>) -> Result<Self> {
        let before = prev_day(norms.from);
        let month = Period::of(before);
        Ok(Ends {
            open: WipOn::read(norms.ctx, norms.org, (month.first_day(), before))?,
            close: WipOn::read(norms.ctx, norms.org, (norms.from, norms.to))?,
            on_production: OnProduction::read(norms.ctx, norms.org, norms.from)?,
        })
    }

    fn unknown(&self, made: &Made, started: &Started) -> Option<Unknown> {
        let missing = [&self.close, &self.open]
            .into_iter()
            .find(|end| end.is_missing(&made.division));
        if let Some(end) = missing {
            return Some(Unknown::NoCount(end.date));
        }
        if !self.open.is_counted(&made.division) && self.on_production.has(made) {
            return Some(Unknown::NoCount(self.open.date));
        }
        let idle = started.output().is_zero() && !self.close.is_counted(&made.division);
        idle.then_some(Unknown::NoOutput)
    }
}

/// The report while its rows are built.
struct Sheet<'a> {
    names: &'a module_sdk_ledger::Names<'a>,
    rows: Vec<ReportRow>,
    total: Amount,
    /// Some product was in progress: the report says how its materials are taken.
    in_progress: bool,
    /// The divisions without a count, by the date it is missing on, and the products without an
    /// output or a count.
    not_counted: BTreeSet<(Date, String)>,
    not_made: BTreeSet<String>,
    /// The divisions whose overuse may be the materials of products still in progress.
    maybe_in_progress: BTreeSet<String>,
}

impl<'a> Sheet<'a> {
    fn new(names: &'a module_sdk_ledger::Names<'a>) -> Self {
        Sheet {
            names,
            rows: Vec::new(),
            total: Amount::ZERO,
            in_progress: false,
            not_counted: BTreeSet::new(),
            not_made: BTreeSet::new(),
            maybe_in_progress: BTreeSet::new(),
        }
    }

    /// Adds a product with the rows of its materials.
    fn add(
        &mut self,
        ends: &Ends,
        (made, unknown): (&Made, Option<Unknown>),
        started: &Started,
        norm: &Norm,
        issues: Option<&BTreeMap<String, Issued>>,
    ) {
        let division = name_of(self.names, &made.division, divisions::NO_DIVISION);
        let product = self.names.get(&made.product);

        let mut overused = false;
        let mut sum = Amount::ZERO;
        let mut children = Vec::new();
        let mut materials: BTreeMap<&String, (Qty, Issued)> = BTreeMap::new();
        for (material, qty) in &norm.materials {
            materials.entry(material).or_default().0 = *qty;
        }
        for (material, issued) in issues.into_iter().flatten() {
            materials.entry(material).or_default().1 = *issued;
        }
        for (material, (norm, issued)) in materials {
            let row = ReportRow::new(1)
                .put(&NAME, &self.names.get(material))
                .put(&NORM, &norm)
                .put(&ACTUAL, &issued.qty);
            if unknown.is_some() {
                children.push(row.put(&DEVIATION_PCT, &NO_WIP.to_string()));
                continue;
            }

            let deviation = issued.qty - norm;
            let amount = issued.at_cost(deviation);
            overused |= deviation.is_positive();
            sum += amount;
            children.push(
                row.put(&DEVIATION, &deviation)
                    .put(&DEVIATION_PCT, &percent(deviation, norm))
                    .put(&DEVIATION_AMOUNT, &amount),
            );
        }

        let mut group = ReportRow::new(0)
            .style(RowStyle::Group)
            .put(&NAME, &format!("{division} · {product}{}", norm.remark()))
            .put(&OUTPUT, &started.output())
            .put(&WIP_OPEN, &started.open())
            .put(&WIP_CLOSE, &started.close())
            .put(&DEVIATION_AMOUNT, &sum);
        group.children = children;
        self.rows.push(group);

        self.total += sum;
        self.in_progress |=
            unknown.is_none() && !(started.open().is_zero() && started.close().is_zero());
        match unknown {
            Some(Unknown::NoCount(date)) => {
                self.not_counted.insert((date, division));
            }
            Some(Unknown::NoOutput) => {
                self.not_made.insert(product);
            }
            None if overused && !ends.close.is_counted(&made.division) => {
                self.maybe_in_progress.insert(division);
            }
            None => {}
        }
    }

    fn notices(&self) -> Vec<Notice> {
        let mut out = Vec::new();
        for (date, division) in &self.not_counted {
            out.push(Notice::new(
                ProductionNotice::NormsWipUnknown,
                format!(
                    "{division}: немає опису незавершеного виробництва на {}. Відхилення не показано: невідомо, скільки матеріалів припадає на вироби в роботі",
                    module_sdk_ledger::kernel::format_date_ua(*date)
                ),
            ));
        }
        if !self.not_made.is_empty() {
            out.push(Notice::new(
                ProductionNotice::NormsWipUnknown,
                format!(
                    "Виробництво розпочато, а випуску й опису незавершеного виробництва на кінець періоду немає: {}. Порівняти з нормою ні з чим",
                    joined(&self.not_made)
                ),
            ));
        }
        if !self.maybe_in_progress.is_empty() {
            out.push(Notice::new(
                ProductionNotice::NormsWipNotCounted,
                format!(
                    "Опису незавершеного виробництва на кінець періоду немає: {}. Якщо вироби ще в роботі, їхні матеріали входять у перевитрату",
                    joined(&self.maybe_in_progress)
                ),
            ));
        }
        if self.in_progress {
            out.push(Notice::new(
                ProductionNotice::NormsWipFull,
                "Матеріали виробів у роботі враховано за повною нормою, ніби їх видано на початку. Якщо частину матеріалів видають пізніше, відхилення буде від'ємним у місяці, коли виріб лишився в роботі, і таким самим додатним у місяці, коли його закінчено",
            ));
        }
        out
    }
}

/// The text of «Відхилення, %» of a material whose norm is not known in full.
const NO_WIP: &str = "немає опису НЗВ";

fn joined(names: &BTreeSet<String>) -> String {
    names
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

impl Report for MaterialNormsReport {
    fn meta(&self) -> ReportMeta {
        ReportMeta::of(
            "production.material_norms_report",
            "Витрати матеріалів проти норм",
        )
        .params(NormsParams::field_metas())
    }

    fn run(&self, ctx: &ReadCtx<'_>, params: &Value) -> Result<ReportResult> {
        let p: NormsParams = read_params(params)?;
        let (org, from, to) = org_range(&p.range)?;
        let norms = Norms { ctx, org, from, to };
        let issues = norms.issues()?;
        let ends = Ends::read(&norms)?;
        let products = norms.products(&p.filter, &issues, (&ends.open, &ends.close))?;

        let names = ctx.names();
        let mut sheet = Sheet::new(&names);
        for (made, started) in &products {
            let Some(product) =
                module_sdk_ledger::stored_id(Some(&made.product), "продукт випуску")?
            else {
                continue;
            };
            let product = Ref::new(product);
            let specs = prod_bom::specs_of(ctx, &org, product)?;
            // Without an output and without a specification there is nothing to compare.
            if started.is_empty() && prod_bom::in_force(&specs, product, to).is_none() {
                continue;
            }
            let unknown = ends.unknown(made, started);
            let norm = match unknown {
                Some(_) => started.norm_of_output(&specs, product),
                None => started.norm(&specs, product),
            };
            sheet.add(&ends, (made, unknown), started, &norm, issues.get(made));
        }

        let mut r = ReportResult::new(
            "Витрати матеріалів проти норм",
            subtitle(from, to, sheet.in_progress),
            vec![
                NAME.column("Підрозділ · продукт / матеріал"),
                OUTPUT.column("Випуск"),
                WIP_OPEN.column("НЗВ на початок"),
                WIP_CLOSE.column("НЗВ на кінець"),
                NORM.column("Норма на випуск і приріст НЗВ"),
                ACTUAL.column("Фактично списано"),
                DEVIATION.column("Відхилення, кількість"),
                DEVIATION_PCT.column("Відхилення, %"),
                DEVIATION_AMOUNT.column("Відхилення за собівартістю"),
            ],
        );
        r.notices(sheet.notices());
        r.totals.put(DEVIATION_AMOUNT.key(), sheet.total);
        r.rows = sheet.rows;
        Ok(r)
    }
}

/// The period, and how the materials in progress are taken when there are any.
fn subtitle(from: Date, to: Date, in_progress: bool) -> String {
    let period = module_sdk_ledger::report::period_subtitle(from, to);
    if in_progress {
        format!(
            "{period}; матеріали незавершеного виробництва — за повною нормою, ніби їх видано на початку"
        )
    } else {
        period
    }
}
