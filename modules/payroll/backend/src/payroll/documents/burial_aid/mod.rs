//! Aid for the burial of an employee paid by the employer to a person who is not on its staff:
//! document `payroll.burial_aid` («Допомога на поховання»).
//!
//! * ПКУ пп. 165.1.22 «б»: the aid of the employer of the deceased at the last place of work is not
//!   taxed within twice the sum of абз. 1 пп. 169.4.1; «сума перевищення … остаточно
//!   оподатковується під час її нарахування». The limit is that of one deceased, shared by the
//!   recipients ([`limit_left`]).
//! * The excess: ПДФО 18 % and the military levy 5 % (пп. 1.7 п. 16¹ підрозд. 10 розд. XX: income
//!   outside ПДФО is outside the levy). No ЄСВ: the aid is not a wage (Інструкція № 5 п. 3.31,
//!   3.32).
//! * Entries on the date of the document: Дт 949 Кт 685 the aid, Дт 685 Кт 641 / 642 the taxes. The
//!   money is paid by a payment document Дт 685 Кт 311 / 301.
//! * 4ДФ: a row of the recipient with the code 146 for the whole sum ([`income`]). The document has
//!   the date of the decision on the aid: a warning when the money was paid before it.
//!
//! An employee of the same enterprise gets the aid by the accrual kind «Допомога на поховання
//! працівника» in the payroll.

pub mod income;
pub mod print {
    pub mod burial_aid_form;
}

use module_sdk_ledger::acc;
use module_sdk_ledger::core_catalogs::{
    CounterpartyData, CounterpartyKind, require_tax_settlement,
};
use module_sdk_ledger::costs::Class8Element;
use module_sdk_ledger::document::Phase;
use module_sdk_ledger::kernel::Rounding;
use module_sdk_ledger::kernel::requisites;
use module_sdk_ledger::kinds::{Counterparty, Employee as EmployeeKind, ExpenseItem};
use module_sdk_ledger::meta::total_labels;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{
    DocDraft, DocFields, DocInvariants, DocTotals, Kind as _, Ref, TypedRow as _,
};

use crate::hr::Employee;
use crate::payroll::calc::taxes::burial_aid_limit;
use crate::payroll::documents::posting::{SubValues, entry, seeded};
use crate::payroll::model::rates::Rates;
use crate::payroll::registers::payroll_taxes::tax::{MILITARY_LEVY_ITEM, PDFO_ITEM};
use crate::payroll::rules::notices::PayrollDocNotice;
use crate::queries::page::posted_of_parties;

module_sdk_ledger::document_kind!(
    /// «Допомога на поховання».
    pub BurialAid = "payroll.burial_aid"
);
module_sdk_ledger::typed_document!(
    BurialAid => header = BurialAidHeader, totals = BurialAidTotals
);

/// The totals: the aid, the «Сума» of the journal.
#[derive(DocTotals, Debug, Clone, PartialEq)]
pub struct BurialAidTotals {
    #[field(no_meta, default)]
    pub total: Amount,
}

/// «Отримувач»: a natural person.
fn person_only(f: FieldMeta) -> FieldMeta {
    f.choice(
        ChoiceParam::values(
            CounterpartyData::F.kind.name(),
            &[CounterpartyKind::Person.code()],
        )
        .message("Отримувач «{value}» — не фізична особа"),
    )
}

/// The header: who died, who gets the aid, the sums.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct BurialAidHeader {
    #[field(
        label = "Працівник",
        party(role = EMPLOYEE),
        hint = "Померлий працівник, для якого підприємство — останнє місце роботи, зокрема перед виходом на пенсію (пп. 165.1.22 «б» ПКУ)"
    )]
    pub employee: Ref<EmployeeKind>,
    #[field(
        label = "Контрагент",
        meta = person_only,
        party(role = PAYEE, settles),
        hint = "Отримувач допомоги — фізична особа, яка поховала працівника. Якщо вона сама працює на підприємстві, додайте в нарахування зарплати рядок «Допомога на поховання працівника»"
    )]
    pub counterparty: Ref<Counterparty>,
    #[field(label = "Сума допомоги")]
    pub amount: Amount,
    #[field(
        label = "Підстава",
        hint = "Заява отримувача, копія свідоцтва про смерть, наказ керівника"
    )]
    pub basis: Option<String>,
    #[field(
        label = "Не оподатковується ПДФО і ВЗ",
        read_only,
        computed,
        hint = "Не більше подвійного граничного доходу для податкової соціальної пільги — на одного померлого, разом з допомогою іншим отримувачам"
    )]
    pub exempt: Option<Amount>,
    #[field(
        label = "ПДФО",
        read_only,
        computed,
        hint = "З перевищення: Дт 685 Кт 641"
    )]
    pub pdfo: Option<Amount>,
    #[field(
        label = "Військовий збір",
        read_only,
        computed,
        hint = "З перевищення: Дт 685 Кт 642"
    )]
    pub military_levy: Option<Amount>,
    #[field(
        label = "До виплати",
        read_only,
        computed,
        hint = "Сума допомоги мінус ПДФО і військовий збір"
    )]
    pub net: Option<Amount>,
}

/// What the other posted documents of the deceased leave of the limit, whatever their dates: a
/// document posted later with an earlier date does not take the limit a second time.
fn limit_left(
    ctx: &dyn module_sdk_ledger::BoundedReads,
    doc: &Document,
    deceased: Id,
) -> Result<Amount> {
    let posted = posted_of_parties(ctx, &doc.org, &[BurialAid::CODE], &[deceased], None, None)?;
    let f = BurialAidHeader::F;
    let mut used = Amount::ZERO;
    for d in posted.iter().filter(|d| d.id != doc.id) {
        if d.header.read(f.employee)?.map(|e| e.id()) == Some(deceased) {
            used += d.header.read_req(f.exempt)?;
        }
    }
    Ok((burial_aid_limit(ctx, doc.date)? - used).max_of(Amount::ZERO))
}

/// «Допомога на поховання».
pub struct BurialAidType;

impl DocumentType for BurialAidType {
    fn meta(&self) -> DocumentTypeMeta {
        DocumentTypeMeta::of(
            BurialAid::CODE,
            "Допомога на поховання",
            "Допомога на поховання",
        )
        .keywords(&[
            "смерть працівника",
            "допомога родичам",
            "матеріальна допомога на поховання",
        ])
        .total_labels(&[total_labels::TOTAL])
        .number_prefix("ДПХ-")
        .writes_entries()
        .printable()
        .header_of::<BurialAidHeader>()
    }

    fn fill(
        &self,
        ctx: &dyn module_sdk_ledger::InteractiveReads,
        doc: &mut Document,
    ) -> Result<()> {
        let f = BurialAidHeader::F;
        for field in [
            f.exempt.name(),
            f.pdfo.name(),
            f.military_levy.name(),
            f.net.name(),
        ] {
            doc.header.shift_remove(field);
        }
        let amount = doc.header.read(f.amount)?.filter(|a| a.is_positive());
        match amount {
            Some(aid) => doc.totals.write(BurialAidTotals::F.total, aid),
            None => doc.totals.unset(BurialAidTotals::F.total),
        }
        let (Some(deceased), Some(amount)) = (doc.header.read(f.employee)?, amount) else {
            return Ok(());
        };
        let exempt = amount.min_of(limit_left(ctx, doc, deceased.id())?);
        let excess = amount - exempt;
        let rates = Rates::on(ctx, doc.date)?;
        let pdfo = excess.percent(rates.pdfo_rate, Rounding::Kopeck);
        let levy = excess.percent(rates.military_levy_rate, Rounding::Kopeck);
        doc.header.write(f.exempt, exempt);
        doc.header.write(f.pdfo, pdfo);
        doc.header.write(f.military_levy, levy);
        doc.header.write(f.net, amount - pdfo - levy);
        Ok(())
    }

    /// The aid paid before the date of its document: the date of the document is that of the
    /// decision, so it is not later than the payment (ПКУ пп. 164.1.2).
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
        let Some(paid) = income::paid_before(ctx, doc)? else {
            return Ok(());
        };
        let day = module_sdk_ledger::kernel::format_date_ua(paid);
        let month = Period::of(paid);
        let result = if month == Period::of(doc.date) {
            String::new()
        } else {
            format!(
                ": інакше 4ДФ за {} покаже виплату без нарахування",
                month.label_ua()
            )
        };
        out.notice(Notice::on(
            PayrollDocNotice::BurialAidPaidBefore,
            FieldError::new(
                "date",
                format!(
                    "Допомогу видано {day}, раніше за дату документа. Поставте дату рішення про допомогу, не пізнішу за {day}{result}"
                ),
            ),
        ));
        Ok(())
    }

    fn post(&self, ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
        let f = BurialAidHeader::F;
        let chart = ctx.chart()?;
        let person = SubValues {
            counterparty: Some(doc.header.read_req(f.counterparty)?.id()),
            ..Default::default()
        };
        let costs = SubValues {
            expense_item: Some(seeded(ctx, ExpenseItem::CODE, ExpenseItem::OTHER.code())?),
            ..Default::default()
        };
        let deceased = Employee::load(ctx, &doc.header.read_req(f.employee)?.id())?.name;
        let creditors = acc::OTHER_CREDITORS.code();

        let mut set = MovementSet::new();
        set.entry(
            entry(
                &chart,
                acc::OTHER_OPERATING_EXPENSE_ITEMS.code(),
                &costs,
                creditors,
                &person,
                doc.header.read_req(f.amount)?,
                format!("Допомога на поховання: {deceased}"),
            )?
            .element(Class8Element::OtherLabor),
        );

        for (field, code, label) in [
            (f.pdfo, PDFO_ITEM, "ПДФО"),
            (f.military_levy, MILITARY_LEVY_ITEM, "Військовий збір"),
        ] {
            let withheld = doc.header.read_req(field)?;
            if !withheld.is_positive() {
                continue;
            }
            let tax = require_tax_settlement(ctx, code)?;
            let to_budget = SubValues {
                tax: Some(tax.id()),
                ..Default::default()
            };
            set.entry(entry(
                &chart,
                creditors,
                &person,
                tax.account(),
                &to_budget,
                withheld,
                format!("{label} з допомоги на поховання понад межу"),
            )?);
        }
        Ok(set)
    }
}

/// The invariants: a sum above zero, a deceased employee of the organization, a recipient with a
/// valid РНОКПП (графа 2 of 4ДФ).
impl DocInvariants for BurialAid {
    type Reading = DocDraft<BurialAid>;

    fn check_reads(
        doc: &Self::Reading,
        ctx: &dyn module_sdk_ledger::PostingReads,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = BurialAidHeader::F;
        if !doc.header.amount.is_some_and(Amount::is_positive) {
            errors.push(FieldError::new(
                f.amount.name(),
                "Сума допомоги має бути більшою за нуль",
            ));
        }
        if let Some(e) = doc.header.employee {
            let item = ctx.catalog_item_of(EmployeeKind::CODE, &e.id())?;
            if item.org != Some(doc.doc.org) {
                errors.push(FieldError::new(
                    f.employee.name(),
                    format!("Працівник «{}» належить іншій організації", item.name),
                ));
            }
        }
        if let Some(cp) = doc.header.counterparty
            && let Some(card) = ctx.catalog_item_opt(&cp.id())?
        {
            let code: Option<String> = card.data.read(CounterpartyData::F.edrpou)?;
            if !code.is_some_and(|c| requisites::check_rnokpp(&c).is_ok()) {
                errors.push(FieldError::new(
                    f.counterparty.name(),
                    format!(
                        "У картці отримувача «{}» не вказано правильний РНОКПП: він потрібен для додатка 4ДФ (ознака доходу 146)",
                        card.name
                    ),
                ));
            }
        }
        Ok(())
    }
}

/// Registers the document type, its print form and its rows of 4ДФ.
pub fn register(m: &mut ModuleBuilder<'_>) {
    m.document(BurialAidType)
        .place("payroll", 65)
        .print(print::burial_aid_form::BurialAidForm)
        .typed::<BurialAid>()
        .invariants();
    m.contribute::<dyn module_sdk_ledger::ports::PersonIncome>(income::BurialAidIncome);
}
