//! «Капіталізація фінансових витрат» (`finance.interest_capitalization`): the interest of a loan taken
//! for a qualifying asset goes into the cost of the asset, Дт 151 (152, 153, 154) Кт 951 / 952
//! (НП(С)БО 31 п. 6; Інструкція № 291, рахунок 95: the credit side).
//!
//! The document accrues the interest up to the end of its days, as a payment does, so the cost is
//! complete before «Введення в експлуатацію» moves it: the closing of the month accrues only the rest.
//! The accountant gives the days, because the program does not know them: the start (all three
//! conditions of п. 10), the breaks (п. 11, a document for each part of the month) and the end, the day
//! before the commissioning (п. 13).
//!
//! All the interest of a loan taken for the asset is capitalized (п. 6), less the income from the
//! temporary investment of its money; the share of the money spent is the rule of п. 7 for the loans
//! taken for no asset, which the program does not compute. A micro and a small enterprise never
//! capitalize (п. 4).

pub mod print {
    pub mod interest_capitalization_note;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::analytics::resolve;
use module_sdk_ledger::app::{ItemRef, Menu};
use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::core_catalogs::EnterpriseCategory;
use module_sdk_ledger::kernel;
use module_sdk_ledger::kernel::Year;
use module_sdk_ledger::kinds::{Contract, ExpenseItem};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    Account, DocDraft, DocFields, DocInvariants, DocTotals, FieldSet, Kind, Ref, TypedRow,
};
use module_sdk_ledger::year_frame::category;

use super::common::lease as contract_of;
use crate::extensions::contract::ContractTerms;
use crate::model::accounts::accrual_accounts;
use crate::model::at::At;
use crate::model::contract::FinContract;
use crate::model::draft::{before, header_of, or_zero};
use crate::model::fin_kind::FinKind;
use crate::queries::interest_periods::InterestPeriods;
use crate::queries::timeline::Timeline;
use crate::queries::{accrual, interest_tax};
use crate::registers::{ACCRUAL, DEBT};

module_sdk_ledger::document_kind!(
    /// «Капіталізація фінансових витрат».
    pub InterestCapitalization = "finance.interest_capitalization"
);
module_sdk_ledger::typed_document!(
    InterestCapitalization => header = CapitalizationHeader, totals = CapitalizationTotals
);

/// The accounts of capital investments a qualifying asset is collected on.
const CAPITAL_ACCOUNTS: [&str; 4] = [
    acc::CAPITAL_CONSTRUCTION.code(),
    acc::FIXED_ASSET_ACQUISITION.code(),
    acc::OTHER_TANGIBLE_ASSET_ACQUISITION.code(),
    acc::INTANGIBLE_ASSET_ACQUISITION.code(),
];

/// The field «Договір позики»: a loan received.
fn loan_contract(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(
            ContractTerms::F.fin_kind.name(),
            &[FinKind::LoanReceived.code()],
        )
        .message("Договір «{value}» — не отриманий кредит чи позика: капіталізують відсотки за отриманою позикою"),
    )
}

/// The header of «Капіталізація фінансових витрат».
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct CapitalizationHeader {
    #[field(
        label = "Договір",
        meta = loan_contract,
        hint = "Позика, яку взято саме на створення цього об'єкта (НП(С)БО 31 п. 6)"
    )]
    pub contract: Ref<Contract>,
    #[field(
        label = "Кваліфікаційний актив",
        hint = "Об'єкт, створення якого обов'язково потребує суттєвого часу (НП(С)БО 31 п. 3); критерій установлює підприємство"
    )]
    pub qualifying_asset: Ref<FixedAsset>,
    #[field(
        label = "З",
        hint = "Перший день капіталізації: не раніше дня, коли є і витрати на об'єкт, і відсотки, і роботи зі створення (НП(С)БО 31 п. 10)"
    )]
    pub date_from: Date,
    #[field(
        label = "По",
        hint = "Останній день місяця або день перед введенням в експлуатацію: день введення не капіталізується. На час зупинки робіт капіталізацію призупиняють (НП(С)БО 31 п. 11) — введіть документ на кожну частину місяця"
    )]
    pub date_to: Date,
    #[field(
        label = "Відсотки",
        read_only,
        hint = "За договором, у межах указаних днів"
    )]
    pub interest: Option<Amount>,
    #[field(
        label = "Дохід від розміщення позики",
        hint = "Дохід від тимчасового інвестування невитрачених коштів позики зменшує суму капіталізації (НП(С)БО 31 п. 6)"
    )]
    pub investment_income: Option<Amount>,
    #[field(
        label = "До вартості об'єкта",
        read_only,
        hint = "Відсотки за ці дні без доходу від розміщення позики: сума проводки Дт 15 Кт 95"
    )]
    pub capitalized: Option<Amount>,
}

/// The totals (not shown under the form).
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct CapitalizationTotals {
    #[field(no_meta)]
    pub total: Option<Amount>,
}

/// Registers the document type and its print form.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    m.document(InterestCapitalization)
        .print(print::interest_capitalization_note::InterestCapitalizationNote)
        .typed::<InterestCapitalization>()
        .invariants();
    m.menu(Menu::place(
        ItemRef::of::<InterestCapitalization>(),
        Placement::new("closing", "documents", 49).visible(Visibility::legal_entity()),
    ));
}

/// The interest of the contract over the days `[from, to]`.
fn interest_of(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    c: &FinContract,
    (from, to): (Date, Date),
    at: At,
) -> Result<Amount> {
    if from > to {
        return Ok(Amount::ZERO);
    }
    let tl = Timeline::load(ctx, c, at)?;
    Ok(InterestPeriods::of(&tl, &c.terms)
        .parts(from, to)
        .iter()
        .map(|p| p.amount)
        .sum())
}

/// The posted documents of the contract that already capitalized a day of `[from, to]`.
fn overlapping(
    ctx: &dyn PostingReads,
    doc: &Document,
    contract: Id,
    (from, to): (Date, Date),
) -> Result<Option<Document>> {
    let filter = DocFilter {
        org: Some(doc.org),
        types: Some(vec![InterestCapitalization::CODE.to_string()]),
        status: Some(DocStatus::Posted),
        include_deleted: Some(false),
        ..Default::default()
    };
    for other in ctx.all_documents(&filter)? {
        if other.id == doc.id {
            continue;
        }
        let h = CapitalizationHeader::read(&other.header)?;
        if h.contract.id() == contract && h.date_from <= to && h.date_to >= from {
            return Ok(Some(other));
        }
    }
    Ok(None)
}

/// The account of capital investments that holds the cost of `asset`.
fn capital_account(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    org: &Id,
    asset: Ref<FixedAsset>,
    at: MomentBound,
) -> Result<Option<&'static str>> {
    for account in CAPITAL_ACCOUNTS {
        let net = ctx.account_net_of(org, &SubcontoKey::new(account, asset.id()), at)?;
        if net.is_positive() {
            return Ok(Some(account));
        }
    }
    Ok(None)
}

impl DocInvariants for InterestCapitalization {
    type Reading = DocDraft<InterestCapitalization>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        doc.strict_problems()?;
        let f = CapitalizationHeader::F;
        let h = &doc.header;
        let org = doc.doc.org;
        let year = Year::of(doc.doc.date);
        let enterprise = category::of_year(ctx, &org, year)?;
        if enterprise.micro() || enterprise.category() == Some(EnterpriseCategory::Small) {
            errors.push(FieldError::new(
                f.qualifying_asset.name(),
                "Мікропідприємства, малі підприємства і непідприємницькі товариства фінансових витрат не капіталізують: відсотки — витрати періоду (НП(С)БО 31 п. 4)",
            ));
        }
        if h.investment_income.is_some_and(Amount::is_negative) {
            errors.push(FieldError::new(
                f.investment_income.name(),
                "Дохід не може бути від'ємним",
            ));
        }

        check_days(doc, ctx, errors)?;
        let bound = before(&doc.doc);
        if let Some(asset) = h.qualifying_asset
            && capital_account(ctx, &org, asset, bound)?.is_none()
        {
            errors.push(FieldError::new(
                f.qualifying_asset.name(),
                "На рахунку 15 немає витрат на цей об'єкт: капіталізація починається з визнання витрат на створення активу (НП(С)БО 31 п. 10) і припиняється, коли його введено в експлуатацію (п. 13)",
            ));
        }

        let Some(c) = contract_of(ctx, h.contract)? else {
            return Ok(());
        };
        if c.is_foreign() {
            errors.push(FieldError::new(
                f.contract.name(),
                "Позика в іноземній валюті: капіталізації її відсотків програма не рахує, введіть Дт 15 Кт 95 «Ручною операцією»",
            ));
        }
        if h.capitalized.is_some_and(|a| !a.is_positive()) {
            errors.push(FieldError::new(
                f.capitalized.name(),
                "За ці дні немає відсотків, які можна включити до вартості об'єкта",
            ));
        }
        Ok(())
    }
}

/// The days are in order, not after the document, and not capitalized by another document.
fn check_days(
    doc: &DocDraft<InterestCapitalization>,
    ctx: &dyn PostingReads,
    errors: &mut Vec<FieldError>,
) -> Result<()> {
    let f = CapitalizationHeader::F;
    let h = &doc.header;
    let (Some(from), Some(to)) = (h.date_from, h.date_to) else {
        return Ok(());
    };
    if from > to {
        errors.push(FieldError::new(
            f.date_to.name(),
            "Останній день раніший за перший",
        ));
        return Ok(());
    }
    if to > doc.doc.date {
        errors.push(FieldError::new(
            f.date_to.name(),
            "Останній день не може бути пізнішим за дату документа",
        ));
    }
    if let Some(contract) = h.contract.map(|r| r.id())
        && let Some(other) = overlapping(ctx, &doc.doc, contract, (from, to))?
    {
        errors.push(FieldError::new(
            f.date_from.name(),
            format!(
                "Відсотки за частину цих днів уже капіталізовано документом № {} від {}",
                other.number,
                kernel::format_date_ua(other.date)
            ),
        ));
    }
    Ok(())
}

impl DocumentType for InterestCapitalization {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            InterestCapitalization::CODE,
            "Капіталізація фінансових витрат",
            "Капіталізація фінансових витрат",
        )
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("КФ-")
        .moves(&[ACCRUAL, DEBT])
        .header_of::<CapitalizationHeader>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = CapitalizationHeader::F;
        let h = header_of::<CapitalizationHeader>(&doc.header);
        let interest = match (contract_of(ctx, h.contract)?, h.date_from, h.date_to) {
            (Some(c), Some(from), Some(to)) => {
                interest_of(ctx, &c, (from, to), At::new(before(doc), Some(doc.id)))?
            }
            _ => Amount::ZERO,
        };
        let amount = interest - or_zero(h.investment_income);
        doc.header.write(f.interest, interest);
        doc.header.write(f.capitalized, amount);
        doc.totals = Row::new();
        doc.totals.write(CapitalizationTotals::F.total, amount);
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let mut set = MovementSet::new();
        let h = CapitalizationHeader::read(&doc.header)?;
        let Some(c) = contract_of(ctx, Some(h.contract))? else {
            return Ok(set);
        };
        let at = At::new(ctx.at(), None);
        accrue(ctx, doc, &c, h.date_to, at, &mut set)?;

        let income = or_zero(h.investment_income);
        let amount = interest_of(ctx, &c, (h.date_from, h.date_to), at)? - income;
        let Some(account) = capital_account(ctx, &doc.org, h.qualifying_asset, ctx.at())? else {
            return Err(Error::field(
                CapitalizationHeader::F.qualifying_asset.name(),
                "На рахунку 15 немає витрат на цей об'єкт",
            ));
        };
        let chart = ctx.chart()?;
        let (expenses, _) = accrual_accounts(&c);
        let item = accrual::interest_item(ctx, &c)?;
        set.entry(
            GlEntry::between(
                Account::parse(account, &chart)?,
                Account::parse(expenses, &chart)?,
                amount,
            )
            .dr_subs([h.qualifying_asset.id()])
            .cr_subs(
                resolve::slots_of(&chart, expenses, &[(ExpenseItem::CODE, item)])
                    .map(Option::unwrap_or_default)
                    .to_vec(),
            )
            .content(format!(
                "Капіталізація відсотків за договором {} за {}–{}",
                c.title(),
                kernel::format_date_ua(h.date_from),
                kernel::format_date_ua(h.date_to)
            )),
        );
        Ok(set)
    }
}

/// Accrues the interest up to the end of day `through` that no document has accrued yet, with the
/// taxes of a lender who is an individual, as a payment under the contract does.
fn accrue(
    ctx: &PostingCtx<'_>,
    doc: &Document,
    c: &FinContract,
    through: Date,
    at: At,
    set: &mut MovementSet,
) -> Result<()> {
    let tl = Timeline::load(ctx, c, at)?;
    // Interest already accrued beyond the day (a later payment, a closed month) stays.
    let pending: Vec<_> = accrual::pending(ctx, c, &tl, through, at)?
        .into_iter()
        .filter(|p| p.amount.is_positive())
        .collect();
    if pending.is_empty() {
        return Ok(());
    }
    let rate = c.rate_on(ctx, doc.date)?;
    let (mut entries, mut movements) = (Vec::new(), Vec::new());
    let accrued = accrual::post_accruals(ctx, c, &pending, rate, &mut entries, &mut movements)?;
    interest_tax::withhold(ctx, c, accrued, doc.date, at, &mut entries, &mut movements)?;
    for e in entries {
        set.entry(e);
    }
    for m in movements {
        set.movement(m);
    }
    Ok(())
}
