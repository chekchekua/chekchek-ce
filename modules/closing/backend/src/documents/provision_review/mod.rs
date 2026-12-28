//! «Перегляд забезпечень» (`closing.provision_review`): the estimate, on a balance date, of what the
//! provisions of the future expenses (472, 473, 474, 478) must be (НП(С)БО 11 п. 17: «залишок
//! забезпечення переглядається на кожну дату балансу та, у разі потреби, коригується»). It posts
//! nothing itself: the closing step `closing.provisions` of the month of its date accrues the month
//! and brings the balances to the amounts of the document. The provisions of the wages (471, 477)
//! are reviewed by their own count in the module of payroll.

pub mod print {
    pub mod provision_review_act;
}

use std::collections::BTreeMap;

use module_sdk_ledger::acc;
use module_sdk_ledger::meta::{ACCOUNT_PARAM, LEAF_PARAM};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTables, Kind, TypedRow,
};

use super::common::posted;

module_sdk_ledger::document_kind!(
    /// «Перегляд забезпечень».
    pub ProvisionReview = "closing.provision_review"
);
module_sdk_ledger::typed_document!(
    ProvisionReview => header = ReviewHeader, tables = ReviewTables
);

/// Document type code.
pub const PROVISION_REVIEW: &str = ProvisionReview::CODE;

/// The provisions the document reviews: those not of the wages.
pub(crate) const PROVISIONS: &[&str] = &[
    acc::PENSION_PROVISION.code(),
    acc::WARRANTY_PROVISION.code(),
    acc::OTHER_PROVISIONS.code(),
    acc::LAND_RESTORATION_PROVISION.code(),
];
/// The accounts of an increase: the operating expenses.
const EXPENSES: &[&str] = &[
    acc::ADMINISTRATIVE_EXPENSES.code(),
    acc::SELLING_EXPENSES.code(),
    acc::OTHER_OPERATING_EXPENSES.code(),
];

/// The header: the basis of the estimate.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReviewHeader {
    #[field(
        label = "Підстава",
        hint = "Наказ про інвентаризацію, розрахунок гарантійних витрат, висновок юриста"
    )]
    pub basis: Option<String>,
}

/// A row: a provision and the amount it must be on the date of the document.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct ReviewRow {
    #[field(label = "Рахунок забезпечення", meta = provision_account)]
    pub provision_account: Account,
    #[field(
        label = "Залишок на дату перегляду",
        read_only,
        hint = "Кредитове сальдо рахунку; нарахування за місяць закриття додасть саме"
    )]
    pub provision_balance: Option<Amount>,
    #[field(
        label = "Потрібна сума",
        hint = "Скільки ще очікується витрат за цим забезпеченням після дати перегляду; 0 — забезпечення більше не потрібне"
    )]
    pub required: Amount,
    #[field(
        label = "Рахунок витрат для збільшення",
        hint = "Якщо потрібно більше, ніж є; не заповнено — рахунок з облікової політики",
        meta = expense_account
    )]
    pub expense_account: Option<Account>,
    #[field(
        label = "Розрахунок",
        hint = "Як визначено потрібну суму: кількість проданого на гарантії, середня вартість ремонту"
    )]
    pub note: Option<String>,
}

fn leaf(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::value(LEAF_PARAM, json!(true))
            .message("рахунок {value} має субрахунки — оберіть субрахунок"),
    )
}

fn provision_account(f: FieldMeta) -> FieldMeta {
    leaf(f.choice(ChoiceParam::values(ACCOUNT_PARAM, PROVISIONS).message(
        "оберіть 472, 473, 474 або 478: забезпечення відпусток і матеріального заохочення (471, 477) переглядає зарплата",
    )))
}

fn expense_account(f: FieldMeta) -> FieldMeta {
    leaf(
        f.choice(
            ChoiceParam::values(ACCOUNT_PARAM, EXPENSES)
                .message("оберіть рахунок витрат 92, 93 або 94"),
        ),
    )
}

/// The table parts: the provisions and the commission that estimates them.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct ReviewTables {
    #[table(label = "Забезпечення")]
    pub provisions: Vec<ReviewRow>,
    #[table(label = module_sdk_ledger::people::COMMISSION_LABEL)]
    pub commission: Vec<module_sdk_ledger::people::CommissionMember>,
}

impl DocumentType for ProvisionReview {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            PROVISION_REVIEW,
            "Перегляд забезпечень",
            "Перегляди забезпечень",
        )
        .number_prefix("ПЗ-")
        .header_of::<ReviewHeader>()
        .tables_of::<ReviewTables>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let at = MomentBound::end_of_day(doc.date);
        let org = doc.org;
        let table = ReviewTables::F.provisions;
        let rows = doc.table_draft(table).strict()?;
        for (row, r) in doc.rows_mut(table.name()).iter_mut().zip(&rows) {
            let Some(account) = r.provision_account.as_ref() else {
                continue;
            };
            if ctx.account(account.code())?.is_none() {
                continue;
            }
            let net: Amount = ctx
                .account_balance_by_folds(&org, &AccountQuery::new(account.code()), at)?
                .iter()
                .map(|b| b.net())
                .sum();
            row.write(ReviewRow::F.provision_balance, -net);
        }
        Ok(())
    }

    fn post(&self, _ctx: &PostingCtx<'_>, _doc: &Document) -> Result<MovementSet> {
        // The document is the basis of the closing step; it posts nothing by itself.
        Ok(MovementSet::new())
    }
}

/// A provision of a posted document and what it must be.
#[derive(Debug, Clone, PartialEq)]
pub struct Reviewed {
    pub account: Account,
    pub required: Amount,
    pub expense_account: Option<Account>,
}

impl Reviewed {
    /// The rows of a posted document.
    pub fn of(doc: &Document) -> Result<Vec<Reviewed>> {
        Ok(doc
            .table(ReviewTables::F.provisions)?
            .into_iter()
            .map(|r| Reviewed {
                account: r.provision_account,
                required: r.required,
                expense_account: r.expense_account,
            })
            .collect())
    }
}

/// The provisions that the documents dated within `from..=to` name, each with its latest document.
pub fn reviewed_within(
    ctx: &ReadCtx<'_>,
    org: &Id,
    from: Date,
    to: Date,
) -> Result<Vec<(Reviewed, Document)>> {
    let mut out: Vec<(Reviewed, Document)> = Vec::new();
    for doc in posted(ctx, org, PROVISION_REVIEW, to)? {
        if doc.date < from {
            break;
        }
        for r in Reviewed::of(&doc)? {
            if out.iter().all(|(known, _)| known.account != r.account) {
                out.push((r, doc.clone()));
            }
        }
    }
    out.sort_by(|(a, _), (b, _)| a.account.code().cmp(b.account.code()));
    Ok(out)
}

/// Every provision once, with an amount that is not negative.
impl DocInvariants for ProvisionReview {
    type Reading = DocDraft<ProvisionReview>;

    fn check_reads(
        doc: &Self::Reading,
        _ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        module_sdk_ledger::people::check_commission(
            ReviewTables::F.commission,
            &doc.tables.commission,
            // The document has no materially responsible person.
            None,
            errors,
        );
        let table = ReviewTables::F.provisions;
        let rows = &doc.tables.provisions;
        if rows.is_empty() {
            errors.push(FieldError::new(
                table.name(),
                "Додайте хоча б одне забезпечення",
            ));
        }

        let f = ReviewRow::F;
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, row) in rows.iter().enumerate() {
            if row.required.is_some_and(Amount::is_negative) {
                errors.push(table.row_error(i, f.required, "потрібна сума не може бути від'ємною"));
            }
            let Some(account) = row.provision_account.as_ref() else {
                continue;
            };
            if let Some(first) = seen.get(account.code()) {
                errors.push(table.row_error(
                    i,
                    f.provision_account,
                    format!(
                        "забезпечення {} уже вказано в рядку {}",
                        account.code(),
                        first + 1
                    ),
                ));
            } else {
                seen.insert(account.code(), i);
            }
        }
        Ok(())
    }
}

/// Registers the document type with its invariants and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(ProvisionReview)
        .print(print::provision_review_act::ProvisionReviewAct)
        .typed::<ProvisionReview>()
        .invariants();
}
