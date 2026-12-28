//! Rules of the deductions from wages: the priority groups, the limits in force and the amount
//! withheld for each claim (ст. 127, 128 КЗпП; ст. 70 Закону № 1404-VIII).
//!
//! Every rule has one implementation that builds its trace (`*_t`,
//! `module_sdk_ledger::kernel::trace::Calc`); the plain function calls it with recording off.

mod net;

use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::kernel::trace::{Calc, Reason, Source, Unit, Val, Value};
use module_sdk_ledger::kernel::{KernelError, Share};
use module_sdk_ledger::prelude::*;

use crate::domain::count::Tally;
use crate::payroll::domain::rules::taxes::non_negative_t;

/// Reason codes of the deductions (`payroll.deduction_base`, `payroll.alimony`,
/// `payroll.deduction_limits`, `payroll.union_dues`). They sit next to the rules that give them, so
/// that the calculation and the registration ([`crate::payroll::explain::deductions`]) do not drift
/// apart.
pub mod deduction_reasons {
    /// The alimony base: the income listed in Перелік № 146 minus the taxes attributable to it.
    pub const ALIMONY_BASE_SHARE_OF_TAXES: &str = "ALIMONY_BASE_SHARE_OF_TAXES";
    /// The alimony is not less than the guaranteed minimum for the children (ч. 2 ст. 182 СК).
    pub const ALIMONY_MIN_GUARANTEED: &str = "ALIMONY_MIN_GUARANTEED";
    /// The share is above the guaranteed minimum.
    pub const ALIMONY_ABOVE_MINIMUM: &str = "ALIMONY_ABOVE_MINIMUM";
    /// The fixed sum or the guaranteed minimum for the calendar days the order is in
    /// force in the month.
    pub const ALIMONY_PART_MONTH: &str = "ALIMONY_PART_MONTH";
    /// A fixed sum of alimony (ст. 184 СК).
    pub const ALIMONY_FIXED_SUM: &str = "ALIMONY_FIXED_SUM";
    /// The percentage of the trade union dues from the policy (no percentage in the statement).
    pub const UNION_DUES_BY_POLICY: &str = "UNION_DUES_BY_POLICY";
    /// A writ of the other kinds: at most 20 % (абз. 3 ч. 2 ст. 70 Закону № 1404-VIII), for each
    /// writ or for all of them together, [`super::WRITS_LIMIT`].
    pub const DEDUCTION_LIMIT_WRIT: &str = "DEDUCTION_LIMIT_WRIT";
    /// A writ for compensation of damage to health: at most 50 % (абз. 2 ч. 2 ст. 70), for each
    /// writ or for all of them together, [`super::WRITS_LIMIT`].
    pub const DEDUCTION_LIMIT_DAMAGE: &str = "DEDUCTION_LIMIT_DAMAGE";
    /// The writs of one queue share what the limits left them ([`super::WRITS_LIMIT`]): (а) the
    /// general limit of 50 % / 70 % is split in proportion to the amounts of the writs, each within
    /// its own 20 %; (б) one 20 % in proportion to the claims; (в) one 20 % in the order of the
    /// documents.
    pub const DEDUCTION_SHARED_LIMIT: &str = "DEDUCTION_SHARED_LIMIT";
    /// The orders of the employer: what the writs and the orders before them left of the general
    /// 20 % of each payment (ч. 1 ст. 128 КЗпП).
    pub const DEDUCTION_LIMIT_ORDERS: &str = "DEDUCTION_LIMIT_ORDERS";
    /// All the writs and orders together: not more than 50 % (ч. 3 ст. 70; ч. 2 ст. 128 КЗпП).
    pub const DEDUCTION_LIMIT_WRITS_TOTAL: &str = "DEDUCTION_LIMIT_WRITS_TOTAL";
    /// With alimony for children all together: not more than 70 % (ч. 3 ст. 70; ч. 3 ст. 128
    /// КЗпП).
    pub const DEDUCTION_LIMIT_ALIMONY: &str = "DEDUCTION_LIMIT_ALIMONY";
    /// A voluntary deduction by the statement of the employee: not limited.
    pub const DEDUCTION_VOLUNTARY: &str = "DEDUCTION_VOLUNTARY";
    /// What was not withheld is carried to the next month.
    pub const DEDUCTION_CARRIED: &str = "DEDUCTION_CARRIED";
    /// The monthly part of a debt is not more than what is left of it.
    pub const DEDUCTION_DEBT_REMAINDER: &str = "DEDUCTION_DEBT_REMAINDER";
    /// The separate payments of the month (the vacation pay paid before the vacation) already
    /// withheld part of the month's amount, so the monthly payroll withholds the rest (ст. 69 ч. 1
    /// Закону № 1404-VIII).
    pub const DEDUCTION_INTERIM_WITHHELD: &str = "DEDUCTION_INTERIM_WITHHELD";
    /// The limits of the monthly payroll apply to the wages it pays itself: the month's net minus
    /// the net of the first-half salary and of the month's separate payments (ст. 70 ч. 3 Закону
    /// № 1404-VIII, ст. 128 ч. 1 КЗпП: «під час кожної виплати»).
    pub const DEDUCTION_BASE_OF_PAYMENT: &str = "DEDUCTION_BASE_OF_PAYMENT";
    /// The severance, the maternity benefit and the other income of ст. 73 Закону № 1404-VIII are
    /// left out of the base, with the taxes attributable to them.
    pub const DEDUCTION_PROTECTED_INCOME: &str = "DEDUCTION_PROTECTED_INCOME";
    /// Wages of the month paid before the payroll without a separate accrual (an advance entered by
    /// hand) are left out of its base: the payroll does not pay them again.
    pub const DEDUCTION_PAID_AHEAD: &str = "DEDUCTION_PAID_AHEAD";
    /// An order on damage compensation is not executed yet: it is executed no earlier than the
    /// number of days set by the norm after the employee is notified (ч. 2 ст. 136 КЗпП,
    /// `payroll.damage_notice_days`).
    pub const DEDUCTION_DAMAGE_NOTICE: &str = "DEDUCTION_DAMAGE_NOTICE";
    /// A deduction set as a share or a percentage of the earnings takes only the earnings for the
    /// time from the «Утримувати з» date of its document (that is what the field means; СК ст. 191
    /// ч. 1, ст. 195 ч. 1; КЗпП ст. 127 ч. 1): the salary for the days worked from that date, an
    /// accrual with its own period for its days from that date, and a one-off accrual by the date
    /// it is accrued on (`calc::deductions::from_date`).
    pub const DEDUCTION_BASE_FROM_START: &str = "DEDUCTION_BASE_FROM_START";
}

pub use net::*;

use deduction_reasons as r;

/// Group of a deduction for the order and limits (ст. 128 КЗпП; ст. 70 Закону № 1404-VIII).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeductionGroup {
    /// Current alimony.
    Alimony,
    /// Arrears of alimony.
    AlimonyDebt,
    /// Compensation of damage to health or life (limit 50 %, for each writ or for all together,
    /// [`WRITS_LIMIT`]).
    Damage,
    /// Other writs of execution (limit 20 %, for each writ or for all together, [`WRITS_LIMIT`]).
    Writ,
    /// Deductions by the employer's order (ст. 127 КЗпП): what the writs left of the general 20 %
    /// of each payment (ст. 128 ч. 1).
    Article127,
    /// Voluntary deductions (trade union dues, loans, other): no limit.
    Voluntary,
}

impl DeductionGroup {
    /// Whether the deductions of the group are not taken from the income of ст. 73 Закону
    /// № 1404-VIII (ст. 129 КЗпП). The current alimony has its own base (Перелік № 146), the
    /// arrears are not taken from a part of that income only
    /// ([`crate::payroll::calc::deductions::protected::Protected::spared_by`]); a voluntary
    /// deduction is the choice of the employee.
    pub fn spares_protected_income(self) -> bool {
        match self {
            DeductionGroup::Damage | DeductionGroup::Writ | DeductionGroup::Article127 => true,
            DeductionGroup::Alimony | DeductionGroup::AlimonyDebt | DeductionGroup::Voluntary => {
                false
            }
        }
    }
}

/// When one employee has several writs of execution of one kind, does the limit of ст. 70 ч. 2
/// Закону № 1404-VIII (20 % «за іншими видами стягнень», 50 % for damage to health) apply to each
/// writ or to all of them together, and how does the employer split it? No norm addressed to the
/// employer settles it: КЗпП ст. 128 ч. 1 («загальний розмір усіх відрахувань»: 20 %, in the cases
/// provided by law 50 %) and ч. 2 (with several writs, the employee keeps 50 % of the wages); Закон
/// № 1404-VIII ст. 70 ч. 3 (all deductions 50 %, «у тому числі у разі відрахування за кількома
/// виконавчими документами»); ст. 46 ч. 2 (the proportional split within a queue) is a rule for the
/// executor. The question is open, and variant (а) is in force for now (a provisional decision); to
/// change the method, change only [`WRITS_LIMIT`]. An example: net 15 400,00, two writs of
/// 5 000,00: (а) 3 080,00 + 3 080,00, to pay 9 240,00; (б) 1 540,00 + 1 540,00, to pay 12 320,00;
/// (в) 3 080,00 + 0,00.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WritsLimit {
    /// (а) each writ takes its amount due, at most its own 20 % (50 % for damage to health), and
    /// all deductions together take at most 50 % (70 % with alimony for children). When the writs
    /// of a queue together exceed what the general limit leaves them, it is split in proportion to
    /// their amounts (each already within its own 20 %), with the rounding kopecks going to the
    /// largest remainders, the first of equal ones (`Calc::allocate`).
    EachWrit,
    /// (б) one 20 % (50 %) for all the writs of the kind together, split in proportion to the
    /// claims.
    SharedInProportion,
    /// (в) one 20 % (50 %) for all the writs of the kind together, in the order of the documents:
    /// the next one gets what the earlier ones left.
    SharedInOrder,
}

/// TEMPORARY: variant (а) while the question is open.
pub const WRITS_LIMIT: WritsLimit = WritsLimit::EachWrit;

/// The base of the limits of the monthly payroll when a separate payment of the month (the vacation
/// pay paid before the vacation, the payments on dismissal, the compensation for a vacation) was
/// made with its own deductions. Закон № 1404-VIII ст. 70 ч. 3: «Загальний розмір усіх відрахувань
/// під час кожної виплати заробітної плати та інших доходів боржника не може перевищувати 50
/// відсотків заробітної плати, що має бути виплачена працівнику» (70 % with alimony for minor
/// children); КЗпП ст. 128 ч. 1: «При кожній виплаті заробітної плати … заробітної плати, яка
/// належить до виплати працівникові». An example: the month's net is 16 730,00, including the
/// vacation pay of 6 930,00 paid 16.10 with alimony 1 732,50; the payroll pays 9 800,00. With
/// alimony 1/4 and arrears 5 000,00: (а) 70 % × 9 800,00 = 6 860,00: 2 450,00 + 4 410,00, to pay
/// 2 940,00, with 590,00 carried to the next month; (б) 70 % × 16 730,00 − 1 732,50 = 9 978,50:
/// 2 450,00 + 5 000,00 = 7 450,00 (76,02 % of the payment), to pay 2 350,00.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayrollLimitBase {
    /// (а) the after-tax wages that the payroll pays itself: the month's net minus the net of the
    /// first-half salary and of the month's separate payments (the first half is a separate payment
    /// of wages). The claims of the payroll are what remains of the month's amounts after what
    /// those payments withheld.
    OwnPayment,
    /// (б) the net of the whole month: the month's amounts within the limits of the month's net,
    /// then less what the separate payments withheld (the program worked so till 27.11.2026).
    Month,
}

/// Variant (а), because the norm says so directly. This is the only place to change.
pub const PAYROLL_LIMIT_BASE: PayrollLimitBase = PayrollLimitBase::OwnPayment;

/// Which payments of wages, besides the monthly payroll, withhold under the writs. КЗпП ст. 115
/// ч. 1, 3: wages are paid at least twice a month, and «заробітна плата за першу половину місяця»
/// is a payment of wages with its own due date; Закон № 1404-VIII ст. 69 ч. 1: the deductions are
/// made and transferred «у строк, встановлений для здійснення зазначених виплат боржнику»; ст. 70
/// ч. 3, КЗпП ст. 128 ч. 1: the limits apply «під час кожної виплати заробітної плати», to the
/// wages «що має бути виплачена» in it. An example: salary 20 000,00, October 2026 (11 of 22
/// working days in the first half), alimony 1/4 and arrears 10 000,00: (а) on 15.10, 70 % ×
/// 7 700,00 = 5 390,00 (1 925,00 + 3 465,00); in the payroll, 70 % × 7 700,00 = 5 390,00 (1
/// 925,00 + 3 465,00), and 3 070,00 of the arrears wait for November; (б) nothing on 15.10, and 3 850,00 +
/// 1 540,00 in the payroll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaymentDeductions {
    /// (а) every payment of wages withholds within its own net, the accrual of the first half of
    /// the month included, like the separate payments. Writs set as a share or a percentage of the
    /// income are taken from the income of that payment; writs set as a sum (alimony as a fixed
    /// sum, a fixed monthly part of a debt, the whole debt) take what is still due for the month
    /// after the payments before it. The law does not say how to split a sum between the payments
    /// of a month **(unverified)**: the earlier payment takes what its limits allow, so the month
    /// never gets less than the law permits.
    EveryPayment,
    /// The intermediate variant: the first half and the separate payments withhold only the writs
    /// set as a share or a percentage; the sums are withheld once a month, in the payroll.
    SharesEveryPayment,
    /// (б) the first half withholds nothing; the separate payments withhold the writs set as a
    /// share or a percentage; the sums are withheld once a month.
    NotFromFirstHalf,
}

impl PaymentDeductions {
    /// Whether the accrual of the first half of the month withholds under the writs.
    pub fn from_first_half(self) -> bool {
        matches!(self, Self::EveryPayment | Self::SharesEveryPayment)
    }

    /// Whether a writ as a sum is withheld at each payment (what is still due for the month), not
    /// once a month in the payroll.
    pub fn sums_each_payment(self) -> bool {
        self == Self::EveryPayment
    }
}

/// Variant (а). The split of the sums between the payments of a month is **(unverified)**: the law
/// does not set it. This is the only place to change.
pub const PAYMENT_DEDUCTIONS: PaymentDeductions = PaymentDeductions::EveryPayment;

/// A deduction requested for the month.
#[derive(Debug, Clone, PartialEq)]
pub struct DeductionClaim {
    pub group: DeductionGroup,
    /// The amount due for the month (alimony is already raised to the guaranteed minimum).
    pub due: Amount,
}

/// Limits on deductions from wages as shares of the net, in force on the date of the payroll. They
/// are the `deduction_limit_*` norms of the legislation
/// ([`crate::payroll::model::rates::deduction_limits`]), so that a change of the law takes effect
/// from its date (Конституція ст. 58 ч. 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeductionLimits {
    /// `payroll.deduction_limit_general` (20 %): «загальний розмір усіх відрахувань» at each
    /// payment (ст. 128 ч. 1 КЗпП), also applied to a writ of the other kinds ([`WRITS_LIMIT`]):
    /// ст. 70 ч. 2 Закону № 1404-VIII («за іншими видами стягнень») sets the same 20 % and has no
    /// separate parameter **(unverified)**. The accepted method: the orders of the employer and the
    /// writs share this one 20 %, the writs first, because their requirements are binding (ст. 18
    /// ч. 4 Закону № 1404-VIII), while the employer «вправі» withhold by an order (ст. 127 ч. 2
    /// КЗпП). An order takes only what the writs, the damages and the orders before it left of the
    /// 20 %, and nothing if they took more (several writs take up to 50 %). Alimony for minor
    /// children is not counted in the 20 % (ч. 3 ст. 128 КЗпП: the limits of ч. 1–2 «не
    /// поширюються» on it, **unverified**).
    pub general: Share,
    /// `payroll.deduction_limit_writs_total` (50 %): all writs and orders together (ст. 128 ч. 1–2 КЗпП,
    /// ст. 70 ч. 3 Закону № 1404-VIII).
    pub writs_total: Share,
    /// `payroll.deduction_limit_alimony` (70 %): the ceiling with alimony for minor children (ст. 128
    /// ч. 3 КЗпП, ст. 70 ч. 3 Закону № 1404-VIII).
    pub alimony: Share,
    /// `payroll.deduction_limit_damage` (50 %): each writ for compensation of damage caused by an
    /// injury, other harm to health or death (абз. 2 ч. 2 ст. 70 Закону № 1404-VIII). A separate
    /// dated norm, not the 50 % limit of all the writs.
    pub damage: Share,
}

/// What the claims earlier in the order took ([`limit_deductions`]): the total of all the limited
/// ones, and the total of the writs, damages and orders (all but the alimony). The second is what
/// an order of the employer finds already taken from the general 20 %, and what counts against the
/// 50 % of all the writs.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Used {
    pub all: Amount,
    pub writs: Amount,
}

/// What can be withheld: the amount withheld for each claim (same order) and the cut.
#[derive(Debug, Clone, PartialEq)]
pub struct DeductionResult {
    pub withheld: Vec<Amount>,
    /// The ceiling of all limited deductions: [`DeductionLimits::alimony`] of the net with
    /// alimony for children, otherwise [`DeductionLimits::writs_total`].
    pub ceiling: Amount,
    /// [`DeductionResult::ceiling`] as a share of the net.
    pub ceiling_rate: Exact,
    /// What the claims before each claim took (same order), used as the operands of its trace. All
    /// members of a [`Shared`] group have the same value: what the claims before the group took.
    pub used: Vec<Used>,
    /// The group of writs of one queue that shared a limit with this claim (same order).
    pub shared: Vec<Option<Shared>>,
    /// The limit that cut each claim (same order): the last `DEDUCTION_LIMIT_*` or
    /// `DEDUCTION_SHARED_LIMIT` reason in the calculation of [`withheld_t`]. The trace of the
    /// withheld amount has the same reason, so the note of the row names the same limit as the
    /// card. `None` if the claim was not cut.
    pub limited_by: Vec<Option<Reason>>,
}

/// Picks, from the reasons of a claim's calculation, the reason of the limit that cut it: the last
/// one, since each later limit is tighter.
fn limit_reason_of(reasons: &[Reason]) -> Option<Reason> {
    reasons
        .iter()
        .rev()
        .find(|r| r.code().starts_with("DEDUCTION_LIMIT_") || r.code() == r::DEDUCTION_SHARED_LIMIT)
        .cloned()
}

/// The writs of one queue sharing a limit ([`WRITS_LIMIT`]): the claims of the group
/// (the indices of the claims, in the order of the documents) and the limit they shared.
#[derive(Debug, Clone, PartialEq)]
pub struct Shared {
    pub members: Vec<usize>,
    /// What the limits left for the group: less than the claims together.
    pub pool: Amount,
}

/// Whether the claims of a group are taken together ([`WRITS_LIMIT`]): true for the writs of the
/// other kinds and the writs on damage to health (ст. 70 ч. 2 Закону № 1404-VIII: «за виконавчими
/// документами … — 20 (50) відсотків»). The alimony keeps its order (the current one first, then
/// the arrears), and the orders of the employer are taken in the order of the documents within
/// their 20 %.
pub fn shares_limit(group: DeductionGroup) -> bool {
    matches!(group, DeductionGroup::Writ | DeductionGroup::Damage)
}

/// Whether the deductions of an employee include alimony: the ceiling is then
/// [`DeductionLimits::alimony`].
pub fn has_alimony(claims: &[DeductionClaim]) -> bool {
    claims.iter().any(|c| {
        matches!(
            c.group,
            DeductionGroup::Alimony | DeductionGroup::AlimonyDebt
        )
    })
}

/// Applies the limits to deductions from wages. Of the net (after PDFO and military levy), current
/// alimony, its arrears, writs and deductions by order together take at most 70 % when there is
/// alimony (ст. 70 ч. 3 Закону № 1404-VIII, ст. 128 ч. 3 КЗпП), otherwise 50 %. Current alimony
/// comes first, then the arrears; each other writ takes ≤ 20 % of the net (50 % for damage to
/// health), and all writs and orders together ≤ 50 %; all deductions by the employer's orders
/// together take ≤ 20 % of each payment (ст. 128 ч. 1 КЗпП: «загальний розмір усіх відрахувань»).
/// Voluntary deductions are not limited. The shares come from `limits`, and [`withheld_t`] computes
/// the amount of each claim.
pub fn limit_deductions(
    net: Amount,
    claims: &[DeductionClaim],
    limits: &DeductionLimits,
) -> DeductionResult {
    limit_deductions_as(net, claims, limits, WRITS_LIMIT)
}

/// [`limit_deductions`] when `net` has an income only the alimony is taken from: the limits of the
/// writs and of the orders of the employer are shares of `levied`, the net without that income.
pub fn limit_deductions_levied(
    net: Amount,
    levied: Amount,
    claims: &[DeductionClaim],
    limits: &DeductionLimits,
) -> DeductionResult {
    limit_within(net, levied, claims, limits, WRITS_LIMIT)
}

/// [`limit_deductions`] with a given variant of [`WritsLimit`] (used by the tests of every
/// variant).
pub fn limit_deductions_as(
    net: Amount,
    claims: &[DeductionClaim],
    limits: &DeductionLimits,
    variant: WritsLimit,
) -> DeductionResult {
    limit_within(net, net, claims, limits, variant)
}

/// `levied`: the net the limits of the writs and of the orders are shares of.
fn limit_within(
    net: Amount,
    levied: Amount,
    claims: &[DeductionClaim],
    limits: &DeductionLimits,
    variant: WritsLimit,
) -> DeductionResult {
    let alimony = has_alimony(claims);
    let ceiling_rate = if alimony {
        limits.alimony.value()
    } else {
        limits.writs_total.value()
    };
    let mut c = Calc::off();
    let mut lim = LimitVals::input(&mut c, limits, alimony);
    lim.levied = Some(c.amount("levied", levied, Source::Input));
    let net_v = c.amount("net", net, Source::Input);
    let mut withheld = vec![Amount::ZERO; claims.len()];
    let mut used_before = vec![Used::default(); claims.len()];
    let mut shared = vec![None; claims.len()];
    let mut limited_by = vec![None; claims.len()];
    let mut order: Vec<usize> = (0..claims.len()).collect();
    order.sort_by_key(|i| claims[*i].group);
    let mut used = Used::default();
    let mut k = 0;
    while k < order.len() {
        let group = claims[order[k]].group;
        let members: Vec<usize> = order[k..]
            .iter()
            .take_while(|i| claims[**i].group == group)
            .copied()
            .collect();
        k += members.len();
        // The writs of one queue are taken together; the other claims one after another.
        let batches: Vec<Vec<usize>> = if shares_limit(group) && members.len() > 1 {
            vec![members]
        } else {
            members.into_iter().map(|i| vec![i]).collect()
        };
        for batch in batches {
            let dues: Vec<Val> = batch
                .iter()
                .map(|i| c.amount("claim", claims[*i].due, Source::Input))
                .collect();
            let u = UsedVals::input(&mut c, &used);
            let mut took = Amount::ZERO;
            for (pos, i) in batch.iter().enumerate() {
                let group_claims = (batch.len() > 1).then_some(GroupClaims {
                    claims: &dues,
                    index: pos,
                    variant,
                });
                // Each claim is recorded separately, so that its reasons say which limit cut it.
                let mut rc = Calc::on();
                let take_v = withheld_t(
                    &mut rc,
                    &net_v,
                    &dues[pos],
                    group,
                    &lim,
                    &u,
                    group_claims.as_ref(),
                );
                let take = take_v.amount();
                limited_by[*i] = rc
                    .finish("payroll.deduction_limits", &take_v)
                    .and_then(|t| limit_reason_of(t.reasons()));
                used_before[*i] = used;
                withheld[*i] = take;
                took += take;
            }
            if batch.len() > 1 {
                let total = unshared_total(levied, claims, &batch, group, limits, variant);
                if took < total {
                    for i in &batch {
                        shared[*i] = Some(Shared {
                            members: batch.clone(),
                            pool: took,
                        });
                    }
                }
            }
            if group != DeductionGroup::Voluntary {
                used.all += took;
                if !matches!(group, DeductionGroup::Alimony | DeductionGroup::AlimonyDebt) {
                    used.writs += took;
                }
            }
        }
    }
    let net = if net.is_positive() { net } else { Amount::ZERO };
    DeductionResult {
        withheld,
        ceiling: net.mul_dec(ceiling_rate),
        ceiling_rate: Exact::new(ceiling_rate),
        used: used_before,
        shared,
        limited_by,
    }
}

fn unshared_total(
    net: Amount,
    claims: &[DeductionClaim],
    batch: &[usize],
    group: DeductionGroup,
    limits: &DeductionLimits,
    variant: WritsLimit,
) -> Amount {
    // What the writs would take without sharing: under (а) each within its own limit,
    // under (б) and (в) the claims.
    let own_cap = match variant {
        WritsLimit::EachWrit => Some(net.max_of(Amount::ZERO).mul_dec(
            if group == DeductionGroup::Damage {
                limits.damage.value()
            } else {
                limits.general.value()
            },
        )),
        WritsLimit::SharedInProportion | WritsLimit::SharedInOrder => None,
    };
    batch
        .iter()
        .map(|i| {
            let due = claims[*i].due.max_of(Amount::ZERO);
            // saturate: an optional value that was not entered means none (0 / empty),
            // as the form shows it
            own_cap.map_or(due, |cap| due.min_of(cap))
        })
        .sum()
}

/// The limits as values of a calculation: the shares of the net (the parameters with their sources)
/// and the employee's ceiling, which is `alimony` when there is alimony and `writs_total`
/// otherwise.
#[derive(Debug, Clone)]
pub struct LimitVals {
    pub general: Val,
    pub writs_total: Val,
    pub damage: Val,
    pub ceiling: Val,
    /// Whether the ceiling is the one with alimony.
    pub alimony: bool,
    /// The net without the income no deduction is taken from (ст. 73 Закону № 1404-VIII), when the
    /// net of the ceiling has a part of it: the limits of the writs and of the orders are shares of
    /// this one.
    pub levied: Option<Val>,
}

impl LimitVals {
    /// The limits without sources (the plain calculation).
    pub fn input(c: &mut Calc, limits: &DeductionLimits, alimony: bool) -> Self {
        LimitVals {
            general: c.rate("generalLimit", limits.general.value(), Source::Input),
            writs_total: c.rate("writsLimit", limits.writs_total.value(), Source::Input),
            damage: c.rate("damageLimit", limits.damage.value(), Source::Input),
            ceiling: if alimony {
                c.rate("alimonyLimit", limits.alimony.value(), Source::Input)
            } else {
                c.rate("writsLimit", limits.writs_total.value(), Source::Input)
            },
            alimony,
            levied: None,
        }
    }
}

/// [`Used`] as operands of a calculation.
#[derive(Debug, Clone)]
pub struct UsedVals {
    pub all: Val,
    pub writs: Val,
}

impl UsedVals {
    /// The amounts without sources (the plain calculation).
    pub fn input(c: &mut Calc, used: &Used) -> Self {
        UsedVals {
            all: c.amount("usedBefore", used.all, Source::Input),
            writs: c.amount("usedByWrits", used.writs, Source::Input),
        }
    }
}

/// `round2(net × share)`, a limit as a share of the net (`Amount::mul_dec`).
fn share_of(c: &mut Calc, net: &Val, share: &Val) -> Val {
    let v = c.mul(net, share);
    c.money(&v)
}

/// The claims of the writs of one queue taken together ([`shares_limit`]): the claim of each
/// document, in document order. `index` is the one being calculated, and `variant` is how they
/// share the limits ([`WRITS_LIMIT`]).
#[derive(Debug, Clone, Copy)]
pub struct GroupClaims<'a> {
    pub claims: &'a [Val],
    pub index: usize,
    pub variant: WritsLimit,
}

/// `cap − used`; `cap` itself when nothing was used.
fn left_of(c: &mut Calc, cap: Val, used: &Val) -> Val {
    c.sub_nonzero(&cap, used)
}

/// `min(v, cap)` with the reason of the limit; adds a node only when the limit cuts the value.
fn cut(c: &mut Calc, v: Val, cap: &Val, reason: impl FnOnce() -> Reason) -> Val {
    if cap.decimal() < v.decimal() {
        let m = c.min(&v, cap);
        c.because(m, reason)
    } else {
        v
    }
}

/// The amount withheld for one claim (rule `payroll.deduction_limits`), given what the claims
/// before it in the order took. A voluntary deduction takes the claim itself. Alimony takes at most
/// what is left of the ceiling. A writ on damage to health takes at most its 50 %, another writ at
/// most 20 %, and an order of the employer at most what the writs, the damages and the orders
/// before it left of the general 20 %; each of these three is also limited to what the writs before
/// it left of the 50 % and to what is left of the ceiling. The result is never below zero, and a
/// non-positive net withholds nothing that is limited.
///
/// The writs of one queue (`group_claims`, [`WritsLimit`]):
/// * (а) each claim is cut to its own 20 % (50 % for damage to health); the general limits cut the
///   sum of these amounts, and what they leave is split in proportion to the amounts;
/// * (б) the limits cut the claims of all the writs together, and what they leave is split in
///   proportion to the claims;
/// * (в) the limits cut the claims of all the writs together, and what they leave goes to the
///   documents in their order.
///
/// A proportional share is cut to the kopeck, and the leftover kopecks go to the largest
/// remainders, the first of equal ones (`Calc::allocate`, the method of the largest remainder of
/// `Amount::allocate`).
pub fn withheld_t(
    c: &mut Calc,
    net: &Val,
    claim: &Val,
    group: DeductionGroup,
    lim: &LimitVals,
    used: &UsedVals,
    group_claims: Option<&GroupClaims<'_>>,
) -> Val {
    let net = non_negative_t(c, net);
    let claim = non_negative_t(c, claim);
    if group == DeductionGroup::Voluntary {
        c.note(r::DEDUCTION_VOLUNTARY);
        return claim;
    }
    // The writs of the queue that are taken together.
    let shared = group_claims.filter(|g| g.claims.len() > 1 && shares_limit(group));
    let ceiling_code = if lim.alimony {
        r::DEDUCTION_LIMIT_ALIMONY
    } else {
        r::DEDUCTION_LIMIT_WRITS_TOTAL
    };
    let limit_reason =
        |net: &Val, code: &'static str, share: &Val, cap: &Val, used: Option<&Val>| {
            let mut reason = Reason::new(code)
                .param("net", net.amount())
                .param("limit", Value::rate(share.decimal()))
                .param("cap", cap.amount());
            if let Some(u) = used {
                reason = reason.param("used", u.amount());
            }
            reason
        };
    let ceiling = share_of(c, &net, &lim.ceiling);
    let ceiling_left = left_of(c, ceiling.clone(), &used.all);
    let v = match group {
        DeductionGroup::Alimony | DeductionGroup::AlimonyDebt => {
            cut(c, claim, &ceiling_left, || {
                limit_reason(&net, ceiling_code, &lim.ceiling, &ceiling, Some(&used.all))
            })
        }
        DeductionGroup::Damage
        | DeductionGroup::Writ
        | DeductionGroup::Article127
        | DeductionGroup::Voluntary => {
            let levied = match &lim.levied {
                Some(levied) => non_negative_t(c, levied),
                None => net.clone(),
            };
            let (own, own_left, code, share, own_used) = own_limit_t(c, &levied, group, lim, used);
            let own_cut = |c: &mut Calc, v: Val| {
                cut(c, v, &own_left, || {
                    limit_reason(&levied, code, share, &own, own_used)
                })
            };
            // The general limits take the following: under (а), the amounts of all the writs of the
            // queue, each within its own limit; under (б) and (в), their claims together, within
            // one such limit; for a single claim, the claim within its own limit.
            let amounts: Option<Vec<Val>> = shared.map(|g| match g.variant {
                WritsLimit::EachWrit => g.claims.iter().map(|v| own_cut(c, v.clone())).collect(),
                WritsLimit::SharedInProportion | WritsLimit::SharedInOrder => g.claims.to_vec(),
            });
            let input = match (&amounts, shared) {
                (Some(a), Some(g)) => {
                    let s = c.sum(a);
                    let s = c.as_unit(s, Unit::Money);
                    match g.variant {
                        WritsLimit::EachWrit => s,
                        WritsLimit::SharedInProportion | WritsLimit::SharedInOrder => own_cut(c, s),
                    }
                }
                _ => own_cut(c, claim.clone()),
            };
            let writs = share_of(c, &levied, &lim.writs_total);
            let writs_left = left_of(c, writs.clone(), &used.writs);
            let v = cut(c, input, &writs_left, || {
                limit_reason(
                    &levied,
                    r::DEDUCTION_LIMIT_WRITS_TOTAL,
                    &lim.writs_total,
                    &writs,
                    Some(&used.writs),
                )
            });
            let pool = cut(c, v, &ceiling_left, || {
                limit_reason(&net, ceiling_code, &lim.ceiling, &ceiling, Some(&used.all))
            });
            match (shared, amounts) {
                (Some(g), Some(amounts)) => share_of_pool(c, g, &amounts, &pool),
                _ => pool,
            }
        }
    };
    non_negative_t(c, &v)
}

/// The own limit of a claim: the cap, what is left of it, the code of the reason, the share, what was
/// used of it.
fn own_limit_t<'a>(
    c: &mut Calc,
    net: &Val,
    group: DeductionGroup,
    lim: &'a LimitVals,
    used: &'a UsedVals,
) -> (Val, Val, &'static str, &'a Val, Option<&'a Val>) {
    match group {
        DeductionGroup::Damage => {
            let cap = share_of(c, net, &lim.damage);
            (
                cap.clone(),
                cap,
                r::DEDUCTION_LIMIT_DAMAGE,
                &lim.damage,
                None,
            )
        }
        // The accepted method: the writs and the orders share one 20 %, the writs first. An
        // order takes what they left, and nothing if they took more (`used.writs` is
        // everything but the alimony, ч. 3 ст. 128 КЗпП).
        DeductionGroup::Article127 => {
            let cap = share_of(c, net, &lim.general);
            let left = left_of(c, cap.clone(), &used.writs);
            (
                cap,
                left,
                r::DEDUCTION_LIMIT_ORDERS,
                &lim.general,
                Some(&used.writs),
            )
        }
        // The voluntary ones returned above, the alimony is the arm above.
        DeductionGroup::Writ
        | DeductionGroup::Voluntary
        | DeductionGroup::Alimony
        | DeductionGroup::AlimonyDebt => {
            let cap = share_of(c, net, &lim.general);
            (
                cap.clone(),
                cap,
                r::DEDUCTION_LIMIT_WRIT,
                &lim.general,
                None,
            )
        }
    }
}

/// The amount of the writ `g.index` of a queue taken together ([`withheld_t`]). `amounts` is what
/// each writ brings (under (а), its amount within its own limit; under (б) and (в), its claim), and
/// `pool` is what the limits left to the queue. If the pool covers them all, the writ gets its own
/// amount; otherwise its share: in proportion under (а) and (б), in the order of the documents
/// under (в).
fn share_of_pool(c: &mut Calc, g: &GroupClaims<'_>, amounts: &[Val], pool: &Val) -> Val {
    let all: Amount = amounts.iter().map(Val::amount).sum();
    let mine = amounts[g.index].clone();
    if pool.amount() >= all {
        // The limits leave enough for all the writs of the queue.
        return mine;
    }
    let pool = non_negative_t(c, pool);
    let reason = || {
        Reason::new(r::DEDUCTION_SHARED_LIMIT)
            .param("pool", pool.amount())
            .param("claims", all)
            .param("claim", mine.amount())
            .param("documents", Value::count(g.claims.iter().tally()))
    };
    match g.variant {
        WritsLimit::EachWrit | WritsLimit::SharedInProportion => {
            let shares = match c.allocate(&pool, amounts) {
                Ok(shares) => shares,
                // The amounts of the queue add up to zero. The guard above lets them through only
                // for a negative pool (more was taken earlier than the ceiling), which is zero now,
                // so there is nothing to share.
                Err(KernelError::ZeroWeights) => return pool,
                Err(e) => overflow(&e),
            };
            let r = reason();
            c.because(shares[g.index].clone(), r)
        }
        WritsLimit::SharedInOrder => {
            // The earlier documents take first: min(claim, pool − min(earlier claims, pool)).
            let left = if g.index == 0 {
                pool.clone()
            } else {
                let before = match &amounts[..g.index] {
                    [one] => one.clone(),
                    many => {
                        let s = c.sum(many);
                        c.as_unit(s, Unit::Money)
                    }
                };
                let taken = if before.decimal() > pool.decimal() {
                    c.min(&before, &pool)
                } else {
                    before
                };
                c.sub_nonzero(&pool, &taken)
            };
            if left.decimal() < mine.decimal() {
                let m = c.min(&mine, &left);
                let r = reason();
                c.because(m, r)
            } else {
                mine
            }
        }
    }
}

/// What an order of alimony owes and what it has withheld above the amounts due before a month,
/// month by month (СК ст. 195 ч. 3: the debt is counted by the executor): the shortfall of a month becomes
/// arrears (Закон № 1404-VIII, ст. 71 ч. 6 абз. 2) that only a later withholding covers; the
/// overpayment of another month never lessens it — the employer does not set the claims of alimony
/// off (ЦК ст. 602 ч. 1 п. 2), only the executor's calculation of the arrears may take all the
/// sums paid into account (ст. 71 ч. 3, 4; СК ст. 195 ч. 3).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AlimonyBalance {
    /// Not withheld yet: carried to the next month.
    pub arrears: Amount,
    /// Withheld above the amounts due, of all the months: only named, never set off.
    pub overpaid: Amount,
    /// The arrears of the run of the months that gave `arrears` start with: the executor's
    /// calculation, else nothing.
    pub start: Amount,
    /// Due in the months of the run.
    pub due: Amount,
    /// Withheld in the months of the run.
    pub withheld: Amount,
}

impl AlimonyBalance {
    /// The arrears calculated by the executor (ст. 71 ч. 3, 4 Закону № 1404-VIII): the months
    /// before the date of the calculation, their overpayments included, are in it.
    pub fn calculated(debt: Amount) -> Self {
        AlimonyBalance {
            arrears: debt,
            start: debt,
            ..AlimonyBalance::default()
        }
    }

    /// The balance after a month with `due` and `withheld`: what is withheld above the arrears and
    /// the amount due is an overpayment, and a new run starts from zero.
    #[must_use]
    pub fn after(self, due: Amount, withheld: Amount) -> Self {
        let left = self.arrears + due - withheld;
        if left.is_positive() {
            return AlimonyBalance {
                arrears: left,
                due: self.due + due,
                withheld: self.withheld + withheld,
                ..self
            };
        }
        AlimonyBalance {
            overpaid: self.overpaid - left,
            ..AlimonyBalance::default()
        }
    }
}

/// The share of an alimony is below the guaranteed minimum, which is due instead of it.
fn raised_to_minimum(share: &Val, minimum: &Val) -> Reason {
    Reason::new(r::ALIMONY_MIN_GUARANTEED)
        .param("share", share.amount())
        .param("minimum", minimum.amount())
}

/// The share of an alimony is not below the guaranteed minimum.
fn above_minimum(share: &Val, minimum: &Val) -> Reason {
    Reason::new(r::ALIMONY_ABOVE_MINIMUM)
        .param("share", share.amount())
        .param("minimum", minimum.amount())
}

#[cfg(test)]
mod tests;
