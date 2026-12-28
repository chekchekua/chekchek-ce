//! **J3001005** and **F3001005**: «Повідомлення про прийняття працівника на роботу» (постанова КМУ від 17.06.2015
//! № 413, додаток 1 у ред. постанови № 184 від 21.02.2025), one per document `hr.hire`, submitted
//! to ДПС before the work starts. A legal entity files the J form, a sole proprietor the F form.
//!
//! A resident of Дія Сіті files the same notice about a gig contract before the specialist starts
//! the works (Закон № 1667-IX, ч. 1 ст. 23; the title of the form names «укладення
//! гіг-контракту»): it is made from the card of the contract.

use chrono::NaiveDate;
use module_sdk_ledger::core_catalogs::OrgKind;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{Kind, TypedRow};
use module_sdk_ledger::xml::InYear;
use module_sdk_ledger::xml::forms::{Int, J3001005, J3001005Code, J3001005Required};
use module_sdk_ledger::xml::{CardBasis, FieldSpec, FillRequest, Filled, FormPackage, TableSpec};

use crate::hr::documents::common::TermsFields;
use crate::hr::documents::hire::{Hire, HireHeader};
use crate::hr::model::catalogs::employee::Employee;
use crate::hr::model::person::PersonInfo;
use crate::payroll::{GPH_CONTRACT, GphContractData, GphContractKind};

/// The form of the notice an employer files: a legal entity J3001005, a sole proprietor (a natural
/// person) F3001005.
pub fn hire_notice_form(kind: OrgKind) -> &'static str {
    match kind {
        OrgKind::Legal => "J3001005",
        OrgKind::Fop => "F3001005",
    }
}

pub fn fill_j3001005(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let basis = basis_of(ctx, req)?;
    if OrgKind::of(&ctx.catalog_item(&basis.org)?)? == OrgKind::Fop {
        return Err(Error::business(
            "Форма J3001005 — повідомлення юридичної особи. Фізична особа — підприємець подає форму фізичної особи F3001005: сформуйте її з того самого документа «Прийняття на роботу»",
        ));
    }
    notice_of(ctx, basis, J3001005Code::J3001005, req.today)
}

pub fn fill_f3001005(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let basis = basis_of(ctx, req)?;
    if OrgKind::of(&ctx.catalog_item(&basis.org)?)? == OrgKind::Legal {
        return Err(Error::business(
            "Форма F3001005 — повідомлення фізичної особи. Юридична особа подає форму J3001005: сформуйте її з того самого документа «Прийняття на роботу»",
        ));
    }
    notice_of(ctx, basis, J3001005Code::F3001005, req.today)
}

/// What a notice is made of: an order on hiring or a gig contract.
struct NoticeBasis {
    org: Id,
    employee: Employee,
    /// Графа 5 (постанова № 413, додаток 1).
    category: i64,
    /// Графа 10: the number of the order or of the contract (optional in the form).
    number: Option<String>,
    /// Графа 11: its date.
    date: NaiveDate,
    /// Графа 12: the first day of the work.
    start: NaiveDate,
    notices: Vec<Notice>,
}

/// The basis of the notice: the document or the card of the request.
fn basis_of(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<NoticeBasis> {
    let id = req
        .doc_id
        .ok_or_else(|| Error::field("document", "Оберіть документ «Прийняття на роботу»"))?;
    if let Some(doc) = ctx.document_opt(&id)?.filter(|d| d.doc_type == Hire::CODE) {
        return hire_basis(ctx, &doc, req.today);
    }
    match ctx
        .catalog_item_opt(&id)?
        .filter(|c| c.catalog_type == GPH_CONTRACT)
    {
        Some(contract) => gig_basis(ctx, &req.org, &contract, req.today),
        None => Err(Error::field(
            "document",
            "Повідомлення про прийняття складається на документ «Прийняття на роботу» або на гіг-контракт",
        )),
    }
}

fn hire_basis(ctx: &ReadCtx<'_>, doc: &Document, today: NaiveDate) -> Result<NoticeBasis> {
    let h = HireHeader::F;
    let employee = Employee::load(ctx, &doc.header.read_req(h.employee)?.id())?;
    if employee.employment.is_contractor() {
        return Err(not_for_contractors());
    }
    let start = doc.header.read_req(h.start_date)?;
    let mut notices = Vec::new();
    if today >= start {
        notices.push(late(
            "Повідомлення подається до початку роботи працівника",
            start,
            today,
            "постанова КМУ № 413, ст. 265 КЗпП",
        ));
    }
    notices.extend(head_notice(ctx, doc, &employee)?);

    Ok(NoticeBasis {
        org: doc.org,
        // 1 is the main place of work, 2 a combined job
        category: if employee.employment.is_combo() { 2 } else { 1 },
        number: Some(doc.number.clone()),
        date: doc.date,
        start,
        employee,
        notices,
    })
}

/// The basis of a gig contract (Закон № 1667-IX, ч. 1 ст. 23: «До початку виконання робіт (надання
/// послуг) гіг-спеціалістом резидент Дія Сіті повідомляє про укладення гіг-контракту»).
fn gig_basis(
    ctx: &ReadCtx<'_>,
    org: &Id,
    contract: &CatalogItem,
    today: NaiveDate,
) -> Result<NoticeBasis> {
    if contract.data.read(GphContractData::F.kind)? != Some(GphContractKind::Gig) {
        return Err(not_for_contractors());
    }
    if contract.org != Some(*org) {
        return Err(Error::field(
            "document",
            "Гіг-контракт належить іншій організації",
        ));
    }
    let card = contract.data_draft::<GphContractData>().strict()?;
    let (Some(employee), Some(date), Some(start)) = (card.employee, card.date, card.from) else {
        return Err(Error::field(
            "document",
            "У картці гіг-контракту вкажіть виконавця, дату і «Строк з»",
        ));
    };
    let notices = (today >= start)
        .then(|| {
            late(
                "Повідомлення про гіг-контракт подається до початку виконання робіт",
                start,
                today,
                "ч. 1 ст. 23 Закону № 1667-IX",
            )
        })
        .into_iter()
        .collect();
    Ok(NoticeBasis {
        org: *org,
        employee: Employee::load(ctx, &employee.id())?,
        category: 3,
        number: card.number,
        date,
        start,
        notices,
    })
}

fn not_for_contractors() -> Error {
    Error::business("Повідомлення про прийняття не подається на виконавців за договорами ЦПХ")
}

fn late(what: &str, start: NaiveDate, today: NaiveDate, norm: &str) -> Notice {
    Notice::new(
        crate::hr::rules::notices::HrDocNotice::HireNoticeLate,
        format!(
            "{what} ({}); подання {} — із запізненням ({norm})",
            module_sdk_ledger::kernel::format_date_ua(start),
            module_sdk_ledger::kernel::format_date_ua(today)
        ),
    )
}

/// The body of the notice. The two forms have the same cells (the structure of F3001005 is that of
/// J3001005); they differ in the code of the document and in the type of `HTIN`.
fn notice_of(
    ctx: &ReadCtx<'_>,
    basis: NoticeBasis,
    code: J3001005Code,
    today: NaiveDate,
) -> Result<Filled> {
    let person = PersonInfo::of(ctx, &basis.employee)?;
    let mut d = J3001005::new(J3001005Required {
        HPAGES: Int::from(1i64),
    });
    d.H01 = true;
    d.T1RXXXXG5.set(1, Int::from(basis.category));
    d.T1RXXXXG6S.set(1, person.rnokpp.as_str());
    d.T1RXXXXG81S.set(1, person.last_name.as_str());
    d.T1RXXXXG82S.set(1, person.first_name.as_str());
    if !person.middle_name.is_empty() {
        d.T1RXXXXG83S.set(1, person.middle_name.as_str());
    }
    d.T1RXXXXG9.set(1, Int::from(i64::from(person.citizen_ua)));
    let number = basis.number.as_deref().map(str::trim);
    if let Some(number) = number.filter(|n| !n.is_empty()) {
        d.T1RXXXXG10S.set(1, number);
    }
    d.T1RXXXXG11D.set(1, basis.date);
    d.T1RXXXXG12D.set(1, basis.start);
    // The date the notice is formed (it must precede the start of the work).
    d.HFILL = Some(today);

    Ok(basis
        .notices
        .into_iter()
        .fold(Filled::new(d.into_data(code)), |filled, notice| {
            filled.notice(notice)
        }))
}

/// постанова КМУ № 413, абз. 2 постановляючої частини (ред. № 41 від 07.01.2026): the notice is
/// submitted «крім повідомлення про прийняття на роботу члена виконавчого органу господарського
/// товариства, керівника підприємства, установи, організації», since ДПС gets these data from
/// the ЄДР (абз. 3). The head is a position of class 1210 of the Класифікатор професій
/// (керівники підприємств, установ та організацій) or one marked as the head (unverified: other
/// members of the executive body can only be marked by hand).
fn head_notice(ctx: &ReadCtx<'_>, doc: &Document, emp: &Employee) -> Result<Option<Notice>> {
    let position = doc
        .header
        .read(TermsFields::F.position)?
        .map(|r| r.id())
        .or(emp.position);
    let Some(item) = position
        .map(|id| ctx.catalog_item_opt(&id))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let head = crate::hr::model::catalogs::position::organization_head(&item.data)?
        || crate::hr::model::catalogs::position::classifier_code(&item.data)?
            .trim()
            .starts_with("1210");
    Ok(head.then(|| {
        Notice::new(crate::hr::rules::notices::HrDocNotice::HireNoticeHeadNotSubmitted, format!(
            "Посада «{}» — керівник підприємства (член виконавчого органу): повідомлення про прийняття керівника до ДПС не подається, відомості надходять з ЄДР (постанова КМУ № 413)",
            item.name
        ))
    }))
}

/// Package of the notice of a legal entity.
pub fn j3001005_package() -> FormPackage {
    hire_notice_package("J3001005")
}

/// Package of the notice of a sole proprietor.
pub fn f3001005_package() -> FormPackage {
    hire_notice_package("F3001005")
}

/// The package of the notice. Its columns are named as the form names them (додаток 1 до постанови № 413
/// у ред. постанови № 184), without the notes for the domestic workers: the
/// organizations of the program do not hire them.
fn hire_notice_package(form: &'static str) -> FormPackage {
    FormPackage::new(form)
        .title("Повідомлення про прийняття працівника на роботу")
        .norm("постанова КМУ від 17.06.2015 № 413, додаток 1 у ред. постанови від 21.02.2025 № 184")
        .periods(&[InYear::Month])
        .per_document(Hire::CODE)
        .per_card(CardBasis {
            catalog: GPH_CONTRACT.to_string(),
            field: GphContractData::F.kind.name().to_string(),
            value: GphContractKind::Gig.code().to_string(),
            label: "Гіг-контракт".to_string(),
            date_field: GphContractData::F.date.name().to_string(),
        })
        // A notice for every hire (постанова КМУ № 413: «до початку роботи працівника»), not one
        // document per month: a second hire in a month gets its own notice, not a «звітний новий»
        // that replaces the first one.
        .keyed_by_document()
        .field(FieldSpec::new("HPAGES", "заголовок", "№ аркуша повідомлення"))
        .field(FieldSpec::new("H01", "1", "Тип повідомлення: початкове"))
        .open_lines(
            form,
            "повідомлення, що скасовує подане, програма не складає",
            &[("H02", "1", "Тип повідомлення: скасовуюче")],
        )
        .table(
            TableSpec::new("1", "Застраховані особи").columns(&[
                ("T1RXXXXG5", "5", "Категорія особи"),
                (
                    "T1RXXXXG6S",
                    "6",
                    "Реєстраційний номер облікової картки платника податків або серія (за наявності) та номер паспорта",
                ),
                ("T1RXXXXG81S", "8", "Прізвище застрахованої особи"),
                ("T1RXXXXG82S", "8", "Ім'я застрахованої особи"),
                (
                    "T1RXXXXG83S",
                    "8",
                    "По батькові (за наявності) застрахованої особи",
                ),
                (
                    "T1RXXXXG9",
                    "9",
                    "Громадянство: 0 — іноземець або особа без громадянства; 1 — громадянин України",
                ),
                (
                    "T1RXXXXG10S",
                    "10",
                    "Номер наказу або розпорядження про прийняття на роботу",
                ),
                (
                    "T1RXXXXG11D",
                    "11",
                    "Дата видання наказу або розпорядження про прийняття на роботу",
                ),
                ("T1RXXXXG12D", "12", "Дата початку роботи"),
            ]),
        )
        .leaves_empty(
            form,
            &["T1RXXXXG7S"],
            "унікального номера запису в Єдиному державному демографічному реєстрі (графу заповнюють за його наявності) у картці фізичної особи немає",
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_is_consistent_with_the_xsd() {
        assert_eq!(j3001005_package().problems(), Vec::<String>::new());
        assert_eq!(f3001005_package().problems(), Vec::<String>::new());
    }
}
