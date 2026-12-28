//! The rules of the income of a ФОП that a release changed and that a database of an earlier release
//! takes up from the first period not closed and not declared ([`module_sdk_ledger::rule_start`]).

use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::rule_start::{ChangedRule, GivenIn, changed, changed_after, given_through};

use crate::documents::fop_declaration::DeclForm;
use crate::model::status::org_kind;
use crate::registers::EXPENSE;

/// The fee withheld by a commission agent and the proceeds settled by an offset are income booked
/// by the program (`fop.commission_income`). Formerly the accountant entered them by hand.
pub const COMMISSION_INCOME: ChangedRule = ChangedRule {
    code: "fop.commission_income",
    change: "винагорода, яку утримав комісіонер, і виручка, зарахована взаємозаліком, – дохід підприємця",
    given_in: &[
        GivenIn::Form(DeclForm::F0103309.code()),
        GivenIn::Form(DeclForm::F0103407.code()),
    ],
};

/// The money of committents in the payments of the buyers of a commission agent is not its income
/// (`fop.agent_money`). Formerly the whole payment was.
pub const AGENT_MONEY: ChangedRule = ChangedRule {
    code: "fop.agent_money",
    change: "у платежах покупців за товар комітента дохід підприємця – лише винагорода",
    given_in: &[
        GivenIn::Form(DeclForm::F0103309.code()),
        GivenIn::Form(DeclForm::F0103407.code()),
    ],
};

/// A legal entity that moved to the single tax: money for what it sold before is no income, and what
/// it sells for an advance received before is (`fop.tax_transition`). Formerly all the money received
/// on the single tax was its income and nothing else.
pub const TAX_TRANSITION: ChangedRule = ChangedRule {
    code: "fop.tax_transition",
    change: "після переходу юридичної особи на єдиний податок оплата проданого до переходу – не дохід, а відвантаження за авансом, одержаним до переходу, – дохід",
    given_in: &[GivenIn::Form(DeclForm::J0103509.code())],
};

/// The month of the state registration of an entrepreneur of groups 1–2 is on the general system
/// (пп. 298.1.2 абз. 1, п. 294.4 ПКУ): its income is taxed by ПДФО and the military levy of that system.
/// Formerly it was the income of the single tax with a fixed rate, taxed by nothing.
pub const REGISTRATION_MONTH: ChangedRule = ChangedRule {
    code: "fop.registration_month",
    change: "дохід місяця державної реєстрації підприємця груп 1–2 оподатковується за загальною системою: ПДФО і військовий збір",
    given_in: &[
        GivenIn::Form(DeclForm::F0103309.code()),
        GivenIn::Form(DeclForm::F0103407.code()),
    ],
};

/// What of the payments to suppliers is an expense of an entrepreneur on the general system: never
/// a fixed asset nor an advance without a receipt (`fop.supplier_expense`), and goods when they are
/// also sold or used (`fop.goods_expense`). Of every payer: the money a supplier gave back takes the
/// expense back. The commission an acquirer or another intermediary withheld is an expense. The VAT in
/// the price is an expense of one who is no VAT payer, and the days of the single tax have no expenses
/// of the general system. Formerly every payment to a supplier was an expense, always without VAT and
/// on any day of the year, money back reduced none, and a commission withheld was in no expenses.
pub const SUPPLIER_PAYMENTS: ChangedRule = ChangedRule {
    code: "fop.supplier_payments",
    change: "у книзі доходів і витрат на загальній системі оплата постачальникові – витрата лише за товар, який продано чи використано, а не за основний засіб чи аванс; гроші, які постачальник повернув, зменшують витрати, а комісія, яку утримав посередник, – витрата; ПДВ у ціні постачальника не віднімається, якщо підприємець не платник ПДВ; витрати днів єдиного податку до розрахунку загальної системи не входять",
    given_in: &[GivenIn::Form("F0500111")],
};

/// Which of the paid taxes is an expense of an entrepreneur: on the general system not ПДВ of its
/// payer, the excise, the real estate tax on housing nor the own ПДФО (пп. 177.4.3 ПКУ); on the
/// single tax not ПДВ (наказ Мінфіну № 405, розд. I п. 10). Formerly only the own taxes of the
/// entrepreneur were none.
pub const TAX_PAYMENTS: ChangedRule = ChangedRule {
    code: "fop.tax_payments",
    change: "у книзі доходів і витрат на загальній системі сплачені ПДВ, акциз, податок на житлову нерухомість і власний ПДФО – не витрата підприємця; на єдиному податку не витрата й ПДВ",
    given_in: &[GivenIn::Form("F0500111")],
};

/// Money given back «на підставі» a receipt that was income, by a payment whose account says nothing,
/// is a refund and makes the income less. Formerly such a payment was not of the book.
pub const MONEY_GIVEN_BACK: ChangedRule = ChangedRule {
    code: "fop.money_given_back",
    change: "гроші, повернуті «на підставі» надходження, яке було доходом, зменшують дохід для оподаткування, навіть якщо рахунок списання не каже, що це за кошти",
    given_in: &[
        GivenIn::Form(DeclForm::F0103309.code()),
        GivenIn::Form(DeclForm::F0103407.code()),
        GivenIn::Form(DeclForm::J0103509.code()),
    ],
};

/// The income of the year before the start of accounting («Вступні дані єдиного податку») counts
/// toward the limit when a receipt is divided into the parts within and over it (п. 291.4, 293.4,
/// 293.5 ПКУ). Formerly the division knew only the income of the book.
pub const OPENING_INCOME: ChangedRule = ChangedRule {
    code: "fop.opening_income",
    change: "дохід року до початку обліку («Вступні дані єдиного податку») входить у ліміт, тож дохід понад ліміт оподатковується за підвищеною ставкою",
    given_in: &[
        GivenIn::Form(DeclForm::F0103309.code()),
        GivenIn::Form(DeclForm::F0103407.code()),
        GivenIn::Form(DeclForm::J0103509.code()),
    ],
};

/// The paid expenses are booked for an entrepreneur only: a legal entity keeps no book of income and
/// expenses (абз. 5 п. 296.1 ПКУ). Formerly its payments were booked too, and nothing read them.
pub const ENTREPRENEUR_EXPENSES: ChangedRule = ChangedRule {
    code: "fop.entrepreneur_expenses",
    change: "облік доходів і витрат підприємця не ведеться для юридичної особи",
    given_in: &[],
};

/// Registers the rules with the seeders that record their start in a database of an earlier release.
pub fn register(m: &mut ModuleBuilder<'_>) {
    changed(m, &COMMISSION_INCOME);
    changed(m, &AGENT_MONEY);
    changed(m, &TAX_TRANSITION);
    changed(m, &REGISTRATION_MONTH);
    changed(m, &MONEY_GIVEN_BACK);
    changed(m, &OPENING_INCOME);
    changed_after(m, &SUPPLIER_PAYMENTS, last_supplier_expense);
    changed_after(m, &TAX_PAYMENTS, last_year_given);
    changed_after(m, &ENTREPRENEUR_EXPENSES, last_expense);
}

/// The last day of the former expenses. For an entrepreneur it is the last year given. A legal entity
/// is asked for no expenses, and the rows it already has stay as they were made, in the open months
/// too ([`ENTREPRENEUR_EXPENSES`]): otherwise the check of the documents would find in them a
/// commission withheld or money back that nobody reads.
fn last_supplier_expense(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    match org_kind(ctx, org)? {
        OrgKind::Legal => last_expense(ctx, org),
        OrgKind::Fop => last_year_given(ctx, org),
    }
}

/// The day of the last expense already booked: the rule starts after it, so that no posted document
/// loses its movements and the check of the documents finds no difference.
fn last_expense(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    let booked = ctx.movements(&MovementQuery::new(EXPENSE, *org))?;
    Ok(booked.iter().map(|m| m.moment.date).max())
}

/// The end of the last year that the entrepreneur is done with. The program makes no annual return
/// of the general system, so its trace is the unified report given for the last quarter of the
/// year; without it the closed months and the date of the ban on changes say what is final.
fn last_year_given(ctx: &ReadCtx<'_>, org: &Id) -> Result<Option<Date>> {
    let given = given_through(ctx, org, SUPPLIER_PAYMENTS.given_in)?;
    Ok(given.and_then(|day| {
        let year = Year::of(day);
        if day == year.last_day() {
            Some(day)
        } else {
            year.first_day().pred_opt()
        }
    }))
}
