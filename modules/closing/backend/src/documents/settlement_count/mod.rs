//! «Інвентаризація розрахунків з контрагентами» (`closing.settlement_count`): the act in which the
//! commission compares the receivables and the payables on the books with what the counterparties
//! confirmed, and names the debts past the limitation period and the hopeless ones (Положення про
//! інвентаризацію № 879, розд. III п. 7).
//!
//! The act posts no entries. A receivable to write off goes to «Списання безнадійної дебіторської
//! заборгованості» entered «на підставі» the act, a payable to «Списання кредиторської
//! заборгованості» with the number of the act.

pub mod print {
    pub mod expired_payables_act;
    pub mod settlement_count_act;
}

use std::collections::{BTreeMap, BTreeSet};

use module_sdk_ledger::core_catalogs::ContractData;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::format_amount_ua;
use module_sdk_ledger::kinds::{Contract, Counterparty};
use module_sdk_ledger::meta::{ACCOUNT_PARAM, LEAF_PARAM};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::ports::{
    CountKey, CountObject, CountRecord, CountSubject, DebtLimitation, DebtQuery, ExpiredDebt,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref,
    TypedRow,
};

use super::common::{debt_balance, form_rows};
use super::count_common::{CountOrder, posted_within};
use crate::domain::format::money;
use crate::domain::receivables::is_current;
use crate::rules::notices::ClosingDocNotice;

module_sdk_ledger::document_kind!(
    /// «Інвентаризація розрахунків з контрагентами».
    pub SettlementCount = "closing.settlement_count"
);
module_sdk_ledger::typed_document!(
    SettlementCount => header = SettlementHeader, tables = SettlementTables, totals = SettlementTotals
);

/// Code of the document type.
pub const SETTLEMENT_COUNT: &str = SettlementCount::CODE;
/// The command «Заповнити за даними обліку» of the form.
pub const FILL_SETTLEMENT_COUNT: &str = "closing.settlementCount.fill";

/// The groups of accounts with the settlements of counterparties: the long-term receivables, the
/// notes, the customers, the other debtors; the loans, the notes issued, the long-term liabilities,
/// their current part, the suppliers, the participants and the other creditors (Інструкція № 291).
/// The settlements with the budget, for insurance and for wages have no counterparty.
const GROUPS: &[&str] = &[
    "16", "18", "34", "36", "37", "50", "51", "53", "55", "60", "61", "62", "63", "67", "68",
];

/// The header: the order of the count.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SettlementHeader {
    #[field(flatten)]
    pub order: CountOrder,
}

/// A row: the debt of one counterparty under one contract on one account.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct SettlementRow {
    #[field(label = "Рахунок", meta = settlement_account)]
    pub account: Account,
    #[field(
        label = "Контрагент",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(label = "Договір", meta = debt_contract)]
    pub contract: Option<Ref<Contract>>,
    #[field(
        label = "Дебіторська заборгованість",
        read_only,
        skip_on_tab,
        hint = "Дебетове сальдо рахунку на кінець дати інвентаризації, грн"
    )]
    pub receivable_amount: Option<Amount>,
    #[field(
        label = "Кредиторська заборгованість",
        read_only,
        skip_on_tab,
        hint = "Кредитове сальдо рахунку на кінець дати інвентаризації, грн"
    )]
    pub payable_amount: Option<Amount>,
    /// Blank while the counterparty has confirmed nothing.
    #[field(
        label = "Узгоджена сума",
        hint = "Сума за актом звірки, яку підтвердив контрагент, грн. Порожньо — контрагент не підтвердив нічого"
    )]
    pub agreed_amount: Option<Amount>,
    #[field(label = "Неузгоджена сума", read_only, skip_on_tab)]
    pub disagreed_amount: Option<Amount>,
    #[field(
        label = "Позовна давність минула",
        hint = "Частина заборгованості, строк позовної давності якої минув, грн"
    )]
    pub expired_amount: Option<Amount>,
    #[field(
        label = "Безнадійна заборгованість",
        hint = "Частина дебіторської заборгованості, яку комісія визнала безнадійною, грн"
    )]
    pub hopeless_amount: Option<Amount>,
    #[field(
        label = "За що виникла",
        hint = "Для довідки до акта: товар, роботи, аванс, позика"
    )]
    pub debt_subject: Option<String>,
    #[field(
        label = "Заборгованість з",
        hint = "З якого часу рахується борг, для довідки до акта. Для боргу, позовна давність якого минула, програма ставить його строк оплати"
    )]
    pub debt_since: Option<Date>,
    #[field(
        label = "Документ-підтвердження",
        hint = "Накладна, акт, договір, акт звірки"
    )]
    pub evidence: Option<String>,
}

/// The table parts of the act: the debts and the commission.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct SettlementTables {
    #[table(label = "Розрахунки")]
    pub counted_debts: Vec<SettlementRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals of the rows, in hryvnias.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct SettlementTotals {
    #[field(label = "Дебіторська заборгованість")]
    pub receivable_amount: Option<Amount>,
    #[field(label = "Кредиторська заборгованість")]
    pub payable_amount: Option<Amount>,
    #[field(label = "Неузгоджена сума")]
    pub disagreed_amount: Option<Amount>,
    #[field(label = "Позовна давність минула")]
    pub expired_amount: Option<Amount>,
    #[field(label = "Безнадійна заборгованість")]
    pub hopeless_amount: Option<Amount>,
}

/// The choice of a row's account: a sub-account of [`GROUPS`].
fn settlement_account(f: FieldMeta) -> FieldMeta {
    f.choice(ChoiceParam::values(ACCOUNT_PARAM, GROUPS).message(
        "рахунок {value} — не розрахунки з контрагентами (рахунки 16, 18, 34, 36, 37, 50, 51, 53, 55, 60–63, 67, 68)",
    ))
    .choice(
        ChoiceParam::value(LEAF_PARAM, json!(true))
            .message("рахунок {value} має субрахунки — оберіть субрахунок"),
    )
}

/// The choice of a row's contract: the contracts of the counterparty.
fn debt_contract(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::field(
            ContractData::F.counterparty.name(),
            SettlementRow::F.counterparty,
        )
        .message("договір «{value}» укладено з іншим контрагентом"),
    )
}

/// An entered amount; a blank one is none.
fn entered(a: Option<Amount>) -> Amount {
    match a {
        Some(a) => a,
        None => Amount::ZERO,
    }
}

/// The debt of a row on the books: positive when the counterparty owes the enterprise.
fn on_books(
    ctx: &dyn BoundedReads,
    doc: &Document,
    row: &<SettlementRow as FieldSet>::Draft,
) -> Result<Amount> {
    let at = MomentBound::end_of_day(doc.date);
    debt_balance(
        ctx,
        &doc.org,
        row.account.as_ref(),
        row.counterparty,
        row.contract,
        at,
    )
}

/// The account of a debt that «Списання безнадійної дебіторської заборгованості» does not take: a
/// manual operation writes it off.
pub(crate) fn by_hand(row: &<SettlementRow as FieldSet>::Draft) -> Option<&str> {
    let account = row.account.as_ref()?.code();
    (!is_current(account)).then_some(account)
}

/// What a row shows of its debt.
struct Shown {
    receivable_amount: Amount,
    payable_amount: Amount,
    disagreed: Amount,
}

impl Shown {
    /// The debt `net` of which the counterparty confirmed `agreed`: the rest is disagreed, and so is
    /// what it confirmed above the books.
    fn of(net: Amount, agreed: Option<Amount>) -> Self {
        let debt = net.abs();
        Shown {
            receivable_amount: net.max_of(Amount::ZERO),
            payable_amount: (-net).max_of(Amount::ZERO),
            disagreed: (debt - entered(agreed)).abs(),
        }
    }
}

impl DocumentType for SettlementCount {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            SETTLEMENT_COUNT,
            "Інвентаризація розрахунків з контрагентами",
            "Інвентаризації розрахунків з контрагентами",
        )
        .number_prefix("ІР-")
        .command(
            DocumentCommand::new(FILL_SETTLEMENT_COUNT, "Заповнити за даними обліку").hint(
                "Додає всі борги контрагентів на дату інвентаризації й проставляє суми, строк позовної давності яких минув",
            ),
        )
        .totals_of::<SettlementTotals>()
        .header_of::<SettlementHeader>()
        .tables_of::<SettlementTables>()
    }

    /// The debts of the rows on the books, what is not confirmed of them, and the totals.
    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let table = SettlementTables::F.counted_debts;
        let f = SettlementRow::F;
        let rows = form_rows(doc, table);
        let mut shown = Vec::with_capacity(rows.len());
        for row in &rows {
            shown.push(Shown::of(on_books(ctx, doc, row)?, row.agreed_amount));
        }

        let mut sums = [Amount::ZERO; 5];
        for ((stored, row), s) in doc.rows_mut(table.name()).iter_mut().zip(&rows).zip(shown) {
            stored.write(f.receivable_amount, s.receivable_amount);
            stored.write(f.payable_amount, s.payable_amount);
            stored.write(f.disagreed_amount, s.disagreed);
            let of_row = [
                s.receivable_amount,
                s.payable_amount,
                s.disagreed,
                entered(row.expired_amount),
                entered(row.hopeless_amount),
            ];
            for (sum, amount) in sums.iter_mut().zip(of_row) {
                *sum += amount;
            }
        }
        let t = SettlementTotals::F;
        let totals = [
            t.receivable_amount,
            t.payable_amount,
            t.disagreed_amount,
            t.expired_amount,
            t.hopeless_amount,
        ];
        for (total, sum) in totals.into_iter().zip(sums) {
            doc.totals.write(total, sum);
        }
        Ok(())
    }

    /// The debts to write off ([`Phase::Edit`]).
    fn check(
        &self,
        _ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let table = SettlementTables::F.counted_debts;
        let rows = form_rows(doc, table);
        for (i, row) in rows.iter().enumerate() {
            let expired = entered(row.expired_amount);
            if !expired.is_positive() {
                continue;
            }
            let payable_amount = row.payable_amount.is_some_and(|a| a.is_positive());
            let how = if payable_amount {
                "спишіть її на дохід документом «Списання кредиторської заборгованості» за окремим актом (друк «Акт про кредиторську заборгованість, строк позовної давності якої минув»)"
                    .to_string()
            } else if let Some(account) = by_hand(row) {
                format!(
                    "спишіть її ручною операцією Дт 944 Кт {account}: «Списання безнадійної дебіторської заборгованості» бере лише рахунки 34, 36, 37"
                )
            } else {
                "спишіть її документом «Списання безнадійної дебіторської заборгованості» на підставі цього акта"
                    .to_string()
            };
            out.notice(Notice::on(
                ClosingDocNotice::SettlementCountExpired,
                table.row_error(
                    i,
                    SettlementRow::F.expired_amount,
                    format!(
                        "строк позовної давності минув за {}: {how} (Положення № 879, розд. III п. 7.5)",
                        money(expired)
                    ),
                ),
            ));
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The write-offs entered by the act move the debts.
        Ok(MovementSet::new())
    }
}

/// The invariants: at least one debt, each on an account kept by counterparty and once per
/// contract; the amounts named are not negative and not above the debt.
impl DocInvariants for SettlementCount {
    type Reading = DocDraft<SettlementCount>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            SettlementTables::F.commission,
            &doc.tables.commission,
            // Nobody answers for the settlements materially.
            None,
            errors,
        );
        let rows = &doc.tables.counted_debts;
        if rows.is_empty() {
            errors.push(FieldError::new(
                SettlementTables::F.counted_debts.name(),
                "Додайте хоча б одного контрагента",
            ));
        }
        let mut seen: BTreeMap<(String, Id), Vec<ListedAt>> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            let (Some(account), Some(counterparty)) = (&row.account, row.counterparty) else {
                continue;
            };
            if let Some(error) = not_by_counterparty(ctx, i, account)? {
                errors.push(error);
                continue;
            }
            let of_debt = seen
                .entry((account.code().to_string(), counterparty.id()))
                .or_default();
            errors.extend(listed(i, row, of_debt));
            of_debt.push((row.contract.map(|c| c.id()), i));
            named_amounts(ctx, &doc.doc, i, row, errors)?;
        }
        Ok(())
    }
}

/// The contract of a debt already in the act and the index of its row.
type ListedAt = (Option<Id>, usize);

/// The error of an account not kept by counterparty.
fn not_by_counterparty(
    ctx: &dyn PostingReads,
    i: usize,
    account: &Account,
) -> Result<Option<FieldError>> {
    let kept = ctx
        .account(account.code())?
        .is_some_and(|a| a.subconto_index(Counterparty::CODE) == Some(0));
    Ok((!kept).then(|| {
        SettlementTables::F.counted_debts.row_error(
            i,
            SettlementRow::F.account,
            format!(
                "рахунок {} не ведеться за контрагентами: його розрахунки цей акт не звіряє",
                account.code()
            ),
        )
    }))
}

/// The error of a debt listed already: the same contract twice, or a row of the whole counterparty
/// beside a row of its contract (the contract would count twice).
fn listed(
    i: usize,
    row: &<SettlementRow as FieldSet>::Draft,
    earlier: &[ListedAt],
) -> Option<FieldError> {
    let contract = row.contract.map(|c| c.id());
    let (_, first) = earlier
        .iter()
        .find(|(c, _)| *c == contract || c.is_none() || contract.is_none())?;
    Some(SettlementTables::F.counted_debts.row_error(
        i,
        SettlementRow::F.counterparty,
        format!(
            "заборгованість цього контрагента вже вказано в рядку {}",
            first + 1
        ),
    ))
}

/// The errors of the amounts the commission named of a debt.
fn named_amounts(
    ctx: &dyn PostingReads,
    doc: &Document,
    i: usize,
    row: &<SettlementRow as FieldSet>::Draft,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let table = SettlementTables::F.counted_debts;
    let f = SettlementRow::F;
    if entered(row.agreed_amount).is_negative() {
        errors.push(table.row_error(i, f.agreed_amount, "узгоджена сума не може бути від'ємною"));
    }
    let named = [
        (f.expired_amount, row.expired_amount),
        (f.hopeless_amount, row.hopeless_amount),
    ];
    if named.iter().all(|(_, a)| entered(*a).is_zero()) {
        return Ok(());
    }
    let net = on_books(ctx, doc, row)?;
    for (field, amount) in named {
        let amount = entered(amount);
        if amount.is_negative() {
            errors.push(table.row_error(i, field, "сума не може бути від'ємною"));
        } else if amount > net.abs() {
            errors.push(table.row_error(
                i,
                field,
                format!(
                    "{} більше за заборгованість {} на дату інвентаризації",
                    format_amount_ua(amount),
                    format_amount_ua(net.abs())
                ),
            ));
        }
    }
    if entered(row.hopeless_amount).is_positive() && net.is_negative() {
        errors.push(table.row_error(
            i,
            f.hopeless_amount,
            "безнадійною визнають дебіторську заборгованість, а це — кредиторська",
        ));
    }
    Ok(())
}

/// A debt on the books.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct BookDebt {
    account: String,
    counterparty: Ref<Counterparty>,
    contract: Option<Ref<Contract>>,
}

impl BookDebt {
    /// The debt of the counterparty on the account as a whole.
    fn without_contract(&self) -> Self {
        BookDebt {
            contract: None,
            ..self.clone()
        }
    }
}

/// The debts with their net balances.
type Debts = BTreeMap<BookDebt, Amount>;

/// The debts of the counterparties on [`GROUPS`] at the end of `at`. A counterparty with a balance
/// without a contract on an account has one row there, without a contract.
fn debts(ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Debts> {
    let chart = ctx.chart()?;
    let bound = MomentBound::end_of_day(at);
    let mut out = Debts::new();
    for group in GROUPS {
        for row in ctx.account_balance(org, &AccountQuery::new(group).by_subconto(3), bound)? {
            let Some(account) = chart.get(&row.account) else {
                continue;
            };
            if account.subconto_index(Counterparty::CODE) != Some(0) {
                continue;
            }
            let Some(counterparty) = module_sdk_ledger::stored_id(
                row.sub[0].as_deref(),
                "аналітика «Контрагент» проводки",
            )?
            else {
                continue;
            };
            let contract = match account.subconto_index(Contract::CODE) {
                Some(slot) => module_sdk_ledger::stored_id(
                    row.sub.get(slot).and_then(|s| s.as_deref()),
                    "аналітика «Договір» проводки",
                )?,
                None => None,
            };
            let debt = BookDebt {
                account: row.account.clone(),
                counterparty: Ref::new(counterparty),
                contract: contract.map(Ref::new),
            };
            *out.entry(debt).or_default() += row.net();
        }
    }

    let whole: BTreeSet<BookDebt> = out
        .iter()
        .filter(|(debt, net)| debt.contract.is_none() && !net.is_zero())
        .map(|(debt, _)| debt.clone())
        .collect();
    let mut grouped = Debts::new();
    for (debt, net) in out {
        let without_contract = debt.without_contract();
        let shown = if whole.contains(&without_contract) {
            without_contract
        } else {
            debt
        };
        *grouped.entry(shown).or_default() += net;
    }
    grouped.retain(|_, net| !net.is_zero());
    Ok(grouped)
}

/// The part of a debt past the limitation period, by the module that keeps the terms.
fn expired(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    debt: &BookDebt,
    net: Amount,
) -> Result<Option<ExpiredDebt>> {
    let (Some(terms), Some(contract)) = (ctx.app().port::<dyn DebtLimitation>(), debt.contract)
    else {
        return Ok(None);
    };
    let query = DebtQuery {
        org: doc.org,
        account: &debt.account,
        counterparty: debt.counterparty,
        contract,
        receivable: net.is_positive(),
        at: MomentBound::end_of_day(doc.date),
        on: doc.date,
    };
    let found = terms.expired(ctx, &query)?;
    Ok(found.map(|e| ExpiredDebt {
        amount: e.amount.min_of(net.abs()),
        ..e
    }))
}

/// «Заповнити за даними обліку»: adds the debts of the counterparties the act does not name yet, by
/// the name of the counterparty, each with its part past the limitation period. A row entered by the
/// commission stays as it is.
pub(crate) fn fill_debts(ctx: &ReadCtx<'_>, doc: &mut Document) -> Result<()> {
    let table = SettlementTables::F.counted_debts;
    // A row without a contract names the debt of the counterparty on the account as a whole.
    let named: BTreeSet<BookDebt> = form_rows(doc, table)
        .iter()
        .filter_map(|r| {
            Some(BookDebt {
                account: r.account.as_ref()?.code().to_string(),
                counterparty: r.counterparty?,
                contract: r.contract,
            })
        })
        .collect();
    let names = ctx.names();
    let mut missing: Vec<_> = debts(ctx, &doc.org, doc.date)?
        .into_iter()
        .filter(|(debt, _)| !named.contains(debt) && !named.contains(&debt.without_contract()))
        .collect();
    missing.sort_by_cached_key(|(debt, _)| {
        (
            names.sort_key(&debt.counterparty.to_string()),
            debt.account.clone(),
        )
    });

    let chart = ctx.chart()?;
    let f = SettlementRow::F;
    let mut rows = Vec::with_capacity(missing.len());
    for (debt, net) in missing {
        let mut row = Row::new();
        row.write(f.account, Account::parse(&debt.account, &chart)?);
        row.write(f.counterparty, debt.counterparty);
        row.write_opt(f.contract, debt.contract);
        if let Some(past) = expired(ctx, doc, &debt, net)? {
            row.write(f.expired_amount, past.amount);
            row.write(f.debt_since, past.due);
        }
        rows.push(row);
    }
    doc.tables
        .entry(table.name().to_string())
        .or_default()
        .extend(rows);
    Ok(())
}

/// The debt of a counterparty on an account as an object of the counts.
fn object(account: &str, counterparty: Id) -> CountObject {
    CountObject {
        subject: CountSubject::Settlements,
        key: CountKey::of(account, counterparty),
        item: Some(counterparty),
    }
}

/// The debts of the counterparties at the end of `at`.
pub(crate) fn objects(ctx: &dyn PostingReads, org: &Id, at: Date) -> Result<Vec<CountObject>> {
    let mut out: Vec<CountObject> = debts(ctx, org, at)?
        .into_keys()
        .map(|debt| object(&debt.account, debt.counterparty.id()))
        .collect();
    out.sort();
    out.dedup();
    Ok(out)
}

/// The posted counts of the settlements dated `from..=to`.
pub(crate) fn counts(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<CountRecord>> {
    let mut out = Vec::new();
    for doc in posted_within(ctx, org, SETTLEMENT_COUNT, from, to)? {
        let covers = doc
            .table(SettlementTables::F.counted_debts)?
            .iter()
            .map(|r| object(r.account.code(), r.counterparty.id()))
            .collect();
        out.push(CountRecord {
            document: doc.id,
            date: doc.date,
            covers,
            // A disagreed debt is neither a shortage nor a surplus: the findings name it.
            shortage: Some(Amount::ZERO),
            surplus: Some(Amount::ZERO),
            findings: findings(&doc)?,
        });
    }
    Ok(out)
}

/// What the act found, for the protocol: «неузгоджено 1 000,00 грн; позовна давність минула за
/// 500,00 грн».
fn findings(doc: &Document) -> Result<Option<String>> {
    let t = SettlementTotals::F;
    let mut out = Vec::new();
    for (total, what) in [
        (t.disagreed_amount, "не узгоджено"),
        (t.expired_amount, "позовна давність минула за"),
        (t.hopeless_amount, "визнано безнадійною"),
    ] {
        if let Some(sum) = doc.totals.read(total)?.filter(|a| a.is_positive()) {
            out.push(format!("{what} {}", money(sum)));
        }
    }
    Ok((!out.is_empty()).then(|| out.join("; ")))
}

/// Registers the document type with its invariants and its print forms.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(SettlementCount)
        .print(print::settlement_count_act::SettlementCountAct)
        .print(print::expired_payables_act::ExpiredPayablesAct)
        .typed::<SettlementCount>()
        .invariants();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &str) -> Amount {
        s.parse().expect("amount")
    }

    #[test]
    fn what_the_counterparty_did_not_confirm_is_disagreed() {
        let nothing = Shown::of(a("12000"), None);
        assert_eq!(nothing.receivable_amount, a("12000"));
        assert_eq!(nothing.payable_amount, Amount::ZERO);
        assert_eq!(nothing.disagreed, a("12000"));

        let part = Shown::of(a("-5000"), Some(a("4200")));
        assert_eq!(part.payable_amount, a("5000"));
        assert_eq!(part.disagreed, a("800"));

        let more = Shown::of(a("-5000"), Some(a("5300")));
        assert_eq!(more.disagreed, a("300"));
    }
}
