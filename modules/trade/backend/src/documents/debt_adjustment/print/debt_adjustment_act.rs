//! «Акт коригування боргу», the default print form of «Коригування боргу»
//! (`trade.debt_adjustment`): the parties, the two contracts, the amount and the agreement by which
//! it passes (ЦКУ ст. 604, 651), with the mandatory details of ст. 9 Закону № 996-XIV
//! (`crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::TypedRow;

use crate::documents::codes::DEBT_ADJUSTMENT;
use crate::documents::debt_adjustment::{AdjustedBalance, DebtAdjustmentHeader};
use crate::print::common::{contract_text, printed_amount, printed_text, under_contract};
use crate::print::party_change::{Act, ActParty, build, full_name};

/// Code of the form.
pub const DEBT_ADJUSTMENT_ACT: &str = "trade.debt_adjustment_act";

/// «Акт коригування боргу».
pub struct DebtAdjustmentAct;

impl PrintForm for DebtAdjustmentAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(DEBT_ADJUSTMENT_ACT, "Акт коригування боргу")
            .document(DEBT_ADJUSTMENT)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Акт коригування боргу» друкується з документа",
            ));
        };
        let f = DebtAdjustmentHeader::F;
        let amount = printed_amount(doc, f.amount)?;
        let basis = printed_text(doc, f.basis)?;
        let from = contract_text(ctx, doc, f.contract.name())?;
        let to = contract_text(ctx, doc, f.target_contract.name())?;
        let cp = doc.header.read_req(f.counterparty)?.id();
        let ours = match doc.header.read(f.side)? {
            Some(Side::Supplier) => ["Покупець", "Постачальник"],
            Some(Side::Customer) | None => ["Постачальник", "Покупець"],
        };
        let parties = vec![ActParty::Org(ours[0]), ActParty::Counterparty(ours[1], cp)];
        let what = match doc.header.read(f.balance_kind)? {
            Some(AdjustedBalance::Advance) => "Аванс Покупця",
            Some(AdjustedBalance::Debt) | None => "Борг Покупця перед Постачальником",
        };
        let points = terms(what, &from, &to, amount);
        let table = moved(what, from, to, amount);
        build(
            ctx,
            doc,
            Act {
                title: "Акт коригування боргу",
                subtitle: "(перенесення розрахунків між договорами)",
                preamble: preamble(ctx, doc, &parties, ours)?,
                parties,
                points,
                basis,
                table,
                total: ("Сума, що переходить".to_string(), amount),
                words_label: "Сума, що переходить",
            },
        )
    }
}

/// «за договором …»; a contract without a number to print is named so.
fn obligation(contract: &str) -> String {
    if contract.is_empty() {
        "(договір не вказано)".to_string()
    } else {
        under_contract(contract)
    }
}

/// The row of what passes from one contract to the other.
fn moved(what: &str, from: String, to: String, amount: Amount) -> Table {
    let mut table = Table::new(vec![
        Col::center("№"),
        Col::text("Розрахунки", 3),
        Col::text("З договору", 2),
        Col::text("На договір", 2),
        Col::number("Сума, грн"),
    ]);
    let what = what.to_string();
    table.row(vec!["1".into(), what, from, to, format::amount(amount)]);
    table
}

/// The points of the act: what passes, that its terms stay, the number of copies.
fn terms(what: &str, from: &str, to: &str, amount: Amount) -> Vec<String> {
    vec![
        format!(
            "{what} {} у сумі {} грн ({}) сторони обліковують {}.",
            obligation(from),
            format::amount(amount),
            words::words_uah_lower(amount),
            obligation(to)
        ),
        "Сума боргу і строк його оплати не змінюються, якщо інше не встановлено угодою сторін; розрахунки за попереднім договором у цій частині припинено (статті 604, 651 Цивільного кодексу України).".to_string(),
        "Акт складено у двох примірниках, що мають однакову юридичну силу, по одному для кожної зі Сторін.".to_string(),
    ]
}

/// Who draws up the act and what the act calls each of them.
fn preamble(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    parties: &[ActParty],
    roles: [&str; 2],
) -> Result<String> {
    let mut named = Vec::new();
    for (party, role) in parties.iter().zip(roles) {
        named.push(format!("{} (далі — {role})", full_name(ctx, doc, party)?));
    }
    Ok(format!("{} склали цей акт про таке:", named.join(" і ")))
}
