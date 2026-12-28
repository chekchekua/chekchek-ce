//! What an act of an author's contract pays for: the making of the work and the right to use it.
//!
//! The pay for the right to use a work is a royalty (ПКУ пп. 14.1.225; ЦК ст. 1109): the income
//! code 103, the PDFO at the rate of пп. 167.5.1 (п. 170.3.1) and the military levy, no ЄСВ,
//! because the author does no work for it (Закон № 2464-VI, п. 1 ч. 1 ст. 7: «за виконання робіт
//! (надання послуг)»). The making of a work by an order is work for the customer (ЦК ст. 1112:
//! «зобов'язується створити об'єкт … відповідно до вимог другої сторони»): the income code 102 and
//! the ЄСВ. The ЄСВ of the making is a temporary decision: Інструкція № 5 п. 3.14 takes the pay
//! «за авторським договором на створення та використання творів» out of the wage fund, so the act
//! warns ([`notice`]). [`FeeParts::of`] is the only place that knows the rule.

use module_sdk_ledger::explain::{Explain, Subject};
use module_sdk_ledger::kernel::format_amount_ua;
use module_sdk_ledger::kernel::trace::{Calc, Source, Trace, Val};
use module_sdk_ledger::kinds::Employee as EmployeeKind;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DocDraft, Ref, TypedRow};

use super::advance::act_amount;
use super::{GphAct, GphActHeader};
use crate::payroll::calc::{AccrualRow, T_ACCRUALS};
use crate::payroll::explain::taxes::GPH_FEE;
use crate::payroll::model::catalogs::accrual_kind::{Kinds, kind_codes};
use crate::payroll::model::catalogs::gph_contract::{AuthorContract, GphContractDataDraft};
use crate::payroll::rules::notices::PayrollDocNotice;

/// The fee of an act by what it pays for.
#[derive(Debug, Clone, Copy)]
pub(super) struct FeeParts {
    /// The works, the services, the making of a work by an order.
    pub works: Amount,
    /// The right to use a work.
    pub royalty: Amount,
}

impl FeeParts {
    /// The parts of the fee `fee` of the act. A mixed contract whose act does not name the sum for
    /// the right pays for the making only.
    pub fn of(act: &Document, fee: Amount) -> Result<Self> {
        let f = GphActHeader::F;
        let royalty = match act.header.read(f.author_contract)? {
            Some(AuthorContract::Licence) => fee,
            Some(AuthorContract::Mixed) => fee.min_of(act_amount(act, f.royalty_amount)?),
            Some(AuthorContract::Creation) | None => Amount::ZERO,
        };
        Ok(FeeParts {
            works: fee - royalty,
            royalty,
        })
    }
}

/// Writes the kind of the author's contract into the act. The sum for the right comes from the
/// contract while the act pays its whole price; the sum the accountant typed stays until the kind
/// of the contract changes.
pub(super) fn take_contract(
    act: &mut Document,
    contract: &GphContractDataDraft,
    fee: Amount,
) -> Result<()> {
    let f = GphActHeader::F;
    let before = act.header.read(f.author_contract)?;
    let now = contract.author();
    let changed = before != now;

    // A blank kind adds no key: the act of works stays as it was.
    match now {
        Some(kind) => act.header.write(f.author_contract, kind),
        None => act.header.unset(f.author_contract),
    }

    let is_mixed = now == Some(AuthorContract::Mixed);
    let is_other_kind = changed && before.is_some();
    let entered = act.header.read(f.royalty_amount)?;
    let entered = entered.filter(|_| is_mixed && !is_other_kind);
    let is_whole_price = changed && contract.price == Some(fee);
    let of_contract = contract
        .royalty_price
        .filter(|_| is_mixed && is_whole_price);
    match entered.or(of_contract) {
        Some(royalty) => act.header.write(f.royalty_amount, royalty),
        None => act.header.unset(f.royalty_amount),
    }
    Ok(())
}

/// The accrual of the royalty: one row of the month of the act, because its income is not divided
/// by the months of works.
pub(super) fn royalty_row(
    act: &Document,
    kinds: &Kinds,
    performer: Ref<EmployeeKind>,
    parts: FeeParts,
) -> Result<Option<AccrualRow>> {
    if !parts.royalty.is_positive() {
        return Ok(None);
    }
    let kind = kinds.by_code(kind_codes::ROYALTY)?;

    let mut row = AccrualRow::new(
        performer,
        kind.reference(),
        Period::of(act.date),
        parts.royalty,
    );
    row.source = Some(act.id);
    row.note = format!("Роялті: право використання твору, акт {}", act.number);
    Ok(Some(row))
}

/// Explains the accrual `row` of the royalty: the fee of a licence, or the sum the act names.
pub(super) fn explain_royalty(ex: Explain<'_>, act: &Document, parts: FeeParts, row: usize) {
    let trace = royalty_trace(ex, act, parts);
    ex.put(|| Subject::cell(T_ACCRUALS, row, "amount"), trace);
}

fn royalty_trace(ex: Explain<'_>, act: &Document, parts: FeeParts) -> Option<Trace> {
    if !ex.is_on() {
        return None;
    }
    let mut c = ex.calc();
    let named = !act.header.blank_at(GphActHeader::F.royalty_amount);
    let v = if named {
        royalty_operand(&mut c, parts.royalty)
    } else {
        c.amount("fee", parts.royalty, || {
            Source::field(GphActHeader::F.amount.name())
        })
    };
    c.finish(GPH_FEE, &v)
}

/// The sum of the act for the right to use the work.
pub(super) fn royalty_operand(c: &mut Calc, royalty: Amount) -> Val {
    c.amount("royalty", royalty, || {
        Source::field(GphActHeader::F.royalty_amount.name())
    })
}

/// The sum for the right is a part of the fee.
pub(super) fn check(act: &DocDraft<GphAct>, errors: &mut Vec<FieldError>) {
    let field = GphActHeader::F.royalty_amount;
    if act.header.author_contract != Some(AuthorContract::Mixed) {
        return;
    }
    let Some(royalty) = act.header.royalty_amount else {
        return;
    };

    let fee: Amount = act.tables.works.iter().filter_map(|w| w.amount).sum();
    if royalty.is_negative() || royalty > fee {
        errors.push(field.error(format!(
            "Сума за право використання — частина винагороди: від 0 до {} грн",
            format_amount_ua(fee)
        )));
    }
}

/// The ЄСВ is charged on the making of a work by an order: the positions of the tax office differ.
pub(super) fn notice(act: &Document) -> Result<Option<Notice>> {
    let f = GphActHeader::F;
    let Some(kind) = act.header.read(f.author_contract)? else {
        return Ok(None);
    };
    let parts = FeeParts::of(act, act_amount(act, f.amount)?)?;
    if !parts.works.is_positive() {
        return Ok(None);
    }

    let undivided = kind == AuthorContract::Mixed && parts.royalty.is_zero();
    let divide = if undivided {
        " Договір змішаний, а суму за право використання в акті не вказано, тож уся винагорода — за створення; візьміть поділ із договору."
    } else {
        ""
    };
    Ok(Some(Notice::on(
        PayrollDocNotice::AuthorCreationContribution,
        f.esv.error(format!(
            "ЄСВ нараховано на {} грн: створення твору за замовленням податкова вважає роботою (ІПК ГУ ДПС у Запорізькій області від 02.12.2019 № 1660, за публікацією); є й протилежна позиція (Інструкція № 5, п. 3.14).{divide} Якщо договір — лише про право на готовий твір, оберіть у ньому «Ліцензія»",
            format_amount_ua(parts.works)
        )),
    )))
}
