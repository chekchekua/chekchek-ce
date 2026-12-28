//! The exact values of № 1-підприємництво (річна) from the general ledger, the master data and the
//! personnel records (the port `module_sdk_ledger::ports::Staffing`), before the form is rounded.
//! The rules come from the Роз'яснення щодо показників форми (Держстат, 10.07.2025 №
//! 19.1.2-12/33-25), cited by section.
//!
//! The costs are read from the entries of the year in the same way as the elements of operating
//! expenses of form 2 (lines 2500–2520, `crate::queries::compute::expense_elements`, the method
//! «класи 8 і 9»): the debit of the cost accounts 23, 24, 91–94 (and of class 8, with the function
//! account that the core keeps as the origin of the entry) against the resources, without the
//! internal transfers between them and the closing to 79. The resource determines the column of
//! section 3: 13 is depreciation (гр. 8); 65 is social charges (гр. 10, by person, see
//! [`social`]); 66, 471, 477 are labour (гр. 9; also 685 when the expense item has a
//! labour element 81х, the fee of a civil contract under the policy «Рахунок ЦПД = 685»); 64 is
//! taxes (ряд. 505 except the ПДФО, the military levy, the VAT, the profit tax and the ЄСВ); the
//! other provisions 47 give no column. Anything else is materials and services (бланк № 202, гр. 6:
//! «матеріальні витрати та витрати на оплату послуг, використані у виробництві»; Роз'яснення від
//! 10.07.2025 № 19.1.2-12/33-25: the materials «витрачених (спожитих)» and the services of third
//! parties, the financial services except the interest), except the per diem (ряд. 491 / 443) and
//! the sub-accounts 942–948 (see `ledger::OUTSIDE`).

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use module_sdk_ledger::calendar::NormCalendar;
use module_sdk_ledger::core_catalogs::OrganizationData;
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{Staffing, WorkerKind};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_profile::activities::with_activities_on;
use module_sdk_ledger::typed::Kind;
use module_sdk_ledger::year_frame::{OpeningSide, YearFrame, opening_side};

mod assets;
mod ledger;
mod social;

use super::attrs::Attrs;
use super::edition::{SurveyEdition, form};
use crate::rules::notices::survey::SurveyNotice;

fn starts_any(account: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| account.starts_with(p))
}

/// The values the accountant enters (the events and the counts the ledger does not have).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Inputs {
    /// Ряд. 100: the months of activity in the year (1–12).
    pub activity_months: i64,
    /// Ряд. 101–104: the event of the year and its date.
    pub event: Option<(String, NaiveDate)>,
    /// Ряд. 602: the unpaid owners and members of their families.
    pub unpaid_owners: i64,
    /// Ряд. 507, 508: the shops and their trading area, m².
    pub shops: i64,
    pub shop_area: i64,
    /// «Інформація щодо відсутності даних»: `TERMINATED` або `REORGANIZED`.
    pub no_data: String,
    /// Ряд. 503: study leaves, severance pay and the additional pay for temporary disability, UAH
    /// (the kinds of accruals are not in the ledger).
    pub line503: Amount,
}

/// The section 3 values of one КВЕД class (UAH).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activity {
    pub name: String,
    /// Гр. 2.
    pub revenue: Amount,
    /// Гр. 3, 4.
    pub own_use: Amount,
    pub own_invest: Amount,
    /// Гр. 5.
    pub capex: Amount,
    /// Гр. 6, 7.
    pub materials: Amount,
    pub subcontract: Amount,
    /// Гр. 8, 9, 10.
    pub depreciation: Amount,
    pub labor: Amount,
    pub social: Amount,
    /// Гр. 9 by the employee that the entry names (in the subconto), used to split гр. 10 by
    /// person. Not a column of the form.
    pub labor_by_person: BTreeMap<String, Amount>,
    /// The share of the workers' person-days (гр. 1), by kind.
    pub worker_days: BTreeMap<WorkerKind, Exact>,
    /// The cost of the products, goods, works and services sold (Дт 90). Together with гр. 3 and 4
    /// it is the allocation base by which the workers shared by several activities are spread
    /// (Роз'яснення, розд. IV.2: «пропорційно витратам»). Not a column of the form.
    pub cost_of_sales: Amount,
}

/// One row of section 8 (UAH).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AssetMoves {
    pub start: Amount,
    pub revaluation: Amount,
    pub received: Amount,
    pub received_new: Amount,
    pub disposed: Amount,
    pub sold: Amount,
    pub liquidated: Amount,
    pub end: Amount,
    pub wear_start: Amount,
    pub wear_end: Amount,
    pub depreciation: Amount,
}

/// One row of section 9.1 (UAH): гр. 2 нові, 3 були у використанні, 4 поліпшення, 6 фінансовий
/// лізинг (гр. 5 «капітальний ремонт» is not distinguished from the improvements).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CapexMoves {
    pub new: Amount,
    pub used: Amount,
    pub improvement: Amount,
    pub lease: Amount,
    /// Section 9.2: the VAT of the investment documents, that is, its tax credit.
    pub vat: Amount,
}

impl CapexMoves {
    pub fn total(&self) -> Amount {
        self.new + self.used + self.improvement
    }
}

/// The workers of the year (гр. 1, ряд. 600, 601).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Workers {
    /// The annual average of each kind (Σ of the 12 monthly averages, each a whole number, / 12,
    /// rounded by the even digit).
    pub average: BTreeMap<WorkerKind, i64>,
    /// The full-time equivalent of each kind, the same way.
    pub fte: BTreeMap<WorkerKind, i64>,
    /// The hours worked (unrounded).
    pub hours: Exact,
    /// Whether the port of the personnel records is installed.
    pub available: bool,
}

/// Section 2 of the form: the organization sold goods or services abroad.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Abroad {
    pub trade: bool,
    pub services: bool,
}

/// Section 1 of the form, rows 105 and 106: it rented assets in, leased assets out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Leases {
    pub leased_in: bool,
    pub leased_out: bool,
}

/// The exact values of the form for a year.
#[derive(Debug, Clone)]
pub struct Survey {
    pub year: module_sdk_ledger::kernel::Year,
    pub edition: SurveyEdition,
    pub deadline: NaiveDate,
    pub title: String,
    pub number: String,
    pub inputs: Inputs,
    /// The main class of КВЕД of the organization (code, name).
    pub main_kved: (String, String),
    /// Section 3 by the class of КВЕД (the main class first in the presentation).
    pub activities: BTreeMap<String, Activity>,
    pub workers: Workers,
    /// Гр. 11–16 (start, end) and 17.
    pub wip: (Amount, Amount),
    pub finished: (Amount, Amount),
    pub goods: (Amount, Amount),
    pub goods_bought: Amount,
    /// Section 4: the material costs by the row, the costs without an ОНП code by expense item.
    pub products: BTreeMap<String, Amount>,
    pub unclassified: BTreeMap<String, Amount>,
    pub lease: Amount,
    pub agency: Amount,
    pub per_diem: Amount,
    /// Section 5.
    pub asset_sale: Amount,
    pub construction: Amount,
    pub subsidies: Amount,
    pub energy: Amount,
    pub taxes: Amount,
    /// Section 2.
    pub abroad: Abroad,
    /// Section 1, rows 105, 106.
    pub leases: Leases,
    /// Section 7.
    pub materials_stock: (Amount, Amount),
    /// Section 8 by the row 1110…1300, 1400 (the capital investments in progress) and 1500.
    pub assets: BTreeMap<String, AssetMoves>,
    /// Section 9.1 by the row (2110…2300 and their details 2141…2324).
    pub capex_rows: BTreeMap<String, CapexMoves>,
    /// The elements of form 2 (2500 + 2520) for the reconciliation with гр. 6.
    pub elements_material_other: Amount,
    /// Line 2000 of form 2 and the income from the operating lease (713) of the year, for the
    /// reconciliation with гр. 2.
    pub net_revenue: Amount,
    pub lease_income: Amount,
    /// Remarks on the figures ([`SurveyNotice::Remark`]).
    pub notices: Vec<Notice>,
}

/// Computes the form for `year`.
pub fn compute(ctx: &ReadCtx<'_>, org: &Id, year: i32, inputs: Inputs) -> Result<Survey> {
    let f = form();
    let edition = f.edition_for(year)?.clone();
    let the_year = Year::new(year).map_err(|_| Error::field("year", "Рік"))?;
    let (from, to) = (the_year.first_day(), the_year.last_day());
    let mut card = ctx.catalog_item_of(Organization::CODE, org)?;
    with_activities_on(ctx, org, to, &mut card.data)?;
    let card = card.data_draft::<OrganizationData>().strict()?;
    let main_kved = (
        // saturate: without a main КВЕД on the card, the activity has no code (the survey asks to
        // fill it in)
        card.kved.unwrap_or_default(),
        // saturate: without a name of the main КВЕД on the card, the name is empty
        card.kved_name.unwrap_or_default(),
    );
    let mut s = Survey {
        year: the_year,
        deadline: f.deadline(ctx, &NormCalendar::load(ctx)?, the_year)?,
        title: f.title.clone(),
        number: f.number.clone(),
        edition,
        inputs,
        main_kved: main_kved.clone(),
        activities: BTreeMap::new(),
        workers: Workers::default(),
        wip: Default::default(),
        finished: Default::default(),
        goods: Default::default(),
        goods_bought: Amount::ZERO,
        products: BTreeMap::new(),
        unclassified: BTreeMap::new(),
        lease: Amount::ZERO,
        agency: Amount::ZERO,
        per_diem: Amount::ZERO,
        asset_sale: Amount::ZERO,
        construction: Amount::ZERO,
        subsidies: Amount::ZERO,
        energy: Amount::ZERO,
        taxes: Amount::ZERO,
        abroad: Abroad::default(),
        leases: Leases::default(),
        materials_stock: Default::default(),
        assets: BTreeMap::new(),
        capex_rows: BTreeMap::new(),
        elements_material_other: Amount::ZERO,
        net_revenue: Amount::ZERO,
        lease_income: Amount::ZERO,
        notices: Vec::new(),
    };
    if main_kved.0.is_empty() {
        s.notices.push(Notice::new(
            SurveyNotice::Remark,
            "У картці організації не вказано основний вид діяльності (КВЕД): показники без ознаки КВЕД не розподілено за видами діяльності",
        ));
    }
    let mut a = Attrs::default();
    let entries = ctx.gl_entries(&EntryQuery {
        org: Some(*org),
        from: Some(from),
        to: Some(to),
        ..Default::default()
    })?;
    let before = from
        .pred_opt()
        .ok_or_else(|| Error::internal(format!("немає дня перед {from}")))?;
    let form_year = assets::FormYear {
        before,
        to,
        entries: &entries,
    };
    let start_cards = cards_at_start(ctx, org, before, &entries)?;

    let social = ledger::ledger(ctx, &mut s, &mut a, &entries, &start_cards)?;
    let contributions = match ctx.port::<dyn Staffing>() {
        Some(p) => p.employer_contributions(ctx, org, from, to)?,
        None => Vec::new(),
    };
    social::social_by_activity(ctx, &mut s, &mut a, &social, &contributions)?;
    assets::stocks(ctx, org, &form_year, &mut s)?;
    assets::non_current_assets(ctx, org, &form_year, &mut s, &mut a)?;
    super::workers::workers(ctx, org, year, &mut s, &mut a)?;

    // Form № 2 of the year also counts the months before the start of the books; it is reconciled
    // for the months that the survey has.
    let frame = YearFrame::of(ctx, org, the_year)?;
    s.notices.extend(super::before_start::remarks(ctx, &frame)?);
    let from = from.max(frame.books_from());
    s.net_revenue = crate::queries::totals::net_revenue(ctx, org, from, to)?.amount();
    let policy = crate::model::policy::StatementsPolicy::of(&ctx.policy(org, to)?)?;
    for (e, _, v) in crate::queries::compute::expense_elements(ctx, org, from, to, &policy)? {
        if matches!(
            e,
            crate::model::edition::Element::Materials | crate::model::edition::Element::Other
        ) {
            s.elements_material_other += v;
        }
    }
    Ok(s)
}

/// The balances of the non-current asset cards at the start of the year.
fn cards_at_start(
    ctx: &ReadCtx<'_>,
    org: &Id,
    before: NaiveDate,
    entries: &[StoredGlEntry],
) -> Result<BTreeMap<String, Amount>> {
    let mut cards = assets::asset_balances(ctx, org, before)?;

    // The balances entered in the year (the first year in the program): the opening entries against
    // 00 are the balances at the start of the year.
    for e in entries {
        let g = &e.entry;
        if opening_side(g) == Some(OpeningSide::Debit)
            && starts_any(&g.dr, &["10", "11", "12"])
            && let Some(c) = &g.dr_sub[0]
        {
            *cards.entry(c.clone()).or_default() += g.amount;
        }
    }

    Ok(cards)
}

impl Survey {
    pub(super) fn activity(&mut self, kved: Option<(String, String)>) -> &mut Activity {
        // saturate: an entry without its КВЕД goes to the main activity of the organization
        let (code, name) = kved.unwrap_or_else(|| self.main_kved.clone());
        let a = self.activities.entry(code).or_default();
        if a.name.is_empty() {
            a.name = name;
        }
        a
    }
}

/// The КВЕД classes that have anything in section 3, the main class first.
pub fn ordered_kveds(s: &Survey) -> Vec<String> {
    let mut v: Vec<String> = s
        .activities
        .iter()
        .filter(|(_, a)| a.has_values())
        .map(|(k, _)| k.clone())
        .collect();
    let set: BTreeSet<String> = v.iter().cloned().collect();
    if !s.main_kved.0.is_empty() && !set.contains(&s.main_kved.0) {
        v.push(s.main_kved.0.clone());
    }
    v.sort_by_key(|k| (k != &s.main_kved.0, k.clone()));
    v
}

impl Activity {
    pub fn has_values(&self) -> bool {
        [
            self.revenue,
            self.own_use,
            self.own_invest,
            self.capex,
            self.materials,
            self.subcontract,
            self.depreciation,
            self.labor,
            self.social,
        ]
        .iter()
        .any(|v| !v.is_zero())
            || self.worker_days.values().any(|v| !v.is_zero())
    }
}
