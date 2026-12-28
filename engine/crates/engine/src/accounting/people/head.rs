//! The position of the head of an organization for the signatures of the printed forms (Закон
//! № 996-XIV ст. 9 ч. 2: «посади і прізвища … осіб, відповідальних за здійснення господарської
//! операції»). The card of the organization names the head by name only; the position is the one the
//! personnel records give the same person on the date of the form («Генеральний директор»).

use chrono::NaiveDate;
use kernel::{Id, PersonName};

use super::EMPLOYEE;
use super::employee::EmployeeData;
use super::position::PositionData;
use crate::catalog::CatalogFilter;
use crate::ctx::ReadCtx;
use crate::error::Result;
use crate::platform::api::interactive::PAGE_MAX;
use crate::posting::BoundedReads;
use crate::typed::Ref;

/// The class «Керівники підприємств, установ та організацій» of the Класифікатор професій ДК
/// 003:2010: a position with a code of this class heads the enterprise.
const HEAD_CLASS: &str = "1210";

/// The head as the card of the organization names them.
pub(crate) struct CardHead<'a> {
    /// «Коваленко Тарас Юрійович» or, when the card holds only the signature, «Тарас КОВАЛЕНКО».
    pub name: &'a str,
    /// The РНОКПП of the head; blank if the card has none.
    pub rnokpp: &'a str,
}

/// How surely a record of the personnel is the person the card names.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    /// The same РНОКПП or the same surname, own name and patronymic.
    Same,
    /// The same surname and own name, and one of the two names has no patronymic: a namesake among
    /// the employees is possible, so only the position of a head counts.
    Namesake,
}

fn matches(head: &CardHead<'_>, record: &str, rnokpp: Option<&str>) -> Option<Match> {
    let ours = head.rnokpp.trim();
    if !ours.is_empty()
        && let Some(theirs) = rnokpp.map(str::trim).filter(|r| !r.is_empty())
    {
        return (ours == theirs).then_some(Match::Same);
    }
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let (a, b) = (
        PersonName::parse_text(head.name),
        PersonName::parse_text(record),
    );
    if a.first.is_empty() || !same(&a.last, &b.last) || !same(&a.first, &b.first) {
        return None;
    }
    if a.middle.is_empty() || b.middle.is_empty() {
        return Some(Match::Namesake);
    }
    same(&a.middle, &b.middle).then_some(Match::Same)
}

/// The position on `on` of the person who heads the organization `org`, from the personnel records:
/// that of the employee record of the same person working on the date. Blank — the forms print their
/// default — if no record is surely of the head, or if the records give several positions and none of them, or more than one,
/// is that of a head.
pub(crate) fn head_position_on(
    ctx: &ReadCtx<'_>,
    org: &Id,
    head: &CardHead<'_>,
    on: NaiveDate,
) -> Result<String> {
    let surname = PersonName::parse_text(head.name).last;
    if surname.is_empty() {
        return Ok(String::new());
    }

    let reads: &dyn BoundedReads = ctx;
    let (records, _) = reads.catalog_page(&CatalogFilter {
        catalog_type: EMPLOYEE.to_string(),
        org: Some(*org),
        is_group: Some(false),
        search: Some(surname),
        limit: Some(PAGE_MAX),
        ..CatalogFilter::default()
    })?;

    // The names of the positions, and those of them that head an enterprise.
    let (mut held, mut heads): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());

    for r in records.iter().filter(|r| !r.deletion_mark) {
        let card = r.data_draft::<EmployeeData>().strict()?;
        let Some(sure) = matches(head, &r.name, card.rnokpp.as_deref()) else {
            continue;
        };
        if super::employed_on(ctx, Ref::new(r.id), on)? == Some(false) {
            continue;
        }

        let Some(position) = super::mvo::position_on(ctx, r, &card, on)? else {
            continue;
        };
        let Some(item) = ctx.catalog_item_opt(&position)? else {
            continue;
        };

        let code = item.data_draft::<PositionData>().strict()?.classifier_code;
        let is_head = code.is_some_and(|c| c.trim().starts_with(HEAD_CLASS));
        let name = item.name.trim().to_string();
        if is_head && !heads.contains(&name) {
            heads.push(name.clone());
        }
        if (is_head || sure == Match::Same) && !held.contains(&name) {
            held.push(name);
        }
    }

    Ok(match (heads.as_slice(), held.as_slice()) {
        ([one], _) | ([], [one]) if !one.is_empty() => one.clone(),
        _ => String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_record_is_that_of_the_head() {
        let of = |name: &str, rnokpp: &str, theirs: &str, their_rnokpp: Option<&str>| {
            matches(&CardHead { name, rnokpp }, theirs, their_rnokpp)
        };
        let full = "Коваленко Тарас Юрійович";
        assert!(of(full, "", full, Some("3246558310")) == Some(Match::Same));
        // The wizard leaves only the signature on the card: a namesake is possible.
        assert!(of("Тарас КОВАЛЕНКО", "", full, None) == Some(Match::Namesake));
        assert!(of(full, "", "Коваленко Тарас Петрович", None).is_none());
        assert!(of("КОВАЛЕНКО", "", full, None).is_none());
        // The РНОКПП decides whatever the names are.
        assert!(of("Тарас КОВАЛЕНКО", "3246558310", full, Some("3246558310")) == Some(Match::Same));
        assert!(of(full, "3246558310", full, Some("3458484909")).is_none());
    }
}
