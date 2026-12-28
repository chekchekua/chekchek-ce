//! «Списання кредиторської заборгованості» (`trade.payable_write_off`) with its print form «Акт
//! списання кредиторської заборгованості»: our debts to suppliers and the advances of buyers whose
//! limitation period (three years, ЦКУ ст. 257) has passed leave the books as income, by the act of
//! their inventory (Положення № 879, розд. III п. 7.5) and the decision of the head.
//!
//! | the debt | entry |
//! |---|---|
//! | of the operating cycle | Дт 631 (632) Кт 717 (Інструкція № 291) |
//! | other | Дт 631 (632) Кт 746 |
//! | an advance received | Дт 681 Кт 717 (746) and its VAT Дт 949 Кт 643 |
//!
//! НП(С)БО 11 п. 5: a liability that is not to be settled is the income of the period.
//!
//! **VAT.** The write-off of a VAT payer writes the event `PAYABLE_WRITE_OFF` of the contract, as
//! «Ручна операція» Дт 631 Кт 717 does: the VAT module decides on the tax credit of the unpaid
//! purchase by the option `vat.payableWriteOffLiability` (ЗІР 101.24 № 43482).
//!
//! **An advance received.** The income is the whole debt (НП(С)БО 11 п. 5, НП(С)БО 15 п. 15). The
//! liabilities charged on the money (п. 187.1 «а» ПКУ) stay: п. 192.1 does not name a write-off
//! among the grounds of an adjustment, so there is no adjustment, no line of the return and no
//! event of VAT, and the first event of the contract stays with the tax invoice on the advance
//! ([`moved_with_first_event`]). Their balance on 643 will never meet a supply and goes to the
//! expenses ([`ADVANCE_VAT_EXPENSE`], a temporary decision: the norm names no account). What goes
//! is the balance of 643 itself, whether a tax invoice was drawn up or not.
//!
//! **The limitation period** is judged with the acknowledgements of the debt
//! ([`super::debt_acknowledgement`]): a part whose period still runs gives a warning, not a
//! refusal, since a debt may end otherwise (ЦКУ ст. 605 — a debt forgiven).

pub mod model;

pub mod print {
    pub mod payable_write_off_act;
}

use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::settlements::queries;
use module_sdk_ledger::settlements::register;
use module_sdk_ledger::vat::balance_kind;
use module_sdk_ledger::vat::liability;
use module_sdk_ledger::vat::payment;
use std::collections::BTreeMap;

use module_sdk_ledger::acc::ChartAccount;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::format;
use module_sdk_ledger::kernel::Valued;
use module_sdk_ledger::kinds::{Contract, Counterparty, ExpenseItem};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::registers::vat_events::VatEventKind;
use module_sdk_ledger::settlements::{
    Balance, Deal, SettlementMove, SettlementRecord, Side, moved_with_first_event,
};
use module_sdk_ledger::typed::{Account, FieldSet, Kind, Ref, TypedRow};
use module_sdk_ledger::vat::{Kind643, VatEvent};

use super::codes::PAYABLE_WRITE_OFF;
use super::common::party_change::{balance_before, row_deal, validation_messages, within_debt};
use crate::documents::common::limitation::{limitation_on, restarted_parts};
use crate::domain::limitation::DebtPart;
use crate::model::accounts::TradeAccounts;
use crate::rules::TradeNotice;
use crate::rules::offset_within_limitation::DebtOf;
use crate::setup::seed::WRITTEN_OFF_ADVANCE_VAT_ITEM;
pub use model::{
    DebtKind, DebtOrigin, PayableRow, PayableWriteOff, PayableWriteOffHeader,
    PayableWriteOffTables, PayableWriteOffTotals,
};

/// The table of the debts and the fields of its rows.
const DEBTS: module_sdk_ledger::typed::TableId<PayableRow, PayableWriteOffTables> =
    PayableWriteOffTables::F.payables;
const R: <PayableRow as FieldSet>::Ids = PayableRow::F;
/// The account of the VAT of a written-off advance. TEMPORARY: the norms allow 949 (НП(С)БО 16) and
/// a debit of 717 (Інструкція № 291, рахунок 71 «за дебетом — суми непрямих податків»); the
/// financial result is the same.
const ADVANCE_VAT_EXPENSE: ChartAccount<(Option<ExpenseItem>,)> =
    module_sdk_ledger::acc::OTHER_OPERATING_EXPENSE_ITEMS;

/// Registers the document type.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(PayableWriteOffType)
        .legal_paths(register::RULES)
        .typed::<PayableWriteOff>();
}

pub struct PayableWriteOffType;

/// A row to write off with its deal.
struct Debt {
    index: usize,
    row: PayableRow,
    deal: Deal,
}

const NO_ROWS: &str = "Немає заборгованості до списання: додайте рядок у таблицю «Кредитори»";
const FOREIGN_CONTRACT: &str = "Договір в іноземній валюті: документ списує лише гривневі борги — валютний борг має курсові різниці (НП(С)БО 21), спишіть його документом «Ручна операція» за курсом на дату списання";

/// The errors of row `index` by itself; `first` is the earlier row of the same contract.
fn row_errors(index: usize, row: &PayableRow, first: Option<usize>) -> Vec<FieldError> {
    let mut errors = Vec::new();
    if !row.amount.is_positive() {
        errors.push(DEBTS.row_error(index, R.amount, "Сума списання має бути більшою за нуль"));
    }
    if let Some(first) = first {
        errors.push(DEBTS.row_error(
            index,
            R.contract,
            format!(
                "Цей договір уже є в рядку {}: зведіть суми в один рядок",
                first + 1
            ),
        ));
    }
    errors
}

/// The rows with their deals, reporting all errors together: at least one row, each contract once,
/// amounts above zero, hryvnia contracts.
fn debts(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Debt>> {
    let rows = doc.table(DEBTS)?;
    let mut errors = Vec::new();
    if rows.is_empty() {
        errors.push(FieldError::new(DEBTS.name(), NO_ROWS));
    }
    let mut seen: BTreeMap<Id, usize> = BTreeMap::new();
    let mut out = Vec::new();
    for (index, row) in rows.into_iter().enumerate() {
        errors.extend(row_errors(
            index,
            &row,
            seen.insert(row.contract.id(), index),
        ));
        let path = format!("{}[{index}].{}", DEBTS.name(), R.contract.name());
        let Some(deal) = row_deal(
            ctx,
            doc,
            row.kind.side(),
            row.counterparty,
            row.contract,
            &path,
            &mut errors,
        )?
        else {
            continue;
        };
        if deal.foreign() {
            errors.push(FieldError::new(path, FOREIGN_CONTRACT));
            continue;
        }
        out.push(Debt { index, row, deal });
    }
    Error::check(errors)?;
    Ok(out)
}

/// The rows whose debt, or a part of it, is written off before its limitation period has passed.
fn early(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let Some(period) = limitation_on(ctx, &doc.org, doc.date)? else {
        return Ok(out);
    };
    for (i, r) in doc.table(DEBTS)?.into_iter().enumerate() {
        let advance = r.kind == DebtKind::Advance;
        let parts = match r.due_date.filter(|_| advance) {
            Some(due) => vec![DebtPart::due(due, r.amount)],
            None => {
                let debt = DebtOf {
                    org: doc.org,
                    counterparty: r.counterparty,
                    contract: r.contract,
                    side: r.kind.side(),
                    advance,
                    at: MomentBound::Before(doc.moment()),
                    exclude: Some(doc.id),
                };
                restarted_parts(ctx, &period, &debt, doc.date)?
            }
        };
        // The write-off takes the expired parts first.
        let (mut expired, mut last) = (Amount::ZERO, None);
        for p in parts {
            match period.end(p.since) {
                Some(end) if end < doc.date => expired += p.amount,
                end => last = last.max(end),
            }
        }
        let running = r.amount - expired.min_of(r.amount);
        let Some(last) = last.filter(|_| running.is_positive()) else {
            continue;
        };
        out.push(Notice::on(
            TradeNotice::WriteOffBeforeLimitation,
            DEBTS.row_error(
                i,
                R.amount,
                format!(
                    "За {} боргу позовна давність ще не минула (спливає {}). Списуйте його, лише якщо борг припинено інакше: прощення, ліквідація кредитора",
                    format::money(running),
                    format::date(last)
                ),
            ),
        ));
    }
    Ok(out)
}

impl DocumentType for PayableWriteOffType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            PAYABLE_WRITE_OFF,
            "Списання кредиторської заборгованості",
            "Списання кредиторської заборгованості",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&["settlements", "vat_events"])
        // The first event of an advance stays with its tax invoice; the movements of a debt to a
        // supplier stay unmarked, their event is `PAYABLE_WRITE_OFF`.
        .capability(Cap::BalanceMove)
        .number_prefix("СКЗ-")
        .printable()
        .header_of::<PayableWriteOffHeader>()
        .tables_of::<PayableWriteOffTables>()
        .totals_of::<PayableWriteOffTotals>()
    }

    /// Fills the debt of every row on the date and the total; a new row without an amount takes the
    /// whole debt.
    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let drafts = doc.table_draft(DEBTS).strict()?;
        let (org, at) = (doc.org, MomentBound::Before(doc.moment()));
        let mut total = Amount::ZERO;
        for (row, d) in doc.rows_mut(DEBTS.name()).iter_mut().zip(&drafts) {
            let mut amount = d.amount;
            // A new row has the default kind, a debt to a supplier.
            let kind = match d.kind {
                Some(DebtKind::Advance) => DebtKind::Advance,
                Some(DebtKind::Payable) | None => DebtKind::Payable,
            };
            if let (Some(cp), Some(contract)) = (d.counterparty, d.contract) {
                let key = queries::key(cp.id(), contract.id(), kind.side());
                let balance = ctx
                    .key_balance_total(SettlementRecord::CODE, &org, at, &key)?
                    .amount(SettlementRecord::F.amount.name())?;
                let debt = match kind {
                    DebtKind::Payable => balance,
                    DebtKind::Advance => -balance,
                }
                .max_of(Amount::ZERO);
                row.write(R.debt_balance, debt);
                if amount.is_none() && debt.is_positive() {
                    row.write(R.amount, debt);
                    amount = Some(debt);
                }
            }
            if let Some(amount) = amount {
                total += amount;
            }
        }
        doc.totals.write(PayableWriteOffTotals::F.total, total);
        Ok(())
    }

    /// The rows and their contracts ([`debts`]); the warnings on the limitation period
    /// ([`early`]).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        if out.shows_warnings() {
            out.notices(early(ctx, doc)?);
            out.notices(advances_without_vat(ctx, doc)?);
        } else if let Err(e) = debts(ctx, doc) {
            out.errors(validation_messages(e)?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut posting = Posting {
            ctx,
            doc,
            chart: ctx.chart()?,
            accounts: TradeAccounts::from_policy(&ctx.policy()?)?,
            vat_payer: ctx.is_vat_payer(&doc.org, doc.date)?,
            set: MovementSet::new(),
        };
        let mut errors = Vec::new();
        for debt in debts(ctx, doc)? {
            let side = debt.row.kind.side();
            let before = balance_before(ctx, &debt.deal, side)?;
            let path = format!("{}[{}].{}", DEBTS.name(), debt.index, R.amount.name());
            let above = match debt.row.kind {
                DebtKind::Payable => within_debt(debt.row.amount, &before, side, &path),
                DebtKind::Advance => above_advance(debt.row.amount, &before, &path),
            };
            match (above, debt.row.kind) {
                (Some(e), _) => errors.push(e),
                (None, DebtKind::Payable) => posting.payable(&debt, &before)?,
                (None, DebtKind::Advance) => posting.advance(&debt, &before)?,
            }
        }
        Error::check(errors)?;
        Ok(posting.set)
    }
}

/// The advance of the buyer (`balance`, before the document) is at least `amount`.
fn above_advance(amount: Amount, balance: &Balance, path: &str) -> Option<FieldError> {
    (amount > balance.advance()).then(|| {
        FieldError::new(
            path,
            format!(
                "Сума {} більша за аванс, одержаний за договором, на дату документа ({})",
                format::amount(amount),
                format::amount(balance.advance())
            ),
        )
    })
}

/// The posting of the rows of a document.
struct Posting<'a, 'c> {
    ctx: &'a PostingCtx<'c>,
    doc: &'a Document,
    chart: Chart,
    accounts: TradeAccounts,
    vat_payer: bool,
    set: MovementSet,
}

impl Posting<'_, '_> {
    /// The entry of a row: Дт the account of the debt Кт its income.
    fn entry(&self, debt: &Debt, account: &str) -> Result<GlEntry> {
        let income = match debt.row.debt_origin {
            DebtOrigin::Operating => module_sdk_ledger::acc::PAYABLES_WRITE_OFF_INCOME.account(),
            DebtOrigin::Other => module_sdk_ledger::acc::OTHER_INCOME_ITEMS.account(),
        };
        Ok(GlEntry::between(
            Account::parse(account, &self.chart)?,
            income,
            debt.row.amount,
        )
        .dr_subs(debt.deal.parties())
        .content(format!(
            "Списання кредиторської заборгованості, {}",
            self.doc.number
        )))
    }

    /// A debt to a supplier, with the event of its tax credit.
    fn payable(&mut self, debt: &Debt, before: &Balance) -> Result<()> {
        let (deal, amount) = (&debt.deal, debt.row.amount);
        let account = self
            .accounts
            .settlements
            .debt(Side::Supplier, deal.foreign_accounts())
            .to_string();
        SettlementMove::of(deal, Side::Supplier)
            .sign(-1)
            .valued(Valued::in_uah(amount))
            .vat(before.debt_vat_share(amount))
            .entry(self.entry(debt, &account)?)
            .post(&mut self.set);
        if self.vat_payer {
            self.set.movement(
                VatEvent::credit(VatEventKind::PayableWriteOff.code())
                    .party(deal.counterparty, deal.contract)
                    .amounts(amount, Amount::ZERO)
                    .movement(),
            );
        }
        Ok(())
    }

    /// An advance of a buyer: its first event stays with the tax invoice, and its VAT leaves 643.
    fn advance(&mut self, debt: &Debt, before: &Balance) -> Result<()> {
        let (deal, amount) = (&debt.deal, debt.row.amount);
        let account = self
            .accounts
            .settlements
            .advance(Side::Customer)
            .to_string();
        let entry = self.entry(debt, &account)?;
        self.set.entry(entry);
        self.set.movement(moved_with_first_event(
            SettlementMove::of(deal, Side::Customer)
                .sign(1)
                .valued(Valued::in_uah(amount))
                .vat(before.advance_vat_share(amount))
                .movement(),
        ));
        self.advance_vat(deal, amount, before)
    }

    /// The VAT of the written-off part of the advance leaves 643 for the expenses.
    fn advance_vat(&mut self, deal: &Deal, amount: Amount, before: &Balance) -> Result<()> {
        let held = advance_vat_held(
            self.ctx,
            self.doc,
            Ref::new(deal.counterparty),
            Ref::new(deal.contract),
        )?;
        let vat = liability::share(held, amount, before.advance());
        if vat.is_positive() {
            let item = self
                .ctx
                .catalog_by_code(ExpenseItem::CODE, WRITTEN_OFF_ADVANCE_VAT_ITEM)?
                .map(|i| Ref::new(i.id));
            let kind = balance_kind::kind_ref(self.ctx, Kind643::Advance)?;
            self.set.entry(
                module_sdk_ledger::acc::entry(
                    ADVANCE_VAT_EXPENSE.with(item),
                    module_sdk_ledger::acc::TAX_LIABILITIES.with((
                        Some(Ref::new(deal.counterparty)),
                        Some(Ref::new(deal.contract)),
                        kind,
                    )),
                    vat,
                )
                .content(format!("ПДВ списаного авансу, {}", self.doc.number)),
            );
        }
        Ok(())
    }
}

/// The liabilities of the advances of a contract on 643 just before the document.
fn advance_vat_held(
    ctx: &dyn PostingReads,
    doc: &Document,
    counterparty: Ref<Counterparty>,
    contract: Ref<Contract>,
) -> Result<Amount> {
    balance_kind::kind_balance(
        ctx,
        &doc.org,
        &counterparty.id().to_string(),
        &contract.id().to_string(),
        Kind643::Advance,
        MomentBound::Before(doc.moment()),
    )
}

/// The advances whose money is a first event of VAT and that hold nothing on 643: the liabilities
/// of п. 187.1 «а» ПКУ arise with the money, with a tax invoice or without one, so a blank balance
/// is an error of the period of the advance or a contract outside the tax, for the accountant to
/// judge.
fn advances_without_vat(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    for (i, r) in doc.table(DEBTS)?.into_iter().enumerate() {
        if r.kind != DebtKind::Advance
            || payment::payment_direction(
                ctx,
                &doc.org,
                doc.date,
                Side::Customer,
                r.counterparty,
                r.contract,
            )?
            .is_none()
            || !advance_vat_held(ctx, doc, r.counterparty, r.contract)?.is_zero()
        {
            continue;
        }
        out.push(Notice::on(
            TradeNotice::WrittenOffAdvanceWithoutVat,
            DEBTS.row_error(
                i,
                R.amount,
                "На рахунку 643 немає ПДВ з авансу за цим договором. Якщо аванс був за оподатковуване постачання, зобов'язання мали виникнути в день одержання коштів — перевірте той період. Проводку Дт 949 Кт 643 документ не робить",
            ),
        ));
    }
    Ok(out)
}
