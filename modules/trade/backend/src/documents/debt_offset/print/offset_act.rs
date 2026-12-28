//! «Акт взаємозаліку», the default print form of «Взаємозалік заборгованостей»
//! (`trade.debt_offset`): an offset of counter homogeneous claims (Art. 601 of the Civil Code of
//! Ukraine).
//!
//! Mandatory details (Art. 9 of Law 996-XIV): the title, number and date; both parties with their
//! codes, tax status, addresses and bank accounts; the content of the operation (the debts of each
//! party under its contract before the offset, the offset amount and the debts after it); the
//! amount in words; the positions and names of the representatives of both parties with places to
//! sign.
//!
//! Prints in Ukrainian, English (Offset Act, an additional copy, Положення № 88 п. 1.4) or both; by
//! default in the «Мова документів» of the contract with the buyer or of the counterparty.

use module_sdk_ledger::kernel::{CurAmount, Currency};
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::print::data;
use module_sdk_ledger::print::data::{Col, Table};
use module_sdk_ledger::print::{format, lang};
use module_sdk_ledger::typed::{Ref, TypedRow};

use crate::documents::codes::DEBT_OFFSET;
use crate::documents::common::Side;
use crate::documents::debt_offset::{DebtOffsetHeader, OffsetKind};
use crate::print::common::{
    act_signatures_in, contract_text, contract_text_en, document_language, printed_amount,
    under_contract,
};

/// Code of the form.
pub const OFFSET_ACT: &str = "trade.offset_act";

const TEMPLATE: &str = include_str!("../../../../templates/offset_act.typ");

/// «Акт взаємозаліку».
pub struct OffsetAct;

/// The settlement debt under a contract just before the document, in the currency of
/// the contract (negative for an advance).
fn debt_before(
    ctx: &PrintCtx<'_>,
    doc: &Document,
    counterparty: &Ref<Counterparty>,
    contract: Option<Ref<Contract>>,
    side: Side,
) -> Result<Amount> {
    let Some(contract) = contract else {
        return Ok(Amount::ZERO);
    };
    let foreign = act_currency(ctx, Some(contract))?.is_foreign();
    let f = module_sdk_ledger::settlements::SettlementRecord::F;
    let filter = DimFilter::new()
        .eq("counterparty", counterparty)
        .eq("contract", contract)
        .eq("side", side.code());
    ctx.balance_total(
        "settlements",
        &doc.org,
        MomentBound::Before(doc.moment()),
        &filter,
    )?
    .amount(if foreign {
        f.cur_amount.name()
    } else {
        f.amount.name()
    })
}

/// The currency of the offset: that of the contract with the buyer (the hryvnia for a draft without
/// one).
pub(super) fn act_currency(
    ctx: &PrintCtx<'_>,
    contract: Option<Ref<Contract>>,
) -> Result<Currency> {
    match contract {
        Some(contract) => module_sdk_ledger::fx::contract_currency_strict(ctx, contract),
        None => Ok(Currency::UAH),
    }
}

/// How a form names the currency after an amount.
pub(super) fn unit(currency: &Currency) -> &str {
    if currency.is_uah() {
        "грн"
    } else {
        currency.as_str()
    }
}

impl PrintForm for OffsetAct {
    fn meta(&self) -> PrintFormMeta {
        PrintFormMeta::new(OFFSET_ACT, "Акт взаємозаліку")
            .document(DEBT_OFFSET)
            .default_form()
            // Offset Act for a nonresident; a primary document
            .multilingual()
            .primary_document()
    }

    fn default_language(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintLanguage> {
        match input {
            PrintInput::Document(doc) => {
                document_language(ctx, doc, DebtOffsetHeader::F.customer_contract.name())
            }
            // The form prints from a document only (`build` refuses the rest).
            PrintInput::Report { .. } | PrintInput::CatalogItem(_) => Ok(PrintLanguage::Uk),
        }
    }

    fn build(&self, ctx: &PrintCtx<'_>, input: PrintInput<'_>) -> Result<PrintSource> {
        let PrintInput::Document(doc) = input else {
            return Err(Error::internal("«Акт взаємозаліку» друкується з документа"));
        };
        let l = ctx.language();
        let (title, title_en) = ("Акт взаємозаліку", "Offset Act");
        let org = ctx.organization(&doc.org, doc.date)?;
        let cp_id = doc.header.read_req(DebtOffsetHeader::F.counterparty)?;
        let cp = ctx.party(&cp_id.id(), doc.date)?;
        let offset = Offset::of(ctx, doc, &cp_id)?;

        let preamble = lang::paragraphs(
            l,
            format!(
                "{} (далі — Сторона 1), з одного боку, і {} (далі — Сторона 2), з другого боку, \
                 склали цей акт про таке:",
                org.full_name, cp.full_name
            ),
            format!(
                "{} (hereinafter Party 1), on the one part, and {} (hereinafter Party 2), on the \
                 other part, have drawn up this act as follows:",
                org.name_en, cp.name_en
            ),
        );
        let points: Vec<Value> = offset
            .points()
            .into_iter()
            .map(|(uk, en)| lang::text_value(lang::paragraphs(l, uk, en)))
            .collect();
        let signatures = act_signatures_in(
            l,
            (
                &format!("Від Сторони 1 ({})", org.name),
                &format!("For Party 1 ({})", org.name_en),
            ),
            &org,
            (
                &format!("Від Сторони 2 ({})", cp.name),
                &format!("For Party 2 ({})", cp.name_en),
            ),
            &cp,
        );
        let amount_label = lang::t(l, "Сума зарахування", "Amount of the offset");

        let data = json!({
            "frame": lang::document_frame(ctx, doc, title, title_en, true),
            "title": title,
            "titles": lang::title_lines(l, title, title_en, &doc.number, doc.date),
            "subtitle": lang::t(
                l,
                "(зарахування зустрічних однорідних вимог)",
                "(offset of counter homogeneous claims)",
            ),
            "number": doc.number,
            "date": format::date_long(doc.date),
            "org": org,
            "counterparty": cp,
            "parties": [
                [lang::t(l, "Сторона 1", "Party 1"), &org],
                [lang::t(l, "Сторона 2", "Party 2"), &cp],
            ],
            "preamble": lang::text_value(preamble),
            "points": points,
            "lines": offset.table(l, &org, &cp).to_json(),
            "totals": [[amount_label, lang::amount(l, offset.amount)]],
            "words": lang::text_value(lang::words(l, offset.in_currency())),
            "wordsLabel": amount_label,
            "signatures": signatures,
            "comment": doc.comment,
            "commentLabel": lang::t(l, "Коментар", "Comment"),
        });
        Ok(PrintSource::new(
            TEMPLATE,
            data,
            lang::document_file_name(l, title, title_en, doc),
        ))
    }
}

/// The offset as the act tells of it; the debts are those before the document.
struct Offset {
    amount: Amount,
    currency: Currency,
    /// The debt of the counterparty to us and its contract.
    receivable: Amount,
    customer_contract: ContractTexts,
    /// Our debt to the counterparty and its contract.
    payable: Amount,
    supplier_contract: ContractTexts,
    /// Our debt is offset against a future supply, so the part above the debt of the buyer is its
    /// advance.
    future_supply: bool,
}

/// A contract as the act names it.
struct ContractTexts {
    uk: String,
    en: String,
}

impl ContractTexts {
    fn of(ctx: &PrintCtx<'_>, doc: &Document, field: &str) -> Result<Self> {
        Ok(ContractTexts {
            uk: contract_text(ctx, doc, field)?,
            en: contract_text_en(ctx, doc, field)?,
        })
    }

    /// «за договором …» and «under Contract …».
    fn under(&self) -> (String, String) {
        let or_missing = |text: String, missing: &str| {
            if text.is_empty() {
                missing.to_string()
            } else {
                text
            }
        };
        let en = if self.en.is_empty() {
            String::new()
        } else {
            format!("under {}", self.en)
        };
        (
            or_missing(under_contract(&self.uk), "(договір не вказано)"),
            or_missing(en, "(no contract named)"),
        )
    }
}

impl Offset {
    fn of(ctx: &PrintCtx<'_>, doc: &Document, counterparty: &Ref<Counterparty>) -> Result<Self> {
        let h = DebtOffsetHeader::F;
        let debt = |contract, side| debt_before(ctx, doc, counterparty, contract, side);
        Ok(Offset {
            amount: printed_amount(doc, h.amount)?,
            currency: act_currency(ctx, doc.header.read(h.customer_contract)?)?,
            receivable: debt(doc.header.read(h.customer_contract)?, Side::Customer)?,
            customer_contract: ContractTexts::of(ctx, doc, h.customer_contract.name())?,
            payable: debt(doc.header.read(h.supplier_contract)?, Side::Supplier)?,
            supplier_contract: ContractTexts::of(ctx, doc, h.supplier_contract.name())?,
            future_supply: doc.header.read(h.offset_kind)? == Some(OffsetKind::FutureSupply),
        })
    }

    fn in_currency(&self) -> CurAmount {
        CurAmount::new(self.amount, self.currency)
    }

    /// The two debts before and after the offset.
    fn table(&self, l: PrintLanguage, org: &Party, counterparty: &Party) -> Table {
        let (unit, unit_en) = (unit(&self.currency), self.currency.as_str());
        let money = |uk: &str, en: &str| {
            Col::number(&lang::t(
                l,
                &format!("{uk}, {unit}"),
                &format!("{en}, {unit_en}"),
            ))
        };
        let owes = |debtor: &Party, creditor: &Party| {
            lang::lines(
                l,
                &format!("{} перед {}", debtor.name, creditor.name),
                &format!("{} to {}", debtor.name_en, creditor.name_en),
            )
        };
        let mut table = Table::new(vec![
            Col::center("№"),
            Col::text(&lang::t(l, "Заборгованість", "Debt"), 2),
            Col::text(&lang::t(l, "Підстава (договір)", "Basis (contract)"), 2),
            money("До зарахування", "Before the offset"),
            money("Зараховано", "Offset"),
            money("Після зарахування", "After the offset"),
        ]);
        let debts = [
            (
                owes(counterparty, org),
                &self.customer_contract,
                self.receivable,
            ),
            (
                owes(org, counterparty),
                &self.supplier_contract,
                self.payable,
            ),
        ];
        for (i, (debt, contract, before)) in debts.into_iter().enumerate() {
            table.row(vec![
                (i + 1).to_string(),
                debt,
                lang::lines(l, &contract.uk, &contract.en),
                lang::amount(l, before),
                lang::amount(l, self.amount),
                lang::amount(l, before - self.amount),
            ]);
        }
        table.fit_width(data::PORTRAIT_WIDTH_MM);
        table
    }

    /// The points of the act, each (Ukrainian, English): the two debts, the offset, what is left of
    /// them.
    fn points(&self) -> Vec<(String, String)> {
        let (unit, unit_en) = (unit(&self.currency), self.currency.as_str());
        let sum = |a: Amount| {
            (
                format!("{} {unit}", format::amount(a)),
                format!("{} {unit_en}", format::amount_en(a)),
            )
        };
        let customer = self.customer_contract.under();
        let supplier = self.supplier_contract.under();
        let receivable = sum(self.receivable.max_of(Amount::ZERO));
        let payable = sum(self.payable.max_of(Amount::ZERO));
        let mut points = vec![
            (
                format!(
                    "Сторона 2 має заборгованість перед Стороною 1 {} у сумі {}.",
                    customer.0, receivable.0
                ),
                format!(
                    "Party 2 owes Party 1 {} the amount of {}.",
                    customer.1, receivable.1
                ),
            ),
            (
                format!(
                    "Сторона 1 має заборгованість перед Стороною 2 {} у сумі {}.",
                    supplier.0, payable.0
                ),
                format!(
                    "Party 1 owes Party 2 {} the amount of {}.",
                    supplier.1, payable.1
                ),
            ),
            self.offset_point(&customer, sum(self.amount)),
        ];

        let receivable_left = sum((self.receivable - self.amount).max_of(Amount::ZERO));
        let payable_left = sum((self.payable - self.amount).max_of(Amount::ZERO));
        points.push((
            format!(
                "Після зарахування заборгованість Сторони 2 перед Стороною 1 становить {}, \
                 заборгованість Сторони 1 перед Стороною 2 — {}.",
                receivable_left.0, payable_left.0
            ),
            format!(
                "After the offset the debt of Party 2 to Party 1 is {}, the debt of Party 1 to \
                 Party 2 is {}.",
                receivable_left.1, payable_left.1
            ),
        ));

        let prepaid = self.amount - self.receivable.max_of(Amount::ZERO).min_of(self.amount);
        if self.future_supply && prepaid.is_positive() {
            let prepaid = sum(prepaid);
            points.push((
                format!(
                    "Сума {} зараховується як попередня оплата Сторони 2 у рахунок майбутньої \
                     поставки {}.",
                    prepaid.0, customer.0
                ),
                format!(
                    "The amount of {} is credited as a prepayment of Party 2 for a future supply \
                     {}.",
                    prepaid.1, customer.1
                ),
            ));
        }
        points.push((
            "Акт складено у двох примірниках, що мають однакову юридичну силу, по одному для \
             кожної зі Сторін."
                .to_string(),
            "This act is drawn up in two copies of equal legal force, one for each Party."
                .to_string(),
        ));
        points
    }

    /// The point of the offset itself: of the counter claims, or of our debt against a future
    /// supply under the contract with the buyer `customer`.
    fn offset_point(
        &self,
        customer: &(String, String),
        amount: (String, String),
    ) -> (String, String) {
        let words = lang::words_lower(self.in_currency());
        if self.future_supply {
            return (
                format!(
                    "Відповідно до статті 601 Цивільного кодексу України Сторони зараховують \
                     заборгованість Сторони 1 на суму {} ({}) у рахунок майбутньої поставки \
                     Стороною 1 товарів (робіт, послуг) Стороні 2 {}.",
                    amount.0, words.0, customer.0
                ),
                format!(
                    "Under Article 601 of the Civil Code of Ukraine the Parties set off the debt \
                     of Party 1 in the amount of {} ({}) against a future supply of goods (works, \
                     services) by Party 1 to Party 2 {}.",
                    amount.1, words.1, customer.1
                ),
            );
        }
        (
            format!(
                "Відповідно до статті 601 Цивільного кодексу України Сторони зараховують \
                 зустрічні однорідні вимоги на суму {} ({}).",
                amount.0, words.0
            ),
            format!(
                "Under Article 601 of the Civil Code of Ukraine the Parties set off their counter \
                 homogeneous claims in the amount of {} ({}).",
                amount.1, words.1
            ),
        )
    }
}
