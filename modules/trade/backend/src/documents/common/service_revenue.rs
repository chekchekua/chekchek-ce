//! The revenue account of a service row of a sale: 703, or an account of other operating income
//! (713, 719: Інструкція № 291). One order for every service: the account typed in the row, that of
//! the contract of an operating lease, that of the card of the service, then the accounting policy.
//! The contract and the card only offer it to a new row; the posting reads the row, so a later
//! change of them touches no document. A row without an account is posted to that of the contract,
//! else of the accounting policy.

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{Item, ItemData, SERVICE_REVENUE_ACCOUNTS};
use module_sdk_ledger::field_states::FieldState;
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::meta::derived::{DeriveScope, is_manual};
use module_sdk_ledger::meta::{ACCOUNT_PARAM, ChoiceParam, FieldMeta, LEAF_PARAM};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Account, Kind, Ref, TypedRow};

use super::rows::CONTRACT;
use super::{SERVICES, row_label, table_label};
use crate::documents::model::{SaleServiceRow, SaleServiceRowDraft};
use crate::ports::lease_acts;
use crate::rules::TradeNotice;

/// The code of the rule that offers a service row its account
/// ([`derive_service_revenue`]).
pub const SERVICE_REVENUE_RULE: &str = "trade.serviceRevenueAccount";

/// The accounts a service row may name, as in the card of the service.
pub fn service_revenue_field(f: FieldMeta) -> FieldMeta {
    f.choice(ChoiceParam::value(LEAF_PARAM, json!(true)))
        .choice(ChoiceParam::values(
            ACCOUNT_PARAM,
            &SERVICE_REVENUE_ACCOUNTS,
        ))
}

/// The rule [`SERVICE_REVENUE_RULE`]: the account of the contract or of the card, for a row the stored document does
/// not have yet. A stored row of the same service without an account was entered under the
/// accounting policy, and its document keeps it.
pub fn derive_service_revenue(ctx: &ReadCtx<'_>, scope: &DeriveScope<'_>) -> Result<Option<Value>> {
    let f = SaleServiceRow::F;
    let Some(item) = scope.id(f.item.name()).map(Ref::<Item>::new) else {
        return Ok(None);
    };
    if let Some(id) = scope.id
        && let Some(stored) = ctx.document_opt(&id)?
    {
        for row in stored.rows(SERVICES) {
            if row.read(f.item)? == Some(item) && row.blank_at(f.revenue_account) {
                return Ok(None);
            }
        }
    }

    let offer = match scope.id(CONTRACT.name()).zip(scope.date) {
        Some((contract, date)) => Offer::of(ctx, item, Some(Ref::new(contract)), date)?,
        None => Offer {
            contract: None,
            card: card_account(ctx, item)?,
        },
    };
    Ok(offer.account().map(|a| json!(a)))
}

/// The accounts that a service row is offered, in their order: the contract of an operating lease,
/// then the card of the service.
struct Offer {
    contract: Option<String>,
    card: Option<String>,
}

impl Offer {
    fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        item: Ref<Item>,
        contract: Option<Ref<Contract>>,
        date: Date,
    ) -> Result<Offer> {
        let contract = match contract {
            Some(contract) => lease_acts::income_account(ctx, &contract.id(), date)?,
            None => None,
        };
        Ok(Offer {
            contract,
            card: card_account(ctx, item)?,
        })
    }

    /// The account of a new row. The account of a contract that a row may not name (any leaf account
    /// fits the contract) is not offered: the posting takes it from the contract.
    fn account(&self) -> Option<&str> {
        match &self.contract {
            Some(own) => SERVICE_REVENUE_ACCOUNTS
                .contains(&own.as_str())
                .then_some(own.as_str()),
            None => self.card.as_deref(),
        }
    }
}

/// The revenue account of the card of the service `item`.
fn card_account(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    item: Ref<Item>,
) -> Result<Option<String>> {
    let Some(card) = ctx
        .catalog_item_opt(&item.id())?
        .filter(|c| c.catalog_type == Item::CODE)
    else {
        return Ok(None);
    };
    let own = card.data.read(ItemData::F.revenue_account)?;
    Ok(own
        .map(|a| a.code().trim().to_string())
        .filter(|a| !a.is_empty()))
}

/// Under the account of every service row, where it comes from: typed in the row, the contract, the
/// card of the service or the accounting policy.
pub fn service_revenue_states(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<(String, FieldState)>> {
    let f = SaleServiceRow::F;
    let contract = doc.header.read(CONTRACT)?;
    let mut out = Vec::new();
    for (i, row) in doc.rows(SERVICES).iter().enumerate() {
        let Some(item) = row.read(f.item)? else {
            continue;
        };
        let offer = Offer::of(ctx, item, contract, doc.date)?;
        let named = row.read(f.revenue_account)?;
        let hint = source(
            named.as_ref().map(Account::code).filter(|a| !a.is_empty()),
            is_manual(row, f.revenue_account.name()),
            &offer,
        );
        out.push((
            format!("{SERVICES}/{i}/{}", f.revenue_account.name()),
            FieldState::default().with_hint(hint),
        ));
    }
    Ok(out)
}

/// The source of the account `named` of a row, in words.
fn source(named: Option<&str>, typed: bool, offer: &Offer) -> String {
    let (contract, card) = (offer.contract.as_deref(), offer.card.as_deref());
    match named {
        None => match contract {
            Some(own) => format!("Порожньо: рахунок з договору — {own}"),
            None => "Порожньо: рахунок з облікової політики".to_string(),
        },
        Some(_) if typed => match contract.or(card) {
            Some(other) if named != Some(other) => {
                let whose = if contract.is_some() {
                    "договорі"
                } else {
                    "картці послуги"
                };
                format!("Указано в рядку; у {whose} — {other}")
            }
            Some(_) | None => "Указано в рядку".to_string(),
        },
        Some(_) if named == contract => match card {
            Some(other) if named != card => {
                format!("З договору; у картці послуги — {other}")
            }
            Some(_) | None => "З договору".to_string(),
        },
        Some(_) if named == card && contract.is_none() => "З картки послуги".to_string(),
        Some(_) => "Записано в рядку раніше".to_string(),
    }
}

/// Whether a row of `services` under the lease `contract` is of the rent: it names no account, that of
/// the contract or 713. A row with another account is of another service, like the utilities paid by
/// the tenant.
pub fn names_rent(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    contract: Ref<Contract>,
    date: Date,
    services: &[SaleServiceRowDraft],
) -> Result<bool> {
    let own = lease_acts::income_account(ctx, &contract.id(), date)?;
    let chart = ctx.chart()?;
    Ok(services.iter().any(|row| {
        let named = row.revenue_account.as_ref().map(Account::code);
        named.is_none_or(|a| {
            a.is_empty()
                || own.as_deref() == Some(a)
                || chart.is_under(a, acc::OPERATING_LEASE_INCOME.code())
        })
    }))
}

/// The service rows of a sale under a contract of an operating lease whose account is not that of the
/// contract. The closing recognizes the rent by the acts on the account of the contract, so a rent
/// posted elsewhere would be recognized once more.
pub fn lease_income_elsewhere(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
) -> Result<Vec<Notice>> {
    let Some(contract) = doc.header.read(CONTRACT)? else {
        return Ok(Vec::new());
    };
    let Some(own) = lease_acts::income_account(ctx, &contract.id(), doc.date)? else {
        return Ok(Vec::new());
    };

    let field = SaleServiceRow::F.revenue_account;
    let mut out = Vec::new();
    for (i, row) in doc.rows(SERVICES).iter().enumerate() {
        let Some(named) = row.read(field)?.filter(|a| !a.code().is_empty()) else {
            continue;
        };
        if named.code() == own {
            continue;
        }
        let text = format!(
            "{}: дохід на {}, а за договором «{}» орендна плата — на {own}. Якщо це орендна плата, закриття місяця може визнати її ще раз на {own}: оберіть у рядку {own}. Для комунальних та інших послуг рахунок лишіть",
            row_label(table_label(SERVICES), i),
            named.code(),
            ctx.repr(&contract.id().to_string())?,
        );
        out.push(Notice::on(
            TradeNotice::LeaseIncomeElsewhere,
            FieldError::new(format!("{SERVICES}[{i}].{}", field.name()), text),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Offer, source};

    fn offer(contract: Option<&str>, card: Option<&str>) -> Offer {
        Offer {
            contract: contract.map(str::to_string),
            card: card.map(str::to_string),
        }
    }

    #[test]
    fn the_contract_comes_before_the_card() {
        assert_eq!(offer(Some("713"), Some("719")).account(), Some("713"));
        assert_eq!(offer(None, Some("719")).account(), Some("719"));
        assert_eq!(offer(None, None).account(), None);
        // an account that a row may not name stays with the contract
        assert_eq!(offer(Some("732"), Some("719")).account(), None);
    }

    #[test]
    fn the_source_is_named() {
        let both = offer(Some("713"), Some("719"));
        assert_eq!(
            source(Some("713"), false, &both),
            "З договору; у картці послуги — 719"
        );
        assert_eq!(
            source(Some("703"), true, &both),
            "Указано в рядку; у договорі — 713"
        );
        assert_eq!(
            source(None, false, &both),
            "Порожньо: рахунок з договору — 713"
        );
        assert_eq!(
            source(Some("719"), false, &offer(None, Some("719"))),
            "З картки послуги"
        );
        assert_eq!(source(Some("719"), false, &both), "Записано в рядку раніше");
        assert_eq!(
            source(None, false, &offer(None, None)),
            "Порожньо: рахунок з облікової політики"
        );
    }
}
