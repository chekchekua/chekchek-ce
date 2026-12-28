//! J0302006 «Податкова декларація екологічного податку» (наказ Мінфіну від 17.08.2015 № 715 у ред.
//! наказу від 07.09.2023 № 488): filed quarterly where the sources are (п. 250.1, 250.2 ПКУ), with
//! an annex for every source: додаток 1 J0320106 of its emissions into the air, додаток 2 J0320206
//! of its discharges into water, додаток 3 J0320306 of the waste placed there. Додаток 5 J0320506,
//! of the sources of ionizing radiation bought in the quarter, is filed only where the payer is
//! registered (пп. 250.2.3). When the sources are elsewhere, a copy of the return goes to the
//! payer's own office (п. 250.8).
//!
//! The form changed under наказ Мінфіну від 08.06.2026 № 300 (ОВУ від 10.07.2026): from the IV
//! quarter of 2026 (п. 46.6 ПКУ) the return is due on the new form, but the ДПС has not published
//! its XSD, so the file is still J0302006, with a warning.

use module_sdk_ledger::prelude::*;
use module_sdk_ledger::xml::InYear;
use module_sdk_ledger::xml::PayerKind;
use module_sdk_ledger::xml::forms::{
    Dec0, Dec1, Dec2, Fixed, Int, J0302006, J0302006Required, J0320106, J0320106Required, J0320206,
    J0320206Required, J0320306, J0320306Required, J0320506, J0320506Required,
};
use module_sdk_ledger::xml::registry;
use module_sdk_ledger::xml::{Check, DocState, FillRequest, Filled, FormData, FormPackage};

use super::cells;
use super::common::{
    self, NEW_BLANK_XSD_CHECKED, community_of, nonzero, put, quarter_docs, to_office_of,
};
use super::quarter_correction::{
    AnnexCorrection, CorrectionTotals, QuarterCorrection, Same, corrected_heading,
};
use module_sdk_ledger::kernel::Exact;
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::typed::{Kind, Ref, TypedRow};

use crate::documents::eco_tax_calc::{EcoTaxCalc, EcoTaxHeader, EcoTaxTables};
use crate::domain::units::int;
use crate::model::catalogs::{EmissionSource, EmissionSourceData, EmissionSourceDataDraft};
use crate::model::eco_rates::{
    RADIATION_SOURCE_SHARE, WASTE_DUMP_COEFFICIENT, WASTE_FAR_COEFFICIENT, WASTE_NEAR_COEFFICIENT,
};
use crate::model::objects::Community;
use crate::rules::notices::LocaltaxNotice;

pub const FORM: &str = "J0302006";
pub const ANNEX_AIR: &str = "J0320106";
pub const ANNEX_WATER: &str = "J0320206";
pub const ANNEX_WASTE: &str = "J0320306";
pub const ANNEX_RADIATION: &str = "J0320506";

/// «Копія»: the return for the payer's own office (п. 250.8 ПКУ).
const COPY: &str = "copy";

pub fn package() -> FormPackage {
    let package = FormPackage::new(FORM).own_calendar()
        .for_payer(PayerKind::of_code(FORM))
        .norm("наказ Мінфіну від 17.08.2015 № 715 у ред. наказу від 07.09.2023 № 488; ПКУ розділ VIII")
        .periods(&[InYear::Quarter])
        .valid_from(module_sdk_ledger::kernel::period!(2024, 3))
        // The form of наказ № 300 (from IV quarter 2026) has no XSD.
        .pending_edition(module_sdk_ledger::xml::PendingEdition {
            act: "наказ Мінфіну від 08.06.2026 № 300 (Офіційний вісник України від 10.07.2026)".into(),
            published: module_sdk_ledger::kernel::date!(2026, 7, 10),
            first_period: Period::of(module_sdk_ledger::kernel::date!(2026, 12, 1)),
            changes: "У новому бланку є позначка «резидент Дефенс Сіті», у рядку 2 немає коду за КАТОТТГ, додатки 1–6 викладено в новій редакції (у додатку 1 — «резидент Дефенс Сіті» і код пільги), рядки 4.1–4.4 посилаються на нові рядки додатків; у J0302006 позначки й коду пільги немає, а код КАТОТТГ у заголовку ця схема вимагає.".into(),
            checked: NEW_BLANK_XSD_CHECKED.into(),
        })
        .annex(ANNEX_AIR)
        .annex(ANNEX_WATER)
        .annex(ANNEX_WASTE)
        .annex(ANNEX_RADIATION)
        .keyed_by(&["community"])
        .copies_keyed_by(COPY)
        .param(common::community_param())
        .param(
            FieldMeta::boolean(COPY, "Копія для інспекції, де платник на обліку")
                .hint("Якщо джерела забруднення не за місцем обліку платника, до своєї інспекції подають копію декларації (п. 250.8 ПКУ)"),
        )
        .check(Check::new(
            "R041G3 = sum(J0320106.R004G5)",
            "Рядок 4.1 = сума рядків 4 додатків 1",
        ))
        .check(Check::new(
            "R042G3 = sum(J0320206.R004G6)",
            "Рядок 4.2 = сума рядків 4 додатків 2",
        ))
        .check(Check::new(
            "R043G3 = sum(J0320306.R004G7)",
            "Рядок 4.3 = сума рядків 4 додатків 3",
        ))
        .check(Check::new(
            "R044G3 = sum(J0320506.R004G5)",
            "Рядок 4.4 = сума рядків 4 додатків 5",
        ));
    cells::j0302006::describe(package)
}

pub fn register(m: &mut ModuleBuilder<'_>) {
    m.contribute::<module_sdk_ledger::xml::RegForms>(registry::form(package(), fill));
}

fn fill(ctx: &ReadCtx<'_>, req: &FillRequest) -> Result<Filled> {
    let mut errors = Vec::new();
    let community = community_of(ctx, req, &mut errors)?;
    Error::check(errors)?;
    let Some(community) = community else {
        return Err(Error::internal("громаду не прочитано"));
    };
    let to = req.period.last_day();
    let from = Period::of(to).quarter_start().first_day();
    let docs = quarter_docs::<EcoTaxCalc>(ctx, &req.org, from, to)?;

    let mut annexes = Annexes {
        ctx,
        req,
        community: &community,
        docs: &docs,
        correction: QuarterCorrection::of(ctx, req)?,
        air: Kinds::default(),
        water: Kinds::default(),
        waste: Kinds::default(),
        radiation: Kinds::default(),
        bad_codes: Vec::new(),
    };
    for source in ctx.catalog_items(EmissionSource::CODE, Some(&req.org))? {
        let card = source.data_draft::<EmissionSourceData>().strict()?;
        if card.community == Some(community.id) {
            annexes.source(Ref::new(source.id), &card)?;
        }
    }
    // «за місцем перебування платника на податковому обліку» (пп. 250.2.3 ПКУ)
    let own = community.katottg.as_str() == req.taxpayer.katottg;
    let radiation = radiation_rows(&docs)?;
    if own {
        annexes.radiation(&radiation)?;
    }
    annexes.dropped()?;
    Error::check(std::mem::take(&mut annexes.bad_codes))?;

    if annexes.count() == 0 {
        return Err(Error::business(format!(
            "У громаді «{}» немає проведених розрахунків екологічного податку організації за {}: спершу проведіть «Розрахунок екологічного податку»",
            community.name,
            req.period.label()
        )));
    }
    let mut filled = to_recipient(ctx, req, &community, annexes.into_filled())?;
    if !own && !radiation.is_empty() {
        filled = filled.notice(Notice::new(
            LocaltaxNotice::RadiationInOwnReturn,
            format!(
                "Податок за джерела іонізуючого випромінювання в цю декларацію не входить: додаток 5 подають за місцем податкового обліку платника (пп. 250.2.3 ПКУ), у декларації за громадою з кодом КАТОТТГ {}, як у картці організації",
                req.taxpayer.katottg
            ),
        ));
    }
    Ok(filled)
}

/// The office of the community, or the payer's own one for a copy (п. 250.8 ПКУ).
fn to_recipient(
    ctx: &ReadCtx<'_>,
    req: &FillRequest,
    community: &Community,
    filled: Filled,
) -> Result<Filled> {
    if !is_copy(req) {
        return Ok(to_office_of(ctx, community, filled));
    }
    let original = to_office_of(ctx, community, filled.clone());
    if original.recipient.as_ref() == Some(&req.taxpayer.tax_office) {
        return Err(Error::field(
            format!("params.{COPY}"),
            format!(
                "Копія не потрібна: декларацію за громадою «{}» подають до тієї самої інспекції, де платник на обліку (п. 250.8 ПКУ)",
                community.name
            ),
        ));
    }
    Ok(filled)
}

fn is_copy(req: &FillRequest) -> bool {
    req.params.get(COPY) == Some(&Value::Bool(true))
}

/// The annexes of one kind and their lines of the main form.
#[derive(Default)]
struct Kinds {
    annexes: Vec<FormData>,
    tax: Amount,
    correction: CorrectionTotals,
}

impl Kinds {
    fn next_number(&self) -> Result<u32> {
        common::next_annex_number(&self.annexes)
    }

    fn add(&mut self, annex: impl Into<FormData>, number: u32, tax: Amount, c: CorrectionTotals) {
        self.annexes.push(annex.into().with_doc_count(number));
        self.tax += tax;
        self.correction += c;
    }

    /// The number of the annexes (рядок 5); a kind without annexes is blank.
    fn count(&self) -> Option<Int> {
        (!self.annexes.is_empty()).then(|| Int::from(self.annexes.len()))
    }
}

/// The annexes of the return being built.
struct Annexes<'a> {
    ctx: &'a ReadCtx<'a>,
    req: &'a FillRequest,
    community: &'a Community,
    docs: &'a [Document],
    correction: QuarterCorrection<'a>,
    air: Kinds,
    water: Kinds,
    waste: Kinds,
    radiation: Kinds,
    /// The cards whose code is not one of the form's codes.
    bad_codes: Vec<FieldError>,
}

/// Рядки 5–7 of an annex.
macro_rules! correction_lines {
    ($annex:ident, $c:expr) => {{
        let AnnexCorrection {
            filed,
            increase,
            decrease,
            share,
            fine,
            totals,
        } = $c;
        $annex.R005G3 = filed;
        $annex.R051G3 = increase;
        $annex.R052G3 = decrease;
        $annex.R006G3 = share;
        $annex.R007G3 = fine;
        totals
    }};
}

/// The volume of a row of a posted calculation, whose invariants require it.
fn posted<T>(volume: Option<T>) -> Result<T> {
    volume.ok_or_else(|| Error::internal("рядок проведеного розрахунку без обсягу"))
}

impl<'a> Annexes<'a> {
    /// The annexes of a source of the community: a separate one for its emissions, discharges and
    /// waste.
    fn source(
        &mut self,
        source: Ref<EmissionSource>,
        card: &EmissionSourceDataDraft,
    ) -> Result<()> {
        // The place of the source; without its own code, the community's code.
        // saturate: a card without its own КАТОТТГ takes the community's
        let place = card.katottg.unwrap_or(self.community.katottg).to_string();
        self.emissions(source, &place)?;
        self.discharges(source, &place)?;
        self.waste(source, card, &place)
    }

    /// Додаток 1: the taxed emissions of the source by the calculations of the quarter.
    fn emissions(&mut self, source: Ref<EmissionSource>, place: &str) -> Result<()> {
        let number = self.air.next_number()?;
        let mut annex = J0320106::new(J0320106Required {
            HNY: Int::from(self.req.sequence),
            HNUM: Int::from(number),
            HKATOTTG1: place.to_string(),
        });

        let mut row = 0u32;
        let mut codes = Vec::new();
        let mut tax = Amount::ZERO;
        for doc in self.docs {
            if doc.header.read(EcoTaxHeader::F.source)? != Some(source) {
                continue;
            }
            for line in doc.table_draft(EcoTaxTables::F.emissions).strict()? {
                // CO₂ within 500 т a year is not taxed and not declared (п. 240.7 ПКУ)
                let Some(amount) = line.amount.filter(|a| !a.is_zero()) else {
                    continue;
                };
                let Some(pollutant) = line.pollutant else {
                    continue;
                };
                let code = self.code(&pollutant.id(), "забруднюючої речовини", "7")?;
                row += 1;
                let volume = posted(line.volume)?.value();
                annex
                    .T1RXXXXG3
                    .set(row, quantity_cell(ANNEX_AIR, &code, volume)?);
                codes.push(code.clone());
                annex.T1RXXXXG2S.set(row, code);
                put(
                    &mut annex.T1RXXXXG4,
                    row,
                    line.rate.map(|r| rate_cell(r.value())),
                );
                annex.T1RXXXXG5.set(row, Dec2::from(amount));
                tax += amount;
            }
        }
        if row == 0 {
            return Ok(());
        }

        annex.HKATOTTG = Some(self.community.katottg.to_string());
        annex.R004G5 = nonzero(tax);
        let same = Same {
            codes: &[("HKATOTTG1", place)],
            rows: Some(("T1RXXXXG2S", codes)),
        };
        let c = self
            .correction
            .compare(ANNEX_AIR, number, &same, "R004G5", tax)?;
        let totals = correction_lines!(annex, c);
        corrected_heading!(annex, HNUM_U, self.req);
        self.air.add(annex, number, tax, totals);
        Ok(())
    }

    /// Додаток 2: the discharges into water bodies (ст. 245, п. 249.5 ПКУ).
    fn discharges(&mut self, source: Ref<EmissionSource>, place: &str) -> Result<()> {
        let number = self.water.next_number()?;
        let mut annex = J0320206::new(J0320206Required {
            HNY: Int::from(self.req.sequence),
            HNUM: Int::from(number),
            HKATOTTG1: place.to_string(),
        });

        let mut row = 0u32;
        let mut codes = Vec::new();
        let mut tax = Amount::ZERO;
        for doc in self.docs {
            for line in doc.table_draft(EcoTaxTables::F.discharges).strict()? {
                let (Some(pollutant), Some(amount)) = (line.pollutant, line.amount) else {
                    continue;
                };
                if line.source != Some(source) || amount.is_zero() {
                    continue;
                }
                let code = self.code(&pollutant.id(), "забруднюючої речовини", "8")?;
                row += 1;
                let volume = posted(line.volume)?.value();
                annex
                    .T1RXXXXG3
                    .set(row, quantity_cell(ANNEX_WATER, &code, volume)?);
                codes.push(code.clone());
                annex.T1RXXXXG2S.set(row, code);
                put(
                    &mut annex.T1RXXXXG4,
                    row,
                    line.rate.map(|r| rate_cell(r.value())),
                );
                // Кос of п. 245.4 ПКУ: 1,5 for ponds and lakes, otherwise 1.
                put(
                    &mut annex.T1RXXXXG5,
                    row,
                    line.pond_coefficient.and_then(|k| Dec1::exact(k.decimal())),
                );
                annex.T1RXXXXG6.set(row, Dec2::from(amount));
                tax += amount;
            }
        }
        if row == 0 {
            return Ok(());
        }

        annex.HKATOTTG = Some(self.community.katottg.to_string());
        annex.R004G6 = nonzero(tax);
        let same = Same {
            codes: &[("HKATOTTG1", place)],
            rows: Some(("T1RXXXXG2S", codes)),
        };
        let c = self
            .correction
            .compare(ANNEX_WATER, number, &same, "R004G6", tax)?;
        let totals = correction_lines!(annex, c);
        corrected_heading!(annex, HNUM_U, self.req);
        self.water.add(annex, number, tax, totals);
        Ok(())
    }

    /// Додаток 3: the waste placed at the site (ст. 246, п. 249.6 ПКУ).
    fn waste(
        &mut self,
        site: Ref<EmissionSource>,
        card: &EmissionSourceDataDraft,
        place: &str,
    ) -> Result<()> {
        let number = self.waste.next_number()?;
        let mut annex = J0320306::new(J0320306Required {
            HNY: Int::from(self.req.sequence),
            HNUM: Int::from(number),
            HKATOTTG1: place.to_string(),
        });

        let mut row = 0u32;
        let mut codes = Vec::new();
        let mut tax = Amount::ZERO;
        for doc in self.docs {
            for line in doc.table_draft(EcoTaxTables::F.waste_placement).strict()? {
                let (Some(kind), Some(amount)) = (line.waste_kind, line.amount) else {
                    continue;
                };
                if line.site != Some(site) || amount.is_zero() {
                    continue;
                }
                let code = self.code(&kind.id(), "відходів", "9")?;
                row += 1;
                let quantity = posted(line.quantity)?;
                annex
                    .T1RXXXXG3
                    .set(row, quantity_cell(ANNEX_WASTE, &code, quantity)?);
                codes.push(code.clone());
                annex.T1RXXXXG2S.set(row, code);
                put(&mut annex.T1RXXXXG4, row, line.rate.map(rate_cell));
                let (near, dump) = place_coefficients(self.ctx, doc, card, line.place_coefficient)?;
                annex.T1RXXXXG5.set(row, near);
                annex.T1RXXXXG6.set(row, dump);
                annex.T1RXXXXG7.set(row, Dec2::from(amount));
                tax += amount;
            }
        }
        if row == 0 {
            return Ok(());
        }

        annex.HKATOTTG = Some(self.community.katottg.to_string());
        annex.R004G7 = nonzero(tax);
        let same = Same {
            codes: &[("HKATOTTG1", place)],
            rows: Some(("T1RXXXXG2S", codes)),
        };
        let c = self
            .correction
            .compare(ANNEX_WASTE, number, &same, "R004G7", tax)?;
        let totals = correction_lines!(annex, c);
        corrected_heading!(annex, HNUM_U, self.req);
        self.waste.add(annex, number, tax, totals);
        Ok(())
    }

    /// Додаток 5: the sources of ionizing radiation bought in the quarter (п. 249.7 ПКУ), a row
    /// for every one.
    fn radiation(&mut self, rows: &[RadiationRow]) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let number = self.radiation.next_number()?;
        let mut annex = self.empty_radiation(number);
        let mut tax = Amount::ZERO;
        for (row, source) in (1u32..).zip(rows) {
            let share = RADIATION_SOURCE_SHARE.get(self.ctx, source.on)?.fraction();
            annex.T1RXXXXG2.set(row, Int::from(1u32));
            annex.T1RXXXXG3.set(row, Dec2::from(source.cost));
            annex.T1RXXXXG4.set(
                row,
                Dec2::exact(share).ok_or_else(|| {
                    Error::internal(format!(
                        "частка ставки {share} має більше 2 знаків після коми"
                    ))
                })?,
            );
            annex.T1RXXXXG5.set(row, Dec2::from(source.tax));
            tax += source.tax;
        }
        annex.R004G5 = nonzero(tax);
        // The return has one annex of the kind.
        let alone = Same {
            codes: &[],
            rows: None,
        };
        let c = self
            .correction
            .compare(ANNEX_RADIATION, number, &alone, "R004G5", tax)?;
        let totals = correction_lines!(annex, c);
        self.radiation.add(annex, number, tax, totals);
        Ok(())
    }

    fn empty_radiation(&self, number: u32) -> J0320506 {
        let mut annex = J0320506::new(J0320506Required {
            HNY: Int::from(self.req.sequence),
            HNUM: Int::from(number),
        });
        annex.HKATOTTG = Some(self.community.katottg.to_string());
        corrected_heading!(annex, HNUM_U, self.req);
        annex
    }

    /// The official code of a pollutant or a waste: the code of its card in the format of the form.
    fn code(&mut self, id: &Id, what: &str, appendix: &str) -> Result<String> {
        let item = self.ctx.catalog_item(id)?;
        let code = item.code.trim();
        if !official_code(code) {
            let text = format!(
                "У картці «{}» код «{code}», а в декларації потрібен код {what} за додатком {appendix} до неї, у вигляді 000.0.000: впишіть його в поле «Код» картки",
                item.name
            );
            if !self.bad_codes.iter().any(|e| e.message == text) {
                self.bad_codes.push(FieldError::new("code", text));
            }
        }
        Ok(code.to_string())
    }

    /// The main form with the annexes.
    fn into_filled(self) -> Filled {
        let mut main = J0302006::new(J0302006Required {
            HNUM: Int::from(self.req.sequence),
        });
        main.HKATOTTG = Some(self.community.katottg.as_str().to_string());
        main.HDOC_COPY = is_copy(self.req);
        corrected_heading!(main, HNUM_U, self.req);
        [main.R041G3, main.R042G3, main.R043G3, main.R044G3] =
            [&self.air, &self.water, &self.waste, &self.radiation].map(|k| nonzero(k.tax));
        [main.R0411G3, main.R0421G3, main.R0431G3, main.R0441G3] =
            [&self.air, &self.water, &self.waste, &self.radiation]
                .map(|k| nonzero(k.correction.difference));
        [main.R0412G3, main.R0422G3, main.R0432G3, main.R0442G3] =
            [&self.air, &self.water, &self.waste, &self.radiation]
                .map(|k| nonzero(k.correction.fine));
        [main.R005G1, main.R005G2, main.R005G3, main.R005G5] =
            [&self.air, &self.water, &self.waste, &self.radiation].map(Kinds::count);

        let number = self.req.corrected_number();
        let mut filled = Filled::new(main);
        for kind in [self.air, self.water, self.waste, self.radiation] {
            for annex in kind.annexes {
                filled = filled.annex(annex);
            }
        }
        // The XSD requires the number in a clarifying J0302006 and its annexes.
        if self.req.state == DocState::Clarifying && number.is_none() {
            filled = filled.error(
                "HNUM_U",
                "Уточнюючу декларацію екологічного податку не приймуть без реєстраційного номера декларації, що уточнюється: внесіть у журнал подань номер з квитанції про її прийняття",
            );
        }
        filled
    }

    fn count(&self) -> usize {
        [&self.air, &self.water, &self.waste, &self.radiation]
            .iter()
            .map(|k| k.annexes.len())
            .sum()
    }
}

/// The annexes of the filed return whose source has no tax in the quarter any more: рядок 4 is
/// zero, and рядки 5 and 5.2 show the decrease.
macro_rules! dropped_annexes {
    ($annexes:ident, $kind:ident, $code:expr, $total:expr, $annex:ident, $required:ident) => {
        for (filed, c) in $annexes.correction.dropped($code, $total)? {
            let number = $annexes.$kind.next_number()?;
            let Some(place) = filed.text("HKATOTTG1") else {
                return Err(Error::internal("попередня декларація: додаток без коду місця"));
            };
            let mut annex = $annex::new($required {
                HNY: Int::from($annexes.req.sequence),
                HNUM: Int::from(number),
                HKATOTTG1: place.to_string(),
            });
            annex.HKATOTTG = Some($annexes.community.katottg.to_string());
            // The XSD requires a row: the codes of the filed one, without volumes.
            for (row, code) in filed.column("T1RXXXXG2S") {
                annex.T1RXXXXG2S.set(row, code);
            }
            corrected_heading!(annex, HNUM_U, $annexes.req);
            let totals = correction_lines!(annex, c);
            $annexes.$kind.add(annex, number, Amount::ZERO, totals);
        }
    };
}

impl Annexes<'_> {
    fn dropped(&mut self) -> Result<()> {
        dropped_annexes!(self, air, ANNEX_AIR, "R004G5", J0320106, J0320106Required);
        dropped_annexes!(
            self,
            water,
            ANNEX_WATER,
            "R004G6",
            J0320206,
            J0320206Required
        );
        dropped_annexes!(
            self,
            waste,
            ANNEX_WASTE,
            "R004G7",
            J0320306,
            J0320306Required
        );
        for (_, c) in self.correction.dropped(ANNEX_RADIATION, "R004G5")? {
            let number = self.radiation.next_number()?;
            let mut annex = self.empty_radiation(number);
            let totals = correction_lines!(annex, c);
            self.radiation.add(annex, number, Amount::ZERO, totals);
        }
        Ok(())
    }
}

/// A source of ionizing radiation with its tax.
struct RadiationRow {
    /// The date of the calculation: the rate is the one in force on it.
    on: Date,
    cost: Amount,
    tax: Amount,
}

/// The taxed sources of ionizing radiation of the quarter; one with a contract for its return has
/// no tax (пп. 240.3.1 ПКУ).
fn radiation_rows(docs: &[Document]) -> Result<Vec<RadiationRow>> {
    let mut rows = Vec::new();
    for doc in docs {
        for line in doc
            .table_draft(EcoTaxTables::F.radiation_sources)
            .strict()?
        {
            if let (Some(cost), Some(tax)) = (line.cost_without_vat, line.amount)
                && !tax.is_zero()
            {
                rows.push(RadiationRow {
                    on: doc.date,
                    cost,
                    tax,
                });
            }
        }
    }
    Ok(rows)
}

/// Графи 5 and 6 of додаток 3: Кт of п. 246.5 ПКУ and Ко of п. 246.4 of the site. The document
/// keeps only their product `applied`, so a card changed after the posting is refused.
fn place_coefficients(
    ctx: &ReadCtx<'_>,
    doc: &Document,
    card: &EmissionSourceDataDraft,
    applied: Option<Exact>,
) -> Result<(Dec0, Dec0)> {
    let near = if card.within_settlement == Some(true) {
        WASTE_NEAR_COEFFICIENT.get(ctx, doc.date)?
    } else {
        WASTE_FAR_COEFFICIENT.get(ctx, doc.date)?
    };
    let dump = if card.dump_without_full_protection == Some(true) {
        WASTE_DUMP_COEFFICIENT.get(ctx, doc.date)?
    } else {
        int(1)
    };
    if applied != Some(near * dump) {
        return Err(Error::business(format!(
            "У розрахунку екологічного податку № {} від {} коефіцієнт місця розміщення відходів не такий, як у картці місця: перепроведіть розрахунок",
            doc.number,
            module_sdk_ledger::kernel::format_date_ua(doc.date)
        )));
    }
    let whole = |k: Exact| common::whole_uah(k.decimal(), "Коефіцієнт місця розміщення відходів");
    Ok((whole(near)?, whole(dump)?))
}

/// The format of the codes of додатки 7–9 to the return (`DGecoCodePollution`): `000.0.000`.
fn official_code(code: &str) -> bool {
    code.len() == 9
        && code.char_indices().all(|(i, c)| match i {
            3 | 5 => c == '.',
            _ => c.is_ascii_digit(),
        })
}

/// The form's rate is DGdecimal2: гривні with kopecks.
fn rate_cell(rate: Exact) -> Dec2 {
    Dec2::from(Amount::new(rate.decimal()))
}

/// A volume in tonnes or a quantity in units (к. 3: `DGdecimal6`).
fn quantity_cell(annex: &str, code: &str, quantity: Exact) -> Result<Fixed<6>> {
    let quantity = quantity.decimal();
    Fixed::<6>::exact(quantity).ok_or_else(|| {
        Error::business(format!(
            "Обсяг за кодом «{code}» ({quantity}) має більше 6 знаків після коми: {annex} приймає 6 знаків"
        ))
    })
}
