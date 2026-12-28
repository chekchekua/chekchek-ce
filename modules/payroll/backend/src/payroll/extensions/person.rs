//! The tax residence of a natural person («Податковий статус», [`TaxStatusOnPerson`]) on the core
//! card `person`: from which date the person is a resident or a nonresident of Ukraine (пп.
//! 14.1.213 ПКУ), the country and the certificate of residence.
//!
//! The income a tax agent accrues to a nonresident from a source in Ukraine is taxed «за ставками,
//! визначеними для резидентів» (пп. 170.10.1 ПКУ); a lower rate or an exemption of an
//! international treaty is applied by the certificate of residence (п. 103.4 ПКУ). For the wages
//! the accountant states that rate in the row with its article ([`WageTreaty`]); an act under a
//! civil-law or gig contract has a mark of its own. A person without a row is a resident, as every
//! card before the table.

use std::collections::BTreeSet;

use module_sdk_ledger::extension::{Checks, Draft, Extension, Of, Phase, Read};
use module_sdk_ledger::kernel::{Percent, Year, format_date_ua};
use module_sdk_ledger::people::person::Person;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::tax_treaty::{
    LEVY_IS_WITHHELD, RATE_OUT_OF_RANGE, Residence, TreatyRate, certificate_due, is_out_of_range,
    not_confirmed,
};
use module_sdk_ledger::typed::{DocFields, DocTables, FieldEnum, FieldKey, FieldSet, NoFields};

use crate::hr::{Employee, table_rows};

/// The key of the table in the data of the card.
pub(crate) const TAX_STATUSES: &str = "taxStatuses";

/// The tax residence of a person (пп. 14.1.213 ПКУ).
#[derive(FieldEnum, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaxResidence {
    #[value(code = "RESIDENT", label = "Податковий резидент України")]
    Resident,
    #[value(code = "NONRESIDENT", label = "Податковий нерезидент")]
    Nonresident,
}

/// A row of «Податковий статус»: the residence from a date.
#[derive(DocFields, Debug, Clone, PartialEq)]
pub struct TaxStatusRow {
    #[field(label = "Діє з")]
    pub from: Date,
    #[field(label = "Статус")]
    pub residence: TaxResidence,
    #[field(label = "Країна податкового резидентства")]
    pub residence_country: Option<String>,
    #[field(
        label = "Довідка про податкове резидентство",
        hint = "Номер і дата довідки, яку видав податковий орган іншої країни (п. 103.4 ПКУ)"
    )]
    pub residence_certificate: Option<String>,
    #[field(
        label = "Підстава",
        hint = "Документ або дні перебування в Україні (пп. 14.1.213 ПКУ)"
    )]
    pub basis: Option<String>,
    /// The rate a treaty of Ukraine gives the wages; blank is the rate of the Code.
    #[field(
        label = "Ставка договору для зарплати, %",
        ctor = decimal,
        hint = "Ставка ПДФО за міжнародним договором (ст. 103 ПКУ). Договір звільняє зарплату в Україні — 0; залишає податок Україні або ставки немає — порожньо, діє ставка кодексу. Діє менша з двох, військовий збір утримується"
    )]
    pub wage_treaty_rate: Option<Percent>,
    #[field(
        label = "Рік, який підтверджує довідка",
        ctor = int,
        hint = "Довідка за цей рік дає ставку договору доходам цього року і наступного (п. 103.8 ПКУ)"
    )]
    pub residence_certificate_year: Option<Year>,
    #[field(
        label = "Стаття договору й умови",
        hint = "Стаття про роботу за наймом і чому вона дає меншу ставку: дні перебування в Україні, хто роботодавець і хто несе витрати на зарплату"
    )]
    pub wage_treaty_basis: Option<String>,
}

/// The table of the extension.
#[derive(DocTables, Debug, Clone, PartialEq)]
pub struct TaxStatusTables {
    #[table(label = "Податковий статус", rename = "taxStatuses")]
    pub tax_statuses: Vec<TaxStatusRow>,
}

/// The extension of «Фізична особа».
pub struct TaxStatusOnPerson;

impl Extension for TaxStatusOnPerson {
    type On = Of<Person>;
    type Fields = NoFields;
    type Tables = TaxStatusTables;

    /// One status from a date; a nonresident is a resident of a named country; the rate of a treaty
    /// has its certificate and its article.
    fn check(
        _r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        if phase != Phase::Commit {
            return Ok(());
        }
        let (table, f) = (TaxStatusTables::F.tax_statuses, TaxStatusRow::F);
        let mut seen: BTreeSet<Date> = BTreeSet::new();

        for (i, r) in (0..).zip(table_rows(&on.item.data, TAX_STATUSES)) {
            let row = TaxStatusRow::read_draft(r).strict()?;
            if let Some(from) = row.from
                && !seen.insert(from)
            {
                out.error_in(
                    table,
                    i,
                    f.from,
                    format!(
                        "Податковий статус, рядок {}: дата «Діє з» {} повторюється",
                        i + 1,
                        format_date_ua(from)
                    ),
                );
            }
            if row.residence == Some(TaxResidence::Nonresident)
                && row
                    .residence_country
                    .as_ref()
                    .is_none_or(|c| c.trim().is_empty())
            {
                out.error_in(
                    table,
                    i,
                    f.residence_country,
                    format!(
                        "Податковий статус, рядок {}: для нерезидента вкажіть країну податкового резидентства",
                        i + 1
                    ),
                );
            }

            for (field, text) in treaty_errors(&row) {
                let text = format!("Податковий статус, рядок {}: {text}", i + 1);
                out.error_in(table, i, field, text);
            }
        }
        Ok(())
    }
}

/// What a row with the rate of a treaty lacks (п. 103.2, 103.4, 103.8 ПКУ): the field and the text.
fn treaty_errors(row: &TaxStatusRowDraft) -> Vec<(FieldKey<TaxStatusRow>, String)> {
    let f = TaxStatusRow::F;
    let mut out: Vec<(FieldKey<TaxStatusRow>, String)> = Vec::new();
    let Some(rate) = row.wage_treaty_rate else {
        return out;
    };
    if is_out_of_range(rate) {
        out.push((f.wage_treaty_rate.key(), RATE_OUT_OF_RANGE.to_string()));
    }
    if row.residence == Some(TaxResidence::Resident) {
        out.push((
            f.wage_treaty_rate.key(),
            "ставка міжнародного договору діє лише для податкового нерезидента (ст. 103 ПКУ)"
                .to_string(),
        ));
        return out;
    }

    if is_blank(row.residence_certificate.as_deref()) {
        out.push((
            f.residence_certificate.key(),
            "вкажіть довідку про податкове резидентство: без неї діє ставка кодексу (п. 103.4, 103.10 ПКУ)"
                .to_string(),
        ));
    }
    match (row.residence_certificate_year, row.from.map(Year::of)) {
        (None, _) => out.push((
            f.residence_certificate_year.key(),
            "вкажіть рік, який підтверджує довідка: ставка договору діє для доходів цього року і наступного (п. 103.8 ПКУ)"
                .to_string(),
        )),
        (Some(certified), Some(from)) if certified > from => out.push((
            f.residence_certificate_year.key(),
            format!(
                "довідка за {certified} рік не підтверджує статусу для доходів {from} року: додайте рядок, що діє з 01.01.{certified}"
            ),
        )),
        (Some(_), _) => {}
    }
    if is_blank(row.wage_treaty_basis.as_deref()) {
        out.push((
            f.wage_treaty_basis.key(),
            "вкажіть статтю договору й умови, за яких вона дає цю ставку (п. 103.2 ПКУ)"
                .to_string(),
        ));
    }
    out
}

fn is_blank(text: Option<&str>) -> bool {
    text.is_none_or(|t| t.trim().is_empty())
}

/// The rows of «Податковий статус» of the card by date: from which day the person is a nonresident
/// (`true`) or a resident.
pub(crate) fn tax_residence(card: &Row) -> Result<Vec<(Date, bool)>> {
    let mut out = Vec::new();
    for r in table_rows(card, TAX_STATUSES) {
        let row = TaxStatusRow::read_draft(r).strict()?;
        if let (Some(from), Some(status)) = (row.from, row.residence) {
            out.push((from, status == TaxResidence::Nonresident));
        }
    }
    out.sort_unstable();
    Ok(out)
}

/// A person who is a nonresident on a date.
#[derive(Debug, Clone, PartialEq)]
pub struct Nonresident {
    country: Option<String>,
    certificate: Option<String>,
    treaty: Option<WageTreaty>,
}

/// The relief of a treaty the card states for the wages.
#[derive(Debug, Clone, PartialEq)]
pub struct WageTreaty {
    rate: TreatyRate,
    /// The year the certificate confirms.
    certified: Year,
    /// The article of the treaty and its conditions.
    basis: String,
}

impl WageTreaty {
    /// The relief of a row; `None` when the row states no rate.
    fn of_row(row: &TaxStatusRowDraft) -> Option<Self> {
        Some(WageTreaty {
            // A blank rate is no relief here, unlike a marked document.
            rate: TreatyRate::stated(Some(row.wage_treaty_rate?)),
            // The card of such a row is not saved without the year and the article.
            certified: row.residence_certificate_year?,
            basis: row.wage_treaty_basis.clone()?,
        })
    }

    /// The rate for the income of the year `income`; `None` when the certificate is for another
    /// year (п. 103.8, 103.10 ПКУ).
    pub fn rate_in(&self, income: Year) -> Option<TreatyRate> {
        Residence::of(income, self.certified)
            .gives_relief()
            .then_some(self.rate)
    }
}

impl Nonresident {
    /// The nonresident behind an employee record on a date; `None` for a resident.
    pub fn of(
        ctx: &dyn module_sdk_ledger::BoundedReads,
        emp: &Employee,
        on: Date,
    ) -> Result<Option<Self>> {
        let card = emp.person_card(ctx)?;
        let mut last: Option<TaxStatusRowDraft> = None;
        for r in table_rows(&card.data, TAX_STATUSES) {
            let row = TaxStatusRow::read_draft(r).strict()?;
            if row.from.is_some_and(|from| {
                from <= on && last.as_ref().is_none_or(|l| l.from <= Some(from))
            }) {
                last = Some(row);
            }
        }
        Ok(last
            .filter(|r| r.residence == Some(TaxResidence::Nonresident))
            .map(|r| Nonresident {
                treaty: WageTreaty::of_row(&r),
                country: r.residence_country.filter(|c| !c.trim().is_empty()),
                certificate: r.residence_certificate.filter(|c| !c.trim().is_empty()),
            }))
    }

    /// The relief of a treaty for the wages.
    pub fn wage_treaty(&self) -> Option<&WageTreaty> {
        self.treaty.as_ref()
    }

    /// « (Польща)». The card of a nonresident is not saved without a country.
    fn in_country(&self) -> String {
        match &self.country {
            Some(c) => format!(" ({c})"),
            None => String::new(),
        }
    }

    /// What an act of the performer says of its taxes, withheld at the rates of residents.
    pub fn act_text(&self, name: &str, pdfo: &str, levy: &str) -> String {
        let country = self.in_country();
        let certificate = match &self.certificate {
            Some(c) => format!("У картці є довідка «{c}»"),
            None => "Довідки про податкове резидентство в картці немає".to_string(),
        };
        format!(
            "{name}: податковий нерезидент{country}. Утримано ПДФО {pdfo} % і військовий збір {levy} % — за ставками для резидентів (пп. 170.10.1 ПКУ). {certificate}. Якщо виконавець подав легалізовану довідку і договір про уникнення подвійного оподаткування дає меншу ставку чи звільнення, позначте в акті «Міжнародний договір (ст. 103 ПКУ)»"
        )
    }

    /// What the payroll says of the wages of the year `income` taxed at the rates of the Code.
    pub fn text(&self, name: &str, income: Year) -> String {
        let country = self.in_country();
        let relief = match (&self.treaty, &self.certificate) {
            (Some(treaty), _) => format!("{}.", not_confirmed(income, treaty.certified)),
            (None, certificate) => {
                let certificate = match certificate {
                    Some(c) => {
                        format!("Довідка «{c}» без ставки договору на розрахунок не впливає")
                    }
                    None => "Довідки про податкове резидентство в картці немає".to_string(),
                };
                format!(
                    "Якщо договір про уникнення подвійного оподаткування дає зарплаті меншу ставку чи звільнення, внесіть у картку фізичної особи, «Податковий статус», ставку договору, довідку, рік, який вона підтверджує, і статтю договору (п. 103.2, 103.4 ПКУ). {certificate}."
                )
            }
        };
        format!(
            "{name}: податковий нерезидент{country}. ПДФО і військовий збір пораховано за ставками для резидентів (пп. 170.10.1 ПКУ). {relief}"
        )
    }

    /// What the payroll says of the wages of the year `income` taxed at the rate `applied`, the
    /// smaller of the rate of the treaty and `of_code`; `None` when the treaty does not apply.
    pub fn treaty_text(
        &self,
        name: &str,
        income: Year,
        (applied, of_code): (Percent, Percent),
    ) -> Option<String> {
        let treaty = self.treaty.as_ref()?;
        treaty.rate_in(income)?;
        let country = self.in_country();
        let (rate, basis) = (
            applied.value().normalize().to_string().replace('.', ","),
            treaty.basis.trim(),
        );
        let later = Residence::of(income, treaty.certified) == Residence::ConfirmedLater;
        let due = if later && applied < of_code {
            format!(". {}", certificate_due(income, of_code))
        } else {
            String::new()
        };
        Some(format!(
            "{name}: податковий нерезидент{country}. ПДФО пораховано за ставкою {rate} % — меншою зі ставок міжнародного договору й кодексу. Підстава в картці: {basis}. Чи виконано умови статті, перевіряє бухгалтер (п. 103.2, 103.4 ПКУ). {LEVY_IS_WITHHELD}{due}"
        ))
    }
}
