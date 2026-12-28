//! Who signs a warehouse act and whether the act has a commission: one rule for every form, by the
//! kind of the organization.
//!
//! * **A legal entity**: the commission, the approval of the head and the materially responsible
//!   person, always, with blank places for what is not known (Положення № 879 розд. II п. 1, 18).
//! * **An entrepreneur** is bound neither by Закон № 996-XIV (ст. 2 ч. 1) nor by Положення № 879
//!   (розд. I п. 2): both are for legal entities. He answers for his goods himself (Цивільний кодекс
//!   ст. 52, 322), so a form that names no employee names him, with his status instead of a position,
//!   and without a commission he alone signs what he drew up (Порядок № 496 розд. II п. 5:
//!   «самостійно складеного ФОП документа»). A commission or an employee he did name signs as
//!   anywhere else.

use engine::Party;
use engine::people::Signatory;
use serde_json::Value;

use crate::commission::{self, Member};
use crate::data::{self, ENTREPRENEUR_POSITION};

/// The role of the person who drew the act up without a commission.
const DREW_UP: &str = "Склав";

/// The least number of members of a commission: one person is not a commission.
const LEAST_MEMBERS: usize = 2;

/// The entrepreneur `org` as a signatory: the name and the status; `None` for a legal entity.
pub fn entrepreneur(org: &Party) -> Option<Signatory> {
    data::is_entrepreneur(org).then(|| Signatory {
        name: kernel::PersonName::parse_text(&org.director),
        position: ENTREPRENEUR_POSITION.to_string(),
    })
}

/// Who answers for the goods: the employee `named`, otherwise the entrepreneur himself; `None` for a
/// legal entity that names nobody.
pub fn responsible(org: &Party, named: Option<Signatory>) -> Option<Signatory> {
    named.or_else(|| entrepreneur(org))
}

/// The only signature, for the role `role`, of a form where the entrepreneur does everything
/// himself; `None` for a legal entity and when some of the persons `named` is an employee.
pub fn alone(org: &Party, named: &[Option<&Signatory>], role: &str) -> Option<data::Signature> {
    if named.iter().any(Option::is_some) {
        return None;
    }
    entrepreneur(org).map(|own| data::Signature::of(role, Some(&own)))
}

/// The signatories of an act that a commission draws up.
#[derive(Debug, Clone, PartialEq)]
pub struct ActSigners {
    /// `None` for a legal entity.
    entrepreneur: Option<Signatory>,
    members: Vec<Member>,
    /// The employee named as the materially responsible person.
    named: Option<Signatory>,
    /// The order that appointed the commission; blank leaves its place to the hand.
    order: String,
}

impl ActSigners {
    /// The signatories of an act of `org`: the `members` of its commission
    /// ([`commission::members_of`]) and the employee `named` as the materially responsible person.
    pub fn of(org: &Party, members: Vec<Member>, named: Option<Signatory>) -> Self {
        ActSigners {
            entrepreneur: entrepreneur(org),
            members,
            named,
            order: String::new(),
        }
    }

    /// The commission is appointed by `order` ([`commission::order`]: «наказом № 15-І від
    /// 20.12.2026»).
    pub fn appointed_by(mut self, order: String) -> Self {
        self.order = order;
        self
    }

    /// Whether the form has a commission, its order and the approval of the head: always for a legal
    /// entity, for an entrepreneur only when he named one.
    pub fn has_commission(&self) -> bool {
        self.entrepreneur.is_none() || self.members.len() >= LEAST_MEMBERS
    }

    /// Who answers for the goods ([`responsible`]).
    pub fn responsible(&self) -> Option<&Signatory> {
        self.named.as_ref().or(self.entrepreneur.as_ref())
    }

    /// Whether the entrepreneur answers for his own goods: the owner gives no receipt to himself.
    pub fn answers_himself(&self) -> bool {
        self.named.is_none() && self.entrepreneur.is_some()
    }

    /// The first sentence of an act: «Комісія у складі: … склала цей акт про те, що `about`», without
    /// a commission «Цей акт складено про те, що `about`».
    pub fn statement(&self, about: &str) -> String {
        if self.has_commission() {
            format!("{} склала цей акт про те, що {about}", self.convened())
        } else {
            format!("Цей акт складено про те, що {about}")
        }
    }

    /// «Комісія у складі: …» ([`commission::opening`]), for a form with a sentence of its own.
    pub fn convened(&self) -> String {
        commission::opening(&self.members, self.responsible(), &self.order)
    }

    /// Those who drew the form up: the commission, or the entrepreneur for the role `role`. The
    /// places of a commission of an entrepreneur are as many as he named; its only member signs
    /// without a role, because one person is no commission.
    pub fn drew_up_as(&self, role: &str) -> Vec<Value> {
        let Some(own) = &self.entrepreneur else {
            return commission::signatures(&self.members);
        };
        let in_commission = self.has_commission();
        let mut out = Vec::new();
        if !in_commission {
            out.push(data::signatory_signature(role, Some(own)));
        }
        out.extend(self.members.iter().map(|m| {
            let role = match (in_commission, m.chairman) {
                (false, _) => "",
                (true, true) => commission::CHAIRMAN,
                (true, false) => commission::MEMBER,
            };
            data::signature(role, &m.position, &m.signed_name())
        }));
        out
    }

    /// The materially responsible person who signs apart from those who drew the act up; `None` if
    /// nobody is named, or if the entrepreneur has already signed the act as its author.
    pub fn apart(&self) -> Option<&Signatory> {
        if self.has_commission() {
            self.responsible()
        } else {
            self.named.as_ref()
        }
    }

    /// The signatures of an act: those who drew it up and the materially responsible person for the
    /// role `role`. A legal entity always has the line of that person, blank to sign by hand.
    pub fn signatures(&self, role: &str) -> Vec<Value> {
        let mut out = self.drew_up_as(DREW_UP);
        let apart = self.apart();
        if self.entrepreneur.is_none() || apart.is_some() {
            out.push(data::signatory_signature(role, apart));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::print::PartyPerson;
    use pretty_assertions::assert_eq;

    const ROLE: &str = "Матеріально відповідальна особа";

    fn org(person: PartyPerson) -> Party {
        Party {
            person: Some(person),
            director: "Тестова Олена Іванівна".into(),
            ..Party::default()
        }
    }

    fn member(name: &str, chairman: bool) -> Member {
        Member {
            position: "Продавець".into(),
            name: name.into(),
            chairman,
        }
    }

    fn keeper() -> Signatory {
        Signatory {
            name: kernel::PersonName::new("Мельник", "Ольга", "Сергіївна"),
            position: "Комірник".into(),
        }
    }

    fn roles(signatures: &[Value]) -> Vec<(&str, &str)> {
        signatures
            .iter()
            .map(|s| (s["role"].as_str().unwrap(), s["name"].as_str().unwrap()))
            .collect()
    }

    #[test]
    fn an_entrepreneur_without_employees_signs_alone() {
        let s = ActSigners::of(&org(PartyPerson::Entrepreneur), Vec::new(), None);
        assert!(!s.has_commission());
        assert!(s.answers_himself());
        assert_eq!(roles(&s.signatures(ROLE)), [("Склав", "Олена ТЕСТОВА")]);
        assert_eq!(
            s.statement("товар підлягає списанню."),
            "Цей акт складено про те, що товар підлягає списанню."
        );
    }

    #[test]
    fn a_named_employee_signs_beside_the_entrepreneur() {
        let s = ActSigners::of(&org(PartyPerson::Entrepreneur), Vec::new(), Some(keeper()));
        assert!(!s.answers_himself());
        assert_eq!(
            roles(&s.signatures(ROLE)),
            [("Склав", "Олена ТЕСТОВА"), (ROLE, "Ольга МЕЛЬНИК")]
        );
    }

    #[test]
    fn a_commission_of_an_entrepreneur_has_no_blank_places() {
        let two = vec![
            member("Бондар Олег Іванович", true),
            member("Литвин Ірина Павлівна", false),
        ];
        let s = ActSigners::of(&org(PartyPerson::Entrepreneur), two, None);
        assert!(s.has_commission());
        assert_eq!(
            roles(&s.signatures(ROLE)),
            [
                (commission::CHAIRMAN, "Олег БОНДАР"),
                (commission::MEMBER, "Ірина ЛИТВИН"),
                (ROLE, "Олена ТЕСТОВА"),
            ]
        );
    }

    #[test]
    fn one_person_is_no_commission() {
        let one = vec![member("Бондар Олег Іванович", true)];
        let s = ActSigners::of(&org(PartyPerson::Entrepreneur), one, None);
        assert!(!s.has_commission());
        assert_eq!(
            roles(&s.signatures(ROLE)),
            [("Склав", "Олена ТЕСТОВА"), ("", "Олег БОНДАР")]
        );
    }

    #[test]
    fn a_legal_entity_keeps_the_blank_places() {
        let s = ActSigners::of(&org(PartyPerson::Legal), Vec::new(), None);
        assert!(s.has_commission());
        assert!(!s.answers_himself());
        let mut same = commission::signatures(&[]);
        same.push(data::signatory_signature(ROLE, None));
        assert_eq!(s.signatures(ROLE), same);
        assert_eq!(s.convened(), commission::opening(&[], None, ""));

        let order = "наказом № 15-І від 20.12.2026";
        assert_eq!(
            s.appointed_by(order.into()).convened(),
            commission::opening(&[], None, order)
        );
    }
}
