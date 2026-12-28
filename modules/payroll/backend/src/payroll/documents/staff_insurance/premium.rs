//! The premium of an insured person as his income (ПКУ пп. 164.2.16 «в», «г»).
//!
//! The premiums a resident employer pays for the voluntary medical insurance of an employee are not
//! taxed «в межах 30 відсотків нарахованої заробітної плати», those of a resident of Дія Сіті for a
//! gig specialist in the same share of his fee. The rest is a non-cash income: the PDFO at the
//! general rate with the coefficient of п. 164.5, the military levy without it. A performer of a
//! civil-law contract is in neither list, so his premium is taxed whole.
//!
//! The law does not name the period of the wage. The limit is counted from the income of the month
//! the premium is paid in ([`exempt_t`]), a temporary decision: the only place that knows it.

use module_sdk_ledger::BoundedReads;
use module_sdk_ledger::kernel::trace::{
    Calc, Cell, DocRef, IntoSource, Source, Trace, TraceTable, Unit, Val,
};
use module_sdk_ledger::kernel::{format_amount_ua, format_date_ua};
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind as _, Ref, TypedRow as _};

use super::{INSURED, InsuredLine, StaffInsurance};
use crate::hr::EmploymentType;
use crate::payroll::calc::AccrualRow;
use crate::payroll::domain::rules::non_negative_t;
use crate::payroll::domain::rules::taxes::reasons;
use crate::payroll::explain::premiums::INSURANCE_PREMIUM;
use crate::payroll::model::catalogs::accrual_kind::{AccrualKind, kind_codes};
use crate::payroll::model::norms::{INSURANCE_EXEMPT_SHARE, PREMIUMS_BEFORE_2022};

/// What a document paid for one person.
#[derive(Debug, Clone)]
pub(crate) struct Premium {
    pub document: DocRef,
    pub employee: Ref<EmployeeKind>,
    pub amount: Amount,
}

/// The premiums paid from `from` through `to`, in the order of the books.
pub(crate) fn paid(
    ctx: &dyn BoundedReads,
    org: &Id,
    (from, to): (Date, Date),
) -> Result<Vec<Premium>> {
    let f = InsuredLine::F;
    let mut out = Vec::new();
    for doc in ctx.documents_of_period(org, StaffInsurance::CODE, from, to)? {
        for row in doc.rows(INSURED.name()) {
            out.push(Premium {
                document: DocRef::new(doc.id, doc.doc_type.clone(), doc.number.clone(), doc.date),
                employee: row.read_req(f.employee)?,
                amount: row.read_req(f.amount)?,
            });
        }
    }
    Ok(out)
}

/// The kind of the premium of a person by his employment: 4ДФ tells an employee (125), a gig
/// specialist (204) and the performer of a civil-law contract (124).
pub(crate) fn kind_code(employment: EmploymentType) -> &'static str {
    match employment {
        EmploymentType::Gig => kind_codes::GIG_INSURANCE,
        EmploymentType::Gph => kind_codes::CONTRACTOR_INSURANCE,
        EmploymentType::Main | EmploymentType::InternalCombo | EmploymentType::ExternalCombo => {
            kind_codes::INSURANCE
        }
    }
}

impl Premium {
    /// The month the income arises in (пп. 164.1.2 ПКУ).
    pub fn month(&self) -> Period {
        Period::of(self.document.date)
    }

    /// The accrual of the income, taxed whole until its limit is counted.
    pub fn accrual(&self, kind: &AccrualKind) -> AccrualRow {
        let mut row = AccrualRow::new(self.employee, kind.reference(), self.month(), self.amount);
        row.source = Some(self.document.id);
        row.note = format!(
            "Страховий платіж за документом {} від {}: дохід за пп. 164.2.16 ПКУ",
            self.document.number,
            format_date_ua(self.document.date),
        );
        row
    }

    /// The trace of the amount of the accrual: the share of the person in the document.
    pub fn trace(&self, mut c: Calc) -> Option<Trace> {
        let paid = c.amount("premium", self.amount, || {
            Source::document(self.document.clone())
        });
        c.finish(INSURANCE_PREMIUM, &paid)
    }
}

/// What the limit of the premiums of a person in a month is counted from.
#[derive(Debug, Clone, Default)]
pub(crate) struct LimitBase {
    /// The wage or the gig fee accrued for the month the premium is paid in, by its parts.
    pub income: Vec<IncomePart>,
    /// The premiums of the month that have already used the limit.
    pub used: Amount,
}

/// A part of the wage or of the fee the limit is counted from.
#[derive(Debug, Clone)]
pub(crate) struct IncomePart {
    /// The code of the accrual kind, or [`FEE_OF_ACT`], [`FEE_OF_OTHER_ACTS`]: the rule of the
    /// explanation names it.
    pub code: String,
    pub amount: Amount,
}

/// The table of the parts of the income in the explanation.
pub(crate) const INCOME_PARTS: &str = "incomeParts";

/// The parts of the fee of a gig specialist: of the act itself and of the other acts of the month.
pub(crate) const FEE_OF_ACT: &str = "feeOfAct";
pub(crate) const FEE_OF_OTHER_ACTS: &str = "feeOfOtherActs";

impl LimitBase {
    fn table(&self) -> TraceTable {
        let mut table = TraceTable::new(INCOME_PARTS)
            .column("part", Unit::Text)
            .column("amount", Unit::Money);
        for part in &self.income {
            table.push_row([Cell::from(part.code.as_str()), Cell::from(part.amount)]);
        }
        let income: Amount = self.income.iter().map(|part| part.amount).sum();
        table.total("amount", income)
    }
}

/// The part of `premium` paid in `month` that is not taxed: `min(premium, income × share − used)`.
pub(crate) fn exempt_t(
    c: &mut Calc,
    ctx: &dyn BoundedReads,
    month: Period,
    base: &LimitBase,
    (premium, income_source): (&Val, impl IntoSource),
) -> Result<Val> {
    let (share, version) = INSURANCE_EXEMPT_SHARE
        .version(ctx, month.last_day())?
        .ok_or_else(|| Error::business(PREMIUMS_BEFORE_2022))?;
    let income = c.amount(
        "income",
        base.income.iter().map(|part| part.amount).sum(),
        income_source,
    );
    c.table(|| base.table());
    let share = c.rate("exemptShare", share.value(), || {
        Source::norm_with(
            INSURANCE_EXEMPT_SHARE.code(),
            version.valid_from,
            version.basis(),
        )
    });
    let limit = c.mul(&income, &share);
    let limit = c.money(&limit);
    let used = c.amount("usedBefore", base.used, || {
        Source::calendar(month.first_day(), month.last_day())
    });
    let left = c.sub_nonzero(&limit, &used);
    let left = non_negative_t(c, &left);

    let exempt = c.min(premium, &left);
    Ok(if exempt.decimal() < premium.decimal() {
        c.because(exempt, reasons::INSURANCE_LIMIT)
    } else {
        exempt
    })
}

/// When the PDFO of a non-cash income is paid.
const PAID_WITHIN: &str = "ПДФО з негрошового доходу сплачують протягом трьох банківських днів, що настають за днем нарахування (пп. 168.1.4 ПКУ)";

/// What a document that taxes `taxed` of the premiums says of the limit.
pub(crate) fn above_limit_text(taxed: Amount) -> String {
    format!(
        "Страхові платежі понад неоподатковувану межу: {} грн оподатковано (пп. 164.2.16, п. 164.5 ПКУ). Межу (30 % нарахованої зарплати чи винагороди) пораховано за місяць сплати: закон періоду не називає. Якщо платіж сплачено наперед за кілька місяців, узгодьте розрахунок із податковою консультацією. {PAID_WITHIN}",
        format_amount_ua(taxed)
    )
}

/// What the act of the performer of a civil-law contract says of the premium: taxed whole, and the
/// ЄСВ the law does not settle.
pub(crate) fn of_contractor_text(taxed: Amount) -> String {
    format!(
        "Страховий платіж за виконавця за договором ЦПХ: {} грн оподатковано повністю, бо неоподатковувана межа діє лише для працівника й гіг-спеціаліста (пп. 164.2.16, п. 164.5 ПКУ). ЄСВ на платіж не нараховано. Перевірте договір: якщо страхування в ньому — частина оплати, платіж може входити до бази ЄСВ (п. 1 ч. 1 ст. 7 Закону № 2464-VI). Норма прямо цього не вирішує. {PAID_WITHIN}",
        format_amount_ua(taxed)
    )
}
