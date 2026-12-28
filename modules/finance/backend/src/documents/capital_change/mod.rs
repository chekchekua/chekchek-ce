//! «Зміна статутного капіталу» (`finance.capital_change`): the registered capital by participant
//! follows the state register, so the document has the date of the **state registration** of the
//! change, not of the decision (Інструкція № 291, субрахунок 401: «сальдо … повинно відповідати
//! розміру статутного капіталу, який зафіксовано в установчих документах»).
//!
//! **Entries** by participant ([`CapitalChange::accounts`]) with the line of form № 4:
//! * the registration of the capital the participants still owe: Дт 46 Кт 401 (4240);
//! * the registration of contributions already made: Дт 404 Кт 401 (Закон № 2275-VIII ст. 18);
//! * an increase from the profit: Дт 443 Кт 401 (4205; ст. 17);
//! * a decrease by the part not paid: Дт 401 Кт 46 (4290; ст. 15 ч. 2);
//! * a decrease paid back to the participants: Дт 401 Кт 672 (4275; ст. 19);
//! * a decrease that covers the losses: Дт 401 Кт 442 (4290).

pub mod print {
    pub mod capital_change_note;
}

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::core_catalogs::CounterpartyKind;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kinds::Counterparty;
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldEnum, FieldSet, Kind, Ref,
    TypedRow,
};

use crate::model::draft::{before, header_of, rows_of};
use crate::queries::capital::{self, movement};
use crate::rules::notices::FinanceNotice;

module_sdk_ledger::document_kind!(
    /// «Зміна статутного капіталу».
    pub CapitalChangeDoc = "finance.capital_change"
);
module_sdk_ledger::typed_document!(
    CapitalChangeDoc => header = ChangeHeader, tables = ChangeTables, totals = ChangeTotals
);

/// What changes the registered capital.
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapitalChange {
    #[value(
        code = "REGISTRATION",
        label = "Реєстрація капіталу: учасники ще мають внести вклади"
    )]
    Registration,
    #[value(
        code = "CONTRIBUTED",
        label = "Збільшення додатковими вкладами, які вже внесено"
    )]
    Contributed,
    #[value(code = "FROM_PROFIT", label = "Збільшення за рахунок прибутку")]
    FromProfit,
    #[value(code = "UNPAID", label = "Зменшення на невнесену частину")]
    Unpaid,
    #[value(code = "PAID_BACK", label = "Зменшення з виплатою учасникам")]
    PaidBack,
    #[value(code = "LOSSES", label = "Зменшення для покриття збитків")]
    Losses,
}

impl CapitalChange {
    /// The entry: debit and credit.
    pub fn accounts(self) -> (&'static str, &'static str) {
        match self {
            CapitalChange::Registration => (capital::UNPAID, capital::CAPITAL),
            CapitalChange::Contributed => (capital::UNREGISTERED, capital::CAPITAL),
            CapitalChange::FromProfit => (acc::PROFIT_USED.code(), capital::CAPITAL),
            CapitalChange::Unpaid => (capital::CAPITAL, capital::UNPAID),
            CapitalChange::PaidBack => (capital::CAPITAL, capital::PAYABLE),
            CapitalChange::Losses => (capital::CAPITAL, acc::UNCOVERED_LOSSES.code()),
        }
    }

    /// The movement of equity (the line of form № 4).
    pub fn movement(self) -> &'static str {
        match self {
            CapitalChange::Registration | CapitalChange::Contributed => movement::CONTRIBUTIONS,
            CapitalChange::FromProfit => movement::FROM_PROFIT,
            CapitalChange::PaidBack => movement::WITHDRAWAL,
            CapitalChange::Unpaid | CapitalChange::Losses => movement::OTHER,
        }
    }

    /// Whether the capital grows.
    pub fn grows(self) -> bool {
        match self {
            CapitalChange::Registration
            | CapitalChange::Contributed
            | CapitalChange::FromProfit => true,
            CapitalChange::Unpaid | CapitalChange::PaidBack | CapitalChange::Losses => false,
        }
    }

    /// The accounts the participant must have the amount on, with the sign of the balance (1: debit)
    /// and what it is.
    fn covered_by(self) -> &'static [(&'static str, bool, &'static str)] {
        const CAPITAL: (&str, bool, &str) = (capital::CAPITAL, false, "зареєстрований капітал");
        match self {
            CapitalChange::Registration | CapitalChange::FromProfit => &[],
            CapitalChange::Contributed => &[(
                capital::UNREGISTERED,
                false,
                "внески до незареєстрованого капіталу",
            )],
            CapitalChange::Unpaid => &[CAPITAL, (capital::UNPAID, true, "невнесена частина")],
            CapitalChange::PaidBack | CapitalChange::Losses => &[CAPITAL],
        }
    }
}

const PARTICIPANTS_LABEL: &str = "Учасники";

/// The header of «Зміна статутного капіталу».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ChangeHeader {
    #[field(
        label = "Вид операції",
        hint = "Дата документа — день державної реєстрації змін: сальдо рахунку 401 має дорівнювати капіталу в реєстрі"
    )]
    pub operation: CapitalChange,
    #[field(
        label = "Рішення учасників",
        hint = "Протокол загальних зборів (рішення єдиного учасника): номер і дата, наприклад «Протокол № 1 від 25.09.2026»"
    )]
    pub decision: String,
}

/// A row of «Учасники».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ChangeRow {
    #[field(label = "Учасник", party(role = PARTICIPANT, settles))]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Сума",
        hint = "На скільки змінюється номінальна вартість частки учасника"
    )]
    pub amount: Amount,
}

/// The table parts of the document.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ChangeTables {
    #[table(label = PARTICIPANTS_LABEL)]
    pub participants: Vec<ChangeRow>,
}

/// The totals under the form.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct ChangeTotals {
    #[field(label = "Усього")]
    pub total: Option<Amount>,
}

/// Registers the document type and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(CapitalChangeDoc)
        .print(print::capital_change_note::CapitalChangeNote)
        .typed::<CapitalChangeDoc>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<CapitalChangeDoc>(),
        Placement::new("closing", "documents", 46).visible(Visibility::legal_entity()),
    ));
}

/// The structural invariants: participants listed once with an amount, a stake paid back only to a
/// resident, and a decrease within what the participant has in the books.
impl DocInvariants for CapitalChangeDoc {
    type Reading = DocDraft<CapitalChangeDoc>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let table = ChangeTables::F.participants;
        let f = ChangeRow::F;
        if doc.tables.participants.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте учасників, частки яких змінюються",
            ));
        }

        let at = before(&doc.doc);
        let mut seen = BTreeSet::new();
        for (i, row) in doc.tables.participants.iter().enumerate() {
            let amount = row.amount.filter(|a| a.is_positive());
            if amount.is_none() {
                errors.push(table.row_error(i, f.amount, "сума має бути більшою за нуль"));
            }
            let Some(participant) = row.counterparty else {
                continue;
            };
            if !seen.insert(participant.id()) {
                errors.push(table.row_error(
                    i,
                    f.counterparty,
                    "учасника вже вказано в іншому рядку",
                ));
            }

            let (Some(amount), Some(operation)) = (amount, doc.header.operation) else {
                continue;
            };
            if operation == CapitalChange::PaidBack
                && capital::kind_of(ctx, &participant.id())? == Some(CounterpartyKind::Nonresident)
            {
                errors.push(table.row_error(i, f.counterparty, super::common::NONRESIDENT_STAKE));
            }
            for (account, debit, what) in operation.covered_by() {
                let net = capital::of_participant(ctx, &doc.doc.org, account, participant, at)?;
                let has = if *debit { net } else { -net };
                if has < amount {
                    errors.push(table.row_error(
                        i,
                        f.amount,
                        format!(
                            "за учасником на рахунку {account} ({what}) — {}, менше за суму рядка",
                            kernel::format_amount_ua(has)
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl DocumentType for CapitalChangeDoc {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            CapitalChangeDoc::CODE,
            "Зміна статутного капіталу",
            "Зміни статутного капіталу",
        )
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("ЗСК-")
        .writes_entries()
        .lines_total(
            ChangeTotals::F.total.name(),
            ChangeTables::F.participants.name(),
            ChangeRow::F.amount.name(),
        )
        .totals_of::<ChangeTotals>()
        .header_of::<ChangeHeader>()
        .tables_of::<ChangeTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let rows = rows_of(doc, ChangeTables::F.participants);
        doc.totals = Row::new();
        doc.totals.write(
            ChangeTotals::F.total,
            rows.iter().filter_map(|r| r.amount).sum::<Amount>(),
        );
        Ok(())
    }

    /// Warns when the capital grows while a contribution to it is still owed (Закон № 2275-VIII ст.
    /// 16 ч. 1).
    fn check_books(
        &self,
        ctx: &dyn PostingReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        if phase != Phase::Commit || !out.shows_warnings() {
            return Ok(());
        }
        let h = header_of::<ChangeHeader>(&doc.header);
        if !h.operation.is_some_and(CapitalChange::grows) {
            return Ok(());
        }
        let at = before(doc);
        let owed = -capital::credit_of(ctx, &doc.org, capital::UNPAID, at)?;
        if owed.is_positive()
            && capital::credit_of(ctx, &doc.org, capital::CAPITAL, at)?.is_positive()
        {
            out.notice(
                Notice::new(
                    FinanceNotice::CapitalGrowsUnpaid,
                    format!(
                        "Учасники ще не внесли {} до статутного капіталу (рахунок 46): збільшувати його можна лише після внесення всіх вкладів (Закон № 2275-VIII ст. 16 ч. 1)",
                        kernel::format_amount_ua(owed)
                    ),
                )
                .at(ChangeHeader::F.operation.name()),
            );
        }
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let h = ChangeHeader::read(&doc.header)?;
        let names = ctx.names();
        for row in doc.table(ChangeTables::F.participants)? {
            let participant = row.counterparty.id();
            set.entry(capital::entry(
                ctx,
                h.operation.accounts(),
                row.amount,
                participant,
                h.operation.movement(),
                format!(
                    "{}: {} ({})",
                    h.operation.label(),
                    names.get(&participant.to_string()),
                    h.decision
                ),
            )?);
        }
        Ok(set)
    }
}
