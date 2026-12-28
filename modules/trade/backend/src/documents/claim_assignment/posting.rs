//! Posting of «Відступлення права вимоги» by the role of the organization (see the table in the
//! documentation of the type).

use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{Moved, Transfer};
use module_sdk_ledger::typed::{Account, TypedRow};
use module_sdk_ledger::vat::attrs::VatEventAttrs;
use module_sdk_ledger::vat::{VAT_EVENT_NOT_OBJECT, VAT_NOT_OBJECT, VatEvent, VatRate, VatRates};

use super::{AssignmentRole, F, advance_right, deals, role};
use crate::documents::codes::CLAIM_ASSIGNMENT;
use crate::documents::common::party_change::{
    OtherParty, advance_vat, balance_before, move_settlement, no_advance, no_debt, within_advance,
    within_debt, within_paid_advance,
};
use crate::documents::common::{Deal, SettlementMove, Side};
use crate::model::accounts::TradeAccounts;

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let role = role(doc)?;
    let mut set = MovementSet::new();
    let posting = Posting::of(ctx, doc)?;

    let (old, new) = deals(ctx, doc)?;
    match (role, &old, &new) {
        (AssignmentRole::Assignor, Some(debtor), _) => posting.sell_claim(&mut set, debtor)?,
        (AssignmentRole::Debtor, Some(from), Some(to)) => posting.move_debt(&mut set, from, to)?,
        (AssignmentRole::AdvanceDebtor, Some(from), Some(to)) => {
            posting.move_advance(&mut set, from, to)?;
        }
        (AssignmentRole::AdvanceAssignor, Some(supplier), _) => {
            posting.sell_advance(&mut set, supplier)?;
        }
        (AssignmentRole::Assignee, _, _) => posting.buy_claim(&mut set)?,
        (
            AssignmentRole::Assignor
            | AssignmentRole::Debtor
            | AssignmentRole::AdvanceDebtor
            | AssignmentRole::AdvanceAssignor,
            _,
            _,
        ) => {
            return Err(Error::internal(
                "сторони відступлення права вимоги не прочитано",
            ));
        }
    }

    Ok(set)
}

/// The posting of the assignment `doc`: what the roles share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    amount: Amount,
    /// The price of the claim; zero for an assignment without compensation (пп. 14.1.255 ПКУ).
    price: Amount,
    acc: TradeAccounts,
    chart: Chart,
    content: String,
}

impl<'a, 'c> Posting<'a, 'c> {
    fn of(ctx: &'a PostingCtx<'c>, doc: &'a Document) -> Result<Self> {
        Ok(Posting {
            ctx,
            doc,
            amount: doc.header.read_req(F.amount)?,
            // saturate: without a price the assignment is without compensation (пп. 14.1.255 ПКУ);
            // `buy_claim` requires the price from the new creditor
            price: doc.header.read(F.price)?.unwrap_or(Amount::ZERO),
            content: format!("Відступлення права вимоги, {}", doc.number),
            acc: TradeAccounts::from_policy(&ctx.policy()?)?,
            chart: ctx.chart()?,
        })
    }

    /// The first party of the document and its contract, when it is a party to other settlements.
    fn first_party(&self, errors: &mut Vec<FieldError>) -> Result<OtherParty> {
        OtherParty::read(
            self.ctx,
            self.doc.header.read_req(F.counterparty)?,
            self.doc.header.read(F.contract)?,
            F.contract.name(),
            errors,
        )
    }

    /// The new party of the document and its contract, when it is a party to other settlements.
    fn new_party(&self, errors: &mut Vec<FieldError>) -> Result<OtherParty> {
        OtherParty::read(
            self.ctx,
            self.doc.header.read_req(F.new_counterparty)?,
            self.doc.header.read(F.new_contract)?,
            F.new_contract.name(),
            errors,
        )
    }

    /// We, the original creditor, sell the claim to `debtor`.
    fn sell_claim(&self, set: &mut MovementSet, debtor: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, debtor, Side::Customer)?;
        let mut errors: Vec<FieldError> =
            within_debt(self.amount, &before, Side::Customer, F.amount.name())
                .into_iter()
                .collect();
        let assignee = self.new_party(&mut errors)?;
        Error::check(errors)?;

        self.sale_income(set, assignee)?;

        // The claim leaves the books at its face value, as the cost of the claim sold.
        let account = self
            .acc
            .settlements
            .debt(Side::Customer, debtor.foreign_accounts());
        SettlementMove::of(debtor, Side::Customer)
            .sign(-1)
            .valued(Valued::in_uah(self.amount))
            .vat(before.debt_vat_share(self.amount))
            .entry(self.claim_cost(debtor, account)?)
            .post(set);
        Ok(())
    }

    /// The income from the sale of a claim or of an advance: the price the new creditor owes us.
    fn sale_income(&self, set: &mut MovementSet, buyer: OtherParty) -> Result<()> {
        if !self.price.is_positive() {
            return Ok(());
        }

        // пп. 196.1.5 ПКУ: the assignment is not an object of VAT, its price is the volume of line 5
        // of the VAT return and of table 1 of Д4.
        if self.ctx.is_vat_payer(&self.doc.org, self.doc.date)? {
            set.movement(not_object_event(self.ctx, self.doc, buyer, self.price)?);
        }
        set.entry(
            GlEntry::between(
                module_sdk_ledger::acc::OTHER_DEBTORS.account(),
                module_sdk_ledger::acc::OTHER_CURRENT_ASSET_SALES_INCOME.account(),
                self.price,
            )
            .dr_subs(buyer.subs())
            .content(self.content.clone()),
        );
        Ok(())
    }

    /// The claim to `party` leaves the settlement account `account` as the cost of the claim sold.
    fn claim_cost(&self, party: &Deal, account: &str) -> Result<GlEntry> {
        Ok(GlEntry::between(
            module_sdk_ledger::acc::COST_OF_MATERIALS_SOLD.account(),
            Account::parse(account, &self.chart)?,
            self.amount,
        )
        .cr_subs(party.parties())
        .content(self.content.clone()))
    }

    /// We are the debtor: our debt passes from the original creditor to the new one.
    fn move_debt(&self, set: &mut MovementSet, from: &Deal, to: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, from, Side::Supplier)?;
        let taker = balance_before(self.ctx, to, Side::Supplier)?;
        Error::check(
            within_debt(self.amount, &before, Side::Supplier, F.amount.name())
                .into_iter()
                .chain(no_advance(&taker, F.new_contract.name()))
                .collect(),
        )?;

        move_settlement(
            set,
            &self.acc.settlements,
            &Transfer {
                side: Side::Supplier,
                moved: Moved::Debt,
                from,
                to,
                amount: self.amount,
                vat: before.debt_vat_share(self.amount),
            },
            self.content.clone(),
        );
        Ok(())
    }

    /// The advance received with its VAT passes to the new buyer; no tax document (п. 187.1, 192.1,
    /// пп. 196.1.5 ПКУ).
    fn move_advance(&self, set: &mut MovementSet, from: &Deal, to: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, from, Side::Customer)?;
        let taker = balance_before(self.ctx, to, Side::Customer)?;
        Error::check(
            within_advance(self.amount, &before, F.amount.name())
                .into_iter()
                .chain(no_debt(&taker, F.new_contract.name()))
                .collect(),
        )?;

        let vat = before.advance_vat_share(self.amount);
        move_settlement(
            set,
            &self.acc.settlements,
            &Transfer {
                side: Side::Customer,
                moved: Moved::Advance,
                from,
                to,
                amount: self.amount,
                vat,
            },
            self.content.clone(),
        );
        if vat.is_positive() {
            advance_vat(self.ctx, Side::Customer, from, to, vat, &self.content, set)?;
        }
        Ok(())
    }

    /// We sell our right to the goods for the advance paid to `supplier`: the advance leaves the
    /// books, and the tax credit of its VAT is compensated (пп. «а» п. 198.5 ПКУ).
    fn sell_advance(&self, set: &mut MovementSet, supplier: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, supplier, Side::Supplier)?;
        let mut errors: Vec<FieldError> =
            within_paid_advance(self.amount, &before, F.amount.name())
                .into_iter()
                .collect();
        let buyer = self.new_party(&mut errors)?;
        Error::check(errors)?;

        self.sale_income(set, buyer)?;

        // The assigned advance leaves the books as the cost of the claim sold; for the first event,
        // the advance given away is consumed (`Cover::transfer`).
        SettlementMove::of(supplier, Side::Supplier)
            .valued(Valued::in_uah(self.amount))
            .vat(before.advance_vat_share(self.amount))
            .entry(self.claim_cost(supplier, self.acc.settlements.advance(Side::Supplier))?)
            .post(set);
        if self.ctx.is_vat_payer(&self.doc.org, self.doc.date)? {
            self.compensate_credit(set, supplier, before.advance())?;
        }
        Ok(())
    }

    /// The liabilities that compensate the tax credit of the assigned part of `advance`: on the
    /// credit held now, and on the one that arises later.
    fn compensate_credit(
        &self,
        set: &mut MovementSet,
        supplier: &Deal,
        advance: Amount,
    ) -> Result<()> {
        let (ctx, doc, amount) = (self.ctx, self.doc, self.amount);
        let now = advance_right::assigned(
            ctx,
            doc,
            supplier,
            (advance_right::credit_held(ctx, supplier)?, amount, advance),
        )?;
        advance_right::post(ctx, doc, supplier, (amount, now), None, set)?;

        // A tax invoice on the advance registered after the assignment gives liabilities in the
        // period the credit arises (п. 198.5 ПКУ); all of them together are no more than the VAT of
        // the part assigned.
        let part_vat = advance_right::part_vat(ctx, doc, supplier, amount)?;
        let mut left = (part_vat - now).max_of(Amount::ZERO);
        for (date, credit) in advance_right::credit_later(ctx, doc, supplier)? {
            let later = advance_right::share(credit, amount, advance)?.min_of(left);
            left -= later;
            advance_right::post(ctx, doc, supplier, (amount, later), Some(date), set)?;
        }
        Ok(())
    }

    /// We, the new creditor, buy the claim. The acquired claim is an asset at its cost, which is
    /// the price (НП(С)БО 13 п. 29, НП(С)БО 10 п. 5 (unverified)); the excess of the face value is
    /// income when it is collected (НП(С)БО 15 п. 5).
    fn buy_claim(&self, set: &mut MovementSet) -> Result<()> {
        let mut errors = Vec::new();
        let assignor = self.first_party(&mut errors)?;
        let debtor = self.new_party(&mut errors)?;
        if !self.price.is_positive() {
            errors.push(F.price.error(
                "Зазначте ціну, за яку ми набуваємо вимогу: за нею вимогу визнають активом (НП(С)БО 10 п. 5)",
            ));
        }
        Error::check(errors)?;

        set.entry(
            GlEntry::between(
                module_sdk_ledger::acc::OTHER_DEBTORS.account(),
                module_sdk_ledger::acc::OTHER_CREDITORS.account(),
                self.price,
            )
            .dr_subs(debtor.subs())
            .cr_subs(assignor.subs())
            .content(self.content.clone()),
        );
        Ok(())
    }
}

/// The name of the operation in table 1 of Д4 (графа 2).
const NOT_OBJECT_OPERATION: &str = "Відступлення права вимоги";

/// The norm of the Code in table 1 of Д4 (графа 3): «операції з … відступлення права вимоги»
/// are not an object of VAT (пп. 196.1.5 ПКУ).
const NOT_OBJECT_NORM: &str = "пп. 196.1.5 ПКУ";

/// The `vat_events` event `NOT_OBJECT` for the sale of a claim by its original creditor: the price,
/// without VAT, to the new creditor and its contract.
fn not_object_event(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    assignee: OtherParty,
    price: Amount,
) -> Result<RegMovement> {
    let rates = VatRates::on(ctx, doc.date)?;
    // The operation and its norm go into графи 2 and 3 of table 1 of Д4.
    let attrs = VatEventAttrs {
        vat_rate: Some(VatRate::NotObject),
        doc_type: Some(CLAIM_ASSIGNMENT.to_string()),
        not_object_operation: Some(NOT_OBJECT_OPERATION.to_string()),
        not_object_norm: Some(NOT_OBJECT_NORM.to_string()),
        ..VatEventAttrs::default()
    };
    Ok(VatEvent::out(VAT_EVENT_NOT_OBJECT)
        .party(
            assignee.counterparty.id(),
            assignee.contract.map(|c| c.id()),
        )
        .amounts(price, Amount::ZERO)
        .rate(&rates, VAT_NOT_OBJECT)
        .attrs(attrs)
        .movement())
}
