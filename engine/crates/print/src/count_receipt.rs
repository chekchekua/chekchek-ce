//! The receipts of the materially responsible person after a count, one text for the lists of the
//! goods and of the non-current assets (Положення про інвентаризацію активів та зобов'язань, наказ
//! Мінфіну від 02.09.2014 № 879, https://zakon.rada.gov.ua/laws/show/z1365-14, розд. II п. 18): the
//! assets were checked in the presence of the person, who has no claims against the commission and
//! takes the assets into custody. When the person changes, the former one signs for the handover of
//! the assets and the new one for their receipt.
//!
//! A count of a cash desk has receipts of the money ([`money_before`], [`money_after`]).
//!
//! The template prints them with `count-receipts` of `lib.typ`.

use engine::people::{Signatory, works_on};
use engine::typed::Ref;
use engine::{PrintCtx, Result};
use kernel::Date;
use serde::Serialize;

use crate::data::Signature;

const CHECKED: &str =
    // form-text: the receipt of the responsible person in the list of a count (Положення № 879)
    "Перевірка активів відбулася в моїй присутності, претензій до членів комісії не маю.";
/// [`CHECKED`] of a count without a commission.
const PRESENT: &str = "Перевірка активів відбулася в моїй присутності.";
const KEPT: &str = "Перелічені в описі активи приймаю на відповідальне зберігання.";
const HANDED_OVER: &str = "Перелічені в описі активи мною передано за фактичною наявністю.";
const TAKEN_OVER: &str =
    "Перелічені в описі активи мною отримано на відповідальне зберігання за фактичною наявністю.";

/// The receipt given before the money is counted (розд. II п. 5; Положення НБУ № 148 розд. IV п. 46).
const MONEY_BEFORE: &str = "Розписка: до початку інвентаризації всі касові документи здано до бухгалтерської служби; усі кошти й цінності, що надійшли під мою відповідальність, оприбутковано, а ті, що вибули, списано.";
const MONEY_CHECKED: &str =
    // form-text: the receipt of the responsible person in the act of a count of the cash (№ 879)
    "Перерахунок коштів і цінностей відбувся в моїй присутності, претензій до членів комісії не маю.";
const MONEY_KEPT: &str =
    "Кошти й цінності, перелічені в акті, приймаю на відповідальне зберігання.";
const MONEY_HANDED_OVER: &str =
    "Кошти й цінності, перелічені в акті, мною передано за фактичною наявністю.";
const MONEY_TAKEN_OVER: &str = "Кошти й цінності, перелічені в акті, мною отримано на відповідальне зберігання за фактичною наявністю.";

/// The texts of the receipts of one kind of a count.
struct Texts {
    checked: &'static str,
    kept: &'static str,
    handed_over: &'static str,
    taken_over: &'static str,
    /// What the persons hand over and take over.
    what: &'static str,
}

const ASSETS: Texts = Texts {
    checked: CHECKED,
    kept: KEPT,
    handed_over: HANDED_OVER,
    taken_over: TAKEN_OVER,
    what: "активи",
};

const MONEY: Texts = Texts {
    checked: MONEY_CHECKED,
    kept: MONEY_KEPT,
    handed_over: MONEY_HANDED_OVER,
    taken_over: MONEY_TAKEN_OVER,
    what: "кошти",
};

/// A receipt: its text and the signature under it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CountReceipt {
    pub text: String,
    /// One signature, as the `signatures` block of `lib.typ` takes it.
    pub signatures: [Signature; 1],
}

impl CountReceipt {
    fn new(text: String, role: &str, person: Option<&Signatory>) -> Self {
        CountReceipt {
            text,
            signatures: [Signature::of(role, person)],
        }
    }

    /// The receipt of a count that an entrepreneur made without a commission: there is no one to
    /// have claims against.
    pub fn without_commission(self) -> Self {
        CountReceipt {
            text: self.text.replace(CHECKED, PRESENT),
            ..self
        }
    }
}

/// The receipts after a count of what `employee` answers for, on the date `on`. Two of them, the
/// handover and the receipt, when the person changes: the `reason` of the count names the change
/// ([`names_a_change`]) or the person no longer works on the date. No count names who takes the
/// assets over, so that line is signed by hand.
pub fn after_count(
    ctx: &PrintCtx<'_>,
    employee: Option<Ref<engine::kinds::Employee>>,
    reason: &str,
    on: Date,
) -> Result<Vec<CountReceipt>> {
    let person = engine::people::signatory_of(ctx, employee, on)?;
    let changes = left_by(ctx, employee, on)? || names_a_change(reason);
    Ok(receipts(&ASSETS, person.as_ref(), changes))
}

/// The receipt of the materially responsible `person` before the money is counted.
pub fn money_before(person: Option<&Signatory>) -> CountReceipt {
    CountReceipt::new(
        MONEY_BEFORE.to_string(),
        "Матеріально відповідальна особа",
        person,
    )
}

/// The receipts after a count of the money `person` answers for, on the date `on`: two of them when
/// the person changes, as in [`after_count`]. `employee` is the employee record of the person, when
/// the count names one.
pub fn money_after(
    ctx: &PrintCtx<'_>,
    person: Option<&Signatory>,
    employee: Option<Ref<engine::kinds::Employee>>,
    reason: &str,
    on: Date,
) -> Result<Vec<CountReceipt>> {
    let changes = left_by(ctx, employee, on)? || names_a_change(reason);
    Ok(receipts(&MONEY, person, changes))
}

/// Whether the employee no longer works on the date.
fn left_by(
    ctx: &PrintCtx<'_>,
    employee: Option<Ref<engine::kinds::Employee>>,
    on: Date,
) -> Result<bool> {
    Ok(match employee {
        Some(e) => works_on(ctx, e, on)? == Some(false),
        None => false,
    })
}

fn receipts(texts: &Texts, person: Option<&Signatory>, changes: bool) -> Vec<CountReceipt> {
    let checked = texts.checked;
    if !changes {
        return vec![CountReceipt::new(
            format!("{checked} {}", texts.kept),
            "Матеріально відповідальна особа",
            person,
        )];
    }
    vec![
        CountReceipt::new(
            format!("{checked} {}", texts.handed_over),
            &format!(
                "Матеріально відповідальна особа, яка передає {}",
                texts.what
            ),
            person,
        ),
        CountReceipt::new(
            texts.taken_over.to_string(),
            &format!(
                "Матеріально відповідальна особа, яка приймає {}",
                texts.what
            ),
            None,
        ),
    ]
}

/// Whether the reason of a count, a text of the accountant, names a change of the responsible
/// person: «Наказ № 5 про зміну матеріально відповідальної особи», «зміна МВО».
pub fn names_a_change(reason: &str) -> bool {
    let lower = reason.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, w)| {
        let next = |n: usize| words.get(i + n).copied();
        matches!(*w, "зміна" | "зміни" | "зміні" | "зміну" | "зміною")
            && match next(1) {
                Some("мво") => true,
                Some("матеріально") => {
                    next(2).is_some_and(|w| w.starts_with("відповідальн"))
                }
                Some(w) => w.starts_with("відповідальн"),
                None => false,
            }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_named_by_its_words_together() {
        for reason in [
            "Наказ № 5 про зміну матеріально відповідальної особи",
            "Зміна матеріально-відповідальних осіб",
            "у зв'язку зі зміною МВО",
            "зміна відповідальної особи",
        ] {
            assert!(names_a_change(reason), "{reason}");
        }
        for reason in [
            "",
            "Наказ № 5 перед річною звітністю",
            "Наказ про зміни до складу комісії; матеріально відповідальна особа та сама",
        ] {
            assert!(!names_a_change(reason), "{reason}");
        }
    }

    #[test]
    fn the_person_who_stays_signs_once_and_a_change_needs_two() {
        let one = receipts(&ASSETS, None, false);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].text, format!("{CHECKED} {KEPT}"));

        let alone = one[0].clone().without_commission();
        assert_eq!(alone.text, format!("{PRESENT} {KEPT}"));

        let two = receipts(&ASSETS, None, true);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0].text, format!("{CHECKED} {HANDED_OVER}"));
        assert_eq!(two[1].text, TAKEN_OVER);
    }
}
