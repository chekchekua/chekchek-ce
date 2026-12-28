//! Posting of «Переведення боргу» by the role of the organization (see the table in the
//! documentation of the type).

use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::{Moved, Transfer};
use module_sdk_ledger::typed::{Account, TypedRow};

use super::{DebtTransferRole, F, deals, role};
use crate::documents::common::party_change::{
    OtherParty, balance_before, move_settlement, no_advance, within_debt,
};
use crate::documents::common::{Deal, SettlementMove, Side};
use crate::model::accounts::TradeAccounts;

pub(super) fn post(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let role = role(doc)?;
    let mut set = MovementSet::new();
    let posting = Posting {
        ctx,
        doc,
        amount: doc.header.read_req(F.amount)?,
        content: format!("Переведення боргу, {}", doc.number),
    };

    let (old, new) = deals(ctx, doc)?;
    match (role, &old, &new) {
        (DebtTransferRole::Creditor, Some(from), Some(to)) => {
            posting.move_debt(&mut set, from, to)?;
        }
        (DebtTransferRole::OriginalDebtor, Some(creditor), _) => {
            posting.give_debt(&mut set, creditor)?;
        }
        (DebtTransferRole::NewDebtor, _, _) => posting.take_debt(&mut set)?,
        (DebtTransferRole::Creditor | DebtTransferRole::OriginalDebtor, _, _) => {
            return Err(Error::internal("сторони переведення боргу не прочитано"));
        }
    }

    Ok(set)
}

/// The posting of the transfer `doc`: what the roles share.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    amount: Amount,
    content: String,
}

impl Posting<'_, '_> {
    /// We are the creditor: the debt of the buyer passes from the original debtor to the new one.
    fn move_debt(&self, set: &mut MovementSet, from: &Deal, to: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, from, Side::Customer)?;
        let taker = balance_before(self.ctx, to, Side::Customer)?;
        Error::check(
            within_debt(self.amount, &before, Side::Customer, F.amount.name())
                .into_iter()
                .chain(no_advance(&taker, F.new_contract.name()))
                .collect(),
        )?;

        let acc = TradeAccounts::from_policy(&self.ctx.policy()?)?;
        move_settlement(
            set,
            &acc.settlements,
            &Transfer {
                side: Side::Customer,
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

    /// We are the original debtor: our debt to the supplier is settled without money. The new
    /// debtor pays it, and we owe the new debtor instead (Інструкція № 291, 685 «за іншими
    /// операціями»).
    fn give_debt(&self, set: &mut MovementSet, creditor: &Deal) -> Result<()> {
        let before = balance_before(self.ctx, creditor, Side::Supplier)?;
        let mut errors: Vec<FieldError> =
            within_debt(self.amount, &before, Side::Supplier, F.amount.name())
                .into_iter()
                .collect();
        let new_debtor = self.new_party(&mut errors)?;
        Error::check(errors)?;

        let acc = TradeAccounts::from_policy(&self.ctx.policy()?)?;
        let payable = Account::parse(
            acc.settlements
                .debt(Side::Supplier, creditor.foreign_accounts()),
            &self.ctx.chart()?,
        )?;
        SettlementMove::of(creditor, Side::Supplier)
            .sign(-1)
            .valued(Valued::in_uah(self.amount))
            .vat(before.debt_vat_share(self.amount))
            .entry(
                GlEntry::between(
                    payable,
                    module_sdk_ledger::acc::OTHER_CREDITORS.account(),
                    self.amount,
                )
                .dr_subs(creditor.parties())
                .cr_subs(new_debtor.subs())
                .content(self.content.clone()),
            )
            .post(set);
        Ok(())
    }

    /// We are the new debtor: we owe the creditor the debt we took over, and the original debtor
    /// owes us compensation for it (Інструкція № 291: 377, 685 — інші розрахунки).
    fn take_debt(&self, set: &mut MovementSet) -> Result<()> {
        let mut errors = Vec::new();
        let creditor = OtherParty::read(
            self.ctx,
            self.doc.header.read_req(F.counterparty)?,
            self.doc.header.read(F.contract)?,
            F.contract.name(),
            &mut errors,
        )?;
        let debtor = self.new_party(&mut errors)?;
        Error::check(errors)?;

        set.entry(
            GlEntry::between(
                module_sdk_ledger::acc::OTHER_DEBTORS.account(),
                module_sdk_ledger::acc::OTHER_CREDITORS.account(),
                self.amount,
            )
            .dr_subs(debtor.subs())
            .cr_subs(creditor.subs())
            .content(self.content.clone()),
        );
        Ok(())
    }

    /// The new party of the document and its contract, a party to other settlements.
    fn new_party(&self, errors: &mut Vec<FieldError>) -> Result<OtherParty> {
        OtherParty::read(
            self.ctx,
            self.doc.header.read_req(F.new_counterparty)?,
            self.doc.header.read(F.new_contract)?,
            F.new_contract.name(),
            errors,
        )
    }
}
