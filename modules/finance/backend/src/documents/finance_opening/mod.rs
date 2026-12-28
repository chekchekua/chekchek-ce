//! «Введення залишків за фінансовими договорами» (`finance.opening`) is for an accountant who moves
//! to the program in the middle of a contract. «Введення залишків» (`opening_balance`) enters the
//! ledger balances: its rows on the loan accounts with the contract move `finance.debt` themselves
//! (the mirror of the register). This document gives the module what the ledger does not know,
//! namely the date of the last payment (the current interest period starts there) and the interest
//! accrued for that period, and checks that its principal and interest are those of the ledger (the
//! register is written once, not twice). It posts no ledger entries: the principal is moved from
//! the date of the balances to the date of the last payment (two movements of the same amount), and
//! the interest of the period goes to `finance.accrual`. The closing accrues from the day after the
//! balances, so the document warns when their interest is less than the terms give.

use chrono::NaiveDate;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::{CurAmount, Valued};
use module_sdk_ledger::kinds::Contract;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Currencies, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind, Ref,
    RegisterRecord, TypedRow,
};

use crate::documents::finance_schedule::financial_contract;
use crate::domain::book_value::Carried;
use crate::model::SECTION;
use crate::model::at::At;
use crate::model::contract;
use crate::model::draft::number_or_zero;
use crate::queries::balances::debt;
use crate::queries::timeline::Timeline;
use crate::registers::{ACCRUAL, DEBT, DebtPart, DebtRecord, accrual_movement};
use crate::rules::notices::FinanceNotice;

module_sdk_ledger::document_kind!(
    /// «Введення залишків за фінансовими договорами».
    pub OpeningDoc = "finance.opening"
);
module_sdk_ledger::typed_document!(
    OpeningDoc => header = module_sdk_ledger::typed::NoFields, tables = OpeningTables, totals = OpeningTotals
);

/// Code of the document type.
pub const OPENING_DOC: &str = OpeningDoc::CODE;
const ROWS_LABEL: &str = "Договори";

fn opening_contract(f: FieldMeta) -> FieldMeta {
    financial_contract(f, "У договорі «{value}» не обрано вид фінансового договору")
}

/// A row: a contract taken over with its principal and the interest of the running period in
/// the currency of the contract (`currency_of` the contract of the row).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct OpeningRow {
    #[field(label = "Договір", meta = opening_contract)]
    pub contract: Ref<Contract>,
    #[field(
        label = "Залишок тіла (у валюті договору)",
        currency_of = Self::F.contract
    )]
    pub principal: CurAmount,
    #[field(label = "Нараховані несплачені відсотки", currency_of = Self::F.contract)]
    pub interest_accrued: Option<CurAmount>,
    /// The lender is an individual: 684 holds the interest to pay, and the interest of the period is
    /// accrued with the taxes (`queries::interest_tax`).
    #[field(
        label = "Утримано податків із цих відсотків",
        hint = "Позика від фізичної особи: ПДФО і військовий збір, утримані до переходу в програму. Нараховані несплачені відсотки — сума до виплати, без них",
        currency_of = Self::F.contract
    )]
    pub interest_withheld: Option<CurAmount>,
    #[field(
        label = "Дата останнього платежу",
        hint = "Від неї тягнеться поточний процентний період; порожньо — дата видачі"
    )]
    pub last_payment_date: Option<Date>,
}

/// The table parts of the document.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct OpeningTables {
    #[table(label = ROWS_LABEL)]
    pub contracts: Vec<OpeningRow>,
}

/// The totals (not shown under the form): the principal of the rows, a number of their
/// currencies.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct OpeningTotals {
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// Registers the document type with its invariants.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(OpeningDoc)
        .place(SECTION, 250)
        .typed::<OpeningDoc>()
        .invariants()
        // An opening is a manual entry: it is left out of the bricks of its section and granted by
        // `manual_entries`.
        .restricted();
    m.contribute::<module_sdk_ledger::access::Grants>(OPENING_TO_MANUAL_ENTRIES);
}

/// «Введення залишків за фінансовими договорами» goes into the core brick «Ручні операції й
/// введення залишків», with every action of the type.
const OPENING_TO_MANUAL_ENTRIES: module_sdk_ledger::access::Grant =
    module_sdk_ledger::access::Grant::into_brick(
        module_sdk_ledger::access::bricks::MANUAL_ENTRIES,
        &[module_sdk_ledger::access::Part::doc::<OpeningDoc>(
            module_sdk_ledger::access::Level::Work,
        )],
    );

/// The structural invariants of «Введення залишків за фінансовими договорами»
/// (`module_sdk_ledger::typed::DocInvariants`): a contract with financial terms that started before
/// the date, the date of the last payment, and principal and interest equal to those of the ledger.
/// The pipeline runs them on posting with the generic checks and reports all errors together
/// (1001).
impl DocInvariants for OpeningDoc {
    type Reading = DocDraft<OpeningDoc>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = OpeningRow::F;
        let table = OpeningTables::F.contracts;
        let date = doc.doc.date;
        for (i, r) in doc.tables.contracts.iter().enumerate() {
            let Some(id) = r.contract.map(|r| r.id()) else {
                continue;
            };
            let Some(c) = contract::load(ctx, &id)? else {
                errors.push(table.row_error(
                    i,
                    f.contract,
                    "оберіть договір з фінансовими умовами",
                ));
                continue;
            };
            if r.principal.is_some_and(|p| p.is_negative()) {
                errors.push(table.row_error(i, f.principal, "залишок тіла не може бути від'ємним"));
            }
            if r.interest_withheld.is_some_and(|p| p.is_negative()) {
                errors.push(table.row_error(
                    i,
                    f.interest_withheld,
                    "утримані податки не можуть бути від'ємними",
                ));
            }
            if let Some(d) = r.last_payment_date
                && d > date
            {
                errors.push(table.row_error(
                    i,
                    f.last_payment_date,
                    "дата останнього платежу пізніша за дату введення залишків",
                ));
            }
            if c.terms.start.is_some_and(|s| s > date) {
                errors.push(table.row_error(
                    i,
                    f.contract,
                    format!(
                        "договір {} починається пізніше за дату введення залишків",
                        c.title()
                    ),
                ));
            }
            // The amounts are those «Введення залишків» put on the accounts of the contract (the
            // register mirrors them), not a second balance.
            let at = At::new(MomentBound::end_of_day(date), Some(doc.doc.id));
            let principal = debt(ctx, &c, DebtPart::Principal, at)?.owed().amount();
            let overdue = debt(ctx, &c, DebtPart::Overdue, at)?.owed().amount();
            let interest = debt(ctx, &c, DebtPart::Interest, at)?.owed().amount();
            // The check reports the blank field itself.
            let given = number_or_zero(r.principal);
            if given != principal + overdue {
                errors.push(table.row_error(
                    i,
                    f.principal,
                    format!(
                        "залишок тіла за договором {} на рахунках кредиту — {}, а не {}: спершу введіть залишки на рахунках договору (50, 53, 60, 61) документом «Введення залишків»; цей документ передає лише дату останнього платежу й відсотки поточного періоду",
                        c.title(),
                        kernel::format_amount_ua(principal + overdue),
                        kernel::format_amount_ua(given)
                    ),
                ));
            }
            let given = number_or_zero(r.interest_accrued);
            if given != interest {
                errors.push(table.row_error(
                    i,
                    f.interest_accrued,
                    format!(
                        "нараховані відсотки за договором {} на рахунку 684 — {}, а не {}: спершу введіть залишок 684 за договором документом «Введення залишків»",
                        c.title(),
                        kernel::format_amount_ua(interest),
                        kernel::format_amount_ua(given)
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// The day the running interest of a contract taken over counts from.
fn interest_from(
    last_payment: Option<NaiveDate>,
    c: &contract::FinContract,
    opening: NaiveDate,
) -> NaiveDate {
    // saturate: no payment yet and no start of the contract: interest from the date of the opening
    last_payment.or(c.terms.start).unwrap_or(opening)
}

/// The warnings of the rows whose interest is less than the terms of the contract give from the last
/// payment to the balances: the closing does not accrue it ([`crate::queries::opening_day`]).
fn short_interest(ctx: &dyn PostingReads, doc: &Document) -> Result<Vec<Notice>> {
    let mut out = Vec::new();
    let rows = doc
        .table_draft_in(OpeningTables::F.contracts, &Currencies::of(ctx))
        .strict()?;
    for (i, r) in rows.iter().enumerate() {
        let Some(id) = r.contract.map(|r| r.id()) else {
            continue;
        };
        let Some(c) = contract::load(ctx, &id)?.filter(|c| c.bears_interest()) else {
            continue;
        };
        let at = At::new(MomentBound::end_of_day(doc.date), Some(doc.id));
        let mut tl = Timeline::load(ctx, &c, at)?;
        let from = interest_from(r.last_payment_date, &c, doc.date);
        tl.events = vec![(from, number_or_zero(r.principal))];
        // The day of the balances may be charged or not by the contract, so it is not claimed.
        let last = kernel::dates::prev_day(doc.date);
        let Some(period) = tl.period_of(doc.date) else {
            continue;
        };
        let due = tl.period_target(&c.terms, period, last);
        let given = number_or_zero(r.interest_accrued) + number_or_zero(r.interest_withheld);
        if given >= due {
            continue;
        }
        let text = format!(
            "за договором {} за {}–{} нараховано {} відсотків, а в залишках — {}. Відсотків до дати залишків закриття не донараховує: якщо їх не сплачено, додайте їх документом «Введення залишків», якщо сплачено — уточніть дату останнього платежу",
            c.title(),
            kernel::format_date_ua(period.start.max(from)),
            kernel::format_date_ua(last),
            kernel::format_amount_ua(due),
            kernel::format_amount_ua(given)
        );
        out.push(Notice::on(
            FinanceNotice::OpeningInterestShort,
            OpeningTables::F
                .contracts
                .row_error(i, OpeningRow::F.interest_accrued, text),
        ));
    }
    Ok(out)
}

impl DocumentType for OpeningDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            OPENING_DOC,
            "Введення залишків за фінансовими договорами",
            "Введення залишків за фінансовими договорами",
        )
        .total_labels(&[total_labels::TOTAL])
        .moves(&[DEBT, ACCRUAL])
        .number_prefix("ЗФ-")
        .tables_of::<OpeningTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        // Adds up the principals of the rows as plain numbers (each is in the currency of its
        // contract), which is how the document has stored the total.
        let total: Amount = doc
            .table_draft_in(OpeningTables::F.contracts, &Currencies::of(ctx))
            .value
            .iter()
            .map(|r| number_or_zero(r.principal))
            .sum();
        doc.totals = Row::new();
        doc.totals.write(OpeningTotals::F.total, total);
        Ok(())
    }

    /// Warns of the interest that the balances lack, when the document is posted.
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase == Phase::Commit && out.shows_warnings() {
            out.notices(short_interest(ctx, doc)?);
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let rows = doc
            .table_draft_in(OpeningTables::F.contracts, &Currencies::of(ctx.reads()))
            .strict()?;
        for r in rows {
            let Some(r_contract) = r.contract else {
                continue;
            };
            let Some(c) = contract::load(ctx, &r_contract.id())? else {
                continue;
            };
            let rate = c.rate_on(ctx, doc.date)?;
            let zero = c.cur(Amount::ZERO);
            // saturate: a blank principal in an opening row means nothing is owed
            let principal = r.principal.unwrap_or(zero);
            // saturate: a blank accrued interest in an opening row means nothing is accrued
            let interest = r.interest_accrued.unwrap_or(zero);
            // saturate: a blank field means no taxes were withheld from it
            let withheld = r.interest_withheld.unwrap_or(zero);
            let accrued = interest.checked_add(withheld)?;
            let from = interest_from(r.last_payment_date, &c, doc.date);
            if principal.is_positive() {
                // The principal that «Введення залишків» moved on the date of the balances counts
                // from the last payment: the same amount goes out on that date and comes in from
                // the day of the last payment.
                let at = At::new(MomentBound::end_of_day(doc.date), Some(doc.id));
                let opened = debt(ctx, &c, DebtPart::Principal, at)?;
                let book = if opened.owed() == principal {
                    opened.book()
                } else {
                    rate.convert(principal)?
                };
                let moved = Carried::new(principal, book);
                set.movement(crate::registers::debt_movement(
                    &c,
                    DebtPart::Principal,
                    -1,
                    moved,
                ));
                set.movement(
                    DebtRecord {
                        contract: c.r(),
                        part: DebtPart::Principal,
                        side: c.kind.side(),
                        amount: moved.book(),
                        cur_amount: moved.owed(),
                        from: Some(from),
                    }
                    .receipt(),
                );
            }
            if accrued.is_positive() {
                // The interest belongs to the period running on the date of the balances.
                let tl = Timeline::load(ctx, &c, At::new(ctx.at(), Some(doc.id)))?;
                // saturate: a date outside the periods of the schedule: the period starts at the last payment
                let start = tl.period_of(doc.date).map(|p| p.start).unwrap_or(from);
                set.movement(accrual_movement(&c, start, 1, Valued::at(accrued, &rate)?));
            }
        }
        Ok(set)
    }
}
