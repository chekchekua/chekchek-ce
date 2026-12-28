//! «Вимога про повернення переплати»: the default print form of «Вимога про повернення переплати»
//! (`trade.refund_demand`). It shows the seller (the organization) and the buyer, the contract, the
//! part of the overpayment returned in money in the contract currency (in figures and in words),
//! the party's document and the refund details; also the mandatory details of ст. 9 Закону
//! № 996-XIV: the title, number and date, the parties with their codes, the content and amount of
//! the operation, the persons and their signatures (`crate::print::party_change`).

use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, words};
use module_sdk_ledger::typed::{FieldSet, TypedRow};

use crate::documents::codes::REFUND_DEMAND;
use crate::documents::refund_demand::RefundDemandHeader;
use crate::print::common::{
    contract_currency, contract_text, currency_short, printed_text, under_contract,
};
use crate::print::party_change::{Act, ActParty, build_in, full_name};

/// Code of the form.
pub const REFUND_DEMAND_FORM: &str = "trade.refund_demand";

/// «Вимога про повернення переплати».
pub struct RefundDemandForm;

impl PrintForm for RefundDemandForm {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(REFUND_DEMAND_FORM, "Вимога про повернення переплати")
            .document(REFUND_DEMAND)
            .default_form()
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal(
                "«Вимога про повернення переплати» друкується з документа",
            ));
        };
        let f = RefundDemandHeader::F;
        let cp = doc.header.read_req(f.counterparty)?.id();
        let draft = RefundDemandHeader::read_draft_in(
            &doc.header,
            &module_sdk_ledger::typed::Currencies::of(ctx),
        )
        .strict()?;
        // saturate: a blank amount of a draft prints zero, as the screen form shows it
        let amount = draft.cur_amount.map_or(Amount::ZERO, |a| a.amount());
        let currency = contract_currency(ctx, doc, f.contract.name())?;
        let cur = currency_short(currency.as_str()).to_string();
        let contract = contract_text(ctx, doc, f.contract.name())?;
        let basis = printed_text(doc, f.party_document)?;
        let details = printed_text(doc, f.refund_details)?;
        let seller = ActParty::Org("Продавець");
        let buyer = ActParty::Counterparty("Покупець", cp);
        let names = [full_name(ctx, doc, &seller)?, full_name(ctx, doc, &buyer)?];
        let obligation = if contract.is_empty() {
            String::new()
        } else {
            format!(" {}", under_contract(&contract))
        };
        let in_words = words::words_lower(CurAmount::new(amount, currency));
        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text("Зміст", 3),
            Col::text("Підстава (договір)", 2),
            Col::number(&format!("Сума, {cur}")),
        ]);
        table.row(vec![
            "1".into(),
            "Переплата Покупця, яку Продавець повертає грошима".to_string(),
            contract.clone(),
            format::amount(amount),
        ]);
        let mut points = vec![
            format!(
                "Кошти, сплачені Покупцем{obligation}, перевищують вартість поставленого. Сторони визначили, що переплату в сумі {} {cur} ({in_words}) Продавець повертає Покупцю грошима, а не зараховує в рахунок наступної поставки.",
                format::amount(amount)
            ),
            format!("Переплату повертають у валюті договору — {cur}."),
        ];
        if !details.is_empty() {
            points.push(format!(
                "Реквізити для повернення: {}.",
                details.trim_end_matches('.')
            ));
        }
        points.push(
            "Документ складено у двох примірниках, що мають однакову юридичну силу, по одному для кожної зі Сторін."
                .to_string(),
        );
        let preamble = format!(
            "{} (далі — Продавець) і {} (далі — Покупець) щодо розрахунків{obligation} визначили таке:",
            names[0], names[1]
        );
        let words = words::words(CurAmount::new(amount, currency));
        build_in(
            ctx,
            doc,
            Act {
                title: "Вимога про повернення переплати",
                subtitle: "(переплату повертають грошима)",
                parties: vec![seller, buyer],
                basis,
                preamble,
                points,
                table,
                total: (format!("Сума переплати, {cur}"), amount),
                words_label: "Сума переплати",
            },
            words,
        )
    }
}
