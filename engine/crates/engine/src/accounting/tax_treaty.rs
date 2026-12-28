//! The relief of a treaty on the avoidance of double taxation for the income of a nonresident
//! (ст. 103 ПКУ), one for every document that withholds his ПДФО: the purchase of movable property
//! ([`crate::movable_sale`]), the act under a civil-law or gig contract.
//!
//! The payer applies «звільнення від оподаткування або зменшену ставку податку» himself (п. 103.2)
//! when the nonresident gave a certificate of his residence (п. 103.4); without it the income is
//! taxed by the law of Ukraine (п. 103.10). So the mark in a document needs the country, the date and
//! the year of the certificate. The rate of the treaty is what the accountant states, an exemption by
//! default; a treaty never raises the tax, so the smaller of its rate and the rate of the Code
//! applies. The military levy is withheld all the same: the tax authority reads the treaties as not
//! covering it (a position, not a norm).
//!
//! What a certificate is good for is counted by the year it confirms ([`Residence`]): the rate of
//! the treaty applies to the income of that year, and to the income of the next one with the
//! condition that the certificate for it is given after its end (п. 103.8 ПКУ). The year is stated:
//! the date does not tell it, because the certificate given in January is for the year before. A
//! document without the year takes that of the date and says so ([`Certificate`]).

use kernel::{Date, Percent, Year};

use crate::error::FieldError;

/// What a document says of the levy next to the treaty relief.
pub const LEVY_IS_WITHHELD: &str = "Військовий збір програма утримує: податкова вважає, що договори на нього не поширюються (ЗІР 103.02 № 43401)";

/// The rate of the ПДФО a treaty gives the income.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct TreatyRate(Percent);

impl TreatyRate {
    /// The rate stated in a document; blank is an exemption.
    pub fn stated(rate: Option<Percent>) -> Self {
        match rate {
            Some(rate) => TreatyRate(rate),
            None => TreatyRate(Percent::ZERO),
        }
    }

    pub fn percent(self) -> Percent {
        self.0
    }

    /// The rate that applies instead of `of_code`: the smaller of the two.
    pub fn applied(self, of_code: Percent) -> Percent {
        self.0.min(of_code)
    }
}

/// Why a rate of a treaty is refused.
pub const RATE_OUT_OF_RANGE: &str = "Ставка податку за міжнародним договором — від 0 до 100 %";

/// Whether a stated rate cannot be a rate of a tax.
pub fn is_out_of_range(rate: Percent) -> bool {
    rate < Percent::ZERO || rate > Percent::HUNDRED
}

/// Why the certificate for the year `certified` gives no relief to the income of the year `income`.
pub fn not_confirmed(income: Year, certified: Year) -> String {
    let (income, certified) = (income.get(), certified.get());
    format!(
        "Довідка за {certified} рік не дає права на ставку договору для доходів {income} року: потрібна довідка за {income} рік або за попередній, {} (п. 103.8, 103.10 ПКУ)",
        income - 1
    )
}

/// What a certificate of residence says of the income of a year.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Residence {
    /// The certificate is for the year of the income.
    Confirmed,
    /// The certificate is for the year before: the treaty applies, and the certificate for the year
    /// of the income is due after its end («довідки з інформацією за попередній звітний податковий
    /// період (рік)», п. 103.8 ПКУ).
    ConfirmedLater,
    /// The certificate is for another year: the income is taxed by the Code (п. 103.10 ПКУ).
    NotConfirmed,
}

impl Residence {
    /// The income of the year `income` with a certificate for the year `certified`.
    pub fn of(income: Year, certified: Year) -> Self {
        match income.get() - certified.get() {
            0 => Residence::Confirmed,
            1 => Residence::ConfirmedLater,
            _ => Residence::NotConfirmed,
        }
    }

    /// Whether the rate of the treaty applies.
    pub fn gives_relief(self) -> bool {
        match self {
            Residence::Confirmed | Residence::ConfirmedLater => true,
            Residence::NotConfirmed => false,
        }
    }
}

/// What the accountant has to do after the end of the year `income` for the relief given by the
/// certificate for the year before ([`Residence::ConfirmedLater`]); `of_code` is the rate that
/// applies without the certificate.
pub fn certificate_due(income: Year, of_code: Percent) -> String {
    let (income, certified) = (income.get(), income.get() - 1);
    let of_code = of_code.value().normalize().to_string().replace('.', ",");
    format!(
        "Ставку договору застосовано за довідкою за {certified} рік. Після закінчення {income} року отримайте довідку за {income} рік (п. 103.8 ПКУ). Без неї доходи {income} року оподатковуються за ставкою кодексу, {of_code} % (п. 103.10): податок треба буде донарахувати"
    )
}

/// The certificate a document states.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Certificate {
    pub date: Option<Date>,
    /// The year it confirms; blank in the documents saved before the field was there.
    pub year: Option<Year>,
}

impl Certificate {
    /// The year the certificate confirms for the income of the year `income`: the stated one, else
    /// the year of its date. One given after the year of the income is then taken as given for that
    /// year (п. 103.8 ПКУ).
    pub fn certified(self, income: Year) -> Option<Year> {
        let by_date = || self.date.map(|date| Year::of(date).min(income));
        self.year.or_else(by_date)
    }

    /// What a document with the relief says of its certificate, each sentence after «. »: the year
    /// the program took from the date, why the certificate of a posted document gives no relief
    /// ([`not_confirmed`]) and the certificate due after the end of the year
    /// ([`certificate_due`]). Empty when the rate `applied` is not below `of_code`.
    pub fn remarks(self, income: Date, (applied, of_code): (Percent, Percent)) -> String {
        let income = Year::of(income);
        let Some(certified) = self.certified(income).filter(|_| applied < of_code) else {
            return String::new();
        };

        let of_year = self.year.is_none().then(|| year_not_stated(certified));
        let of_certificate = match Residence::of(income, certified) {
            Residence::Confirmed => None,
            Residence::ConfirmedLater => Some(certificate_due(income, of_code)),
            Residence::NotConfirmed => Some(not_confirmed(income, certified)),
        };
        [of_year, of_certificate]
            .into_iter()
            .flatten()
            .map(|sentence| format!(". {sentence}"))
            .collect()
    }
}

/// The year of the certificate is that of its date: a certificate given in January usually confirms
/// the year before, and it would then serve a year longer than п. 103.8 ПКУ lets it.
fn year_not_stated(taken: Year) -> String {
    format!(
        "Вкажіть «Рік, який підтверджує довідка»: зараз програма взяла {taken} рік з її дати. Довідка, видана на початку року, звичайно підтверджує попередній рік, і тоді ставка договору діє на рік менше (п. 103.8 ПКУ)"
    )
}

/// The fields of a document that state the treaty relief, with their values.
pub struct Statement<'a> {
    pub rate: (&'a str, Option<Percent>),
    /// The field of the country of the certificate and whether it is given.
    pub country: (&'a str, bool),
    /// The field of the date of the certificate and the date.
    pub date: (&'a str, Option<Date>),
    /// The field of the year the certificate confirms and the year.
    pub year: (&'a str, Option<Year>),
    /// The date of the income.
    pub income: Date,
    /// Whether the document is posted already. The program did not always check the year of the
    /// certificate, so a posted document is reposted with a warning ([`Certificate::remarks`]).
    pub is_posted: bool,
}

impl Statement<'_> {
    /// The errors of a marked document: no certificate (п. 103.4, 103.10 ПКУ) or one for another
    /// year (п. 103.8), a rate out of range.
    pub fn errors(&self) -> Vec<FieldError> {
        let (date_field, date) = self.date;
        let mut out: Vec<FieldError> = [self.country, (date_field, date.is_some())]
            .into_iter()
            .filter(|(_, given)| !given)
            .map(|(field, _)| {
                FieldError::new(
                    field,
                    "Вкажіть країну й дату довідки про резидентство: без неї звільнення за міжнародним договором немає, і ПДФО утримується (п. 103.4, 103.10 ПКУ)",
                )
            })
            .collect();

        let (year_field, year) = self.year;
        let income = Year::of(self.income);
        let certified = Certificate { date, year }.certified(income);
        if let Some(certified) = certified
            && !self.is_posted
            && !Residence::of(income, certified).gives_relief()
        {
            let field = if year.is_some() {
                year_field
            } else {
                date_field
            };
            out.push(FieldError::new(field, not_confirmed(income, certified)));
        }
        if let Some((year, given)) = year.zip(date)
            && year > Year::of(given)
        {
            out.push(FieldError::new(
                year_field,
                "Довідка не підтверджує року, який на її дату ще не почався: перевірте рік і дату довідки",
            ));
        }

        let (field, rate) = self.rate;
        if rate.is_some_and(is_out_of_range) {
            out.push(FieldError::new(field, RATE_OUT_OF_RANGE));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn year(y: i32) -> Year {
        Year::new(y).unwrap()
    }

    /// П. 103.8 ПКУ: a certificate serves the income of its year and of the next one.
    #[test]
    fn a_certificate_serves_its_year_and_the_next_one() {
        let income = year(2027);
        assert_eq!(Residence::of(income, year(2027)), Residence::Confirmed);
        assert_eq!(Residence::of(income, year(2026)), Residence::ConfirmedLater);
        assert_eq!(Residence::of(income, year(2025)), Residence::NotConfirmed);
        assert_eq!(Residence::of(income, year(2028)), Residence::NotConfirmed);
    }

    fn certificate(date: (i32, u32, u32), year: Option<Year>) -> Certificate {
        Certificate {
            date: Date::from_ymd_opt(date.0, date.1, date.2),
            year,
        }
    }

    #[test]
    fn a_certificate_without_its_year_is_for_that_of_its_date() {
        let certified = |date| certificate(date, None).certified(year(2026));
        assert_eq!(certified((2027, 1, 20)), Some(year(2026)));
        assert_eq!(certified((2025, 11, 3)), Some(year(2025)));
    }

    /// Given on 15.01.2026 for the year 2025: it serves 2025 and 2026, not 2027.
    #[test]
    fn the_stated_year_comes_before_that_of_the_date() {
        let given = certificate((2026, 1, 15), Some(year(2025)));
        let of = |income| Residence::of(income, given.certified(income).unwrap());
        assert_eq!(of(year(2026)), Residence::ConfirmedLater);
        assert_eq!(of(year(2027)), Residence::NotConfirmed);
    }
}
