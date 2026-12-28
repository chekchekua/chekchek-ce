//! «Акт переведення боргу», the default print form of «Переведення боргу» (`trade.debt_transfer`):
//! the three parties of the transfer (the creditor, the original and the new debtor, ЦКУ ст. 520),
//! the obligation and its contract, the amount, the transfer agreement (ст. 521, 513) and the
//! consent of the creditor (ст. 520 ч. 1), with the mandatory details of ст. 9 Закону № 996-XIV
//! (`crate::print::party_change`).

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::TypedRow;

use crate::documents::codes::DEBT_TRANSFER;
use crate::documents::debt_transfer::{DebtTransferHeader, DebtTransferRole};
use crate::print::common::{contract_text, printed_amount, printed_text, under_contract};
use crate::print::party_change::{Act, ActParty, build, full_name};

/// Code of the form.
pub const DEBT_TRANSFER_ACT: &str = "trade.debt_transfer_act";

/// «Акт переведення боргу».
pub struct DebtTransferAct;

impl PrintForm for DebtTransferAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(DEBT_TRANSFER_ACT, "Акт переведення боргу")
            .document(DEBT_TRANSFER)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Акт переведення боргу» друкується з документа",
            ));
        };
        let f = DebtTransferHeader::F;
        let amount = printed_amount(doc, f.amount)?;
        let agreement = printed_text(doc, f.transfer_agreement)?;
        let contract = contract_text(ctx, doc, f.contract.name())?;
        let parties = parties(doc)?;
        let mut names = Vec::new();
        for party in &parties {
            names.push(full_name(ctx, doc, party)?);
        }

        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Зобов'язання", 3),
            Col::text("Підстава (договір)", 2),
            Col::number("Сума, грн"),
        ]);
        table.row(vec![
            "1".into(),
            "Борг Первісного боржника перед Кредитором, що переходить до Нового боржника"
                .to_string(),
            contract.clone(),
            format::amount(amount),
        ]);

        build(
            ctx,
            doc,
            Act {
                title: "Акт переведення боргу",
                subtitle: "(заміна боржника у зобов'язанні)",
                parties,
                points: points(doc, amount, &agreement, &contract)?,
                basis: agreement,
                preamble: format!(
                    "{} (далі — Кредитор), {} (далі — Первісний боржник) і {} (далі — Новий боржник) склали цей акт про таке:",
                    names[0], names[1], names[2]
                ),
                table,
                total: ("Сума боргу".to_string(), amount),
                words_label: "Сума боргу",
            },
        )
    }
}

/// The creditor, the original debtor and the new debtor.
fn parties(doc: &Document) -> Result<Vec<ActParty>> {
    let f = DebtTransferHeader::F;
    let role = match doc.header.read(f.role)? {
        Some(role) => role,
        // The default of the field.
        None => DebtTransferRole::Creditor,
    };
    let cp = doc.header.read_req(f.counterparty)?.id();
    let new = doc.header.read_req(f.new_counterparty)?.id();
    Ok(match role {
        DebtTransferRole::Creditor => vec![
            ActParty::Org("Кредитор"),
            ActParty::Counterparty("Первісний боржник", cp),
            ActParty::Counterparty("Новий боржник", new),
        ],
        DebtTransferRole::OriginalDebtor => vec![
            ActParty::Counterparty("Кредитор", cp),
            ActParty::Org("Первісний боржник"),
            ActParty::Counterparty("Новий боржник", new),
        ],
        DebtTransferRole::NewDebtor => vec![
            ActParty::Counterparty("Кредитор", cp),
            ActParty::Counterparty("Первісний боржник", new),
            ActParty::Org("Новий боржник"),
        ],
    })
}

/// The points of the act: the debt, its transfer, the consent of the creditor, the terms.
fn points(doc: &Document, amount: Amount, agreement: &str, contract: &str) -> Result<Vec<String>> {
    let consent = printed_text(doc, DebtTransferHeader::F.creditor_consent)?;
    let obligation = if contract.is_empty() {
        "(договір не вказано)".to_string()
    } else {
        under_contract(contract)
    };
    let under_agreement = if agreement.is_empty() {
        String::new()
    } else {
        format!(" та договору про переведення боргу {agreement}")
    };

    let mut points = vec![
        format!(
            "Первісний боржник має перед Кредитором заборгованість {obligation} у сумі {} грн.",
            format::amount(amount)
        ),
        format!(
            "Відповідно до статей 520–523 Цивільного кодексу України{under_agreement} Первісний боржник переводить, а Новий боржник приймає борг перед Кредитором у сумі {} грн ({}).",
            format::amount(amount),
            words::words_uah_lower(amount)
        ),
    ];
    if !consent.is_empty() {
        points.push(format!(
            "Кредитор надав згоду на переведення боргу: {consent} (стаття 520 Цивільного кодексу України)."
        ));
    }
    points.push(
        "Борг переходить до Нового боржника в обсязі й на умовах, що існували на момент переведення (стаття 522 Цивільного кодексу України); заміна боржника не змінює порядку обчислення та перебігу позовної давності (стаття 262)."
            .to_string(),
    );
    points.push(
        "Акт складено у трьох примірниках, що мають однакову юридичну силу, по одному для кожної зі Сторін."
            .to_string(),
    );
    Ok(points)
}
