//! The commission of an act (inventory lists, write-off, surplus and revaluation acts, defect acts,
//! the fuel write-off act, the assessment of doubtful debts): every print form reads the core's
//! «Склад комісії» table (`engine::people::CommissionMember`) the same way.
//!
//! A primary document names the positions and surnames of the persons responsible for the operation
//! (ст. 9 ч. 2 Закону № 996-XIV, https://zakon.rada.gov.ua/laws/show/996-14). The members are
//! employee records, so the form prints the name from the individual's card and the position on the
//! document date ([`members_of`]), and nothing it does not know: a member whose card names no
//! position prints an empty position, never one made from the words of the name. The chairman is
//! the member marked as such, otherwise the first one.

use engine::people::{CommissionMember, Signatory};
use engine::{PrintCtx, Result};
use kernel::{Date, SignatoryName};
use serde_json::Value;

use crate::data::Signature;

/// The role of the chairman under a signature.
pub const CHAIRMAN: &str = "Голова комісії";
/// The role of a member under a signature.
pub const MEMBER: &str = "Член комісії";
/// The signature places of a commission: the chairman and two members.
const PLACES: usize = 3;
/// A blank for writing a name by hand.
const BLANK: &str = "________________________";

/// A member of a commission.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    /// «Головний бухгалтер»; empty when the employee card does not say.
    pub position: String,
    /// The full name from the individual's card («Шевченко Марія Петрівна»); empty for a blank
    /// line.
    pub name: String,
    /// Whether this is the commission chairman.
    pub chairman: bool,
}

impl Member {
    /// The name under a signature, «Власне ім'я ПРІЗВИЩЕ» ([`SignatoryName::of`]); blank for
    /// a member without a name.
    pub fn signed_name(&self) -> SignatoryName {
        SignatoryName::of(&self.name)
    }

    /// The signature data of the `signatures` block of `lib.typ`.
    pub fn signature(&self) -> Signature {
        Signature::new(
            if self.chairman { CHAIRMAN } else { MEMBER },
            &self.position,
            &self.signed_name(),
        )
    }

    /// The member in a sentence: «головний бухгалтер Марія ШЕВЧЕНКО», «директор ____», or the
    /// name alone.
    pub fn text(&self) -> String {
        let name = if self.name.trim().is_empty() {
            BLANK.to_string()
        } else {
            self.signed_name().to_string()
        };
        if self.position.is_empty() {
            name
        } else {
            format!("{} {name}", lower_first(&self.position))
        }
    }
}

/// Lowercases the first letter of a position used inside a sentence («Головний бухгалтер» →
/// «головний бухгалтер»); an abbreviation in capitals is left unchanged.
fn lower_first(s: &str) -> String {
    crate::format::in_sentence(s)
}

/// The members of a document's commission (`engine::people::CommissionMember`), chairman first
/// ([`engine::people::in_order`]), each with the name from their individual card and their position
/// on the document date `on` ([`engine::people::signatory`]). Every row is printed: the materially
/// responsible person is never a member, because saving the document rejects them
/// (`engine::people::check_commission`, Положення № 879 розд. II п. 2.4). A row whose employee
/// record no longer exists is printed as a blank line.
pub fn members_of(ctx: &PrintCtx<'_>, rows: &[CommissionMember], on: Date) -> Result<Vec<Member>> {
    let mut out = Vec::new();
    for row in engine::people::in_order(rows) {
        let member = match engine::people::signatory(ctx, row.employee, on)? {
            Some(s) => Member {
                position: s.position.clone(),
                name: s.full(),
                chairman: row.chairman,
            },
            None => Member {
                chairman: row.chairman,
                ..Member::default()
            },
        };
        out.push(member);
    }
    Ok(out)
}

/// The commission's signatures: the chairman, then the members, padded with blank lines up to a
/// chairman and two members, to be signed by hand.
pub fn places(members: &[Member]) -> Vec<Signature> {
    let mut out: Vec<Signature> = members.iter().map(Member::signature).collect();
    while out.len() < PLACES {
        let role = if out.is_empty() { CHAIRMAN } else { MEMBER };
        out.push(Signature::new(role, "", &SignatoryName::BLANK));
    }
    out
}

/// [`places`] as JSON.
pub fn signatures(members: &[Member]) -> Vec<Value> {
    places(members).iter().map(Signature::to_json).collect()
}

/// The commission and the order that appointed it: «Комісія у складі: голова комісії — директор
/// Олег БОНДАРЕНКО; члени комісії: головний бухгалтер Марія ШЕВЧЕНКО, …, призначена наказом
/// (розпорядженням) № ___ від ___». The names are the same as in the signatures; blank lines stand
/// for what is unknown (with an empty `order`, the order is filled in by hand).
pub fn convened(members: &[Member], order: &str) -> String {
    let chairman = members
        .first()
        .map(Member::text)
        .unwrap_or_else(|| BLANK.to_string());
    let others: Vec<String> = members.iter().skip(1).map(Member::text).collect();
    let others = if others.is_empty() {
        format!("{BLANK}, {BLANK}")
    } else {
        others.join(", ")
    };
    let order = if order.trim().is_empty() {
        "наказом (розпорядженням) № ______ від «____» ____________ 20____ р."
    } else {
        order
    };
    format!(
        "Комісія у складі: голова комісії — {chairman}; члени комісії: {others}, призначена {order}"
    )
}

/// The opening sentence of a commission act on what a person answers for: [`convened`], «у
/// присутності матеріально відповідальної особи (Ольга МЕЛЬНИК)». The materially responsible person
/// comes from the employee record.
pub fn opening(members: &[Member], mvo: Option<&Signatory>, order: &str) -> String {
    let responsible = match mvo.map(Signatory::signature).filter(|n| !n.is_empty()) {
        // in brackets the name keeps the nominative case, which the program cannot decline
        Some(name) => format!("({name})"),
        None => BLANK.to_string(),
    };
    format!(
        "{}, у присутності матеріально відповідальної особи {responsible}",
        convened(members, order)
    )
}

/// The number of an order as it was typed, without spaces at the ends; `None` for a blank one.
fn numbered(number: Option<&str>) -> Option<&str> {
    number.map(str::trim).filter(|n| !n.is_empty())
}

/// The order that appointed the commission, for [`opening`]: «наказом № 15-І від 20.12.2026», or
/// without the date «наказом № 15-І». Empty without a number: the act leaves the place for it.
pub fn order(number: Option<&str>, date: Option<Date>) -> String {
    match (numbered(number), date) {
        (Some(number), Some(date)) => {
            format!("наказом № {number} від {}", crate::format::date(date))
        }
        (Some(number), None) => format!("наказом № {number}"),
        (None, _) => String::new(),
    }
}

/// The same order as the basis of a count: «наказ № 15-І від 20.12.2026», or a line for writing it
/// in by hand.
pub fn order_basis(number: Option<&str>, date: Option<Date>) -> String {
    match (numbered(number), date) {
        (Some(number), Some(date)) => {
            format!("наказ № {number} від {}", crate::format::date(date))
        }
        (Some(number), None) => format!("наказ № {number}"),
        (None, _) => "наказ (розпорядження) № ______ від «____» ____________ 20____ р.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data;
    use pretty_assertions::assert_eq;

    fn m(position: &str, name: &str, chairman: bool) -> Member {
        Member {
            position: position.into(),
            name: name.into(),
            chairman,
        }
    }

    #[test]
    fn a_member_without_a_position_or_a_name_prints_blank_places() {
        let no_position = m("", "Ткаченко Андрій Васильович", false);
        assert_eq!(no_position.text(), "Андрій ТКАЧЕНКО");
        let no_name = m("Головний бухгалтер", "", false);
        assert!(no_name.signed_name().is_empty());
        assert_eq!(no_name.text(), format!("головний бухгалтер {BLANK}"));
        assert_eq!(
            signatures(&[m("Директор", "Бондаренко Олег Іванович", true), no_name])[1],
            data::signature(MEMBER, "Головний бухгалтер", &SignatoryName::BLANK)
        );
    }

    #[test]
    fn an_order_without_a_number_leaves_the_place_for_it() {
        let date = Date::from_ymd_opt(2026, 12, 20);
        assert_eq!(order(Some(" 15-І "), date), "наказом № 15-І від 20.12.2026");
        assert_eq!(order(Some("15-І"), None), "наказом № 15-І");
        assert_eq!(order(Some(" "), date), "");
        assert_eq!(
            order_basis(Some("15-І"), date),
            "наказ № 15-І від 20.12.2026"
        );
        assert!(order_basis(None, date).contains("№ ______"));
    }

    #[test]
    fn an_empty_commission_leaves_the_places_blank() {
        assert_eq!(
            signatures(&[]),
            vec![
                data::signature(CHAIRMAN, "", &SignatoryName::BLANK),
                data::signature(MEMBER, "", &SignatoryName::BLANK),
                data::signature(MEMBER, "", &SignatoryName::BLANK),
            ]
        );
        let blank = opening(&[], None, "");
        assert!(blank.starts_with(&format!(
            "Комісія у складі: голова комісії — {BLANK}; члени комісії: {BLANK}, {BLANK}, призначена наказом"
        )));
        assert!(blank.ends_with(&format!("матеріально відповідальної особи {BLANK}")));
    }

    #[test]
    fn the_opening_names_the_members_the_order_and_the_responsible_person() {
        let ms = [
            m("Директор", "Бондаренко Олег Іванович", true),
            m("Головний бухгалтер", "", false),
        ];
        assert_eq!(
            opening(
                &ms,
                Some(&Signatory {
                    name: kernel::PersonName::new("Мельник", "Ольга", "Сергіївна"),
                    position: "Комірник".into(),
                }),
                "наказом № 5 від 01.03.2026"
            ),
            format!(
                "Комісія у складі: голова комісії — директор Олег БОНДАРЕНКО; члени комісії: \
                 головний бухгалтер {BLANK}, призначена наказом № 5 від 01.03.2026, у присутності \
                 матеріально відповідальної особи (Ольга МЕЛЬНИК)"
            )
        );
    }
}
