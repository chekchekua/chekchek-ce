//! «Інвентаризація каси» (`closing.cash_count`): the act in which the commission records the money
//! and the valuables found in a cash desk and compares the money with the books (Положення про
//! інвентаризацію № 879, розд. II п. 15, розд. III п. 6.1; Положення про ведення касових операцій,
//! постанова Правління НБУ від 29.12.2017 № 148, розд. IV п. 46).
//!
//! The act posts no entries: the surplus is received into the desk by «Прибутковий касовий ордер»
//! and the shortage is written off by «Видатковий касовий ордер», both entered «на підставі» the
//! act (`Cap::CashCount`), because the money of a desk moves only by a cash order.

pub mod print {
    pub mod cash_count_act;
}

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::cash::{CashRecord, Holder, HolderKind, HolderRef, main_holder};
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::{CurAmount, Qty};
use module_sdk_ledger::kinds::{CashDesk, Employee};
use module_sdk_ledger::meta::{PartyMeta, PartyRole};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::people::MVO_ON;
use module_sdk_ledger::ports::{CountKey, CountObject, CountRecord, CountSubject};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::stock::stock_moment;
use module_sdk_ledger::typed::{
    Currencies, DocDraft, DocFields, DocInvariants, DocTables, DocTotals, FieldSet, Kind, Ref,
    TypedRow,
};

use super::common::form_header_in;
use super::count_common::{CountOrder, Difference, in_hryvnias, posted_within};
use crate::domain::format::cur;
use crate::rules::notices::ClosingDocNotice;

module_sdk_ledger::document_kind!(
    /// «Інвентаризація каси».
    pub CashCount = "closing.cash_count"
);
module_sdk_ledger::typed_document!(
    CashCount => header = CashCountHeader, tables = CashCountTables, totals = CashCountTotals
);

/// Code of the document type.
pub const CASH_COUNT: &str = CashCount::CODE;

/// The person whose cash desk is counted. The condition is soft: a count is due when the person
/// changes (Положення № 879 розд. I п. 7), and the money of a dismissed cashier is still recorded
/// on them.
fn counted_person(f: FieldMeta) -> FieldMeta {
    f.party(PartyMeta::of(PartyRole::MATERIALLY_RESPONSIBLE).extra()).choice(
        MVO_ON
            .by_context(ChoiceContextKey::Date)
            .soft()
            .message("«{value}» не працює в організації на дату документа за трудовим договором чи гіг-контрактом: перевірте, чи каса справді обліковується за цією особою"),
    )
}

/// The header: the desk, its money on the books and in fact, and the order of the count.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CashCountHeader {
    #[field(key, label = "Каса")]
    pub cash_desk: Ref<CashDesk>,
    #[field(
        label = "Матеріально відповідальна особа",
        hint = "Порожньо — акт друкує касира з картки каси",
        meta = counted_person
    )]
    pub responsible: Option<Ref<Employee>>,
    #[field(flatten)]
    pub order: CountOrder,
    #[field(
        label = "Залишок за обліком",
        read_only,
        currency_of = Self::F.cash_desk,
        hint = "Залишок каси на час проведення інвентаризації, у валюті каси"
    )]
    pub book_balance: Option<CurAmount>,
    #[field(
        label = "Фактична наявність",
        currency_of = Self::F.cash_desk,
        hint = "Скільки грошей перерахувала комісія, у валюті каси. Каса порожня — 0"
    )]
    pub actual_amount: CurAmount,
    #[field(
        label = "Лишок",
        read_only,
        skip_on_tab,
        currency_of = Self::F.cash_desk,
        hint = "Рахується: фактична наявність більша за залишок за обліком"
    )]
    pub surplus: Option<CurAmount>,
    #[field(
        label = "Нестача",
        read_only,
        skip_on_tab,
        currency_of = Self::F.cash_desk,
        hint = "Рахується: фактична наявність менша за залишок за обліком"
    )]
    pub shortage: Option<CurAmount>,
    #[field(
        label = "Пояснення причин",
        hint = "Пояснення матеріально відповідальної особи про лишок чи нестачу"
    )]
    pub explanation: Option<String>,
}

/// A row of «Інші цінності»: a money document or a strict reporting form kept in the desk
/// (Положення № 879 розд. III п. 6.1: the name, the number, the series and the nominal value).
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ValuableRow {
    #[field(
        label = "Найменування",
        hint = "Марки, путівки, бланки суворої звітності"
    )]
    pub name: String,
    #[field(label = "Серія, номери")]
    pub series_number: Option<String>,
    #[field(label = "Кількість фактична")]
    pub actual_qty: Qty,
    #[field(label = "Номінальна вартість, грн")]
    pub nominal_amount: Option<Amount>,
}

/// The table parts of the act: the valuables other than money and the commission.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct CashCountTables {
    #[table(label = "Інші цінності в касі")]
    pub valuables: Vec<ValuableRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

/// The totals: what the count found, in hryvnias at the NBU rate of its date. Blank for a desk in a
/// currency without a rate.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct CashCountTotals {
    #[field(label = "Лишок, грн")]
    pub surplus_amount: Option<Amount>,
    #[field(label = "Нестача, грн")]
    pub shortage_amount: Option<Amount>,
}

/// The balance of a desk on the books at `at`, in its currency.
pub(crate) fn book_balance(
    ctx: &dyn BoundedReads,
    org: &Id,
    desk: &Holder,
    at: MomentBound,
) -> Result<CurAmount> {
    let key = RegKey::of(HolderKind::Cash.code()).eq(CashRecord::F.account.name(), desk.id);
    let row = ctx.key_balance_total(CashRecord::CODE, org, at, &key)?;
    let amount = row.amount(CashRecord::F.cur_amount.name())?;
    Ok(CurAmount::new(amount, desk.iso_currency()?))
}

/// The header read with the currency of its desk.
fn header(ctx: &dyn BoundedReads, doc: &Document) -> <CashCountHeader as FieldSet>::Draft {
    form_header_in::<CashCountHeader>(doc, &Currencies::of(ctx))
}

impl DocumentType for CashCount {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(CASH_COUNT, "Інвентаризація каси", "Інвентаризації каси")
            .number_prefix("ІК-")
            .totals_of::<CashCountTotals>()
            .header_of::<CashCountHeader>()
            .tables_of::<CashCountTables>()
            .capability(Cap::CashCount)
    }

    /// A new count is of the desk the cash orders begin with, until the accountant chooses another.
    fn new_draft(
        &self,
        ctx: &dyn InteractiveReads,
        doc: &mut Document,
        _based_on: Option<&Document>,
    ) -> Result<()> {
        if let Some(desk) = main_holder(ctx, HolderKind::Cash, &doc.org, doc.date, None)? {
            doc.header
                .write(CashCountHeader::F.cash_desk, Ref::new(desk));
        }
        Ok(())
    }

    /// The balance on the books, the surplus or the shortage and both in hryvnias.
    fn fill(&self, ctx: &dyn InteractiveReads, doc: &mut Document) -> Result<()> {
        let h = CashCountHeader::F;
        let t = CashCountTotals::F;
        let given = header(ctx, doc);
        for field in [h.book_balance, h.surplus, h.shortage] {
            doc.header.write_cur_opt(field, None);
        }
        for field in [t.surplus_amount, t.shortage_amount] {
            doc.totals.write_opt(field, None);
        }
        let Some(desk) = given.cash_desk else {
            return Ok(());
        };

        let desk = Holder::load(ctx, HolderKind::Cash, &doc.org, HolderRef::new(desk.id()))?;
        // Its own moment once the act is saved, the end of the day while it is new.
        let at = MomentBound::Before(stock_moment(doc));
        let book = book_balance(ctx, &doc.org, &desk, at)?;
        doc.header.write_cur(h.book_balance, book);
        let Some(actual) = given.actual_amount else {
            return Ok(());
        };

        let found = Difference::of(actual.amount(), book.amount());
        let sum = |a| CurAmount::new(a, book.currency());
        let date = doc.date;
        for (field, total, amount) in [
            (h.surplus, t.surplus_amount, sum(found.surplus)),
            (h.shortage, t.shortage_amount, sum(found.shortage)),
        ] {
            doc.header.write_cur(field, amount);
            doc.totals.write_opt(total, in_hryvnias(ctx, amount, date)?);
        }
        Ok(())
    }

    /// What to do with the difference ([`Phase::Edit`]).
    fn check(
        &self,
        ctx: &dyn BoundedReads,
        doc: &Document,
        phase: Phase,
        out: &mut DocChecks,
    ) -> Result<()> {
        match phase {
            Phase::Edit => {}
            Phase::Commit | Phase::Withdraw => return Ok(()),
        }
        let h = header(ctx, doc);
        let positive = |a: Option<CurAmount>| a.filter(|a| a.amount().is_positive());
        if let Some(surplus) = positive(h.surplus) {
            out.notice(
                Notice::new(
                    ClosingDocNotice::CashCountDifference,
                    format!(
                        "У касі лишок {}: оприбуткуйте його прибутковим касовим ордером на підставі цього акта — у дохід (Положення № 879, розд. IV п. 4; Положення НБУ № 148, п. 46)",
                        cur(surplus)
                    ),
                )
                .at(CashCountHeader::F.surplus.name()),
            );
        }
        if let Some(shortage) = positive(h.shortage) {
            out.notice(
                Notice::new(
                    ClosingDocNotice::CashCountDifference,
                    format!(
                        "У касі нестача {}: спишіть її видатковим касовим ордером на підставі цього акта; суму, яку відшкодовує винна особа, нарахуйте їй (Дт 375 Кт 716), а доки винних не встановлено — обліковуйте на позабалансовому рахунку 072",
                        cur(shortage)
                    ),
                )
                .at(CashCountHeader::F.shortage.name()),
            );
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The cash orders entered on the basis of the act move the money.
        Ok(MovementSet::new())
    }
}

impl DocInvariants for CashCount {
    type Reading = DocDraft<CashCount>;

    fn check_reads(
        doc: &Self::Reading,
        _ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            CashCountTables::F.commission,
            &doc.tables.commission,
            doc.header.responsible,
            errors,
        );
        if doc
            .header
            .actual_amount
            .is_some_and(|a| a.amount().is_negative())
        {
            errors.push(FieldError::new(
                CashCountHeader::F.actual_amount.name(),
                "Фактична наявність не може бути від'ємною",
            ));
        }
        let table = CashCountTables::F.valuables;
        for (i, row) in doc.tables.valuables.iter().enumerate() {
            if row.actual_qty.is_some_and(|q| !q.is_positive()) {
                errors.push(table.row_error(
                    i,
                    ValuableRow::F.actual_qty,
                    "кількість має бути більшою за нуль",
                ));
            }
        }
        Ok(())
    }
}

/// The desk as an object of the counts.
pub(crate) fn object(desk: Id) -> CountObject {
    CountObject {
        subject: CountSubject::Cash,
        key: CountKey::of(HolderKind::Cash.code(), desk),
        item: Some(desk),
    }
}

/// The posted counts of the desks dated `from..=to`.
pub(crate) fn counts(
    ctx: &dyn PostingReads,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<CountRecord>> {
    let t = CashCountTotals::F;
    let mut out = Vec::new();
    for doc in posted_within(ctx, org, CASH_COUNT, from, to)? {
        let Some(desk) = doc.header.read(CashCountHeader::F.cash_desk)? else {
            continue;
        };
        out.push(CountRecord {
            document: doc.id,
            date: doc.date,
            covers: vec![object(desk.id())],
            shortage: doc.totals.read(t.shortage_amount)?,
            surplus: doc.totals.read(t.surplus_amount)?,
            findings: None,
        });
    }
    Ok(out)
}

/// Registers the document type with its invariants and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(CashCount)
        .print(print::cash_count_act::CashCountAct)
        .typed::<CashCount>()
        .invariants();
}
