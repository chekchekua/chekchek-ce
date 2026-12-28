//! Document `payroll.staff_insurance` («Страхування працівників»): a payment under a contract of
//! voluntary medical insurance of the staff, divided by the insured persons.
//!
//! * The premium: Дт 39 (or an expense account) Кт 654 with the insurer. The payment itself is a
//!   document of the bank, Дт 654 Кт 311. A premium paid for months ahead is written off from 39 by
//!   the schedule of its object of the distribution in time (НП(С)БО 16 п. 7, 8).
//! * The document has the date of the payment, because the premium is the income of the persons in
//!   the month it is paid (ПКУ пп. 164.2.16: «сума страхових платежів … сплачена»; пп. 164.1.2).
//! * The shares of the persons are their income ([`premium`]): the payroll of the month takes the
//!   share of an employee, the act of the month the share of a contractor. The part within the
//!   limit is not taxed, the rest is a non-cash income. No ЄСВ: the premium is not a wage
//!   (Інструкція № 5 п. 3.5).

pub mod premium;
pub mod print {
    pub mod insured_register;
}

use std::collections::BTreeSet;

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::CostAddress;
use module_sdk_ledger::deferrals::Deferral;
use module_sdk_ledger::kernel::format_amount_ua;
use module_sdk_ledger::kinds::{Counterparty, Division, Employee as EmployeeKind, ExpenseItem};
use module_sdk_ledger::meta::{
    ACCOUNT_PARAM, LEAF_PARAM, address_default, address_part_name, total_labels,
};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTables, DocTotals, Kind as _, Ref, TableId,
    TypedRow as _,
};

use crate::hr::paid_in_month;
use crate::payroll::documents::posting::SubValues;
use crate::payroll::domain::rules::split_by_weights;

module_sdk_ledger::document_kind!(
    /// «Страхування працівників».
    pub StaffInsurance = "payroll.staff_insurance"
);
module_sdk_ledger::typed_document!(
    StaffInsurance => header = StaffInsuranceHeader, tables = StaffInsuranceTables, totals = StaffInsuranceTotals
);

/// The accounts the premium goes to.
const PREMIUM_ACCOUNTS: &[&str] = &[
    acc::PREPAID_EXPENSES.code(),
    acc::OVERHEADS.code(),
    acc::ADMINISTRATIVE_EXPENSES.code(),
    acc::SELLING_EXPENSES.code(),
];

/// «Рахунок витрат» of the premium.
fn premium_address(f: FieldMeta) -> FieldMeta {
    const MESSAGE: &str =
        "Рахунок «{value}» не підходить: оберіть 39, 91, 92 або 93 (рахунок без субрахунків)";
    f.address_account(|a| {
        a.hint("39 — платіж за кілька місяців; 91, 92 або 93 — платіж за один місяць")
            .choice(ChoiceParam::values(ACCOUNT_PARAM, PREMIUM_ACCOUNTS).message(MESSAGE))
            .choice(ChoiceParam::value(LEAF_PARAM, json!(true)).message(MESSAGE))
    })
    .address_part::<ExpenseItem>("Стаття витрат", |p| p.required())
    .address_part::<Division>("Підрозділ", |p| p.hint("Лише для рахунку 91"))
    .address_part::<Deferral>("Об'єкт розподілу в часі", |p| {
        p.hint("Для рахунка 39: картка з місяцем початку, строком і рахунком списання. За нею закриття місяця списує витрати")
    })
    .no_cost_object()
}

/// The header: the contract with the insurer and the premium.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct StaffInsuranceHeader {
    #[field(
        label = "Страховик",
        party(role = crate::model::roles::INSURER, settles),
        hint = "Страхова компанія: розрахунки з нею — на рахунку 654"
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(
        label = "Договір страхування",
        hint = "Номер і дата договору добровільного медичного страхування"
    )]
    pub policy: String,
    #[field(label = "Страхування з")]
    pub period_from: Date,
    #[field(label = "Страхування по")]
    pub period_to: Date,
    #[field(
        label = "Сума платежу",
        hint = "Страховий платіж, сплачений за всіх застрахованих. Дата документа — дата сплати: у цьому місяці платіж є доходом працівників (пп. 164.2.16 ПКУ)"
    )]
    pub amount: Amount,
    #[field(
        label = "Рахунок витрат",
        default_value(address_default(acc::PREPAID_EXPENSES.code())),
        meta = premium_address
    )]
    pub expense: CostAddress,
}

/// An insured person.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct InsuredLine {
    #[field(
        label = "Працівник",
        party(role = EMPLOYEE),
        choice(paid_in_month()),
        hint = "Працівник або гіг-спеціаліст. Платіж за члена сім'ї чи іншу особу сюди не вносьте: межа 30 % на нього не діє"
    )]
    pub employee: Ref<EmployeeKind>,
    #[field(
        label = "Платіж за особу",
        hint = "Частка особи за списком страховика. Якщо не заповнено в жодному рядку, програма ділить суму платежу порівну"
    )]
    pub amount: Amount,
}

/// The table part.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct StaffInsuranceTables {
    #[table(label = "Застраховані особи")]
    pub insured: Vec<InsuredLine>,
}

/// The totals: the sum of the rows.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct StaffInsuranceTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

/// The insured persons.
pub const INSURED: TableId<InsuredLine, StaffInsuranceTables> = StaffInsuranceTables::F.insured;

/// «Страхування працівників».
pub struct StaffInsuranceType;

impl DocumentType for StaffInsuranceType {
    fn meta(&self) -> DocumentTypeMeta {
        let f = StaffInsuranceHeader::F;
        DocumentTypeMeta::of(
            StaffInsurance::CODE,
            "Страхування працівників",
            "Страхування працівників",
        )
        .keywords(&[
            "ДМС",
            "медичне страхування",
            "страховий платіж",
            "застраховані працівники",
        ])
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("СТР-")
        .writes_entries()
        .printable()
        .header_of::<StaffInsuranceHeader>()
        .facet("Строки", &[f.period_from.name(), f.period_to.name()])
        .facet("Облік", &[f.expense.name()])
        .tables_of::<StaffInsuranceTables>()
    }

    fn fill(
        &self,
        _ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        divide_equally(doc)?;

        let mut total = Amount::ZERO;
        for row in doc.rows(INSURED.name()) {
            total += row.read_or_default(InsuredLine::F.amount)?;
        }
        doc.totals.write(StaffInsuranceTotals::F.total, total);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let f = StaffInsuranceHeader::F;
        let chart = ctx.chart()?;
        let expense = doc.header.read_req(f.expense)?;
        let insurer = SubValues {
            counterparty: Some(doc.header.read_req(f.counterparty)?.id()),
            ..Default::default()
        };

        let mut set = MovementSet::new();
        set.entry(
            GlEntry::between(
                expense.account,
                acc::INDIVIDUAL_INSURANCE.account(),
                doc.header.read_req(f.amount)?,
            )
            .dr_analytics(&chart, &expense.analytics)
            .cr_analytics(&chart, &insurer.analytics()?)
            .content(format!(
                "Страхування працівників, договір {}",
                doc.header.read_req(f.policy)?
            )),
        );
        Ok(set)
    }
}

/// Divides the premium equally while no row has a share: the last row takes the rest of the
/// rounding.
fn divide_equally(doc: &mut Document) -> Result<()> {
    let share = InsuredLine::F.amount;
    let typed = doc.rows(INSURED.name()).iter().any(|r| !r.blank_at(share));
    let premium = doc.header.read(StaffInsuranceHeader::F.amount)?;
    let Some(premium) = premium.filter(|p| p.is_positive() && !typed) else {
        return Ok(());
    };

    let rows = doc.rows_mut(INSURED.name());
    let weights = vec![Amount::from_int(1); rows.len()];
    let shares = split_by_weights(premium, &weights);
    for (row, amount) in rows.iter_mut().zip(shares) {
        row.write(share, amount);
    }
    Ok(())
}

/// The invariants: a sum above zero equal to the shares, each person once and of the organization,
/// the object of the distribution in time for the account 39.
impl DocInvariants for StaffInsurance {
    type Reading = DocDraft<StaffInsurance>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let (f, h) = (StaffInsuranceHeader::F, &doc.header);
        if !h.amount.is_some_and(Amount::is_positive) {
            errors.push(f.amount.error("Сума платежу має бути більшою за нуль"));
        }
        if h.period_from
            .zip(h.period_to)
            .is_some_and(|(from, to)| to < from)
        {
            errors.push(
                f.period_to
                    .error("Строк страхування закінчується раніше, ніж починається"),
            );
        }
        if h.expense.as_ref().is_some_and(without_schedule) {
            let part = address_part_name(Deferral::CODE);
            errors.push(FieldError::new(
                format!("{}.{part}", f.expense.name()),
                "Оберіть об'єкт розподілу в часі: за його графіком закриття місяця спише витрати з рахунка 39",
            ));
        }
        check_insured(doc, ctx, errors)
    }
}

/// Whether the premium goes to 39 without the object that writes it off.
fn without_schedule(expense: &CostAddress) -> bool {
    let deferred = expense
        .account
        .code()
        .starts_with(acc::PREPAID_EXPENSES.code());
    deferred && expense.analytics.get(Deferral::CODE).is_none()
}

/// The rows: a person of the organization once, a share above zero, the shares make the premium.
fn check_insured(
    doc: &DocDraft<StaffInsurance>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = InsuredLine::F;
    let rows = &doc.tables.insured;
    if rows.is_empty() {
        errors.push(FieldError::new(
            INSURED.name(),
            "Додайте застрахованих осіб: за ними програма рахує дохід і податки",
        ));
        return Ok(());
    }

    let mut named = BTreeSet::new();
    let mut total = Amount::ZERO;
    for (i, row) in rows.iter().enumerate() {
        match row.amount.filter(|a| a.is_positive()) {
            Some(share) => total += share,
            None => {
                errors.push(INSURED.row_error(
                    i,
                    f.amount,
                    "платіж за особу має бути більшим за нуль",
                ));
            }
        }
        let Some(person) = row.employee else {
            continue;
        };
        let card = ctx.catalog_item_of(EmployeeKind::CODE, &person.id())?;
        if card.org != Some(doc.doc.org) {
            errors.push(INSURED.row_error(
                i,
                f.employee,
                format!("працівник «{}» належить іншій організації", card.name),
            ));
        }
        if !named.insert(person.id()) {
            errors.push(INSURED.row_error(
                i,
                f.employee,
                format!(
                    "«{}» уже є в списку: зведіть платіж в один рядок",
                    card.name
                ),
            ));
        }
    }

    if let Some(premium) = doc.header.amount.filter(|p| *p != total) {
        errors.push(FieldError::new(
            INSURED.name(),
            format!(
                "Платежі за осіб разом {} грн, а сума платежу {} грн: виправте рядки або суму",
                format_amount_ua(total),
                format_amount_ua(premium)
            ),
        ));
    }
    Ok(())
}

/// Registers the document type and its print form.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(StaffInsuranceType)
        .place("payroll", 66)
        .print(print::insured_register::InsuredRegister)
        .typed::<StaffInsurance>()
        .invariants();
}
