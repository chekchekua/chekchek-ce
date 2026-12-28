//! The contracts with financial terms (a loan, a deposit, a lease) behind the lines of a statement:
//! which contract the money is of and which operation it is there, the one the accountant would
//! choose for the same money by hand (the port `DebtSettlement` names them). The split into the
//! principal and the interest is made by the posting, from the schedule of the contract.
//!
//! Such money must not become an advance to a supplier (Дт 371) or from a buyer: the debt of the
//! contract would stay. So a line that may be either is left for the accountant
//! ([`Money::Doubtful`]):
//!
//! | the purpose | the money |
//! |---|---|
//! | names the number of a contract | of that contract |
//! | speaks of a rent or a deposit | of the only such contract; several: doubtful |
//! | names goods or an open invoice | ordinary |
//! | says nothing of these | of the only contract the party has; otherwise doubtful |

use std::sync::LazyLock;

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::ports::{ContractMoney, DebtSettlement};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::settlements::contracts_of;
use module_sdk_ledger::typed::{Ref, TypedRow};
use regex::Regex;

use super::loans::{INTEREST, loan_line, pattern};
use crate::model::ops::{Direction, Op};

/// A rent: «орендна плата», «лізинговий платіж», «за договором найму».
static LEASE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:суб)?оренд|\bлізинг|\b(?:під)?найм[уо]?\b"));
static DEPOSIT: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bдепозит|\bвклад"));
/// Goods, for a line that names no contract.
static GOODS: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\bтовар|\bпродукц|\bматеріал|\bзапчаст|\bзапасн\p{L}*\s+частин|\bобладнан|\bсировин|\bнакладн",
    )
});
/// Money under a contract that is neither its principal nor its interest. «Відшкодування частини
/// вартості предмета лізингу» is the lease payment itself.
static OTHER_CHARGE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\bкомунальн|\b(?:відшкодув|компенсац)\p{L}*\s+витрат|\bелектроенерг|\bстрах[ву]|\bштраф|\bпен[яіюе]\b|\bнеустойк|\bгарантійн|\bзабезпечувальн",
    )
});
/// The words of a document before a number: of a contract, or of another one.
static DOCUMENT: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?P<other>додатков\p{L}*\s+угод\p{L}*|рах\p{L}*|інвойс\p{L}*|накладн\p{L}*|акт(?:у|ом|а|и|ів|ах|ами)?|специфікац\p{L}*|замовлен\p{L}*|додат(?:ок|к)\p{L}*|чек\p{L}*)\b|\b(?P<contract>дог(?:ов\p{L}*|-р\p{L}*)?|контракт\p{L}*|угод\p{L}*)\b",
    )
});
/// The number in the name of a card: «Договір лізингу № Л-1».
static NUMBER_IN_NAME: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"№\s*([\p{L}\d][\p{L}\d/.-]*[\p{L}\d]|\d)"));

/// What the money of the direction of the line is under a contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Terms {
    /// The contract has no financial terms.
    Ordinary,
    /// A lease with acts of the lessor: the rent is a payment from a buyer.
    ByActs,
    /// The operations of the contract; none if its money does not move this way.
    Settled(Vec<Op>),
}

/// A contract of the party of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PartyContract {
    pub id: Id,
    /// `contract.kind`.
    pub kind: String,
    pub currency: String,
    pub number: String,
    pub terms: Terms,
}

impl PartyContract {
    /// Whether the money under the contract may be `op`.
    fn takes(&self, op: Op) -> bool {
        matches!(&self.terms, Terms::Settled(ops) if ops.contains(&op))
    }

    pub(super) fn is_financial(&self) -> bool {
        matches!(self.terms, Terms::Settled(_))
    }
}

/// The contracts of `party` with what the money in the direction `dir` is under each on `date`.
pub(super) fn party_contracts(
    ctx: &ReadCtx<'_>,
    org: &Id,
    party: Ref<Counterparty>,
    dir: Direction,
    date: Date,
) -> Result<Vec<PartyContract>> {
    let finance = ctx.port::<dyn DebtSettlement>();
    let mut out = Vec::new();
    for (id, kind, currency) in contracts_of(ctx, org, party)? {
        let money = match finance {
            Some(finance) => finance.contract_money(ctx, &id, dir == Direction::In, date)?,
            None => ContractMoney::Ordinary,
        };
        let terms = match money {
            ContractMoney::Ordinary => Terms::Ordinary,
            ContractMoney::ByActs => Terms::ByActs,
            ContractMoney::Settled(ops) => {
                Terms::Settled(ops.into_iter().filter_map(Op::of_finance).collect())
            }
        };

        let card = ctx.catalog_item(&id)?;
        let number = match card.data.read(ContractData::F.number)? {
            Some(number) if !number.trim().is_empty() => number,
            Some(_) | None => number_in_name(&card.name),
        };
        out.push(PartyContract {
            id,
            kind,
            currency,
            number,
            terms,
        });
    }
    Ok(out)
}

/// The number a card without one has in its name; blank if none.
fn number_in_name(name: &str) -> String {
    match NUMBER_IN_NAME.captures(name).and_then(|c| c.get(1)) {
        Some(number) => number.as_str().to_string(),
        None => String::new(),
    }
}

/// What tells the contract of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    /// The purpose names the number of the contract.
    Number,
    /// The purpose names an open invoice issued under the contract.
    Invoice,
    /// The purpose speaks of what the contract is about.
    Purpose,
    /// The party has no other contract.
    OnlyContract,
}

impl Evidence {
    /// How sure the match is, in percent, and the words that tell the accountant why.
    pub(super) fn weight(self) -> (u8, &'static str) {
        match self {
            Evidence::Number => (95, "договір названо в призначенні"),
            Evidence::Invoice => (95, "договір — за рахунком, названим у призначенні"),
            Evidence::Purpose => (90, "договір визначено за призначенням"),
            Evidence::OnlyContract => (80, "це єдиний договір контрагента"),
        }
    }
}

/// What the money of a line is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Money {
    /// The payment for goods and services, or its refund; `contract`: the one the purpose names.
    Ordinary { contract: Option<Id> },
    /// The operation of a contract with financial terms.
    Settled { contract: Id, op: Op, by: Evidence },
    /// The accountant decides: `why` says what the line does not tell.
    Doubtful {
        contract: Option<Id>,
        op: Option<Op>,
        why: &'static str,
    },
}

const SEVERAL: &str = "знайдено кілька договорів, а призначення не називає номера";
const NOT_THIS_WAY: &str =
    "за договором з фінансовими умовами гроші в цей бік не надходять і не сплачуються";
const OTHER_MONEY: &str = "за призначенням це не основна сума й не відсотки за договором";
const MIXED: &str = "у контрагента є і договір з фінансовими умовами, і звичайний, а призначення не каже, за яким з них платіж";
const RENT_INVOICED: &str =
    "на оренду виставлено рахунок: якщо на неї складають акти, оберіть «Оплата від покупця»";

/// What the money of a line with `purpose` (in lower case) is, by the `contracts` of the party in
/// the currency of the account. `invoice`: the open invoice the purpose names, with its contract.
pub(super) fn money_of(
    purpose: &str,
    dir: Direction,
    contracts: &[PartyContract],
    invoice: Option<Option<Id>>,
) -> Money {
    if !contracts.iter().any(|c| c.terms != Terms::Ordinary) {
        return Money::Ordinary {
            contract: named(purpose, contracts).map(|c| c.id),
        };
    }
    if let Some(contract) = named(purpose, contracts) {
        return under(contract, purpose, Evidence::Number);
    }
    if let Some(contract) = invoice {
        return invoiced(purpose, dir, contracts, contract);
    }
    if let Some(money) = by_topic(purpose, contracts) {
        return money;
    }
    if GOODS.is_match(purpose) {
        return Money::Ordinary { contract: None };
    }
    without_evidence(purpose, contracts)
}

/// The money under the contract that `by` tells.
fn under(contract: &PartyContract, purpose: &str, by: Evidence) -> Money {
    let Terms::Settled(ops) = &contract.terms else {
        return Money::Ordinary {
            contract: Some(contract.id),
        };
    };
    let Some(op) = operation(ops, purpose) else {
        return Money::Doubtful {
            contract: Some(contract.id),
            op: None,
            why: NOT_THIS_WAY,
        };
    };
    if OTHER_CHARGE.is_match(purpose) {
        return Money::Doubtful {
            contract: Some(contract.id),
            op: None,
            why: OTHER_MONEY,
        };
    }
    Money::Settled {
        contract: contract.id,
        op,
        by,
    }
}

/// The operation of the contract: the interest if the purpose names it and nothing returned (the
/// posting covers the interest first anyway), otherwise the principal.
fn operation(ops: &[Op], purpose: &str) -> Option<Op> {
    let interest = INTEREST.is_match(purpose) && !purpose.contains("поверн");
    if interest && ops.contains(&Op::InterestReceived) {
        return Some(Op::InterestReceived);
    }
    ops.iter()
        .copied()
        .find(|op| !matches!(op, Op::InterestReceived | Op::LoanFee))
}

/// The money of an open invoice under `contract`. A lessor that invoices the rent may book it by
/// acts, which the program does not know until the first of them.
fn invoiced(
    purpose: &str,
    dir: Direction,
    contracts: &[PartyContract],
    contract: Option<Id>,
) -> Money {
    let found = contracts
        .iter()
        .find(|c| Some(c.id) == contract && c.is_financial());
    let Some(found) = found else {
        return Money::Ordinary { contract: None };
    };
    match under(found, purpose, Evidence::Invoice) {
        Money::Settled { contract, op, .. } if dir == Direction::In => Money::Doubtful {
            contract: Some(contract),
            op: Some(op),
            why: RENT_INVOICED,
        },
        money @ (Money::Settled { .. } | Money::Ordinary { .. } | Money::Doubtful { .. }) => money,
    }
}

/// The money of a rent or a deposit the purpose speaks of; `None` if it speaks of neither.
fn by_topic(purpose: &str, contracts: &[PartyContract]) -> Option<Money> {
    let (lease, deposit) = (LEASE.is_match(purpose), DEPOSIT.is_match(purpose));
    if !(lease || deposit) {
        return None;
    }
    let about: Vec<&PartyContract> = contracts
        .iter()
        .filter(|c| {
            (lease
                && (c.terms == Terms::ByActs
                    || c.takes(Op::LeasePayment)
                    || c.takes(Op::LeaseReceipt)))
                || (deposit && (c.takes(Op::DepositPlacement) || c.takes(Op::DepositReturn)))
        })
        .collect();

    Some(match about.as_slice() {
        [only] => under(only, purpose, Evidence::Purpose),
        [] if contracts.iter().any(|c| c.terms == Terms::Settled(vec![])) => Money::Doubtful {
            contract: None,
            op: None,
            why: NOT_THIS_WAY,
        },
        // A rent under a contract without financial terms is an ordinary service.
        [] => Money::Ordinary { contract: None },
        [_, _, ..] => Money::Doubtful {
            contract: None,
            op: common_operation(&about, purpose),
            why: SEVERAL,
        },
    })
}

/// The money of a purpose that says nothing of the contract.
fn without_evidence(purpose: &str, contracts: &[PartyContract]) -> Money {
    if let [only] = contracts {
        return under(only, purpose, Evidence::OnlyContract);
    }
    let financial: Vec<&PartyContract> = contracts.iter().filter(|c| c.is_financial()).collect();
    let all_financial = financial.len() == contracts.len();
    if !all_financial
        && financial
            .iter()
            .all(|c| c.terms == Terms::Settled(Vec::new()))
    {
        return Money::Ordinary { contract: None };
    }
    Money::Doubtful {
        contract: None,
        op: all_financial
            .then(|| common_operation(&financial, purpose))
            .flatten(),
        why: if all_financial { SEVERAL } else { MIXED },
    }
}

/// The operation that is the same under every contract.
fn common_operation(contracts: &[&PartyContract], purpose: &str) -> Option<Op> {
    let mut ops = contracts.iter().map(|c| match &c.terms {
        Terms::Settled(ops) => operation(ops, purpose),
        Terms::Ordinary | Terms::ByActs => None,
    });
    let first = ops.next()??;
    ops.all(|op| op == Some(first)).then_some(first)
}

/// The commission the purpose names under a contract with financial terms: the fee of a loan.
/// `None` for a commission of the bank for its services.
pub(super) fn fee_of_contract(purpose: &str, contracts: &[PartyContract]) -> Option<Money> {
    let fee = |contract: &PartyContract, by| Money::Settled {
        contract: contract.id,
        op: Op::LoanFee,
        by,
    };
    if let Some(contract) = named(purpose, contracts) {
        return match &contract.terms {
            Terms::Settled(_) if contract.takes(Op::LoanFee) => {
                Some(fee(contract, Evidence::Number))
            }
            Terms::Settled(_) => Some(Money::Doubtful {
                contract: Some(contract.id),
                op: None,
                why: OTHER_MONEY,
            }),
            Terms::Ordinary | Terms::ByActs => None,
        };
    }

    loan_line(purpose, Direction::Out)?;
    let mut loans = contracts.iter().filter(|c| c.takes(Op::LoanFee));
    match (loans.next(), loans.next()) {
        (Some(only), None) => Some(fee(only, Evidence::Purpose)),
        (Some(_), Some(_)) => Some(Money::Doubtful {
            contract: None,
            op: Some(Op::LoanFee),
            why: SEVERAL,
        }),
        (None, _) => None,
    }
}

/// What the contracts of the party say of a loan line ([`super::loans`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LoanContract {
    /// No contract with financial terms takes the operation.
    None,
    /// The one the purpose names, or the only one.
    Found(Id),
    /// Several, and the purpose names none of them.
    Several,
}

/// The contract of the loan operation `op`.
pub(super) fn loan_contract(contracts: &[PartyContract], purpose: &str, op: Op) -> LoanContract {
    let mut suitable = contracts.iter().filter(|c| c.takes(op));
    if let Some(named) = suitable.clone().find(|c| names_number(purpose, &c.number)) {
        return LoanContract::Found(named.id);
    }
    match (suitable.next(), suitable.next()) {
        (None, _) => LoanContract::None,
        (Some(only), None) => LoanContract::Found(only.id),
        (Some(_), Some(_)) => LoanContract::Several,
    }
}

/// The contract whose number the purpose names.
fn named<'a>(purpose: &str, contracts: &'a [PartyContract]) -> Option<&'a PartyContract> {
    contracts.iter().find(|c| names_number(purpose, &c.number))
}

/// Whether the purpose (in lower case) has the number of the contract as a whole word. A number of
/// digits alone may be a day or a number of an invoice, so it is of a contract only after «№» or the
/// word of a contract.
fn names_number(purpose: &str, number: &str) -> bool {
    let number = number.trim().to_lowercase();
    if number.is_empty() {
        return false;
    }
    let digits = number.chars().all(|c| c.is_ascii_digit());
    let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '/');
    purpose.match_indices(&number).any(|(at, found)| {
        let (before, rest) = purpose.split_at(at);
        let mut after = rest.chars().skip(found.chars().count());
        !before.chars().next_back().is_some_and(part)
            && match after.next() {
                // «№ 7-» at the end of a phrase is still № 7
                Some('-' | '/') => !after.next().is_some_and(part),
                // a day: «7.12.2026»
                Some('.') if digits => !after.next().is_some_and(|c| c.is_ascii_digit()),
                Some(c) => !c.is_alphanumeric(),
                None => true,
            }
            && (!digits || introduces_contract(before))
    })
}

/// Whether the text before a number of digits calls it a number of a contract: by «№» after no word
/// of another document, or by the word of a contract right before it.
fn introduces_contract(before: &str) -> bool {
    let before = before.trim_end();
    let last = DOCUMENT.captures_iter(before).last();
    if last.as_ref().is_some_and(|c| c.name("other").is_some()) {
        return false;
    }
    before.ends_with('№')
        || last.and_then(|c| c.name("contract")).is_some_and(|word| {
            before
                .get(word.end()..)
                .is_some_and(|rest| rest.trim_matches('.').is_empty())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract(number: &str, kind: &str, terms: Terms) -> PartyContract {
        PartyContract {
            id: Id::new(),
            kind: kind.into(),
            currency: "UAH".into(),
            number: number.into(),
            terms,
        }
    }

    fn rent(number: &str) -> PartyContract {
        contract(number, "PURCHASE", Terms::Settled(vec![Op::LeasePayment]))
    }

    fn supply(number: &str) -> PartyContract {
        contract(number, "PURCHASE", Terms::Ordinary)
    }

    fn settled(c: &PartyContract, op: Op, by: Evidence) -> Money {
        Money::Settled {
            contract: c.id,
            op,
            by,
        }
    }

    fn ordinary(contract: Option<&PartyContract>) -> Money {
        Money::Ordinary {
            contract: contract.map(|c| c.id),
        }
    }

    fn doubtful(money: &Money) -> bool {
        matches!(money, Money::Doubtful { .. })
    }

    #[test]
    fn the_number_of_a_contract_is_a_whole_word() {
        assert!(names_number("договір позики № п-1 від 01.03.2026", "П-1"));
        assert!(!names_number("договір позики № п-12", "П-1"));
        assert!(!names_number("договір позики № п-1/2", "П-1"));
        assert!(!names_number("договір позики", ""));
    }

    #[test]
    fn a_number_of_digits_needs_the_word_of_a_contract() {
        for (purpose, named) in [
            ("оплата за договором № 7 від 01.12.2026", true),
            ("оплата за договором оренди № 7", true),
            ("оплата зг. дог. 7", true),
            ("погашення кредиту № 7", true),
            ("оплата рахунку № 7 за договором", false),
            ("оплата за актом № 7", false),
            ("додаткова угода № 7 до договору № 8", false),
            ("оренда за 7 днів", false),
            ("оплата за договором від 7.12.2026", false),
        ] {
            assert_eq!(names_number(purpose, "7"), named, "{purpose}");
        }
    }

    #[test]
    fn a_card_without_a_number_has_it_in_the_name() {
        assert_eq!(number_in_name("Договір лізингу № Л-1/26"), "Л-1/26");
        assert_eq!(number_in_name("Договір № 7."), "7");
        assert_eq!(number_in_name("Оренда офісу"), "");
    }

    #[test]
    fn a_line_names_its_contract() {
        let (goods, office) = (supply("12"), rent("ОР-31"));
        let both = [goods.clone(), office.clone()];
        let money = |purpose: &str| money_of(purpose, Direction::Out, &both, None);
        assert_eq!(
            money("платіж за договором № ор-31"),
            settled(&office, Op::LeasePayment, Evidence::Number)
        );
        assert_eq!(
            money("оренда за грудень"),
            settled(&office, Op::LeasePayment, Evidence::Purpose)
        );
        assert_eq!(money("оплата за договором № 12"), ordinary(Some(&goods)));
        assert_eq!(money("оплата за товар"), ordinary(None));
        assert!(doubtful(&money("оплата згідно з договором")));
        assert!(doubtful(&money("комунальні послуги за договором № ор-31")));
        assert_eq!(
            money("відшкодування частини вартості предмета лізингу"),
            settled(&office, Op::LeasePayment, Evidence::Purpose)
        );
        // an open invoice of the supplier under its contract
        assert_eq!(
            money_of("оплата", Direction::Out, &both, Some(Some(goods.id))),
            ordinary(None)
        );
    }

    #[test]
    fn the_contracts_without_a_word_of_the_purpose() {
        let office = rent("ОР-31");
        assert_eq!(
            money_of(
                "оплата",
                Direction::Out,
                std::slice::from_ref(&office),
                None
            ),
            settled(&office, Op::LeasePayment, Evidence::OnlyContract)
        );
        assert_eq!(
            money_of("оренда", Direction::Out, &[office, rent("ОР-32")], None),
            Money::Doubtful {
                contract: None,
                op: Some(Op::LeasePayment),
                why: SEVERAL
            }
        );
        // money back from a lessor
        let back = contract("ОР-31", "PURCHASE", Terms::Settled(vec![]));
        assert!(doubtful(&money_of(
            "повернення переплати",
            Direction::In,
            std::slice::from_ref(&back),
            None
        )));
        assert_eq!(
            money_of("оплата", Direction::In, &[back, supply("12")], None),
            ordinary(None)
        );
        assert_eq!(
            money_of("оренда", Direction::Out, &[supply("12")], None),
            ordinary(None)
        );
    }

    #[test]
    fn the_rent_of_a_lessor() {
        let let_out = contract("5", "SALE", Terms::Settled(vec![Op::LeaseReceipt]));
        assert!(doubtful(&money_of(
            "оплата рахунку № 3",
            Direction::In,
            std::slice::from_ref(&let_out),
            Some(Some(let_out.id))
        )));
        let by_acts = contract("5", "SALE", Terms::ByActs);
        assert_eq!(
            money_of(
                "оренда",
                Direction::In,
                std::slice::from_ref(&by_acts),
                None
            ),
            ordinary(Some(&by_acts))
        );
    }

    #[test]
    fn interest_and_fees() {
        let deposit = contract(
            "Д-2",
            "OTHER",
            Terms::Settled(vec![Op::InterestReceived, Op::DepositReturn]),
        );
        let only = std::slice::from_ref(&deposit);
        assert_eq!(
            money_of("відсотки за вкладом", Direction::In, only, None),
            settled(&deposit, Op::InterestReceived, Evidence::Purpose)
        );
        assert_eq!(
            money_of("повернення вкладу та відсотків", Direction::In, only, None),
            settled(&deposit, Op::DepositReturn, Evidence::Purpose)
        );

        let credit = contract(
            "КЛ-7",
            "OTHER",
            Terms::Settled(vec![Op::LoanRepayment, Op::LoanFee]),
        );
        let only = std::slice::from_ref(&credit);
        assert_eq!(
            fee_of_contract("комісія за договором № кл-7", only),
            Some(settled(&credit, Op::LoanFee, Evidence::Number))
        );
        assert_eq!(
            fee_of_contract("комісія за видачу кредиту", only),
            Some(settled(&credit, Op::LoanFee, Evidence::Purpose))
        );
        assert_eq!(
            fee_of_contract("комісія за розрахункове обслуговування", only),
            None
        );
    }
}
