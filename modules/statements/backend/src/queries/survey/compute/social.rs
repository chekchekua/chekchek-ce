//! Гр. 10 of № 1-підприємництво: the employer's ЄСВ by КВЕД class, by person.

use std::collections::BTreeMap;

use module_sdk_ledger::ports::EmployerContribution;
use module_sdk_ledger::prelude::*;

use super::{Activity, Survey};
use crate::queries::survey::attrs::Attrs;

/// The employer's ЄСВ (гр. 10) by КВЕД class, by person. The Роз'яснення Держстату від 10.07.2025
/// № 19.1.2-12/33-25 read гр. 10 by the people of each activity: розд. IV п. 11 says «суму єдиного
/// внеску на загальнообов'язкове державне соціальне страхування всіх працівників підприємства, що
/// сплачується роботодавцем»; розд. I п. 2 says the form is made «з використанням регістрів
/// бухгалтерського обліку»; a proportion is provided only for the workers of several activities
/// (розд. IV п. 2). The entries Дт 23 / 91–94 Кт 651 have no employee, so:
/// 1. the ЄСВ of the costs of a document that the payroll charged by person
///    ([`module_sdk_ledger::ports::Staffing::employer_contributions`]) goes to its persons in
///    proportion to their contributions in the document ([`social_by_person`]);
/// 2. a person's contribution goes where their pay (гр. 9) went, in the same proportion; for a
///    person without pay in the year it goes to the class on their card ([`spread_social`]);
/// 3. the rest (a contribution without a person: a manual entry, a closing document) goes in
///    proportion to гр. 9 of the people whose contribution is not known by person, and when there
///    are none, in proportion to the whole гр. 9.
pub(super) fn social_by_activity(
    ctx: &ReadCtx<'_>,
    s: &mut Survey,
    a: &mut Attrs,
    social: &BTreeMap<Id, Amount>,
    contributions: &[EmployerContribution],
) -> Result<()> {
    if social.values().all(|v| v.is_zero()) {
        return Ok(());
    }
    let mut persons: BTreeMap<Id, BTreeMap<String, Amount>> = BTreeMap::new();
    for c in contributions {
        *persons
            .entry(c.document)
            .or_default()
            .entry(c.employee.to_string())
            .or_default() += c.amount;
    }
    let (by_person, rest) = social_by_person(social, &persons)?;
    let main = s.main_kved.clone();
    s.activity(Some(main.clone()));
    let mut homes = BTreeMap::new();
    for p in by_person.keys() {
        if s.activities
            .values()
            .any(|x| x.labor_by_person.contains_key(p))
        {
            continue;
        }
        let kved = a.kved_of(ctx, &[&Some(p.clone())])?;
        // saturate: a card without a class uses the main class, as [`Survey::activity`] does
        let code = kved.as_ref().map_or(main.0.clone(), |k| k.0.clone());
        s.activity(kved);
        homes.insert(p.clone(), code);
    }
    spread_social(&mut s.activities, &by_person, rest, &homes, &main.0)
}

/// Weights [`Amount::allocate`] can spread by without a share of the wrong sign: not all zero,
/// none of the sign opposite to their sum.
fn same_sign(w: &[Amount]) -> bool {
    let sum = w.iter().fold(Amount::ZERO, |x, y| x + *y);
    !sum.is_zero()
        && w.iter()
            .all(|x| x.is_zero() || x.is_negative() == sum.is_negative())
}

/// `total` in the proportion of the amounts `w` ([`Amount::allocate`]).
fn spread(total: Amount, w: &[Amount]) -> Result<Vec<Amount>> {
    let weights: Vec<_> = w.iter().map(|x| x.decimal()).collect();
    Ok(Amount::allocate(total, &weights)?)
}

/// Splits the ЄСВ of the costs by document (`social`) between the persons that the payroll charged
/// it to in the document (`persons`: document → person → contribution), in proportion to their
/// contributions. The second value is the ЄСВ of the documents without persons (or with
/// contributions of both signs, a reversal mixed with an accrual).
fn social_by_person(
    social: &BTreeMap<Id, Amount>,
    persons: &BTreeMap<Id, BTreeMap<String, Amount>>,
) -> Result<(BTreeMap<String, Amount>, Amount)> {
    let mut out: BTreeMap<String, Amount> = BTreeMap::new();
    let mut rest = Amount::ZERO;
    for (doc, total) in social {
        let Some(ps) = persons.get(doc) else {
            rest += *total;
            continue;
        };
        let w: Vec<Amount> = ps.values().copied().collect();
        if !same_sign(&w) {
            rest += *total;
            continue;
        }
        for (p, v) in ps.keys().zip(spread(*total, &w)?) {
            *out.entry(p.clone()).or_default() += v;
        }
    }
    Ok((out, rest))
}

/// Гр. 10 of every class: each employee's contribution is spread over the classes in proportion to
/// their pay (`homes` gives the class of an employee without pay); the `rest` is spread in
/// proportion to the pay of the employees without a known contribution, otherwise to the whole pay,
/// and otherwise goes to the `main` class.
fn spread_social(
    activities: &mut BTreeMap<String, Activity>,
    by_person: &BTreeMap<String, Amount>,
    rest: Amount,
    homes: &BTreeMap<String, String>,
    main: &str,
) -> Result<()> {
    let keys: Vec<String> = activities.keys().cloned().collect();
    let zeros =
        || -> BTreeMap<String, Amount> { keys.iter().map(|k| (k.clone(), Amount::ZERO)).collect() };
    let (mut social, mut covered) = (zeros(), zeros());
    for (p, v) in by_person {
        let pay: Vec<Amount> = keys
            .iter()
            .map(|k| {
                let paid = activities[k].labor_by_person.get(p);
                // saturate: a class in which the person has no pay gets zero weight
                paid.copied().unwrap_or(Amount::ZERO)
            })
            .collect();
        if same_sign(&pay) {
            for ((k, part), paid) in keys.iter().zip(spread(*v, &pay)?).zip(&pay) {
                *social.entry(k.clone()).or_default() += part;
                *covered.entry(k.clone()).or_default() += *paid;
            }
        } else {
            // saturate: an employee without pay in the year gets the class on their card (`homes`);
            // an employee whose pay has both signs gets the main class (Роз'яснення, розд. I.6,
            // IV.2)
            let home = homes.get(p).map_or(main, String::as_str);
            *social.entry(home.to_string()).or_default() += *v;
        }
    }
    if !rest.is_zero() {
        let free: Vec<Amount> = keys
            .iter()
            .map(|k| activities[k].labor - covered[k])
            .collect();
        let all: Vec<Amount> = keys.iter().map(|k| activities[k].labor).collect();
        match [free, all].into_iter().find(|w| same_sign(w)) {
            Some(w) => {
                for (k, part) in keys.iter().zip(spread(rest, &w)?) {
                    *social.entry(k.clone()).or_default() += part;
                }
            }
            None => *social.entry(main.to_string()).or_default() += rest,
        }
    }
    for (k, v) in social {
        activities.entry(k).or_default().social = v;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amt(v: &str) -> Amount {
        v.parse().unwrap()
    }

    /// A КВЕД class: its code, гр. 9 and гр. 9 by person.
    type Class<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

    fn classes(pay: &[Class<'_>]) -> BTreeMap<String, Activity> {
        pay.iter()
            .map(|(k, labor, people)| {
                let act = Activity {
                    labor: amt(labor),
                    labor_by_person: people
                        .iter()
                        .map(|(p, v)| (p.to_string(), amt(v)))
                        .collect(),
                    ..Default::default()
                };
                (k.to_string(), act)
            })
            .collect()
    }

    fn social_of(acts: &BTreeMap<String, Activity>) -> Vec<(String, Amount)> {
        acts.iter().map(|(k, a)| (k.clone(), a.social)).collect()
    }

    /// The example of `enterprise-survey-it-company-2026`: the gig specialist of 62.02 gets 12 ×
    /// 1 902,34 = 22 828,08 by person; the manual entry of 160 482,52 without an employee goes by
    /// the pay of the employees without a known contribution, all of it to 62.01.
    #[test]
    fn social_by_person_then_the_rest_by_the_pay_not_covered() {
        let mut acts = classes(&[
            ("62.01", "4735000", &[("s1", "4690000"), ("cph", "45000")]),
            ("62.02", "960000", &[("gig", "960000")]),
        ]);
        let by_person = BTreeMap::from([("gig".to_string(), amt("22828.08"))]);
        spread_social(
            &mut acts,
            &by_person,
            amt("160482.52"),
            &BTreeMap::new(),
            "62.01",
        )
        .unwrap();
        assert_eq!(
            social_of(&acts),
            vec![
                ("62.01".to_string(), amt("160482.52")),
                ("62.02".to_string(), amt("22828.08")),
            ]
        );
    }

    /// Without employees, the split is in proportion to гр. 9: 183 310,60 × 960 000 / 5 695 000 =
    /// 30 900,4699 → 30 900,47; 62.01 gets 152 410,13.
    #[test]
    fn social_without_persons_by_the_pay() {
        let mut acts = classes(&[("62.01", "4735000", &[]), ("62.02", "960000", &[])]);
        spread_social(
            &mut acts,
            &BTreeMap::new(),
            amt("183310.60"),
            &BTreeMap::new(),
            "62.01",
        )
        .unwrap();
        assert_eq!(
            social_of(&acts),
            vec![
                ("62.01".to_string(), amt("152410.13")),
                ("62.02".to_string(), amt("30900.47")),
            ]
        );
    }

    /// An employee in two classes is split by their pay in each; an employee without pay goes to
    /// the class on their card.
    #[test]
    fn social_of_a_person_follows_his_pay() {
        let mut acts = classes(&[
            ("10.71", "300", &[("w", "300")]),
            ("49.41", "100", &[("w", "100")]),
        ]);
        let by_person = BTreeMap::from([("w".to_string(), amt("88")), ("x".to_string(), amt("5"))]);
        let homes = BTreeMap::from([("x".to_string(), "49.41".to_string())]);
        spread_social(&mut acts, &by_person, Amount::ZERO, &homes, "10.71").unwrap();
        assert_eq!(
            social_of(&acts),
            vec![
                ("10.71".to_string(), amt("66")),
                ("49.41".to_string(), amt("27"))
            ]
        );
    }

    /// A document with employees is split by their contributions; a document without them, or with
    /// contributions of both signs, goes to the rest.
    #[test]
    fn social_of_documents_by_person() {
        let (d1, d2, d3) = (Id::new(), Id::new(), Id::new());
        let social = BTreeMap::from([(d1, amt("300")), (d2, amt("50")), (d3, amt("10"))]);
        let persons = BTreeMap::from([
            (
                d1,
                BTreeMap::from([("a".to_string(), amt("200")), ("b".to_string(), amt("100"))]),
            ),
            (
                d3,
                BTreeMap::from([("a".to_string(), amt("20")), ("b".to_string(), amt("-10"))]),
            ),
        ]);
        let (by_person, rest) = social_by_person(&social, &persons).unwrap();
        assert_eq!(
            by_person,
            BTreeMap::from([("a".to_string(), amt("200")), ("b".to_string(), amt("100"))])
        );
        assert_eq!(rest, amt("60"));
    }
}
