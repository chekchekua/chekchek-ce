//! What the documents that replace a party to an obligation share: «Переведення боргу»
//! (`trade.debt_transfer`), «Відступлення права вимоги» (`trade.claim_assignment`) and
//! «Правонаступництво» (`trade.succession`). A document entered «на підставі» keeps the party of
//! its base, and the party to an obligation changes only through a document made for that change.
//!
//! The obligation stays the same and only its party changes (ЦКУ ст. 514: the new creditor takes
//! the rights «в обсязі і на умовах, що існували на момент переходу цих прав»; ст. 520, 522: the
//! new debtor takes the same debt with the objections of the original one; ст. 262: the limitation
//! period runs on). So the balance keeps its account **(unverified)** and carries the first event
//! of VAT with it (`module_sdk_ledger::settlements::transfer`,
//! `module_sdk_ledger::vat::cover::Cover::transfer`). The replacement itself is not an object of
//! VAT (пп. 196.1.5 ПКУ — відступлення права вимоги, переведення боргу; пп. 196.1.7 —
//! реорганізація), and the tax invoice of the supply stays with its buyer (пп. «д» п. 201.1 ПКУ).
//!
//! **Advances.** A succession moves both the advance received and our advance (ЦКУ ст. 104:
//! everything passes to the successor). By an agreement only the advance received moves, through
//! «Відступлення права вимоги» ([`super::super::claim_assignment::AssignmentRole::AdvanceDebtor`]:
//! the buyer assigned its claim to the goods). The supplier adjusts nothing: the liability arose on
//! the advance (п. 187.1 ПКУ), a replacement of the buyer is none of the grounds of an adjustment
//! (п. 192.1), the tax invoice on the advance stays with the original buyer, and the new one has no
//! tax credit for it (п. 198.6). Our advance to a supplier (371 / 644) does not move to another
//! supplier or buyer. Instead, we assign our right to the goods by «Відступлення права вимоги» with
//! a separate role ([`super::super::claim_assignment::AssignmentRole::AdvanceAssignor`]): the
//! advance leaves the books, and its tax credit is compensated by the liabilities of пп. «а»
//! п. 198.5 ПКУ. «Переведення боргу» rejects it (there is no debt). Only hryvnia contracts with
//! residents are supported.

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::format;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::deal;
use module_sdk_ledger::settlements::{Balance, Deal, SettlementAccounts, Side, Transfer};
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};
use module_sdk_ledger::vat::Kind643;
use module_sdk_ledger::vat::balance_kind;

use crate::documents::claim_assignment::AssignmentRole;

/// The error message for a currency contract or a nonresident party.
const HRYVNIA_RESIDENT: &str = "Заміну сторони зобов'язання програма поки оформлює лише за гривневими договорами з резидентами: валютний борг має свій курс і курсові різниці за договором (НП(С)БО 21)";

/// A currency contract or a nonresident party of `deal` refused on `field`.
pub(crate) fn hryvnia_resident(deal: &Deal, field: &str, errors: &mut Vec<FieldError>) {
    if deal.foreign() || deal.nonresident {
        errors.push(FieldError::new(field, HRYVNIA_RESIDENT));
    }
}

/// The error of a contract whose kind is not one of the kinds of `side`.
fn wrong_kind(
    ctx: &dyn PostingReads,
    side: Side,
    contract: &CatalogItem,
    path: &str,
) -> Result<Option<FieldError>> {
    let kinds = ctx.settlements().contract_kinds(side);
    let kind = contract.data.read(ContractData::F.kind)?;
    if kind.is_some_and(|k| kinds.contains(&k.as_str())) {
        return Ok(None);
    }
    Ok(Some(FieldError::new(
        path,
        format!(
            "Договір «{}» не підходить для розрахунків зі стороною «{}»",
            contract.name,
            side.label()
        ),
    )))
}

/// The deal of a contract of a row: of the organization and of the counterparty, of a kind of
/// the side (`module_sdk_ledger::settlements::load_deal` for a row).
pub(crate) fn row_deal(
    ctx: &dyn PostingReads,
    doc: &Document,
    side: Side,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
    path: &str,
    errors: &mut Vec<FieldError>,
) -> Result<Option<Deal>> {
    let item = ctx.catalog_item_of(
        <module_sdk_ledger::kinds::Contract as module_sdk_ledger::typed::Kind>::CODE,
        &contract.id(),
    )?;
    let c = ContractData::F;
    let before = errors.len();
    if item.org.is_some_and(|o| o != doc.org) {
        errors.push(FieldError::new(
            path,
            format!(
                "Договір «{}» укладено іншою організацією. Оберіть договір цієї організації.",
                item.name
            ),
        ));
    }
    if item.data.read(c.counterparty)?.map(|r| r.id()) != Some(counterparty.id()) {
        errors.push(FieldError::new(
            path,
            format!(
                "Договір «{}» укладено з іншим контрагентом. Оберіть договір контрагента «{}».",
                item.name,
                ctx.repr(&counterparty.to_string())?
            ),
        ));
    }
    errors.extend(wrong_kind(ctx, side, &item, path)?);
    if errors.len() > before {
        return Ok(None);
    }
    Ok(Some(deal::deal_of(ctx, counterparty.id(), &item)?))
}

/// The amount is above zero.
pub(crate) fn positive(amount: Option<Amount>, field: &str, label: &str) -> Option<FieldError> {
    (!amount.is_some_and(Amount::is_positive))
        .then(|| FieldError::new(field, format!("{label} має бути більшою за нуль")))
}

/// Checks that the debt of a contract (`balance`, before the document) is at least `amount`. An
/// advance is not a debt (the advance of a buyer moves by «Відступлення права вимоги» with a
/// separate role; our advance to a supplier does not move by an agreement), and the new party takes
/// no more than there was (ЦКУ ст. 514, 520).
pub(crate) fn within_debt(
    amount: Amount,
    balance: &Balance,
    side: Side,
    field: &str,
) -> Option<FieldError> {
    let whose = match side {
        Side::Customer => "борг покупця",
        Side::Supplier => "наша заборгованість постачальнику",
    };
    if balance.advance().is_positive() {
        let advance = format::amount(balance.advance());
        return Some(FieldError::new(
            field,
            match side {
                Side::Customer => format!(
                    "За договором на дату документа не борг, а аванс покупця {advance}: якщо покупець відступив право на товар новому покупцю, оформіть «Відступлення права вимоги» з роллю «{}»; за реорганізації контрагента — «Правонаступництво»",
                    AssignmentRole::AdvanceDebtor.label()
                ),
                Side::Supplier => format!(
                    "За договором на дату документа не борг, а наш аванс постачальнику {advance}: аванс, сплачений постачальнику, через заміну сторони за правочином не переноситься — поверніть або зарахуйте його; якщо право на товар за авансом ми відступили новому покупцю, оформіть «Відступлення права вимоги» з роллю «{}»; за реорганізації контрагента — «Правонаступництво»",
                    AssignmentRole::AdvanceAssignor.label()
                ),
            },
        ));
    }
    (amount > balance.debt()).then(|| {
        FieldError::new(
            field,
            format!(
                "Сума {} більша, ніж {whose} за договором на дату документа ({})",
                format::amount(amount),
                format::amount(balance.debt())
            ),
        )
    })
}

/// Checks that our advance to a supplier (`balance`, before the document) is at least `amount` and
/// that the balance is not a debt: the new buyer takes the right to the goods for no more than we
/// paid (ЦКУ ст. 514).
pub(crate) fn within_paid_advance(
    amount: Amount,
    balance: &Balance,
    field: &str,
) -> Option<FieldError> {
    if balance.debt().is_positive() {
        return Some(FieldError::new(
            field,
            format!(
                "За договором на дату документа не аванс, а наша заборгованість постачальнику {}: право на товар відступають лише за сплаченим авансом; наш борг переносить «Переведення боргу»",
                format::amount(balance.debt())
            ),
        ));
    }
    if !balance.advance().is_positive() {
        return Some(FieldError::new(
            field,
            "За договором на дату документа немає сплаченого нами авансу постачальнику: право на товар відступають лише за сплаченим авансом",
        ));
    }
    (amount > balance.advance()).then(|| {
        FieldError::new(
            field,
            format!(
                "Сума {} більша за наш аванс постачальнику за договором на дату документа ({})",
                format::amount(amount),
                format::amount(balance.advance())
            ),
        )
    })
}

/// Checks that the advance of a buyer (`balance`, before the document) is at least `amount` and
/// that the balance is not a debt: the new buyer takes no more than was paid (ЦКУ ст. 514).
pub(crate) fn within_advance(amount: Amount, balance: &Balance, field: &str) -> Option<FieldError> {
    if balance.debt().is_positive() {
        return Some(FieldError::new(
            field,
            format!(
                "За договором на дату документа не аванс, а борг покупця {}: його переносить «Переведення боргу» або «Відступлення права вимоги» з роллю первісного кредитора",
                format::amount(balance.debt())
            ),
        ));
    }
    (amount > balance.advance()).then(|| {
        FieldError::new(
            field,
            format!(
                "Сума {} більша за аванс покупця за договором на дату документа ({})",
                format::amount(amount),
                format::amount(balance.advance())
            ),
        )
    })
}

/// Checks that the contract taking over an advance has no debt on the date. Otherwise the advance
/// would settle it, which is a netting the parties did not agree on, not a replacement of the
/// buyer.
pub(crate) fn no_debt(balance: &Balance, field: &str) -> Option<FieldError> {
    balance.debt().is_positive().then(|| {
        FieldError::new(
            field,
            format!(
                "За цим договором на дату документа є борг {}: аванс, що переходить, оформіть за окремим договором нового покупця",
                format::amount(balance.debt())
            ),
        )
    })
}

/// Moves the VAT of an advance along with it (`from` → `to` of `side`): the liability on 643 of an
/// advance received (Дт 643 `to` Кт 643 `from`), the tax credit on 644 of an advance issued (Дт 644
/// `from` Кт 644 `to`). It moves as much as the contract `from` holds, at most the VAT of the
/// advance (the VAT of an advance follows the advance).
pub(crate) fn advance_vat(
    ctx: &PostingCtx<'_>,
    side: Side,
    from: &Deal,
    to: &Deal,
    vat: Amount,
    content: &str,
    set: &mut MovementSet,
) -> Result<()> {
    let (account, vat_account) = match side {
        Side::Customer => (
            module_sdk_ledger::acc::TAX_LIABILITIES.code(),
            module_sdk_ledger::acc::TAX_LIABILITIES.account(),
        ),
        Side::Supplier => (
            module_sdk_ledger::acc::TAX_CREDIT.code(),
            module_sdk_ledger::acc::TAX_CREDIT.account(),
        ),
    };
    // The VAT of an advance passes as «ПДВ авансу» on both sides, at most the balance of that kind
    // of the original party: a decrease waiting for its adjustment and the goods at an agent stay
    // with the contract of the tax invoice they belong to.
    let kind = match side {
        Side::Customer => Some(balance_kind::kind_id(ctx, Kind643::Advance)?),
        Side::Supplier => None,
    };
    let mut query = AccountQuery::new(account)
        .sub(0, from.counterparty)
        .sub(1, from.contract);
    if let Some(k) = &kind {
        query = query.sub(2, k);
    }
    let held = ctx.account_net(&query)?;
    // 643 holds the liability for an advance received as a debit balance, and 644 the credit for an
    // advance issued (its registered tax invoice) as a credit balance.
    let (amount, (dr, cr)) = match side {
        Side::Customer => (held.min_of(vat), (to, from)),
        Side::Supplier => ((-held).min_of(vat), (from, to)),
    };
    if amount.is_positive() {
        let subs = |d: &Deal| -> Vec<String> {
            d.parties()
                .iter()
                .map(ToString::to_string)
                .chain(kind.clone())
                .collect()
        };
        set.entry(
            GlEntry::between(vat_account.clone(), vat_account, amount)
                .dr_subs(subs(dr))
                .cr_subs(subs(cr))
                .content(format!("ПДВ авансу, {content}")),
        );
    }
    Ok(())
}

/// Checks that the contract taking over a debt has no advance on the date: an advance there is the
/// first event of future supplies to that party (п. 187.1 «а» ПКУ), not a payment of the debt taken
/// over.
pub(crate) fn no_advance(balance: &Balance, field: &str) -> Option<FieldError> {
    balance.advance().is_positive().then(|| {
        FieldError::new(
            field,
            format!(
                "За цим договором на дату документа є аванс {}: борг, що переходить, оформіть за окремим договором нової сторони",
                format::amount(balance.advance())
            ),
        )
    })
}

/// A party to other settlements (377 / 685) with its contract, if one is given.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OtherParty {
    pub counterparty: Ref<Counterparty>,
    pub contract: Option<Ref<Contract>>,
}

impl OtherParty {
    /// The contract, if given, must be a contract of that counterparty: otherwise an error of
    /// `field`.
    pub fn read(
        ctx: &dyn PostingReads,
        counterparty: Ref<Counterparty>,
        contract: Option<Ref<Contract>>,
        field: &str,
        errors: &mut Vec<FieldError>,
    ) -> Result<Self> {
        let party = OtherParty {
            counterparty,
            contract,
        };
        let Some(c) = contract else {
            return Ok(party);
        };

        let item = ctx.catalog_item_of(Contract::CODE, &c.id())?;
        let owner = item.data.read(ContractData::F.counterparty)?;
        if owner.map(|r| r.id()) != Some(counterparty.id()) {
            errors.push(FieldError::new(
                field,
                format!(
                    "Договір «{}» укладено з іншим контрагентом. Оберіть договір контрагента «{}».",
                    item.name,
                    ctx.repr(&counterparty.to_string())?
                ),
            ));
        }
        Ok(party)
    }

    /// The subconto of an other-settlements account: the counterparty and, if given, the contract.
    pub fn subs(&self) -> Vec<String> {
        let mut subs = vec![self.counterparty.to_string()];
        if let Some(c) = self.contract {
            subs.push(c.to_string());
        }
        subs
    }
}

/// The balance of the contract of `deal` on `side` just before the document.
pub(crate) fn balance_before(ctx: &PostingCtx<'_>, deal: &Deal, side: Side) -> Result<Balance> {
    super::settlement_balance(
        ctx,
        Ref::new(deal.counterparty),
        Ref::new(deal.contract),
        side,
    )
}

/// Moves a debt or an advance from one contract to another: the entry and the two movements of
/// `settlements`.
pub(crate) fn move_settlement(
    set: &mut MovementSet,
    accounts: &SettlementAccounts,
    transfer: &Transfer<'_>,
    content: String,
) {
    let (entry, movements) = module_sdk_ledger::settlements::transfer(accounts, transfer, content);
    set.entry(entry);
    for m in movements {
        set.movement(m);
    }
}

/// Returns the messages of a validation error; any other error is passed back.
pub(crate) fn validation_messages(e: Error) -> Result<Vec<FieldError>> {
    if let Error::Validation { messages } = e {
        Ok(messages)
    } else {
        Err(e)
    }
}
