//! Recognition of statement lines: what document each line becomes and how sure we are.
//!
//! Rules, in order of priority:
//! 1. the other party is an own bank account → transfer / VAT account (СЕА) top-up;
//! 2. payments to the treasury (МФО 899998) or with a budget purpose → tax payment: the current
//!    format of наказ Мінфіну № 148 (`101;ПДФО за …` — the code of the kind of payment and free
//!    text) or the former `*;101;<код платника>;…;<ККДБ>;` of наказ № 666, still used by payers and
//!    banks; the tax is recognized by the budget classification code in the purpose, by the payee
//!    account of the tax in its card (`TaxRef::payee_ibans`), or by keywords — an account of the
//!    Treasury has no budget classification code in it, so the account alone names the tax only
//!    when a card holds it;
//! 3. bank commission keywords → bank fee;
//! 4. currency purchase, cash withdrawal / deposit keywords;
//! 5. salary and accountable payments (employee by РНОКПП or name);
//! 6. counterparty by ЄДРПОУ/РНОКПП, then by IBAN; the money of a loan by the purpose
//!    ([`super::loans`]); the money of another contract with financial terms, a lease or a deposit
//!    ([`super::contracts`]); otherwise customer payment or supplier payment (refunds for counterparties
//!    with contracts of the opposite kind only); the contract comes from the invoice whose number is
//!    mentioned in the purpose (ours to a customer; the supplier's own number of its invoice in a
//!    payment), otherwise from the only suitable contract;
//! 7. an open customer invoice named in the purpose («рахунок № …»), when nothing in the line says
//!    that somebody else pays (counterparty taken from the invoice);
//! 8. otherwise — not recognized («на розгляд»); an invoice named by a payer who is not its
//!    customer is a hint of the reason only.
//!
//! Who pays is told by the details of the line — the code, the IBAN, the name ([`somebody_else`]) —
//! and never by a number in the free text: a number of a contract, an act or a waybill is not a
//! number of an invoice ([`invoice_mentions`]), and a number of an invoice does not overrule a
//! different code of the payer.

use module_sdk_ledger::cash::treasury;
use module_sdk_ledger::kernel;
use module_sdk_ledger::settlements::Side;
use module_sdk_ledger::typed::Ref;
use std::collections::HashMap;

use module_sdk_ledger::cash::PaidDealView;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::TypedRow;

use crate::model::ops::{Direction, Op};
use crate::statement::parser::{Party, StatementDoc};

use super::contracts::{
    LoanContract, Money, PartyContract, Terms, fee_of_contract, loan_contract, money_of,
    party_contracts,
};
use super::loans::loan_line;
use super::purpose::{
    budget_purpose_format, has_any, invoice_mentions, lower, number_key, purpose_vat_rate,
};
use module_sdk_ledger::cash::{Holder, HolderKind};
use module_sdk_ledger::core_catalogs::{CounterpartyData, IncomeTaxBudget, TaxData};
use module_sdk_ledger::kernel::{EdrpouOrRnokpp, Iban};
use module_sdk_ledger::kinds::{BankAccount, Counterparty, Tax};
use module_sdk_ledger::typed::Kind;

/// Bank code (МФО) of the State Treasury Service of Ukraine.
pub const TREASURY_BANK_CODE: &str = "899998";

/// Whether `account` is an account of the State Treasury Service: the МФО of a right IBAN (a
/// wrong one is not evidence, `Party::account`).
fn is_treasury(account: Option<&Iban>) -> bool {
    account
        .and_then(Iban::mfo)
        .is_some_and(|m| m.as_ref() == TREASURY_BANK_CODE)
}

/// The valid IBAN in the text of a card (`None` if blank or wrong).
fn iban_of(text: &str) -> Option<Iban> {
    // saturate: a text that is not an IBAN is none
    Iban::parse(text).ok()
}

/// A recognized line.
#[derive(Debug, Clone, PartialEq)]
pub struct LineMatch {
    /// `ownAccount`, `vatTopup`, `tax`, `bankFee`, `currencyPurchase`, `cash`, `salary`,
    /// `accountable`, `loan`, `counterparty`, `invoice`, `unknown`.
    pub kind: &'static str,
    pub doc_type: &'static str,
    pub operation: Option<Op>,
    /// 0–100.
    pub confidence: u8,
    pub reason: String,
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
    pub invoice: Option<Id>,
    pub tax: Option<Id>,
    pub employee: Option<Id>,
    /// Target account of an outgoing own transfer.
    pub target: Option<Id>,
    /// The document belongs to another own account (incoming leg of an own transfer: the
    /// payment is recorded on the source account).
    pub holder: Option<Id>,
    pub vat_rate: Option<&'static str>,
    /// The counterparty was created during the import.
    pub created_counterparty: bool,
    /// The line does not tell its operation or its contract: the import leaves the document a draft
    /// for the accountant.
    pub check: bool,
}

impl LineMatch {
    fn new(
        kind: &'static str,
        doc_type: &'static str,
        op: Option<Op>,
        confidence: u8,
        reason: impl Into<String>,
    ) -> Self {
        LineMatch {
            kind,
            doc_type,
            operation: op,
            confidence,
            reason: reason.into(),
            counterparty: None,
            contract: None,
            invoice: None,
            tax: None,
            employee: None,
            target: None,
            holder: None,
            vat_rate: None,
            created_counterparty: false,
            check: false,
        }
    }
}

/// Human label of a confidence value.
pub fn confidence_label(c: u8) -> &'static str {
    match c {
        85..=100 => "висока",
        60..=84 => "середня",
        1..=59 => "низька",
        _ => "не розпізнано",
    }
}

#[derive(Debug, Clone)]
struct CounterpartyRef {
    id: Id,
    name: String,
    /// ЄДРПОУ / РНОКПП of the card (blank — not entered).
    code: String,
}

/// The ЄДРПОУ / РНОКПП a bank or a card names; `None`: blank, of another format or a filler
/// («0000000000», «9999999999» — how banks write a person without a code).
fn person_code(text: &str) -> Option<EdrpouOrRnokpp> {
    let text = text.trim();
    let mut digits = text.bytes();
    let first = digits.next()?;
    if digits.all(|d| d == first) {
        return None;
    }
    // saturate: a code of another format (a foreign tax number) is compared with none
    EdrpouOrRnokpp::parse(text).ok()
}

/// Whether two codes are of two persons: both are known and differ.
fn codes_differ(a: &str, b: &str) -> bool {
    matches!((person_code(a), person_code(b)), (Some(a), Some(b)) if a != b)
}

/// Whether the line says its party is not the counterparty of `card`: the codes tell, and when one
/// of them is not known — the names, which have nothing in common («Альфа» and «ФОП Іваненко»; a
/// name written shorter, «Петренко П. П.», does not contradict).
fn somebody_else(party: &Party, card: &CounterpartyRef) -> bool {
    if let (Some(a), Some(b)) = (person_code(&party.code), person_code(&card.code)) {
        return a != b;
    }
    matches!(
        (own_name(&party.name), own_name(&card.name)),
        (Some(a), Some(b)) if a != b
    )
}

/// The words of the legal forms a name is compared without: banks write them in full, short or
/// not at all.
const LEGAL_FORM_WORDS: &[&str] = &[
    "тов",
    "тдв",
    "фоп",
    "пп",
    "ат",
    "пат",
    "прат",
    "дп",
    "кп",
    "товариство",
    "з",
    "обмеженою",
    "додатковою",
    "відповідальністю",
    "публічне",
    "приватне",
    "акціонерне",
    "підприємство",
    "державне",
    "комунальне",
    "фізична",
    "особа",
    "підприємець",
];

/// The first word of the own name of a person (a name of a firm, a surname) in lower case, past the
/// quotes and the words of the legal form: «ТОВ «Ясен-Торг»» and «ТОВАРИСТВО З ОБМЕЖЕНОЮ
/// ВІДПОВІДАЛЬНІСТЮ "ЯСЕН-ТОРГ"» are «ясен».
fn own_name(name: &str) -> Option<String> {
    lower(name)
        .replace(['\'', '’', 'ʼ', '`'], "")
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty() && !LEGAL_FORM_WORDS.contains(w))
        .map(str::to_string)
}

/// The accounts a payment of a tax with the card account `card` goes to ([`TaxRef::payee_ibans`]).
fn payee_ibans(
    accounts: &[module_sdk_ledger::cash::treasury::TreasuryAccount],
    card: Option<&str>,
) -> Vec<Iban> {
    let Some(own) = card.and_then(iban_of) else {
        return Vec::new();
    };
    let mut out: Vec<Iban> = treasury::same_code(accounts, own.as_str())
        .into_iter()
        .filter_map(|i| iban_of(&i))
        .collect();
    if !out.contains(&own) {
        out.push(own);
    }
    out
}

#[derive(Debug, Clone)]
struct TaxRef {
    id: Id,
    code: String,
    name: String,
    budget_code: String,
    /// The payee accounts of the tax: the one in the `tax` catalog (a valid IBAN only) and, for a
    /// Treasury account in м. Київ that changes by dates, every account of its code
    /// (`module_sdk_ledger::cash::treasury::same_code`).
    payee_ibans: Vec<Iban>,
}

#[derive(Debug, Clone)]
struct EmployeeRef {
    id: Id,
    name: String,
    tax_id: String,
}

#[derive(Debug, Clone)]
pub(crate) struct InvoiceRef {
    pub id: Id,
    /// Ours to a customer or a supplier's to us.
    pub side: Side,
    /// The number the payer writes in the purpose: ours, or the supplier's own number of its
    /// invoice (never the number of the document in the program).
    pub number: String,
    pub date: Date,
    pub counterparty: Option<Id>,
    pub contract: Option<Id>,
    /// The currency of the invoice, that of its contract (UAH without one); the total and the paid
    /// amount are in it.
    pub currency: String,
    pub total: Amount,
    /// Paid against the invoice, in its currency and not in the hryvnia equivalents of the
    /// receipts.
    pub paid: Amount,
    /// The returns and the price decreases of the goods of the invoice, in its currency.
    pub returned: Amount,
}

/// Reference data loaded once per statement.
pub struct Lookup {
    pub org: Id,
    pub holder: Holder,
    own: Vec<Holder>,
    by_code: HashMap<String, CounterpartyRef>,
    by_iban: HashMap<Iban, CounterpartyRef>,
    /// Every card, by its id (the customer of an invoice).
    cards: HashMap<Id, CounterpartyRef>,
    taxes: Vec<TaxRef>,
    employees: Vec<EmployeeRef>,
    invoices: Vec<InvoiceRef>,
}

const TAX_KEYWORDS: &[(&str, &[&str])] = &[
    (
        "vat",
        &[
            "пдв",
            "податок на додану вартість",
            "податку на додану вартість",
        ],
    ),
    (
        "pdfo",
        &[
            "пдфо",
            "податок на доходи фізичних осіб",
            "податку на доходи фізичних осіб",
        ],
    ),
    (
        "military_levy",
        &[
            "військовий збір",
            "військового збору",
            "військ.збір",
            "військ. збір",
        ],
    ),
    (
        "esv",
        &[
            "єсв",
            "єдиний соціальний внесок",
            "єдиного соціального внеску",
            // «Єдиний внесок за липень» — the name of the payment in the Закон № 2464-VI
            // («єдиний внесок на загальнообов'язкове державне соціальне страхування»)
            "єдиний внесок",
            "єдиного внеску",
        ],
    ),
    (
        "profit_tax",
        &["податок на прибуток", "податку на прибуток"],
    ),
];

/// The words by which a purpose that names the ПДФО tells the kind of income, so the card of its
/// budget account ([`IncomeTaxBudget`]). Without them it is the ПДФО of the wages.
const INCOME_WORDS: &[(IncomeTaxBudget, &[&str])] = &[
    (
        IncomeTaxBudget::DiiaCity,
        &["дія сіті", "дія.сіті", "дія city", "гіг-"],
    ),
    (IncomeTaxBudget::Interest, &["процент"]),
    (
        IncomeTaxBudget::Other,
        &[
            "інших доходів",
            "дивіденд",
            "цивільно-правов",
            "цпд",
            "цпх",
            "оренд",
            "роялті",
        ],
    ),
];

const FEE_WORDS: &[&str] = &[
    "комісія",
    "комісії",
    "комiсiя",
    "розрахунково-касове",
    "розрахунково касове",
    "рко ",
    "за обслуговування рахунку",
    "плата за обслуговування",
    "абонентська плата",
    "банківські послуги",
];

impl Lookup {
    pub fn load(ctx: &ReadCtx<'_>, org: Id, holder: Holder) -> Result<Lookup> {
        let mut own = Vec::new();
        for item in ctx.catalog_items(BankAccount::CODE, Some(&org))? {
            if !item.deletion_mark {
                own.push(Holder::from_item(ctx, HolderKind::Bank, &item)?);
            }
        }
        let mut by_code = HashMap::new();
        let mut by_iban = HashMap::new();
        let mut cards = HashMap::new();
        for c in ctx.catalog_items(Counterparty::CODE, None)? {
            if c.deletion_mark || c.is_group {
                continue;
            }
            let card = c.data_draft::<CounterpartyData>().strict()?;
            let r = CounterpartyRef {
                id: c.id,
                name: c.name.clone(),
                // saturate: a card without a code matches by none
                code: card.edrpou.unwrap_or_default().trim().to_string(),
            };
            cards.insert(r.id, r.clone());
            if !r.code.is_empty() {
                by_code.entry(r.code.clone()).or_insert_with(|| r.clone());
            }
            if let Some(iban) = card.iban.as_deref().and_then(iban_of) {
                by_iban.entry(iban).or_insert(r);
            }
        }
        // The Treasury accounts of the database (the set `engine.treasury_kyiv` of the pack).
        let accounts = treasury::accounts(ctx)?;
        let taxes = ctx
            .catalog_items(Tax::CODE, None)?
            .into_iter()
            .filter(|t| !t.deletion_mark)
            .map(|t| {
                let card = t.data_draft::<TaxData>().strict()?;
                Ok(TaxRef {
                    id: t.id,
                    code: t.code.clone(),
                    name: t.name.clone(),
                    // saturate: a card without a budget code matches by none
                    budget_code: card.budget_code.unwrap_or_default(),
                    payee_ibans: payee_ibans(&accounts, card.payee_iban.as_deref()),
                })
            })
            .collect::<Result<_>>()?;
        let mut employees = Vec::new();
        for e in module_sdk_ledger::people::employees(ctx, None)? {
            if e.deletion_mark || e.is_group {
                continue;
            }
            if e.org.is_some_and(|o| o != org) {
                continue;
            }
            let mut tax_id = String::new();
            // The tax number of the card under its key and under the keys that older databases use.
            let label =
                <module_sdk_ledger::people::EmployeeData as module_sdk_ledger::typed::FieldSet>::F
                    .rnokpp
                    .label();
            for k in ["rnokpp", "ipn", "taxId", "inn"] {
                tax_id = e.data.text_of(k, label)?;
                if !tax_id.is_empty() {
                    break;
                }
            }
            employees.push(EmployeeRef {
                id: e.id,
                name: e.name.clone(),
                tax_id,
            });
        }
        let mut invoices = load_invoices(ctx, &org, Side::Customer)?;
        invoices.extend(load_invoices(ctx, &org, Side::Supplier)?);
        Ok(Lookup {
            org,
            holder,
            own,
            by_code,
            by_iban,
            cards,
            taxes,
            employees,
            invoices,
        })
    }

    /// Own bank account by IBAN (other than the statement account).
    fn own_account(&self, iban: Option<&Iban>) -> Option<&Holder> {
        let iban = iban?;
        self.own
            .iter()
            .find(|h| h.id != self.holder.id && iban_of(&h.iban).as_ref() == Some(iban))
    }

    fn counterparty(&self, party: &Party) -> Option<(&CounterpartyRef, &'static str)> {
        if !party.code.is_empty()
            && let Some(c) = self.by_code.get(&party.code)
        {
            return Some((c, "за кодом ЄДРПОУ/РНОКПП"));
        }
        // An account in the card of a person with another code (a transit account of a bank, a
        // mistake of the card) does not make the party that person.
        self.holder_of_account(party)
            .filter(|c| !codes_differ(&party.code, &c.code))
            .map(|c| (c, "за IBAN"))
    }

    /// The counterparty whose card has the account of the party. A wrong IBAN is not evidence:
    /// the line is matched by the code of the party only.
    fn holder_of_account(&self, party: &Party) -> Option<&CounterpartyRef> {
        self.by_iban.get(party.account()?.iban())
    }

    /// Registers a counterparty created during the import, so later lines find it.
    pub fn remember_counterparty(&mut self, id: Id, name: &str, party: &Party) {
        let r = CounterpartyRef {
            id,
            name: name.to_string(),
            code: party.code.trim().to_string(),
        };
        self.cards.insert(id, r.clone());
        if !party.code.is_empty() {
            self.by_code.insert(party.code.clone(), r.clone());
        }
        if let Some(account) = party.account() {
            self.by_iban.insert(account.iban().clone(), r);
        }
    }

    fn employee(&self, party: &Party) -> Option<&EmployeeRef> {
        if !party.code.is_empty()
            && let Some(e) = self.employees.iter().find(|e| e.tax_id == party.code)
        {
            return Some(e);
        }
        let name = lower(party.name.trim());
        if name.is_empty() {
            return None;
        }
        // A namesake: the РНОКПП of the line is of another person (the ЄДРПОУ of a bank that passes
        // the money to the card says nothing of the employee).
        let namesake = |e: &EmployeeRef| {
            matches!(person_code(&party.code), Some(EdrpouOrRnokpp::Rnokpp(_)))
                && codes_differ(&party.code, &e.tax_id)
        };
        self.employees.iter().find(|e| {
            let n = lower(e.name.trim());
            !n.is_empty() && (n == name || name.contains(&n)) && !namesake(e)
        })
    }

    /// The latest open invoice of `side` the purpose names: of the known party `counterparty`, or —
    /// `None` — of any, and then only a number the text calls an invoice.
    fn open_invoice(
        &self,
        side: Side,
        purpose: &str,
        counterparty: Option<Id>,
        on: Date,
    ) -> Option<&InvoiceRef> {
        let mut mentions = invoice_mentions(purpose);
        if counterparty.is_none() {
            mentions.retain(|m| m.named);
        }
        if mentions.is_empty() {
            return None;
        }
        self.invoices
            .iter()
            .filter(|inv| inv.side == side && inv.date <= on && inv.paid + inv.returned < inv.total)
            // A line of a USD account pays an invoice in USD (the contract of a payment is in the
            // account currency, `money_common::validate::check_contract`).
            .filter(|inv| inv.currency == self.holder.currency)
            .filter(|inv| counterparty.is_none() || inv.counterparty == counterparty)
            .filter(|inv| {
                let Some((letters, digits)) = number_key(&inv.number) else {
                    return false;
                };
                mentions
                    .iter()
                    .any(|m| m.digits == digits && (m.letters.is_empty() || m.letters == letters))
            })
            .max_by_key(|inv| inv.date)
    }

    /// Recognizes a line in the given direction, by the rules of the module documentation in their
    /// order.
    pub fn recognize(
        &self,
        ctx: &ReadCtx<'_>,
        doc: &StatementDoc,
        dir: Direction,
    ) -> Result<LineMatch> {
        let line = Line::of(doc, dir);
        if let Some(found) = self.own_transfer(&line).or_else(|| self.tax_payment(&line)) {
            return Ok(found);
        }
        if let Some(found) = self.contract_fee(ctx, &line)? {
            return Ok(found);
        }
        let by_line = line
            .bank_fee()
            .or_else(|| line.currency_purchase())
            .or_else(|| line.cash())
            .or_else(|| self.employee_payment(&line));
        if let Some(found) = by_line {
            return Ok(found);
        }

        let mut found = if let Some((cp, how)) = self.counterparty(line.other) {
            let party = KnownParty {
                id: cp.id,
                name: &cp.name,
                how,
            };
            self.counterparty_match(ctx, doc, dir, party, &line.purpose)?
        } else {
            self.named_invoice(&line)
        };
        found.vat_rate = purpose_vat_rate(&doc.purpose);
        Ok(found)
    }

    /// Rule 1: the other party is an own bank account.
    fn own_transfer(&self, line: &Line<'_>) -> Option<LineMatch> {
        let own = self.own_account(line.iban.as_ref())?;
        let to_sea = match line.dir {
            Direction::Out => own.is_vat_account() && !self.holder.is_vat_account(),
            Direction::In => self.holder.is_vat_account() && !own.is_vat_account(),
        };
        let (kind, op) = if to_sea {
            ("vatTopup", Op::VatAccountTopup)
        } else {
            ("ownAccount", Op::OwnTransfer)
        };
        let mut found = LineMatch::new(
            kind,
            PAYMENT,
            Some(op),
            95,
            format!("Рахунок контрагента — власний рахунок «{}»", own.name),
        );
        match line.dir {
            Direction::Out => found.target = Some(own.id),
            Direction::In => {
                found.holder = Some(own.id);
                found.target = Some(self.holder.id);
                found.confidence = 90;
                found.reason = format!(
                    "Надходження з власного рахунку «{}»: переказ відображається списанням з того рахунку",
                    own.name
                );
            }
        }
        Some(found)
    }

    /// Rule 2: a payment to the Treasury or with a budget purpose is a tax payment.
    ///
    /// A purpose in the format of наказ № 148 has no budget classification code, so the account of
    /// the payee names the tax when it is the payee account of the tax in the catalog (for a city
    /// account that changes by dates, any account of its code). The digits of a Treasury account
    /// are not a budget classification code (UA71 899998 0313 0900 6300 0026 001 is the military
    /// levy of Kyiv), so an account that no card holds does not name a tax.
    fn tax_payment(&self, line: &Line<'_>) -> Option<LineMatch> {
        let to_treasury = is_treasury(line.iban.as_ref());
        let format = budget_purpose_format(&line.doc.purpose);
        let why = match format {
            Some(format) => format,
            None if to_treasury => "отримувач — Казначейство (МФО 899998)",
            None => return None,
        };
        if line.dir != Direction::Out {
            return None;
        }

        let payment = |tax: Option<&TaxRef>, confidence: u8, reason: String| {
            let mut found =
                LineMatch::new("tax", PAYMENT, Some(Op::TaxPayment), confidence, reason);
            found.tax = tax.map(|t| t.id);
            Some(found)
        };
        if let Some(t) = self.tax_of_budget_code(&line.doc.purpose) {
            let reason = format!(
                "Сплата податку «{}»: {why}, код бюджетної класифікації {}",
                t.name, t.budget_code
            );
            return payment(Some(t), 95, reason);
        }
        if let Some(t) = self.tax_of_payee(line.iban.as_ref()) {
            let reason = format!(
                "Сплата податку «{}»: {why}, рахунок отримувача — рахунок цього податку",
                t.name
            );
            return payment(Some(t), 95, reason);
        }
        if let Some(t) = self.tax_of_words(&line.purpose) {
            let reason = format!(
                "Сплата податку «{}»: {why}, назва податку в призначенні",
                t.name
            );
            return payment(Some(t), 85, reason);
        }
        let reason = format!("Схоже на сплату податку ({why}), але податок не визначено");
        payment(None, 50, reason)
    }

    fn tax_of_budget_code(&self, purpose: &str) -> Option<&TaxRef> {
        self.taxes
            .iter()
            .find(|t| !t.budget_code.is_empty() && purpose.contains(&t.budget_code))
    }

    fn tax_of_payee(&self, payee: Option<&Iban>) -> Option<&TaxRef> {
        let payee = payee?;
        self.taxes.iter().find(|t| t.payee_ibans.contains(payee))
    }

    /// The first tax of [`TAX_KEYWORDS`] that `purpose` (in lower case) names and the catalog has;
    /// for the ПДФО, the card of the kind of income it names ([`INCOME_WORDS`]).
    fn tax_of_words(&self, purpose: &str) -> Option<&TaxRef> {
        let tax = TAX_KEYWORDS
            .iter()
            .filter(|(_, words)| has_any(purpose, words))
            .find_map(|(code, _)| self.tax_of_code(code))?;
        if tax.code != IncomeTaxBudget::Wages.tax().code() {
            return Some(tax);
        }

        INCOME_WORDS
            .iter()
            .filter(|(_, words)| has_any(purpose, words))
            .find_map(|(budget, _)| self.tax_of_code(budget.tax().code()))
            .or(Some(tax))
    }

    fn tax_of_code(&self, code: &str) -> Option<&TaxRef> {
        self.taxes.iter().find(|t| t.code == code)
    }

    /// Rule 5: a salary or money for an accountable person.
    fn employee_payment(&self, line: &Line<'_>) -> Option<LineMatch> {
        if line.dir != Direction::Out {
            return None;
        }
        let (kind, op, text) = if line.names(&["заробітн", "зарплат", "з/п", "з/плат"])
        {
            ("salary", Op::SalaryPayment, "Виплата заробітної плати")
        } else if line.names(&["під звіт", "підзвіт"]) {
            ("accountable", Op::AccountableIssue, "Видача під звіт")
        } else {
            return None;
        };
        let mut found = LineMatch::new(
            kind,
            PAYMENT,
            Some(op),
            60,
            format!("{text}: ключові слова в призначенні; працівника не визначено"),
        );
        if let Some(e) = self.employee(line.other) {
            found.employee = Some(e.id);
            found.confidence = 85;
            found.reason = format!("{text}: працівник «{}»", e.name);
        }
        Some(found)
    }

    /// Rule 7: an invoice named in the purpose: the payer is its customer unless the line says it
    /// is somebody else. Otherwise the line is not recognized (rule 8).
    fn named_invoice(&self, line: &Line<'_>) -> LineMatch {
        let invoice = match line.dir {
            Direction::In => {
                self.open_invoice(Side::Customer, &line.doc.purpose, None, line.doc.date)
            }
            Direction::Out => None,
        };
        let customer = invoice
            .and_then(|inv| inv.counterparty)
            .and_then(|id| self.cards.get(&id));
        let (Some(invoice), Some(customer)) = (invoice, customer) else {
            return self.not_recognized(line);
        };
        if somebody_else(line.other, customer) {
            let mut found = self.not_recognized(line);
            found.reason.push_str(&format!(
                "; у призначенні — рахунок № {} від {} покупця «{}»: якщо платять за нього, оберіть його вручну",
                invoice.number,
                kernel::format_date_ua(invoice.date),
                customer.name
            ));
            return found;
        }

        let mut found = LineMatch::new(
            "invoice",
            RECEIPT,
            Some(Op::CustomerPayment),
            60,
            format!(
                "Контрагента не знайдено за кодом і IBAN; визначено за рахунком № {} від {}",
                invoice.number,
                kernel::format_date_ua(invoice.date)
            ),
        );
        found.counterparty = Some(customer.id);
        found.contract = invoice.contract;
        found.invoice = Some(invoice.id);
        found
    }

    /// Rule 8: what the line says of its unknown party.
    fn not_recognized(&self, line: &Line<'_>) -> LineMatch {
        let other = line.other;
        let account = if other.wrong_iban() {
            format!("{}, що не є правильним IBAN", other.iban)
        } else {
            other.iban.clone()
        };
        let who = match (other.code.is_empty(), other.iban.is_empty()) {
            (false, false) => format!("з кодом {} і рахунком {account}", other.code),
            (false, true) => format!("з кодом {}", other.code),
            (true, false) => format!("з рахунком {account}"),
            (true, true) => "без коду і рахунку".to_string(),
        };
        let op = match line.dir {
            Direction::In => Op::OtherIncome,
            Direction::Out => Op::OtherExpense,
        };
        let mut found = LineMatch::new(
            "unknown",
            money_document(line.dir),
            Some(op),
            0,
            format!(
                "Не розпізнано: контрагента «{}» {who} немає в довіднику — рядок потребує розгляду",
                other.name
            ),
        );
        if let Some(cp) = self.holder_of_account(other) {
            found.reason.push_str(&format!(
                "; рахунок записано в картці «{}» з іншим кодом {} — перевірте картку",
                cp.name, cp.code
            ));
        }
        found
    }

    /// Match for a known counterparty: payment or refund, loan, contract and invoice.
    pub fn counterparty_match(
        &self,
        ctx: &ReadCtx<'_>,
        doc: &StatementDoc,
        dir: Direction,
        party: KnownParty<'_>,
        purpose: &str,
    ) -> Result<LineMatch> {
        let contracts = party_contracts(ctx, &self.org, Ref::new(party.id), dir, doc.date)?;
        let own_currency = self.in_own_currency(&contracts);
        if let Some(loan) = self.loan_match(&contracts, &own_currency, dir, party, purpose) {
            return Ok(loan);
        }

        let side = match dir {
            Direction::In => Side::Customer,
            Direction::Out => Side::Supplier,
        };
        let invoice = self.open_invoice(side, &doc.purpose, Some(party.id), doc.date);
        let money = money_of(purpose, dir, &own_currency, invoice.map(|i| i.contract));
        if let Some(found) = contract_match(dir, party, &money) {
            return Ok(found);
        }

        let ordinary: Vec<PartyContract> = contracts
            .into_iter()
            .filter(|c| !c.is_financial())
            .collect();

        let has_sale = ordinary.iter().any(|c| c.kind == "SALE");
        let has_purchase = ordinary.iter().any(|c| c.kind == "PURCHASE");
        let (op, expected, mut confidence): (Op, &str, u8) = match dir {
            Direction::In if has_purchase && !has_sale => (Op::SupplierRefund, "PURCHASE", 70),
            Direction::In => (Op::CustomerPayment, "SALE", 95),
            Direction::Out if has_sale && !has_purchase => (Op::CustomerRefund, "SALE", 70),
            Direction::Out => (Op::SupplierPayment, "PURCHASE", 95),
        };
        if op.is_refund() && purpose.contains("поверн") {
            confidence = 85;
        }
        if party.how == "за IBAN" {
            confidence = confidence.saturating_sub(5);
        }
        let mut found = LineMatch::new(
            "counterparty",
            money_document(dir),
            Some(op),
            confidence,
            format!(
                "{}: контрагент «{}» знайдено {}",
                op.label(),
                party.name,
                party.how
            ),
        );
        found.counterparty = Some(party.id);

        // A refund does not pay the invoice.
        if matches!(op, Op::CustomerPayment | Op::SupplierPayment)
            && let Some(inv) = invoice
        {
            found.invoice = Some(inv.id);
            found.contract = inv.contract;
            found.reason.push_str(&format!(
                "; оплата рахунку № {} від {}",
                inv.number,
                kernel::format_date_ua(inv.date)
            ));
            found.confidence = found.confidence.max(95);
        }
        if found.contract.is_none() {
            self.only_contract(&ordinary, expected, &money, &mut found);
        }
        Ok(found)
    }

    /// The money of a loan ([`super::loans`]): the operation by the purpose, the contract with
    /// financial terms it names or the only one. `None` for a line that is not of a loan, or that
    /// may be of a sale on credit when the party has no such contract.
    fn loan_match(
        &self,
        contracts: &[PartyContract],
        own_currency: &[PartyContract],
        dir: Direction,
        party: KnownParty<'_>,
        purpose: &str,
    ) -> Option<LineMatch> {
        let line = loan_line(purpose, dir)?;
        let contract = loan_contract(own_currency, purpose, line.op);
        if contract == LoanContract::None && !line.sure {
            return None;
        }
        let mut found = LineMatch::new(
            "loan",
            money_document(dir),
            Some(line.op),
            80,
            format!(
                "{}: контрагент «{}» ({}), ключові слова в призначенні",
                line.op.label(),
                party.name,
                party.how
            ),
        );
        found.counterparty = Some(party.id);

        match contract {
            LoanContract::Found(id) => {
                found.contract = Some(id);
                found.confidence = 90;
            }
            LoanContract::Several => {
                found.confidence = 60;
                found.check = true;
                found
                    .reason
                    .push_str("; знайдено кілька договорів — оберіть потрібний");
            }
            // A loan received may be kept under a contract without financial terms.
            LoanContract::None if matches!(line.op, Op::Loan | Op::LoanRepayment) => {
                let mut other = contracts
                    .iter()
                    .filter(|c| c.kind == "OTHER" && !c.is_financial());
                if let (Some(only), None) = (other.next(), other.next()) {
                    found.contract = Some(only.id);
                }
            }
            LoanContract::None => {
                found.confidence = 60;
                found.reason.push_str(
                    "; договору позики з фінансовими умовами не знайдено — створіть його й укажіть перед проведенням",
                );
            }
        }
        Some(found)
    }

    /// The commission under a contract with financial terms of a known party.
    fn contract_fee(&self, ctx: &ReadCtx<'_>, line: &Line<'_>) -> Result<Option<LineMatch>> {
        if line.bank_fee().is_none() {
            return Ok(None);
        }
        let Some((cp, how)) = self.counterparty(line.other) else {
            return Ok(None);
        };
        let party = KnownParty {
            id: cp.id,
            name: &cp.name,
            how,
        };
        let contracts = party_contracts(ctx, &self.org, Ref::new(cp.id), line.dir, line.doc.date)?;
        let fee = fee_of_contract(&line.purpose, &self.in_own_currency(&contracts));
        Ok(fee.and_then(|money| contract_match(line.dir, party, &money)))
    }

    /// The contracts in the currency of the account: those its money may be under.
    fn in_own_currency(&self, contracts: &[PartyContract]) -> Vec<PartyContract> {
        contracts
            .iter()
            .filter(|c| c.currency == self.holder.currency)
            .cloned()
            .collect()
    }

    /// The contract that the purpose names (`money`), if the operation may be under it, or the only
    /// one of the kind `expected` in the currency of the account; with none or several, the line says
    /// so and is less sure.
    fn only_contract(
        &self,
        contracts: &[PartyContract],
        expected: &str,
        money: &Money,
        found: &mut LineMatch,
    ) {
        let named = |c: &PartyContract| {
            *money
                == Money::Ordinary {
                    contract: Some(c.id),
                }
        };
        let fits = |c: &PartyContract| c.kind == expected || c.terms == Terms::ByActs;
        if let Some(contract) = contracts.iter().find(|c| named(c) && fits(c)) {
            found.contract = Some(contract.id);
            return;
        }
        let suitable: Vec<Id> = contracts
            .iter()
            .filter(|c| c.kind == expected && c.currency == self.holder.currency)
            .map(|c| c.id)
            .collect();
        let problem = match suitable.as_slice() {
            [only] => {
                found.contract = Some(*only);
                return;
            }
            [] => "; договір не знайдено — вкажіть його перед проведенням",
            _ => "; знайдено кілька договорів — оберіть потрібний",
        };
        found.confidence = found.confidence.saturating_sub(20);
        found.reason.push_str(problem);
    }
}

/// The line of a contract with financial terms: its operation, or what the accountant decides.
/// `None` for ordinary money.
fn contract_match(dir: Direction, party: KnownParty<'_>, money: &Money) -> Option<LineMatch> {
    let other = match dir {
        Direction::In => Op::OtherIncome,
        Direction::Out => Op::OtherExpense,
    };
    let (contract, op, confidence, reason) = match money {
        Money::Settled { contract, op, by } => {
            let (confidence, why) = by.weight();
            let reason = format!(
                "{}: контрагент «{}» ({}); {why}",
                op.label(),
                party.name,
                party.how,
            );
            (Some(*contract), *op, confidence, reason)
        }
        Money::Doubtful { contract, op, why } => (
            *contract,
            // Without an operation the line names no debt until the accountant chooses.
            match op {
                Some(op) => *op,
                None => other,
            },
            50,
            format!(
                "Перевірте вид операції й договір: контрагент «{}» ({}); {why}",
                party.name, party.how
            ),
        ),
        Money::Ordinary { .. } => return None,
    };
    let kind = if matches!(op, Op::Loan | Op::LoanRepayment | Op::LoanFee) {
        "loan"
    } else {
        "counterparty"
    };

    let mut found = LineMatch::new(kind, money_document(dir), Some(op), confidence, reason);
    if party.how == "за IBAN" {
        found.confidence = confidence.saturating_sub(5);
    }
    found.counterparty = Some(party.id);
    found.contract = contract;
    found.check = matches!(money, Money::Doubtful { .. });
    Some(found)
}

/// The documents of the module that a line becomes.
const RECEIPT: &str = "cash.bank_receipt";
const PAYMENT: &str = "cash.bank_payment";

/// The bank document of money in the direction `dir`.
fn money_document(dir: Direction) -> &'static str {
    match dir {
        Direction::In => RECEIPT,
        Direction::Out => PAYMENT,
    }
}

/// A line of the statement as the rules read it.
struct Line<'a> {
    doc: &'a StatementDoc,
    dir: Direction,
    /// The party on the other side of the money.
    other: &'a Party,
    /// The account of the other party, if it is a right IBAN (`Party::account`).
    iban: Option<Iban>,
    /// The purpose in lower case.
    purpose: String,
}

impl<'a> Line<'a> {
    fn of(doc: &'a StatementDoc, dir: Direction) -> Line<'a> {
        let other = match dir {
            Direction::In => &doc.payer,
            Direction::Out => &doc.payee,
        };
        Line {
            doc,
            dir,
            other,
            iban: other.account().map(|a| a.iban().clone()),
            purpose: lower(&doc.purpose),
        }
    }

    /// Whether the purpose has one of `words`.
    fn names(&self, words: &[&str]) -> bool {
        has_any(&self.purpose, words)
    }

    /// Rule 3: the commission of the bank.
    fn bank_fee(&self) -> Option<LineMatch> {
        (self.dir == Direction::Out && self.names(FEE_WORDS)).then(|| {
            LineMatch::new(
                "bankFee",
                PAYMENT,
                Some(Op::BankFee),
                90,
                "Банківська комісія: ключові слова в призначенні",
            )
        })
    }

    /// Rule 4: a currency purchase.
    fn currency_purchase(&self) -> Option<LineMatch> {
        let purchase = self.dir == Direction::Out
            && self.purpose.contains("купівл")
            && self.purpose.contains("валют");
        purchase.then(|| {
            LineMatch::new(
                "currencyPurchase",
                "cash.currency_purchase",
                None,
                80,
                "Купівля іноземної валюти: ключові слова в призначенні",
            )
        })
    }

    /// Rule 4: cash withdrawn from the account or deposited to it.
    fn cash(&self) -> Option<LineMatch> {
        let (words, op, reason): (&[&str], _, _) = match self.dir {
            Direction::Out => (
                &["зняття готівки", "видача готівки", "отримання готівки"],
                Op::CashWithdrawal,
                "Зняття готівки: ключові слова в призначенні",
            ),
            Direction::In => (
                &[
                    "внесення готівки",
                    "здача готівки",
                    "інкасац",
                    "торгова виручка",
                    "торгової виручки",
                ],
                Op::CashDeposit,
                "Внесення готівки: ключові слова в призначенні",
            ),
        };
        self.names(words)
            .then(|| LineMatch::new("cash", money_document(self.dir), Some(op), 80, reason))
    }
}

/// The invoices of the organization on `side` with the amounts already paid against them, in the
/// currency of each invoice (П(С)БО 21 п. 4, 5: an operation in a foreign currency is kept in it).
/// A receipt pays in the currency of its account or cash desk, which is the currency of its
/// contract (`money_common::validate::check_contract`); a receipt in a currency other than the
/// invoice's does not pay it.
fn load_invoices(ctx: &ReadCtx<'_>, org: &Id, side: Side) -> Result<Vec<InvoiceRef>> {
    use crate::queries::invoice_payments::{SupplierPaper, invoices, paid_of, returned_of};
    let docs = invoices(ctx, org, side)?;
    // What the receipts paid, by the single convention of the program: the same one that the port
    // `module_sdk_ledger::ports::InvoicePayments` gives the trade module.
    let paid = paid_of(ctx, org, docs.iter().map(|(_, k)| k), None)?;
    let returned = returned_of(ctx, org, side)?;
    docs.into_iter()
        .map(|(d, k)| {
            let number = match side {
                Side::Customer => Some(d.number.clone()),
                Side::Supplier => SupplierPaper::of(&d)?.number,
            };
            // An invoice is found by the number in the purpose alone, so one without the number of
            // the supplier is not a candidate.
            let Some(number) = number else {
                return Ok(None);
            };
            Ok(Some(InvoiceRef {
                id: d.id,
                side,
                number,
                date: d.date,
                counterparty: k.party,
                // The contract of an invoice of any module: the key of the capability
                // (`module_sdk_ledger::cash::PaidDealView`, plan §4б).
                contract: d.header.read(PaidDealView::F.contract)?.map(|r| r.id()),
                // A document without a total has nothing to pay (a blank total reads as zero).
                total: d.totals.get_amount("total")?,
                // saturate: a key without movements has a zero balance
                paid: paid.get(&d.id).copied().unwrap_or(Amount::ZERO),
                returned: match returned.get(&d.id) {
                    Some(returned) => *returned,
                    None => Amount::ZERO,
                },
                currency: k.currency,
            }))
        })
        .filter_map(Result::transpose)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tax_with_a_dated_kyiv_account_is_paid_to_any_account_of_its_code() {
        // The card keeps the account of 11011700 in use until 01.07.2026; a line of 20.11.2026 paid
        // to the account of 01.07–31.12.2026 is the same tax.
        let regular = "UA328999980313020198000026001";
        let temporary = "UA868999980313131029000026001";
        let account = |iban: &str, from: Option<&str>, to: Option<&str>| {
            module_sdk_ledger::cash::treasury::TreasuryAccount::new(
                "11011700",
                "ГУК у м.Києві/м.Київ/11011700",
                "37993783",
                iban,
                from.map(|d| d.parse().unwrap()),
                to.map(|d| d.parse().unwrap()),
            )
        };
        let accounts = [
            account(regular, None, Some("2026-06-30")),
            account(temporary, Some("2026-07-01"), Some("2026-12-31")),
            account(regular, Some("2027-01-01"), None),
        ];
        let ibans = payee_ibans(&accounts, Some(regular));
        assert!(ibans.contains(&iban_of(temporary).unwrap()));
        assert!(ibans.contains(&iban_of(regular).unwrap()));
        // An account entered by the accountant is the only one.
        let own = "UA058999980314080699000026002";
        assert_eq!(
            payee_ibans(&accounts, Some(own)),
            vec![iban_of(own).unwrap()]
        );
        assert!(payee_ibans(&accounts, None).is_empty());
    }

    #[test]
    fn a_payer_is_compared_by_the_code_then_by_the_name() {
        let card = |name: &str, code: &str| CounterpartyRef {
            id: Id::new(),
            name: name.into(),
            code: code.into(),
        };
        let party = |name: &str, code: &str| Party {
            name: name.into(),
            code: code.into(),
            ..Party::default()
        };
        let known = card("ТОВ «Альфа»", "41000001");
        let blank = card("ТОВ «Ясен-Торг»", "");
        for (p, c, expected) in [
            (party("ТОВ «Інша назва»", "41000001"), &known, false),
            (party("ТОВ «Альфа»", "43000030"), &known, true),
            // A person without his own code: the name tells.
            (party("Альфа", "0000000000"), &known, false),
            (party("Іваненко Іван", "9999999999"), &known, true),
            (party("", ""), &known, false),
            (
                party(
                    "ТОВАРИСТВО З ОБМЕЖЕНОЮ ВІДПОВІДАЛЬНІСТЮ \"ЯСЕН-ТОРГ\"",
                    "43000030",
                ),
                &blank,
                false,
            ),
            (party("ТОВ «Клен»", "43000030"), &blank, true),
        ] {
            assert_eq!(somebody_else(&p, c), expected, "{p:?} — {c:?}");
        }
    }

    #[test]
    fn confidence_labels() {
        assert_eq!(confidence_label(95), "висока");
        assert_eq!(confidence_label(70), "середня");
        assert_eq!(confidence_label(50), "низька");
        assert_eq!(confidence_label(0), "не розпізнано");
    }
}

/// A counterparty of the directory a statement line is matched to ([`Lookup::counterparty_match`]):
/// its id, its name and how it was found («за кодом ЄДРПОУ/РНОКПП», «за IBAN»…).
#[derive(Debug, Clone, Copy)]
pub struct KnownParty<'a> {
    pub id: Id,
    pub name: &'a str,
    pub how: &'a str,
}
