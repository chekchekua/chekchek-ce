//! The port of the minimum tax liability (МПЗ, ст. 38-1 ПКУ) of a year: the plots it is computed
//! for, the taxes paid in the year that it is compared with, and the difference that increases the
//! annual tax of the payer.
//!
//! `mod-localtax` owns the land plots and provides the port. The returns that carry the difference
//! read it: the profit tax return (`mod-closing`, рядок 06.2 with the annexes МПЗ and МПЗ-З,
//! п. 141.9 ПКУ) and the return of the single tax (`mod-fop`, its annex «Розрахунок загального
//! мінімального податкового зобов'язання», ст. 297-1 ПКУ). Without a provider the application keeps
//! no land plots and the liability is absent.
//!
//! The two articles differ in what counts as paid, so the port gives every tax on its own line with
//! the full amount and the counted one, and does not leave the rule to the reader:
//!
//! | Tax | General system (пп. 141.9.2, 141.9.3) | Single tax (п. 297-1.2 – 297-1.5) |
//! |---|---|---|
//! | the payer's own tax of the return | in full, or by the share below 75 % | the same |
//! | the tax of the other system | only in the year of a change of the system | the same |
//! | the land tax | in full | only in the year of a change from the general system |
//! | the military levy of the payer | none | in full (пп. 1.14 п. 16-1 підрозд. 10 розд. XX) |
//! | ПДФО and the levy of the staff | in full, or by the share below 75 % | the same; group 2 in full |
//! | ПДФО and the levy of the leases of land | in full | in full |
//! | the rent for water | in full, or by the share below 75 % | the same; group 2 in full |
//! | 20 % of the rent for land | in full | in full |

use kernel::{Amount, Exact, Id, Percent, Year};

use crate::accounting::tax_profile::TaxSystem;
use crate::error::Result;
use crate::notice::Notice;
use crate::posting::{BoundedReads, PostingReads};
use crate::typed::FieldEnum;

/// How the payer holds a plot (графи 4–7 додатка МПЗ-З: «власна», «орендована»).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlotTenure {
    /// Owned, or in permanent use.
    #[value(code = "OWNED", label = "Власна")]
    Owned,
    /// Leased, subleased or held under an emphyteusis.
    #[value(code = "LEASED", label = "Орендована")]
    Leased,
}

/// The normative valuation the liability of a plot is computed from (ст. 38-1 ПКУ).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotValuation {
    /// НГОд, the valuation of the whole plot, indexed (пп. 38-1.1.1).
    Plot(Amount),
    /// НГО of a hectare of arable land of the region, when the plot is not valued (пп. 38-1.1.2).
    RegionalArable(Exact),
}

/// The floor of п. 74 підрозд. 10 розд. XX ПКУ for a plot whose formula gives less per hectare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MinimumTaxFloor {
    /// Whether arable land is at least a half of the plot: the higher floor (графа 16), otherwise
    /// the lower one (графа 17).
    pub arable: bool,
    /// The floor for the area and the months.
    pub amount: Amount,
}

/// The minimum tax liability of one agricultural plot for a year.
#[derive(Debug, Clone, PartialEq)]
pub struct MinimumTaxPlot {
    pub name: String,
    /// The cadastral number; empty if the card has none.
    pub cadastral: String,
    pub tenure: PlotTenure,
    /// S, hectares.
    pub area_ha: Exact,
    /// The arable part of the area, hectares.
    pub arable_ha: Exact,
    pub valuation: PlotValuation,
    /// К of the year.
    pub coefficient: Exact,
    /// М, the calendar months of the year the plot was held (п. 38-1.4).
    pub months: u32,
    /// The liability by the formula of ст. 38-1.
    pub by_formula: Amount,
    /// `None`: the formula gives no less than the floor, or the floor does not apply to the plot.
    pub floor: Option<MinimumTaxFloor>,
    /// The liability of the plot: the larger of the formula and the floor.
    pub liability: Amount,
}

/// A tax or an expense that the total liability is compared with.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PaidTax {
    #[value(code = "PROFIT_TAX", label = "Податок на прибуток")]
    ProfitTax,
    #[value(code = "SINGLE_TAX", label = "Єдиний податок")]
    SingleTax,
    /// ПДФО of an entrepreneur on the income from the entrepreneur's own agricultural products.
    #[value(
        code = "OWN_INCOME_TAX",
        label = "ПДФО з доходу від власної сільськогосподарської продукції"
    )]
    OwnIncomeTax,
    /// The military levy of the payer: of a payer of the single tax, and of an entrepreneur on the
    /// income from the entrepreneur's own agricultural products.
    #[value(code = "OWN_MILITARY_LEVY", label = "Військовий збір платника")]
    OwnMilitaryLevy,
    /// ПДФО of the persons in labour and civil law relations with the payer, without the purchases
    /// of goods from natural persons.
    #[value(
        code = "STAFF_INCOME_TAX",
        label = "ПДФО з доходів працівників і за цивільно-правовими договорами"
    )]
    StaffIncomeTax,
    /// The military levy of the same persons.
    #[value(
        code = "STAFF_MILITARY_LEVY",
        label = "Військовий збір з доходів працівників і за цивільно-правовими договорами"
    )]
    StaffMilitaryLevy,
    /// ПДФО of natural persons under the leases of agricultural land.
    #[value(
        code = "LAND_LEASE_INCOME_TAX",
        label = "ПДФО з орендної плати фізичним особам за землю"
    )]
    LandLeaseIncomeTax,
    /// The military levy under the same leases.
    #[value(
        code = "LAND_LEASE_MILITARY_LEVY",
        label = "Військовий збір з орендної плати фізичним особам за землю"
    )]
    LandLeaseMilitaryLevy,
    /// The land tax of agricultural land.
    #[value(
        code = "LAND_TAX",
        label = "Земельний податок за сільськогосподарські угіддя"
    )]
    LandTax,
    /// The rent for the special use of water.
    #[value(
        code = "WATER_RENT",
        label = "Рентна плата за спеціальне використання води"
    )]
    WaterRent,
    /// 20 % of the rent paid for agricultural land to legal entities, the state and communities.
    #[value(
        code = "LAND_RENT",
        label = "20 % орендної плати за землю юридичним особам, державі й громадам"
    )]
    LandRent,
}

/// What was paid of one tax during the year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaidTaxLine {
    pub tax: PaidTax,
    /// The whole amount paid during the year, without the overpayments and without the positive
    /// difference of the previous year.
    pub paid: Amount,
    /// The part of it that reduces the liability: in proportion to the share of agricultural
    /// production where the law says so.
    pub counted: Amount,
}

/// The minimum tax liability of an organization for a year.
#[derive(Debug, Clone, PartialEq)]
pub struct MinimumTaxYear {
    /// The tax system on the last day of the year: its return carries the annex.
    pub system: TaxSystem,
    /// The share of agricultural production of the year (пп. 14.1.262 ПКУ); `None` if the
    /// accountant has not entered it (an entrepreneur and a payer of group 1, 2 or 4 need none).
    pub share: Option<Percent>,
    pub plots: Vec<MinimumTaxPlot>,
    /// The total liability: the sum of the plots.
    pub total: Amount,
    /// The taxes of the year in the order of [`PaidTax`]; a tax that was not paid has no line.
    pub paid: Vec<PaidTaxLine>,
    /// The total liability less what is counted as paid; negative when more was paid. `None` when
    /// the calculation of the year is not posted: the return then has no difference, and `notices`
    /// say why.
    pub difference: Option<Amount>,
    /// Why the calculation is not complete; the return or the closing step that reads it shows them.
    pub notices: Vec<Notice>,
}

impl MinimumTaxYear {
    /// The counted amount of the listed taxes together (a line of an annex).
    pub fn counted(&self, taxes: &[PaidTax]) -> Amount {
        self.paid
            .iter()
            .filter(|line| taxes.contains(&line.tax))
            .fold(Amount::ZERO, |sum, line| sum + line.counted)
    }

    /// Everything counted as paid.
    pub fn counted_total(&self) -> Amount {
        self.paid
            .iter()
            .fold(Amount::ZERO, |sum, line| sum + line.counted)
    }

    /// The part that increases the tax of the return: the positive difference (пп. 141.9.5,
    /// п. 297-1.7 ПКУ). `None` when the difference is unknown.
    pub fn increase(&self) -> Option<Amount> {
        self.difference.map(|d| d.max_of(Amount::ZERO))
    }
}

/// The minimum tax liability of an organization.
#[engine_macros::scoped]
pub trait MinimumTaxLiability: Send + Sync {
    /// The liability of `org` for `year`; `None` when the organization held no agricultural plot
    /// in the year, or the year is before 2022 (п. 64 підрозд. 10 розд. XX ПКУ).
    fn year(&self, ctx: &dyn PostingReads, org: &Id, year: Year) -> Result<Option<MinimumTaxYear>>;

    /// The increase of the tax by the posted calculation of the year, for a form that recalculates
    /// while it is edited ([`MinimumTaxYear::increase`] of the same calculation). `None` when no
    /// calculation is posted: the return then has no difference.
    fn posted_increase(
        &self,
        ctx: &dyn BoundedReads,
        org: &Id,
        year: Year,
    ) -> Result<Option<Amount>>;
}
