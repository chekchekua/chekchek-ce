//! «Списання безнадійної дебіторської заборгованості» (`closing.bad_debt_writeoff`): the act by
//! which the enterprise writes off, debtor by debtor, a receivable that it no longer expects to
//! collect.
//!
//! * The source of a row is the reserve for doubtful debts, Дт 38 Кт 34/36/37 (НП(С)БО 10 п. 11:
//!   «визнана безнадійною дебіторська заборгованість списується з балансу з одночасним зменшенням
//!   величини резерву сумнівних боргів»; Інструкція № 291, рахунок 38), or the expenses, Дт 944 Кт
//!   34/36/37 (НП(С)БО 10 п. 11 абз. 2: «у разі недостатності суми нарахованого резерву …
//!   безнадійна дебіторська заборгованість списується з активів на інші операційні витрати»).
//! * The criterion of a row: which of the criteria of a bad debt of пп. 14.1.11 ПКУ the debt meets,
//!   or none. It decides the tax differences of the profit tax (пп. 139.2.1 абз. 3, 139.2.2, rows
//!   РІ 2.1.3 and 2.2.3, [`crate::closing::profit_tax::bad_debt_differences`]). From 01.01.2017
//!   (Закон № 1797-VIII), a written-off debt that meets пп. 14.1.11 decreases the result, also when
//!   written off at the expense of the reserve, and every write-off above the reserve increases it.
//!   Before that (ред. Закону № 71-VIII), only a write-off above the reserve of a debt that does
//!   not meet пп. 14.1.11 increased it, and nothing decreased it. This is the dated variant
//!   [`crate::model::norms::DOUBTFUL_DEBT_DIFFERENCES`].
//! * Our advance to a supplier written off (Кт 371) takes its tax credit with it: no supply will
//!   come, so the first event of the prepayment is taken back as by its refund
//!   ([`module_sdk_ledger::settlements::supplier_advance_lost`]). The credit falls by the option of
//!   the policy for a refunded prepayment: a tax invoice older than 1095 days — the liabilities by
//!   the mechanism of п. 198.5 ПКУ (Дт 644 Кт 641, line 4.1), otherwise line 15. TEMPORARY: п. 192.1
//!   and 198.5 ПКУ name no write-off; without a registered tax invoice there was no credit and
//!   there is no entry.
//! * The print form is «Акт списання безнадійної дебіторської заборгованості» (ст. 9 Закону
//!   № 996-XIV).

pub mod print {
    pub mod bad_debt_writeoff_act;
}

use crate::rules::notices::ClosingDocNotice;
use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::caps::{BasisDeal, Cap};
use module_sdk_ledger::core_catalogs::{
    ContractData, CounterpartyData, CounterpartyKind, SALE_CONTRACTS,
};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::CurAmount;
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem};
use module_sdk_ledger::meta::Condition;
use module_sdk_ledger::meta::derived::{DeriveScope, or_gone, or_undecided};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::register_side::OtherSide;
use module_sdk_ledger::register_side::SideCur;
use module_sdk_ledger::register_side::{RegisterAccounts, register_movement};
use module_sdk_ledger::registers::{RegMovement, ResValue};
use module_sdk_ledger::settlements::{
    SettlementKey, SettlementRecord, Side, register, settled_balances, supplier_advance_lost,
};
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldSet,
    FromBasis, Kind, Ref, Remainder, Taken, TypedRow,
};

use super::common::{debt_balance, form_rows};
use super::settlement_count::{SettlementCount, SettlementRow, SettlementTables, by_hand};
use crate::closing::doubtful_debts_reserve::EXPENSE_ITEM;
use crate::domain::format::money;
use crate::domain::receivables::{BUYER_ACCOUNTS, ReserveArticle};
use crate::model::policy::{ClosingPolicy, DoubtfulMethod};

module_sdk_ledger::document_kind!(
    /// «Списання безнадійної дебіторської заборгованості».
    pub BadDebtWriteoff = "closing.bad_debt_writeoff"
);
module_sdk_ledger::typed_document!(
    BadDebtWriteoff => header = WriteoffHeader, tables = WriteoffTables, totals = WriteoffTotals
);

/// Document type code.
pub const BAD_DEBT_WRITEOFF: &str = BadDebtWriteoff::CODE;
const DEBTS_LABEL: &str = "Дебітори";
/// The rule of «Джерело списання» ([`usual_source`]).
const SOURCE_RULE: &str = "closing.badDebtWriteoffSource";
/// The rule of «Стаття витрат»: the item [`WRITEOFF_ITEM`].
const ITEM_RULE: &str = "closing.badDebtWriteoffItem";
/// The expense item of a debt written off to the expenses (seeded by the module). The reserve has an
/// item of its own ([`EXPENSE_ITEM`]): an enterprise that keeps no reserve has no expense of it.
pub(crate) const WRITEOFF_ITEM: &str = "bad_debt_writeoff";

/// The header of the act: its basis.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WriteoffHeader {
    #[field(
        label = "Підстава",
        hint = "Документи, що підтверджують безнадійність: рішення суду, витяг з ЄДР про припинення боржника, акт інвентаризації і претензія з датою (строк позовної давності), рішення керівника"
    )]
    pub basis: Option<String>,
}

/// Where the written-off debt goes: the reserve or the expenses.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WriteoffSource {
    #[value(
        code = "RESERVE",
        label = "За рахунок резерву сумнівних боргів (Дт 38)"
    )]
    Reserve,
    #[value(code = "EXPENSE", label = "На витрати, понад резерв (Дт 944)")]
    Expense,
}

/// The sign of a bad debt of пп. 14.1.11 ПКУ the debt meets (the letters of the subparagraph; «г»
/// was struck out by Закон № 2245-VIII), or none.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BadDebtSign {
    #[value(code = "A", label = "а) минув строк позовної давності")]
    A,
    #[value(
        code = "B",
        label = "б) прострочена заборгованість померлої фізичної особи без спадкового майна"
    )]
    B,
    #[value(
        code = "V",
        label = "в) прострочена заборгованість особи, визнаної безвісно відсутньою чи оголошеної померлою"
    )]
    V,
    #[value(
        code = "G",
        label = "ґ) прострочена понад 180 днів заборгованість у межах мінімального розміру вимог"
    )]
    G,
    #[value(
        code = "D",
        label = "д) корпоративні права чи неборгові цінні папери емітента-банкрута або припиненого"
    )]
    D,
    #[value(code = "E", label = "е) залишок призового фонду лотереї")]
    E,
    #[value(
        code = "IE",
        label = "є) не погашено через недостатність майна боржника після примусового стягнення"
    )]
    Ie,
    #[value(
        code = "ZH",
        label = "ж) стягнення неможливе через обставини непереборної сили"
    )]
    Zh,
    #[value(
        code = "Z",
        label = "з) боржника визнано банкрутом або припинено як юридичну особу"
    )]
    Z,
    #[value(code = "Y", label = "и) інша ознака за пп. «и» пп. 14.1.11 ПКУ")]
    Y,
    #[value(code = "I", label = "і) інша ознака за пп. «і» пп. 14.1.11 ПКУ")]
    I,
    #[value(code = "NONE", label = "Не відповідає ознакам пп. 14.1.11 ПКУ")]
    None,
}

impl BadDebtSign {
    /// The debt meets пп. 14.1.11 ПКУ.
    pub fn is_bad(self) -> bool {
        match self {
            BadDebtSign::None => false,
            BadDebtSign::A
            | BadDebtSign::B
            | BadDebtSign::V
            | BadDebtSign::G
            | BadDebtSign::D
            | BadDebtSign::E
            | BadDebtSign::Ie
            | BadDebtSign::Zh
            | BadDebtSign::Z
            | BadDebtSign::Y
            | BadDebtSign::I => true,
        }
    }
}

/// A row of «Дебітори»: the receivable of a debtor (and contract), the amount written off, where it
/// goes and the criterion of пп. 14.1.11.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct WriteoffRow {
    #[field(
        label = "Рахунок",
        default_value(json!(acc::DOMESTIC_CUSTOMERS.code())),
        hint = "Рахунок дебіторської заборгованості: 341, 361, 362, 363, 371, 373–377",
        meta = crate::documents::doubtful_debt_assessment::receivable_account
    )]
    // not-a-cost-address: the account of the receivable written off
    pub account: Account,
    #[field(
        label = "Дебітор",
        ctor = module_sdk_ledger::core_catalogs::counterparty_ref(Self::F.contract.name()),
        party(role = crate::model::roles::DEBTOR, settles)
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(label = "Договір", meta = debt_contract)]
    pub contract: Option<Ref<Contract>>,
    #[field(
        label = "Заборгованість на дату списання",
        read_only,
        hint = "Дебетове сальдо рахунку за дебітором (і договором) на початок дня списання"
    )]
    pub debt_balance: Option<Amount>,
    #[field(label = "Сума", hint = "Сума списання")]
    pub amount: Amount,
    /// The source is the reserve where the policy creates one or the debtor still has one on 38, and
    /// the expenses otherwise, until the accountant chooses it.
    #[field(
        label = "Джерело списання",
        derived(SOURCE_RULE, &["account", "counterparty"]),
        hint = "За рахунок резерву — Дт 38; на витрати (резерву бракує або його не створювали) — Дт 944 (НП(С)БО 10 п. 11). Типово — за обліковою політикою: без методу резерву борг списують на витрати"
    )]
    pub writeoff_source: WriteoffSource,
    /// Blank in the acts saved before the field existed: they keep the item of the reserve.
    #[field(
        label = "Стаття витрат",
        derived(ITEM_RULE, &["writeoffSource"]),
        hint = "Стаття рахунку 944. Типово — «Списання безнадійної заборгованості»",
        visible_when(Condition::field_in(
            Self::F.writeoff_source,
            &[WriteoffSource::Expense.code()]
        )),
        meta = expense_item_choices
    )]
    pub expense_item: Option<Ref<ExpenseItem>>,
    #[field(
        label = "Ознака безнадійної заборгованості (пп. 14.1.11 ПКУ)",
        hint = "Від ознаки залежать різниці податку на прибуток: списана заборгованість, що відповідає пп. 14.1.11, зменшує фінансовий результат (пп. 139.2.2 ПКУ, рядок РІ 2.2.3)"
    )]
    pub bad_debt_sign: BadDebtSign,
    #[field(
        label = "Документ-підтвердження",
        hint = "Рішення суду, витяг з ЄДР, постанова виконавця тощо"
    )]
    pub evidence: Option<String>,
}

/// The choice of the contract of a row: the contracts of the debtor.
fn debt_contract(f: FieldMeta) -> FieldMeta {
    let c = ContractData::F;
    f.choice(
        ChoiceParam::field(c.counterparty.name(), WriteoffRow::F.counterparty)
            .message("договір «{value}» укладено з іншим контрагентом"),
    )
    .choice(
        ChoiceParam::values(c.kind.name(), SALE_CONTRACTS)
            .soft()
            .when(Condition::field_in(WriteoffRow::F.account, BUYER_ACCOUNTS))
            .message("договір «{value}» має вид «{actual}»: дебіторську заборгованість покупця зазвичай обліковують за договором продажу"),
    )
    .auto_fill()
}

/// «Стаття витрат» of a row: an item, not a group.
fn expense_item_choices(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::is_group(false).message("«{value}» — група статей витрат, оберіть статтю"),
    )
}

/// The table parts of the act: the debts written off and the commission that signs it (the employee
/// records of the organization — `module_sdk_ledger::people::CommissionMember`).
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct WriteoffTables {
    #[table(label = DEBTS_LABEL)]
    pub debts: Vec<WriteoffRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals of `recalc`.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct WriteoffTotals {
    #[field(label = "За рахунок резерву")]
    pub reserve: Option<Amount>,
    #[field(label = "На витрати")]
    pub expense: Option<Amount>,
    #[field(label = "Разом")]
    pub total: Option<Amount>,
}

/// A written-off row of a posted act, for the differences of the profit tax.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WrittenOff {
    pub date: Date,
    pub source: WriteoffSource,
    pub sign: BadDebtSign,
    pub amount: Amount,
}

/// The rows of the posted acts of `org` dated `from..=to`.
pub fn written_off(ctx: &ReadCtx<'_>, org: &Id, from: Date, to: Date) -> Result<Vec<WrittenOff>> {
    let mut out = Vec::new();
    for d in super::common::posted(ctx, org, BAD_DEBT_WRITEOFF, to)? {
        if d.date < from {
            continue;
        }
        for r in d.table(WriteoffTables::F.debts)? {
            out.push(WrittenOff {
                date: d.date,
                source: r.writeoff_source,
                sign: r.bad_debt_sign,
                amount: r.amount,
            });
        }
    }
    Ok(out)
}

/// The reserve on 38 of a debtor on `at` (a credit balance, positive).
fn reserve_of(
    ctx: &dyn PostingReads,
    org: &Id,
    counterparty: Ref<Counterparty>,
    at: MomentBound,
) -> Result<Amount> {
    let reserve = acc::DOUBTFUL_DEBTS_PROVISION.code();
    if ctx.account(reserve)?.is_none() {
        return Ok(Amount::ZERO);
    }
    Ok(-ctx.account_net(
        org,
        &AccountQuery::new(reserve).sub(0, counterparty.id()),
        at,
    )?)
}

/// Where a debt of `account` is usually written off to (НП(С)БО 10 п. 11 абз. 1, 2: a debt with no
/// reserve provided for goes to the other operating expenses): the reserve that covers
/// the account, if the policy creates one ([`DoubtfulDebts::reserving_method`]) or the debtor has a
/// balance of an earlier one on 38; the expenses otherwise.
///
/// [`DoubtfulDebts::reserving_method`]: crate::model::policy::DoubtfulDebts::reserving_method
fn usual_source(
    ctx: &ReadCtx<'_>,
    org: &Id,
    date: Date,
    account: &str,
    counterparty: Option<Ref<Counterparty>>,
) -> Result<WriteoffSource> {
    // An account outside the base of the reserve (371) has no reserve to be written off against.
    if ReserveArticle::of(account).is_err() {
        return Ok(WriteoffSource::Expense);
    }
    let creates = ClosingPolicy::from_policy(&ctx.policy(org, date)?)?
        .doubtful_debts
        .reserving_method()
        .is_some();
    if creates {
        return Ok(WriteoffSource::Reserve);
    }
    let left = match counterparty {
        Some(cp) => reserve_of(ctx, org, cp, MomentBound::start_of_day(date))?,
        None => Amount::ZERO,
    };
    Ok(if left.is_positive() {
        WriteoffSource::Reserve
    } else {
        WriteoffSource::Expense
    })
}

/// The rule of [`WriteoffRow::writeoff_source`].
fn source_of_row(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let (Some(org), Some(date)) = (s.org, s.date) else {
        return Ok(None);
    };
    let f = WriteoffRow::F;
    let Some(account) = s.value(f.account).and_then(Value::as_str) else {
        return Ok(None);
    };
    let debtor = s.id(f.counterparty.name()).map(Ref::new);
    let source = usual_source(ctx, &org, date, account, debtor)?;
    Ok(Some(json!(source.code())))
}

/// The rule of [`WriteoffRow::expense_item`]: a row written off against the reserve has no expense.
fn item_of_row(ctx: &ReadCtx<'_>, s: &DeriveScope<'_>) -> Result<Option<Value>> {
    let source = s
        .value(WriteoffRow::F.writeoff_source)
        .and_then(Value::as_str);
    if source != Some(WriteoffSource::Expense.code()) {
        return Ok(None);
    }
    Ok(ctx
        .catalog_by_code(ExpenseItem::CODE, WRITEOFF_ITEM)?
        .map(|i| json!(i.id.to_string())))
}

/// The reserve on 38 of an article of receivables on `at`, of all its debtors (a credit balance,
/// positive). A base whose 38 keeps no article has one reserve for all.
fn reserve_of_article(
    ctx: &dyn PostingReads,
    org: &Id,
    article: ReserveArticle,
    at: MomentBound,
) -> Result<Amount> {
    let reserve = acc::DOUBTFUL_DEBTS_PROVISION.code();
    if ctx.account(reserve)?.is_none() {
        return Ok(Amount::ZERO);
    }
    let item = ctx
        .catalog_by_code(
            module_sdk_ledger::core_catalogs::RECEIVABLE_ITEM,
            article.code(),
        )?
        .map(|i| i.id.to_string());
    let mut total = Amount::ZERO;
    for row in ctx.account_balance(org, &AccountQuery::new(reserve).by_subconto(2), at)? {
        // A blank article is the article of goods, works and services (the reserve step).
        let of_article = match &row.sub[1] {
            Some(id) => Some(id) == item.as_ref(),
            None => article == ReserveArticle::Trade || !keeps_article(&ctx.chart()?),
        };
        if of_article {
            total -= row.net();
        }
    }
    Ok(total)
}

/// Whether 38 keeps the reserve by the article of the receivable (its second analytics).
fn keeps_article(chart: &Chart) -> bool {
    chart
        .get(acc::DOUBTFUL_DEBTS_PROVISION.code())
        .is_some_and(|a| {
            a.subconto_index(module_sdk_ledger::core_catalogs::RECEIVABLE_ITEM) == Some(1)
        })
}

impl DocumentType for BadDebtWriteoff {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            BAD_DEBT_WRITEOFF,
            "Списання безнадійної дебіторської заборгованості",
            "Списання безнадійної дебіторської заборгованості",
        )
        .number_prefix("БЗ-")
        .moves(&[module_sdk_ledger::settlements::REGISTER, "vat_events"])
        .totals_of::<WriteoffTotals>()
        // The act settles the balances of its own rows on its own date, not a deal of the count.
        .capability(Cap::Basis(BasisDeal::Fills))
        .base_date(BaseDate::consumes(
            "списують борги, які виявила ця інвентаризація",
        ))
        .base_side_none(
            "a count covers many debtors: it only fills the rows, and each row settles its own counterparty and contract",
        )
        .header_of::<WriteoffHeader>()
        .tables_of::<WriteoffTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // The balance before the act itself: the start of its day.
        let at = MomentBound::start_of_day(doc.date);
        let org = doc.org;
        let table = WriteoffTables::F.debts;
        let rows = form_rows(doc, table);
        let (mut reserve, mut expense) = (Amount::ZERO, Amount::ZERO);
        for (row, r) in doc.rows_mut(table.name()).iter_mut().zip(&rows) {
            let b = debt_balance(
                ctx,
                &org,
                r.account.as_ref(),
                r.counterparty,
                r.contract,
                at,
            )?;
            row.write(WriteoffRow::F.debt_balance, b);
            let Some(a) = r.amount else {
                continue;
            };
            match r.writeoff_source {
                Some(WriteoffSource::Reserve) => reserve += a,
                Some(WriteoffSource::Expense) => expense += a,
                None => {}
            }
        }
        let t = WriteoffTotals::F;
        doc.totals.write(t.reserve, reserve);
        doc.totals.write(t.expense, expense);
        doc.totals.write(t.total, reserve + expense);
        Ok(())
    }

    /// The warnings about the criterion «ґ» for a debtor that is a legal entity and about the debts
    /// of the count that the act does not take.
    fn check(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let table = WriteoffTables::F.debts;
        out.notices(not_taken(ctx, doc)?);
        for (i, r) in form_rows(doc, table).iter().enumerate() {
            if r.bad_debt_sign != Some(BadDebtSign::G) {
                continue;
            }
            let Some(cp) = r.counterparty else {
                continue;
            };
            // A legal entity counts, resident or not (a blank kind is not judged).
            let legal = ctx.catalog_item_opt(&cp.id())?.is_some_and(|c| {
                c.data_draft::<CounterpartyData>()
                    // saturate(input): `check` reads a form, a card or a draft before it is saved; the generic
                    // check on save reports a malformed field
                    .value
                    .kind
                    .is_some_and(|k: CounterpartyKind| !k.is_natural_person())
            });
            if legal {
                out.notice(Notice::on(ClosingDocNotice::BadDebtSignGLegalEntity, table.row_error(
                    i,
                    WriteoffRow::F.bad_debt_sign,
                    "Пп. «ґ» пп. 14.1.11 ПКУ для боржника — юридичної особи після введення в дію Кодексу України з процедур банкрутства не застосовується: мінімального розміру безспірних вимог для порушення справи про банкрутство Кодекс не встановлює (позиція Мінфіну, УПК № 661 від 10.12.2021 — перевірити)",
                )));
            }
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let chart = ctx.chart()?;
        // The item of the acts that have none of their own ([`WriteoffRow::expense_item`]).
        let item_of_reserve = ctx
            .catalog_by_code(ExpenseItem::CODE, EXPENSE_ITEM)?
            .map(|i| i.id.to_string());
        let reserve = acc::DOUBTFUL_DEBTS_PROVISION.code();
        let by_article = keeps_article(&chart);
        let registers = RegisterAccounts::load(ctx, &doc.org, doc.date)?;
        let mut set = MovementSet::new();
        for r in doc.table(WriteoffTables::F.debts)? {
            if r.amount.is_zero() {
                continue;
            }
            let account = r.account.code();
            let cp = r.counterparty.id().to_string();
            let cr = [
                (Counterparty::CODE, Some(r.counterparty.id())),
                (Contract::CODE, r.contract.map(|c| c.id())),
            ];
            let who = ctx.names().get(&cp);
            let entry = match r.writeoff_source {
                WriteoffSource::Reserve => {
                    let mut dr = vec![cp.clone()];
                    if by_article {
                        let article = ReserveArticle::of(account).map_err(|why| {
                            Error::field(WriteoffTables::F.debts.name(), why.message(account))
                        })?;
                        if let Some(item) = ctx.catalog_by_code(
                            module_sdk_ledger::core_catalogs::RECEIVABLE_ITEM,
                            article.code(),
                        )? {
                            dr.push(item.id.to_string());
                        }
                    }
                    GlEntry::between(
                        Account::parse(reserve, &chart)?,
                        Account::parse(account, &chart)?,
                        r.amount,
                    )
                    .dr_subs(dr)
                    .cr_by_kind(&chart, cr)
                    .content(format!(
                        "Списання безнадійної заборгованості за рахунок резерву: {who}"
                    ))
                }
                WriteoffSource::Expense => GlEntry::between(
                    acc::BAD_DEBTS.account(),
                    Account::parse(account, &chart)?,
                    r.amount,
                )
                .dr_subs(
                    r.expense_item
                        .map(|i| i.id().to_string())
                        .or_else(|| item_of_reserve.clone()),
                )
                .cr_by_kind(&chart, cr)
                .content(format!(
                    "Списання безнадійної заборгованості на витрати: {who}"
                )),
            };
            set.entry(entry);
            // The settlements of the debtor go down with the receivable (the mirror of the register
            // `settlements` on 361, 362 and the accounts of the policy).
            let subs = resolve::slots_of(&chart, account, &cr);
            let side = module_sdk_ledger::register_side::Side {
                account,
                subs: &subs,
                row: None,
                net: -r.amount,
                qty: None,
                cur: SideCur::Unknown,
            };
            // The other side: the reserve or the expense the debt is written off to (no money).
            let other = match r.writeoff_source {
                WriteoffSource::Reserve => reserve,
                WriteoffSource::Expense => acc::BAD_DEBTS.code(),
            };
            for m in register_movement(ctx, &registers, side, OtherSide::account(other), doc.id)? {
                match r.contract.filter(|_| is_our_advance(&m)) {
                    Some(contract) => {
                        for m in
                            supplier_advance_lost(ctx, doc, r.counterparty, contract, r.amount, m)?
                        {
                            set.movement(m);
                        }
                    }
                    None => {
                        set.movement(with_vat_of_debt(ctx, doc, &r, m)?);
                    }
                }
            }
        }
        Ok(set)
    }
}

/// The movement `m` of a buyer's written-off debt with the VAT that the debt held: the register
/// keeps the VAT inside the balance, so a debt that is gone leaves none. The tax liabilities stay
/// as they are, because a write-off changes no compensation (п. 192.1 ПКУ). A movement of another
/// register, or of a debt in a foreign currency, is returned as it is.
fn with_vat_of_debt(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    row: &WriteoffRow,
    m: RegMovement,
) -> Result<RegMovement> {
    let Some(contract) = row.contract else {
        return Ok(m);
    };
    if m.register != module_sdk_ledger::settlements::REGISTER {
        return Ok(m);
    }
    let key = SettlementKey {
        counterparty: row.counterparty,
        contract,
        side: Side::Customer,
    };
    let at = MomentBound::Before(doc.moment());
    let Some((deal, balances)) = settled_balances(ctx, doc, key, at)? else {
        return Ok(m);
    };
    if !balances.currency().is_uah() {
        return Ok(m);
    }

    let vat = balances.settled_vat(deal, false, CurAmount::uah(row.amount));
    Ok(with_vat(m, vat))
}

/// The settlements movement `m` with the VAT `vat`.
fn with_vat(mut m: RegMovement, vat: Amount) -> RegMovement {
    let name = SettlementRecord::F.vat_amount.name();
    m.values.retain(|(n, _)| n != name);
    m.values.push((name.to_string(), ResValue::Amount(vat)));
    m
}

/// Whether the movement of a written-off receivable is our advance to a supplier (371 in the
/// settlements of the supplier's side).
fn is_our_advance(m: &RegMovement) -> bool {
    m.register == module_sdk_ledger::settlements::REGISTER
        && m.dims.iter().any(|(name, value)| {
            name == SettlementRecord::F.side.name() && value == Side::Supplier.code()
        })
}

/// The structural invariants of the act: debtors on receivable accounts kept by counterparty, each
/// once per contract; a positive amount not above the debt; a reserve that is enough for the rows at
/// its expense (НП(С)БО 10 п. 11): of the article or of the debtor, by the method of the policy.
impl DocInvariants for BadDebtWriteoff {
    type Reading = DocDraft<BadDebtWriteoff>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            WriteoffTables::F.commission,
            &doc.tables.commission,
            // The document has no materially responsible person.
            None,
            errors,
        );
        let table = WriteoffTables::F.debts;
        let rows = &doc.tables.debts;
        if rows.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте хоча б одного дебітора",
            ));
        }

        let mut review = Review {
            ctx,
            org: doc.doc.org,
            at: MomentBound::start_of_day(doc.doc.date),
            errors,
        };
        let mut seen = Vec::new();
        let mut from_reserve = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let Some((code, amount)) = review.debt(i, row)? else {
                continue;
            };
            review.listed_once(i, row, code, &mut seen);
            review.within_balance(i, row, amount)?;
            if row.writeoff_source == Some(WriteoffSource::Reserve)
                && let Some(debtor) = row.counterparty
                // An account without an article is refused by its own check.
                && let Ok(article) = ReserveArticle::of(code)
            {
                from_reserve.push(ReserveUse {
                    debtor,
                    article,
                    amount,
                    i,
                });
            }
        }
        let method = ClosingPolicy::from_policy(&ctx.policy(&doc.doc.org, doc.doc.date)?)?
            .doubtful_debts
            .reserving_method();
        // An act posted within the reserve of its debtors stays posted: an earlier release compared
        // with it under every method.
        if doc.doc.is_posted() && review.within_reserve_of_debtors(&from_reserve)? {
            return Ok(());
        }
        review.within_reserve(&from_reserve, method)
    }
}

/// The checks of the rows of the act against the balances before its date.
struct Review<'a> {
    ctx: &'a dyn PostingReads,
    org: Id,
    at: MomentBound,
    errors: &'a mut Vec<FieldError>,
}

/// A row written off at the expense of the reserve.
struct ReserveUse {
    debtor: Ref<Counterparty>,
    article: ReserveArticle,
    amount: Amount,
    i: usize,
}

/// A debt already listed: the account, the debtor, the contract and the row.
type Listed = (
    String,
    Option<Ref<Counterparty>>,
    Option<Ref<Contract>>,
    usize,
);

impl Review<'_> {
    fn refuse<V: ?Sized>(
        &mut self,
        i: usize,
        field: module_sdk_ledger::typed::FieldId<V, impl Sized>,
        text: impl AsRef<str>,
    ) {
        self.errors
            .push(WriteoffTables::F.debts.row_error(i, field, text));
    }

    /// The account and the amount of a row; `None` when it cannot be checked further.
    fn debt<'r>(
        &mut self,
        i: usize,
        row: &'r WriteoffRowDraft,
    ) -> Result<Option<(&'r str, Amount)>> {
        let f = WriteoffRow::F;
        let Some(account) = row.account.as_ref() else {
            return Ok(None);
        };
        let code = account.code();
        match self.ctx.account(code)? {
            Some(a) if a.subconto_index(Counterparty::CODE).is_some() => {}
            Some(_) => {
                self.refuse(
                    i,
                    f.account,
                    format!(
                        "рахунок {code} веде заборгованість не за контрагентами: списуйте її ручною операцією"
                    ),
                );
                return Ok(None);
            }
            None => return Ok(None),
        }

        // The required-field check reports a blank amount.
        let Some(amount) = row.amount else {
            return Ok(None);
        };
        if !amount.is_positive() {
            self.refuse(i, f.amount, "вкажіть суму списання");
        }
        if row.writeoff_source == Some(WriteoffSource::Reserve)
            && let Err(why) = ReserveArticle::of(code)
        {
            self.refuse(
                i,
                f.writeoff_source,
                format!(
                    "{}; за рахунок резерву її не списують — оберіть джерело «На витрати»",
                    why.message(code)
                ),
            );
        }
        Ok(Some((code, amount)))
    }

    fn listed_once(
        &mut self,
        i: usize,
        row: &WriteoffRowDraft,
        code: &str,
        seen: &mut Vec<Listed>,
    ) {
        let first = seen
            .iter()
            .find(|(a, c, k, _)| (a.as_str(), c, k) == (code, &row.counterparty, &row.contract))
            .map(|(.., first)| first + 1);
        match first {
            Some(first) => self.refuse(
                i,
                WriteoffRow::F.counterparty,
                format!("цього дебітора за тим самим договором уже вказано в рядку {first}"),
            ),
            None => seen.push((code.to_string(), row.counterparty, row.contract, i)),
        }
    }

    fn within_balance(&mut self, i: usize, row: &WriteoffRowDraft, amount: Amount) -> Result<()> {
        let balance = debt_balance(
            self.ctx,
            &self.org,
            row.account.as_ref(),
            row.counterparty,
            row.contract,
            self.at,
        )?
        .max_of(Amount::ZERO);
        if amount > balance {
            self.refuse(
                i,
                WriteoffRow::F.amount,
                format!(
                    "сума списання {} більша за заборгованість дебітора {} на дату списання",
                    money(amount),
                    money(balance)
                ),
            );
        }
        Ok(())
    }

    /// Whether the reserve of each debtor covers the rows of the debtor at its expense.
    fn within_reserve_of_debtors(&self, uses: &[ReserveUse]) -> Result<bool> {
        for u in uses {
            let of_debtor = uses.iter().filter(|o| o.debtor == u.debtor);
            let total: Amount = of_debtor.map(|o| o.amount).sum();
            if total > reserve_of(self.ctx, &self.org, u.debtor, self.at)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The reserve must cover all the rows at its expense together; the last of them carries the
    /// error. What reserve it is depends on the method of the policy: the coefficient of
    /// doubtfulness gives one reserve for the receivables of an article (НП(С)БО 10 п. 9, пп. 13.6),
    /// the absolute sum — a reserve for each debtor (п. 8).
    fn within_reserve(
        &mut self,
        uses: &[ReserveUse],
        method: Option<DoubtfulMethod>,
    ) -> Result<()> {
        let by_article = method == Some(DoubtfulMethod::Aging);
        let mut limits: Vec<ReserveLimit> = Vec::new();
        for u in uses {
            let limit = if by_article {
                ReserveLimit::Article(u.article)
            } else {
                ReserveLimit::Debtor(u.debtor)
            };
            if !limits.contains(&limit) {
                limits.push(limit);
            }
        }

        for limit in limits {
            let covered = || {
                uses.iter().filter(|u| match limit {
                    ReserveLimit::Article(article) => u.article == article,
                    ReserveLimit::Debtor(debtor) => u.debtor == debtor,
                })
            };
            let total: Amount = covered().map(|u| u.amount).sum();
            let have = match limit {
                ReserveLimit::Article(article) => {
                    reserve_of_article(self.ctx, &self.org, article, self.at)?
                }
                ReserveLimit::Debtor(debtor) => reserve_of(self.ctx, &self.org, debtor, self.at)?,
            }
            .max_of(Amount::ZERO);
            if total > have
                && let Some(last) = covered().next_back()
            {
                let whose = match limit {
                    ReserveLimit::Article(article) => {
                        format!("за статтею «{}»", article.label())
                    }
                    ReserveLimit::Debtor(debtor) => format!(
                        "за дебітором {}",
                        self.ctx.names().get(&debtor.id().to_string())
                    ),
                };
                self.refuse(
                    last.i,
                    WriteoffRow::F.amount,
                    format!(
                        "сума списання {} перевищує залишок резерву сумнівних боргів {whose} ({}): різницю списуйте на витрати окремим рядком з джерелом «На витрати»",
                        money(total),
                        money(have)
                    ),
                );
            }
        }
        Ok(())
    }
}

/// The reserve that limits a write-off at its expense.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReserveLimit {
    Article(ReserveArticle),
    Debtor(Ref<Counterparty>),
}

/// The act «на підставі» «Інвентаризація розрахунків з контрагентами»: the receivables the
/// commission named past the limitation period or hopeless (Положення № 879 розд. III п. 7.5), less
/// what the earlier acts on the same basis wrote off. An advance to a supplier (371) is one of them:
/// it has no reserve, so it goes to the expenses. A count that leaves none gives nothing to enter.
impl FromBasis<SettlementCount> for BadDebtWriteoff {
    fn from_basis(
        basis: &DocDraft<SettlementCount>,
        taken: &Taken,
        ctx: &dyn InteractiveReads,
        doc: &mut Document,
    ) -> Result<Remainder<()>> {
        let left = taken.rest(|took| left_to_write_off(&basis.doc, took))?;
        if left.get().is_empty() {
            let at = MomentBound::end_of_day(doc.date);
            return Err(nothing_to_take(&debts_by_hand(ctx, &basis.doc, at)?));
        }
        let f = WriteoffRow::F;
        for (debt, amount) in left.get() {
            let Some(account) = &debt.account else {
                continue;
            };
            let mut row = Row::new();
            row.write(f.account, account.clone());
            row.write_opt(f.counterparty, debt.counterparty);
            row.write_opt(f.contract, debt.contract);
            row.write(f.amount, *amount);
            if debt.expired_amount.is_some_and(|a| a.is_positive()) {
                row.write(f.bad_debt_sign, BadDebtSign::A);
            }
            row.write_opt(f.evidence, debt.evidence.clone());
            doc.rows_mut(WriteoffTables::F.debts.name()).push(row);
        }
        doc.header.write(
            WriteoffHeader::F.basis,
            format!(
                "Акт інвентаризації розрахунків № {} від {}",
                basis.doc.number,
                module_sdk_ledger::kernel::format_date_ua(basis.doc.date)
            ),
        );
        Ok(left.map(|_| ()))
    }
}

/// The refusal of a count that leaves the act nothing; `by_hand` are the debts it does not take.
fn nothing_to_take(by_hand: &[String]) -> Error {
    if by_hand.is_empty() {
        return Error::business(
            "За цим актом інвентаризації розрахунків списувати нічого: безнадійної дебіторської заборгованості в ньому немає або її вже списано",
        );
    }
    Error::business(format!(
        "Цей документ списує борги лише на рахунках 34, 36, 37, а їх за цим актом інвентаризації розрахунків не лишилося. Спишіть решту: {}",
        by_hand.join("; ")
    ))
}

/// The warnings about the debts of the count the act is entered by that it does not take and nobody
/// has written off by today.
fn not_taken(ctx: &dyn BoundedReads, doc: &Document) -> Result<Vec<Notice>> {
    let Some(count) = count_of(ctx, doc)? else {
        return Ok(Vec::new());
    };
    let by_today = MomentBound::end_of_day(doc.date.max(ctx.app().today()));
    let debts = debts_by_hand(ctx, &count, by_today)?;
    let notice = |debt: String| {
        let text = format!(
            "В акті інвентаризації є борг, якого цей документ не списує (він бере лише рахунки 34, 36, 37): {debt}"
        );
        Notice::new(ClosingDocNotice::CountDebtNotTaken, text).at(WriteoffTables::F.debts.name())
    };
    Ok(debts.into_iter().map(notice).collect())
}

/// The count of the settlements the act is entered by.
fn count_of(ctx: &dyn BoundedReads, doc: &Document) -> Result<Option<Document>> {
    let Some(basis) = doc.based_on else {
        return Ok(None);
    };
    let found = ctx.document_opt(&basis)?;
    Ok(found.filter(|d| d.doc_type == SettlementCount::CODE))
}

/// A receivable of a count with the amount to write off.
type ToWriteOff = (<SettlementRow as FieldSet>::Draft, Amount);

/// The receivables of the count to write off, less the amounts of the acts `took`; those of an
/// account the act does not take are left to [`debts_by_hand`].
fn left_to_write_off(count: &Document, took: &[Document]) -> Result<Vec<ToWriteOff>> {
    let mut out = Vec::new();
    for (debt, mut amount) in hopeless(count)? {
        if by_hand(&debt).is_some() {
            continue;
        }
        let code = debt.account.as_ref().map(Account::code);
        for act in took.iter().filter(|d| d.doc_type == BAD_DEBT_WRITEOFF) {
            for row in act.table(WriteoffTables::F.debts)? {
                if Some(row.account.code()) == code
                    && Some(row.counterparty) == debt.counterparty
                    && row.contract == debt.contract
                {
                    amount -= row.amount;
                }
            }
        }
        if amount.is_positive() {
            out.push((debt, amount));
        }
    }
    Ok(out)
}

/// The receivables of the count to write off.
fn hopeless(count: &Document) -> Result<Vec<ToWriteOff>> {
    let rows = count
        .table_draft(SettlementTables::F.counted_debts)
        .strict()?;
    Ok(rows
        .into_iter()
        .filter(|debt| debt.receivable_amount.is_some_and(|a| a.is_positive()))
        .map(|debt| {
            let amount = to_write_off(debt.expired_amount, debt.hopeless_amount);
            (debt, amount)
        })
        .filter(|(_, amount)| amount.is_positive())
        .collect())
}

/// The receivables of the count that a manual operation writes off, as texts: long-term debts,
/// advances kept on an account of a supplier. A debt no longer on the books at `at` is not named.
fn debts_by_hand(ctx: &dyn BoundedReads, count: &Document, at: MomentBound) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for (debt, amount) in hopeless(count)? {
        let (Some(account), Some(debtor)) = (by_hand(&debt), debt.counterparty) else {
            continue;
        };
        let on_books = debt_balance(
            ctx,
            &count.org,
            debt.account.as_ref(),
            debt.counterparty,
            debt.contract,
            at,
        )?;
        let amount = amount.min_of(on_books);
        if amount.is_positive() {
            out.push(format!(
                "{}, {} — ручною операцією Дт 944 Кт {account}",
                ctx.catalog_item(&debtor.id())?.name,
                money(amount)
            ));
        }
    }
    Ok(out)
}

/// What of a debt is written off: a debt past the limitation period may be hopeless too, so the
/// larger of the two amounts, not their sum.
fn to_write_off(expired: Option<Amount>, hopeless: Option<Amount>) -> Amount {
    [expired, hopeless]
        .into_iter()
        .flatten()
        .fold(Amount::ZERO, Amount::max_of)
}

/// Registers the document type with its invariants and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.derive_rule(SOURCE_RULE, or_gone(source_of_row));
    m.derive_rule(ITEM_RULE, or_undecided(item_of_row));
    m.document(BadDebtWriteoff)
        .legal_paths(register::RULES)
        .print(print::bad_debt_writeoff_act::BadDebtWriteoffAct)
        .typed::<BadDebtWriteoff>()
        .invariants()
        .based_on::<SettlementCount>();
}
