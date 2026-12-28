//! The `fop.setup` step of the «Нове підприємство» wizard (`org.create`) creates the first
//! «Податковий статус» of a new single tax payer or of a FOP on the general system.
//!
//! The status is the source of truth for every calculation of the module: without it the closing
//! steps 64–67 accrue no ЄП, ВЗ, ЄСВ or ПДФО and the limit is not controlled. The wizard therefore
//! creates and posts it in the same transaction as the organization, dated `accountingStartDate`.
//!
//! # Draft part (`draft.modules.fop`, camelCase JSON)
//!
//! ```jsonc
//! {
//!   "taxSystem": "SINGLE_2",          // single_1 | single_2 | single_3 | general;
//!                                     // default: organization.taxSystem
//!   "singleTaxRate": "5",             // 3rd group: "5" | "3" (or 0.05 / 0.03); default by VAT
//!   "fixedRate": "1729.40",           // 1st–2nd group: the monthly rate of the local council;
//!                                     // default: the maximum (п. 293.2 ПКУ) with a warning
//!   "councilRatePercent": "20",       // or its percent of the minimum: every year has its amount
//!   "localCouncilDecision": "…",      // number and date of the decision
//!   "registrationDate": "2026-01-15", // state registration of the FOP (if within accounting)
//!   "kveds": ["62.01", "63.11"]       // classes of the core classifier `kved` (codes or ids),
//!                                     // the first one is the main; default: the kinds of
//!                                     // activity of the organization (`activities`, the main one
//!                                     // first), else `organization.kved`
//! }
//! ```
//!
//! Errors are returned under `draft.modules.fop.*` (or the organization field they come from) so
//! the wizard opens the right step.

use chrono::Datelike;
use module_sdk_ledger::kernel::{Percent, Year};
use module_sdk_ledger::notice::Notice;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::setup::SetupPart;
use module_sdk_ledger::typed::Ref;

use crate::rules::notices::FopNotice;
use module_sdk_ledger::setup::{DraftRate, OpeningClose, SetupCreated};
use module_sdk_ledger::tax_profile::Rate3;

use module_sdk_ledger::typed::TypedRow;
use serde_json::Map;

use crate::documents::fop_opening::{
    OpeningEsvLine, OpeningHeader, OpeningQuarterLine, OpeningTables,
};
use crate::documents::fop_tax_status::{KvedLine, TaxStatusHeader, TaxStatusTables};
use crate::documents::{OPENING, TAX_STATUS, put_flag};
use crate::model::rates::YearRates;
use crate::model::status::{EsvExemption, Group, StatusReason, System, ThirdGroupRate};
use crate::queries::opening::start_quarter_tax_missing;
use module_sdk_ledger::core_catalogs::{ACTIVITIES, ActivityRow, KVED, OrganizationData};

/// Path prefix of the module part of the draft.
const PATH: &str = "draft.modules.fop";

/// The step `fop.setup` of `org.create`.
pub struct FopSetup;

/// What the draft asks for.
#[derive(Debug, Clone, PartialEq)]
enum Wanted {
    Single(Group),
    General,
}

fn parse_tax_system(code: &str) -> Option<Wanted> {
    Some(match code {
        "SINGLE_1" => Wanted::Single(Group::G1),
        "SINGLE_2" => Wanted::Single(Group::G2),
        "SINGLE_3" => Wanted::Single(Group::G3),
        "GENERAL" => Wanted::General,
        _ => return None,
    })
}

/// `"5"`, `"5 %"`, `"0.05"`, `"WITHOUT_VAT"` → [`ThirdGroupRate::Five`]; the same for 3 % and
/// `"WITH_VAT"` (both the wording of the accountant and the codes of the choice are accepted).
pub fn parse_rate(s: &str) -> Option<ThirdGroupRate> {
    let t: String = s
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '%')
        .collect::<String>()
        .replace(',', ".");
    match t.as_str() {
        "5" | "5.0" | "0.05" => Some(ThirdGroupRate::Five),
        "3" | "3.0" | "0.03" => Some(ThirdGroupRate::Three),
        other => ThirdGroupRate::parse(other),
    }
}

/// Where an error of the status document is entered in the wizard.
fn draft_path(field: &str) -> String {
    match field {
        "group" => format!("{PATH}.taxSystem"),
        "rate" => format!("{PATH}.singleTaxRate"),
        "vatPayer" => "draft.organization.vatPayer".to_string(),
        "kveds" => "draft.organization.kved".to_string(),
        "date" => "draft.accountingStartDate".to_string(),
        "" => PATH.to_string(),
        other => format!("{PATH}.{other}"),
    }
}

fn remap(err: Error) -> Error {
    // Only the messages of the fields move to the paths of the draft; other errors as they are.
    let Error::Validation { messages } = err else {
        return err;
    };
    Error::Validation {
        messages: messages
            .into_iter()
            .map(|m| FieldError::new(draft_path(&m.field), m.message))
            .collect(),
    }
}

/// The single tax rate of the 3rd group in the module's part (`draft.modules.fop.singleTaxRate`:
/// `"3"`, `"5"`, `"0.03"`, `"0.05"`, `"3%"`), `None` when it is absent or is none of these (the
/// step reports a wrong rate). Used to read the VAT status while the draft is parsed; the step
/// itself reads the rate with [`parse_rate`].
fn draft_single_tax_rate(raw: &Map<String, Value>) -> Option<u8> {
    let rate = module_sdk_ledger::setup::module_part_as::<FopPart>(raw, "fop")?.single_tax_rate?;
    let text = rate
        .text()
        .trim()
        .trim_end_matches('%')
        .trim()
        .replace(',', ".");
    match text.as_str() {
        "3" | "0.03" => Some(3),
        "5" | "0.05" => Some(5),
        other => match ThirdGroupRate::parse(other)? {
            ThirdGroupRate::Three => Some(3),
            ThirdGroupRate::Five => Some(5),
            // The 2 % regime (01.04.2022–31.07.2023) is not a rate a new database starts with.
            ThirdGroupRate::Two => None,
        },
    }
}

/// The part `draft.modules.fop` (the header of this file), one source: the schema of
/// `OrgSetupDraft` for it, the check of the draft and what `run` reads are this type.
#[derive(serde::Deserialize, schemars::JsonSchema, Default)]
#[schemars(inline, title = "ФОП: перший податковий статус")]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct FopPart {
    /// Система оподаткування; типово — та, що в реквізитах організації
    tax_system: Option<FopTaxSystem>,
    /// Ставка 3-ї групи: "5" або "3" (чи 0.05 / 0.03); типово — за статусом платника ПДВ
    single_tax_rate: Option<FopRateValue>,
    /// Групи 1 і 2: місячна ставка за рішенням місцевої ради; типово — найбільша (п. 293.2 ПКУ)
    fixed_rate: Option<Amount>,
    /// Групи 1 і 2: ставка за рішенням місцевої ради у відсотках; сума рахується щороку за нею
    council_rate_percent: Option<Percent>,
    /// Номер і дата рішення місцевої ради
    local_council_decision: Option<String>,
    /// Дата державної реєстрації ФОП
    #[schemars(with = "Option<module_sdk_ledger::usecase::refs::Date>")]
    registration_date: Option<Date>,
    /// Класи КВЕД (коди чи id), перший — основний; типово — види діяльності організації
    kveds: Option<Vec<String>>,
    /// Вступні дані єдиного податку, коли облік починається не з 1 січня
    opening: Option<FopOpening>,
}

/// The error texts shown to the accountant under the fields of the tab (the client shows them as
/// they are): a field of «Вступні дані єдиного податку» is named by its label in the document
/// ([`OPENING`]); for a value that is not one of the exemptions, the text is followed by the
/// exemptions with their labels.
impl module_sdk_ledger::usecase::ParsedObject for FopPart {
    const TEXTS: &'static [(&'static str, &'static str)] = &[
        (
            "registrationDate",
            "Некоректна дата державної реєстрації (очікується РРРР-ММ-ДД)",
        ),
        (
            "fixedRate",
            "Некоректна ставка єдиного податку (сума в гривнях на місяць)",
        ),
        (
            "councilRatePercent",
            "Некоректна ставка за рішенням ради (відсоток, наприклад 9 або 17,5)",
        ),
        (
            "opening.singleTax",
            "ЄП за попередній звітний період: некоректна сума",
        ),
        (
            "opening.militaryLevy",
            "ВЗ за попередній звітний період: некоректна сума",
        ),
        (
            "opening.startQuarterSingleTax",
            "ЄП кварталу початку обліку, нарахований до старту: некоректна сума",
        ),
        (
            "opening.startQuarterMilitaryLevy",
            "ВЗ кварталу початку обліку, нарахований до старту: некоректна сума",
        ),
        (
            "opening.esvFrom",
            "Платник ЄСВ за себе з: некоректна дата (очікується РРРР-ММ-ДД)",
        ),
        (
            "opening.quarters[].income",
            "Дохід за ставкою групи: некоректна сума",
        ),
        (
            "opening.quarters[].incomeExcess",
            "Дохід за ставкою 15 %: некоректна сума",
        ),
        (
            "opening.esvMonths[].period",
            "Місяць ЄСВ: некоректний місяць (очікується РРРР-ММ)",
        ),
        ("opening.esvMonths[].base", "База ЄСВ: некоректна сума"),
        (
            "opening.esvMonths[].exempt",
            "Невідомий вид звільнення від ЄСВ",
        ),
    ];
}

/// The taxation system in the module's part (`taxSystem`).
#[derive(serde::Deserialize, schemars::JsonSchema, Clone, Copy)]
#[schemars(inline)]
enum FopTaxSystem {
    #[serde(rename = "SINGLE_1")]
    Single1,
    #[serde(rename = "SINGLE_2")]
    Single2,
    #[serde(rename = "SINGLE_3")]
    Single3,
    #[serde(rename = "GENERAL")]
    General,
}

impl FopTaxSystem {
    /// The code of the system, as `organization.taxSystem` has it.
    fn code(self) -> &'static str {
        match self {
            FopTaxSystem::Single1 => "SINGLE_1",
            FopTaxSystem::Single2 => "SINGLE_2",
            FopTaxSystem::Single3 => "SINGLE_3",
            FopTaxSystem::General => "GENERAL",
        }
    }
}

/// A rate as the wizard passes it: a string or a number.
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(untagged)]
enum FopRateValue {
    Text(String),
    Number(serde_json::Number),
}

impl FopRateValue {
    /// The rate as text (`"5"`, `"0.05"`).
    fn text(&self) -> String {
        match self {
            FopRateValue::Text(s) => s.clone(),
            FopRateValue::Number(n) => n.to_string(),
        }
    }
}

/// «Вступні дані єдиного податку» of the part (`opening`): the fields of the document
/// [`OPENING`] by their names (`the_opening_of_the_part_names_the_fields_of_the_document`).
#[derive(serde::Deserialize, schemars::JsonSchema, Default)]
#[schemars(inline, title = "Вступні дані єдиного податку")]
#[serde(rename_all = "camelCase", default, deny_unknown_fields)]
struct FopOpening {
    /// Дохід з 1 січня за кварталами до початку обліку
    quarters: Vec<FopOpeningQuarter>,
    /// Єдиний податок з декларації за попередній звітний період
    single_tax: Option<Amount>,
    /// Військовий збір з декларації за попередній звітний період
    military_levy: Option<Amount>,
    /// Єдиний податок за місяці кварталу початку обліку, нарахований до старту
    start_quarter_single_tax: Option<Amount>,
    /// Військовий збір за місяці кварталу початку обліку, нарахований до старту
    start_quarter_military_levy: Option<Amount>,
    /// З якого дня рахується ЄСВ за себе до початку обліку
    #[schemars(with = "Option<module_sdk_ledger::usecase::refs::Date>")]
    esv_from: Option<Date>,
    /// Бази ЄСВ до початку обліку звірено
    esv_checked: Option<bool>,
    /// ЄСВ за себе за місяці до початку обліку
    esv_months: Vec<FopOpeningEsvMonth>,
}

/// A quarter of [`FopOpening`].
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FopOpeningQuarter {
    /// Квартал: 1–4
    #[serde(default)]
    quarter: Option<FopRateValue>,
    /// Дохід кварталу
    #[serde(default)]
    income: Option<Amount>,
    /// Дохід понад ліміт
    #[serde(default)]
    income_excess: Option<Amount>,
}

/// A month of ЄСВ of [`FopOpening`].
#[derive(serde::Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FopOpeningEsvMonth {
    /// Місяць, РРРР-ММ
    #[serde(default)]
    period: Option<module_sdk_ledger::kernel::Period>,
    /// База ЄСВ місяця
    #[serde(default)]
    base: Option<Amount>,
    /// Вид звільнення від ЄСВ
    #[serde(default)]
    exempt: Option<ExemptionCode>,
}

/// An exemption from ЄСВ ([`EsvExemption`]) given as its code: only the codes of the exemptions are
/// read.
struct ExemptionCode(EsvExemption);

impl<'de> serde::Deserialize<'de> for ExemptionCode {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let code = String::deserialize(d)?;
        EsvExemption::parse(&code)
            .map(ExemptionCode)
            .ok_or_else(|| {
                serde::de::Error::custom(format!("невідомий вид звільнення від ЄСВ «{code}»"))
            })
    }
}

impl schemars::JsonSchema for ExemptionCode {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> std::borrow::Cow<'static, str> {
        "FopEsvExemption".into()
    }

    /// The codes with their labels (`x-enumLabels`): the error of a value outside them names
    /// what each code means, as the form of the document does.
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let codes: Vec<&str> = EsvExemption::ALL.iter().map(|e| e.code()).collect();
        let labels: serde_json::Map<String, Value> = EsvExemption::ALL
            .iter()
            .map(|e| (e.code().to_string(), Value::String(e.label().to_string())))
            .collect();
        schemars::json_schema!({
            "type": "string",
            "title": "Звільнення від ЄСВ",
            "enum": codes,
            "x-enumLabels": labels,
        })
    }
}

impl SetupStep for FopSetup {
    fn code(&self) -> &str {
        "fop.setup"
    }

    /// `draft.modules.fop` (the header of this file): [`FopPart`].
    fn part(&self) -> Option<module_sdk_ledger::setup::SetupPart> {
        Some(SetupPart::of::<FopPart>("fop"))
    }

    /// The rate of the 3rd group of the part (`modules.fop.singleTaxRate`): the core checks it
    /// against the VAT status by the rules of the profile (п. 293.3 ПКУ).
    fn rate3(&self, draft: &Map<String, Value>) -> Option<DraftRate> {
        let rate = match draft_single_tax_rate(draft)? {
            3 => Rate3::Vat3,
            _ => Rate3::NoVat5,
        };
        Some(DraftRate {
            code: rate.code(),
            path: "draft.modules.fop.singleTaxRate".to_string(),
        })
    }

    /// The rate of the 3rd group on the date by the norms of the module (`fop.g3_rate_vat`,
    /// `fop.g3_rate_novat`, `fop.g3_rate_martial`; п. 293.3 ПКУ — in 2015 the same choice was 2 %
    /// and 4 %).
    fn rate3_percent(
        &self,
        ctx: &dyn module_sdk_ledger::BoundedReads,
        rate_code: &str,
        on: chrono::NaiveDate,
    ) -> Result<Option<String>> {
        use crate::model::rates::{FOP_G3_RATE_MARTIAL, FOP_G3_RATE_NOVAT, FOP_G3_RATE_VAT};
        Ok(match Rate3::parse(rate_code) {
            Some(Rate3::Vat3) => Some(FOP_G3_RATE_VAT.on(ctx, on)?.format_ua()),
            Some(Rate3::NoVat5) => Some(FOP_G3_RATE_NOVAT.on(ctx, on)?.format_ua()),
            Some(Rate3::Martial2) => FOP_G3_RATE_MARTIAL.on(ctx, on)?.map(|p| p.format_ua()),
            None => None,
        })
    }

    fn order(&self) -> u32 {
        // After the opening balances (70): the status starts on the first day of accounting; before
        // the period lock (90) and the preferences (95).
        80
    }

    fn run(
        &self,
        ctx: &mut WriteCtx<'_>,
        draft: &SetupDraft,
        state: &mut SetupState,
    ) -> Result<()> {
        let module = draft.module_as::<FopPart>("fop")?;
        let requested = module.is_some();
        // saturate: a blank part of the wizard keeps its defaults
        let part = module.unwrap_or_default();
        let organization = draft
            .part("organization")
            .and_then(Value::as_object)
            .cloned()
            // saturate: a blank part of the wizard keeps its defaults
            .unwrap_or_default();
        let given = Given {
            draft,
            part,
            requested,
            organization,
        };
        let mut errors = Vec::new();
        let Some(wanted) = given.wanted(&mut errors)? else {
            if draft.is_fop() {
                state.notice(
                    Notice::new(
                        FopNotice::SetupTaxSystemMissing,
                        "Систему оподаткування ФОП не вказано: податковий статус не створено. \
                         Оформіть документ «Податковий статус»",
                    )
                    .at("draft.organization.taxSystem"),
                );
            }
            return Ok(());
        };
        // A legal entity on the general system has no status (that is the profit tax).
        if wanted == Wanted::General && !draft.is_fop() {
            return Error::check(errors);
        }

        let mut doc = Document::new(TAX_STATUS, state.org()?, draft.start);
        doc.comment = "Податковий статус на початок обліку (майстер «Нова організація»)".into();
        given.write_status(&mut doc.header);
        match wanted {
            Wanted::General => doc.header.write(TaxStatusHeader::F.system, System::General),
            Wanted::Single(group) => {
                given.write_single_tax(ctx, state, &mut doc.header, group, &mut errors)?;
            }
        }
        let activities = given.activities()?;
        if matches!(wanted, Wanted::Single(_)) && activities.is_empty() {
            if !requested {
                // An API caller without the module part: the organization is still created.
                state.notice(Notice::new(FopNotice::SetupKvedMissing, "Податковий статус платника єдиного податку не створено: не вказано КВЕД. \
                     Оформіть документ «Податковий статус» — без нього єдиний податок, військовий збір \
                     і ЄСВ за себе не нараховуються").at(PATH));
                return Error::check(errors);
            }
            errors.push(FieldError::new(
                "draft.organization.kved",
                activity_missing(&wanted),
            ));
        }
        let kveds = kved_rows(&ctx.read(), &activities, &mut errors)?;
        Error::check(errors)?;

        doc.tables
            .insert(TaxStatusTables::F.kveds.name().to_string(), kveds);
        save(ctx, state, doc, remap)?;
        match wanted {
            Wanted::Single(_) => given.opening(ctx, state)?,
            Wanted::General => given.general_mid_year(state),
        }
        Ok(())
    }
}

/// Why a single tax payer names its activity. The rate of 15 % for an activity that is not in the
/// register is of groups 1–2 only (пп. 2 п. 293.4 ПКУ); every payer names its activities in the
/// application (пп. 5 п. 298.3 ПКУ).
fn activity_missing(wanted: &Wanted) -> &'static str {
    match wanted {
        Wanted::Single(Group::G1 | Group::G2) => {
            "Вкажіть основний вид діяльності (КВЕД): дохід від діяльності, не зазначеної в реєстрі платників єдиного податку, оподатковується за ставкою 15 % (пп. 2 п. 293.4 ПКУ)"
        }
        Wanted::Single(Group::G3) | Wanted::General => {
            "Вкажіть основний вид діяльності (КВЕД): платник єдиного податку зазначає види діяльності в заяві про спрощену систему (пп. 5 п. 298.3 ПКУ)"
        }
    }
}

/// What the draft says about the taxes of the new organization.
struct Given<'a> {
    draft: &'a SetupDraft,
    /// `draft.modules.fop`; the defaults when the draft has none.
    part: FopPart,
    /// The draft has the part of the module.
    requested: bool,
    organization: Map<String, Value>,
}

/// An activity (КВЕД) of the draft and the field of the wizard that names it.
struct Activity {
    code: String,
    path: String,
}

impl Given<'_> {
    /// The taxation system of the module's part, else of the organization. `None` when the draft
    /// names none and has no part of the module; an error of the field counts as the general system.
    fn wanted(&self, errors: &mut Vec<FieldError>) -> Result<Option<Wanted>> {
        // The draft names the system by its code (checked below against the module part).
        let of_organization = self.organization.text_at(OrganizationData::F.tax_system)?;
        let mut error = |text: &str| {
            errors.push(FieldError::new(format!("{PATH}.taxSystem"), text));
        };
        let code = match self.part.tax_system.map(FopTaxSystem::code) {
            Some(of_module) => {
                if !of_organization.is_empty() && of_module != of_organization {
                    error(
                        "Система оподаткування модуля ФОП не збігається з системою оподаткування організації",
                    );
                }
                of_module
            }
            None => &of_organization,
        };
        if let Some(wanted) = parse_tax_system(code) {
            return Ok(Some(wanted));
        }
        if code == "SINGLE_4" {
            error("Єдиний податок групи 4 (сільськогосподарські товаровиробники) програма не веде");
        } else if self.requested {
            error("Оберіть систему оподаткування: єдиний податок групи 1, 2 або 3 чи загальна");
        } else {
            return Ok(None);
        }
        Ok(Some(Wanted::General))
    }

    /// The fields of the status that any taxation system has.
    fn write_status(&self, h: &mut Row) {
        let f = TaxStatusHeader::F;
        put_flag(h, f.vat_payer, self.draft.vat_payer);
        // The VAT registration date, taken from the part of the module `vat`; the tax status is its
        // only source.
        if let Some(on) = self.draft.vat_registered_on {
            h.write(
                module_sdk_ledger::tax_profile::status_doc::TaxStatusHeader::F.vat_registered_on,
                on,
            );
        }
        h.write(f.esv_exempt, EsvExemption::NotExempt);
        let decision = self.part.local_council_decision.as_deref().map(str::trim);
        if let Some(decision) = decision.filter(|d| !d.is_empty()) {
            h.write(f.local_council_decision, decision.to_string());
        }
        // The state registration falls within the accounting, so the status (and ЄСВ за себе for
        // the month of registration, ч. 5 ст. 8 Закону № 2464-VI) begins on that date. This is the
        // same reading as in the choice of the rates (`setup.taxOption.list`): no 3 % from it
        // (пп. 298.1.2 абз. 2, пп. 4 п. 293.8 ПКУ, the rules of the profile).
        let reason = match self.part.registration_date {
            Some(on) => {
                h.write(f.registration_date, on);
                if module_sdk_ledger::tax_profile::begins_at_state_registration(
                    on,
                    self.draft.start,
                ) {
                    StatusReason::Registration
                } else {
                    StatusReason::Initial
                }
            }
            None => StatusReason::Initial,
        };
        h.write(f.reason, reason);
    }

    /// The group of the single tax and its rate.
    fn write_single_tax(
        &self,
        ctx: &WriteCtx<'_>,
        state: &mut SetupState,
        h: &mut Row,
        group: Group,
        errors: &mut Vec<FieldError>,
    ) -> Result<()> {
        let f = TaxStatusHeader::F;
        h.write(f.system, System::Single);
        h.write(f.group, group);
        if group == Group::G3 {
            match self.rate_3() {
                Some(rate) => h.write(f.rate, rate),
                None => errors.push(FieldError::new(
                    format!("{PATH}.singleTaxRate"),
                    "Ставка єдиного податку групи 3 — 3 % або 5 % (п. 293.3 ПКУ)",
                )),
            }
            return Ok(());
        }

        // п. 293.2 ПКУ: the local council sets the rate within 10 % ПМ (1 група) / 20 % МЗП
        // (2 група) on 1 January
        let year = Year::of(self.draft.start);
        let rates = YearRates::load(&ctx.read(), year)?;
        let max = rates.max_monthly_rate(group);
        let (percent, amount) = (self.part.council_rate_percent, self.part.fixed_rate);
        if let Some(percent) = percent {
            h.write(f.council_rate_percent, percent);
        }
        if let Some(amount) = amount {
            h.write(f.fixed_rate, amount);
        }
        if percent.is_some() || amount.is_some() {
            return Ok(());
        }
        h.write(f.fixed_rate, max);
        let base = if group == Group::G1 {
            "10 % прожиткового мінімуму"
        } else {
            "20 % мінімальної заробітної плати"
        };
        state.notice(Notice::new(FopNotice::SetupFixedRateDefault, format!(
                "Ставку єдиного податку групи {} не вказано: застосовано граничну {} грн на місяць ({base} на 01.01.{year}, п. 293.2 ПКУ). \
                 Якщо рішенням місцевої ради встановлено меншу ставку, вкажіть її в полі «Ставка ЄП на місяць» кроку «Система оподаткування»",
                group.number(),
                module_sdk_ledger::kernel::format_amount_ua(max)
            )).at(format!("{PATH}.fixedRate")));
        Ok(())
    }

    /// п. 293.3 ПКУ: 3 % for a VAT payer, 5 % for a non-payer, unless the draft names the rate;
    /// `None` for a rate that is neither.
    fn rate_3(&self) -> Option<ThirdGroupRate> {
        let given = self.part.single_tax_rate.as_ref().map(FopRateValue::text);
        match given.filter(|text| !text.trim().is_empty()) {
            Some(text) => parse_rate(&text),
            None if self.draft.vat_payer => Some(ThirdGroupRate::Three),
            None => Some(ThirdGroupRate::Five),
        }
    }

    /// КВЕД codes: the income from an activity that is not in the register of single tax payers is
    /// taxed at 15 % (п. 293.4 ПКУ), so the status of a single tax payer names its activities
    /// (classes of the core classifier `kved`, ДК 009:2010). These are the module's own `kveds`,
    /// else the kinds of activity of the organization (`activities`, the main one first), else its
    /// main `kved`.
    fn activities(&self) -> Result<Vec<Activity>> {
        let of_module = |i: usize, code: &str| Activity {
            code: code.to_string(),
            path: format!("{PATH}.kveds[{i}]"),
        };
        let mut list: Vec<Activity> = match &self.part.kveds {
            Some(codes) => codes
                .iter()
                .enumerate()
                .map(|(i, code)| of_module(i, code.trim()))
                .collect(),
            // When the part of the module names no `kveds`, the codes of the kinds of activity that
            // the core resolved are used, the main one first, as if the part had named them.
            None if self.requested => self
                .draft
                .activity_codes
                .iter()
                .enumerate()
                .map(|(i, code)| of_module(i, code))
                .collect(),
            None => Vec::new(),
        };
        if list.is_empty() {
            list = self.activities_of_organization()?;
        }
        if list.is_empty() {
            let main = self.organization.text_at(OrganizationData::F.kved)?;
            if !main.trim().is_empty() {
                list.push(Activity {
                    code: main.trim().to_string(),
                    path: "draft.organization.kved".to_string(),
                });
            }
        }
        Ok(list)
    }

    /// The rows of `activities` of the organization that name a КВЕД, the main one first.
    fn activities_of_organization(&self) -> Result<Vec<Activity>> {
        let rows = self.organization.get(ACTIVITIES).and_then(Value::as_array);
        let mut main_first: Vec<(bool, usize, String)> = Vec::new();
        for (i, row) in rows.into_iter().flatten().enumerate() {
            let Some(row) = row.as_object() else { continue };
            // The draft names the kind of activity by its code.
            let code = row.text_at(ActivityRow::F.kved)?.trim().to_string();
            if !code.is_empty() {
                main_first.push((!row.flag_at(ActivityRow::F.main)?, i, code));
            }
        }
        main_first.sort();
        Ok(main_first
            .into_iter()
            .map(|(_, i, code)| Activity {
                code,
                path: format!("draft.organization.{ACTIVITIES}[{i}].kved"),
            })
            .collect())
    }

    /// ПДФО of the general system is counted from the net income of the calendar year (ПКУ п. 177.2,
    /// пп. 177.5.1), and the books of a ФОП that start after 1 January lack its first months: the
    /// wizard says what to add by hand. A ФОП registered within the accounting had no income before.
    fn general_mid_year(&self, state: &mut SetupState) {
        let start = self.draft.start;
        let from_new_year = start.month() == 1 && start.day() == 1;
        let new_fop = self.part.registration_date.is_some_and(|on| {
            module_sdk_ledger::tax_profile::begins_at_state_registration(on, start)
        });
        if from_new_year || new_fop {
            return;
        }

        let from = module_sdk_ledger::kernel::format_date_ua(start);
        state.notice(
            Notice::new(
                FopNotice::SetupGeneralMidYear,
                format!(
                    "Доходів і витрат з 1 січня до {from} програма не має: «Облік доходів і витрат», ПДФО і військовий збір рахуються лише з {from}. У річній декларації додайте доходи й витрати цих місяців і вже нараховані авансові внески (п. 177.2, пп. 177.5.1, 177.5.3 ПКУ)"
                ),
            )
            .at("draft.accountingStartDate"),
        );
    }

    /// Accounting starts after 1 January, so the income of the year before the start and the tax of
    /// the last declaration (п. 291.4, 296.3 ПКУ) come from «Вступні дані єдиного податку», taken
    /// from the draft (`opening`) or entered after the wizard.
    fn opening(&self, ctx: &mut WriteCtx<'_>, state: &mut SetupState) -> Result<()> {
        let start = self.draft.start;
        if start.month() == 1 && start.day() == 1 {
            return Ok(());
        }
        if let Some(opening) = &self.part.opening {
            return opening_data(ctx, self.draft, state, opening);
        }
        let from = module_sdk_ledger::kernel::format_date_ua(start);
        state.notice(Notice::new(FopNotice::SetupOpeningMissing, format!(
                "Облік починається з {from}: внесіть документ «Вступні дані єдиного податку» (Звітність → Вступні дані єдиного податку) — дохід з 1 січня за кварталами і ЄП та ВЗ з декларації за попередній звітний період. Без нього ліміт доходу й декларація наростаючим підсумком рахуються лише з {from} (п. 291.4, 296.3 ПКУ)"
            )).at(format!("{PATH}.opening")));
        Ok(())
    }
}

/// The rows «КВЕД» of the status, the first one is the main; a КВЕД named twice is one row.
fn kved_rows(
    ctx: &ReadCtx<'_>,
    activities: &[Activity],
    errors: &mut Vec<FieldError>,
) -> Result<Vec<Row>> {
    let mut rows: Vec<Row> = Vec::new();
    let mut written = Vec::new();
    for Activity { code, path } in activities {
        let Some(class) = kved_class(ctx, code)? else {
            errors.push(FieldError::new(
                path.clone(),
                format!("Код КВЕД «{code}» відсутній у класифікаторі ДК 009:2010"),
            ));
            continue;
        };
        let kved = Ref::new(class.id);
        if written.contains(&kved) {
            continue;
        }
        written.push(kved);
        let mut row = Row::new();
        row.write(KvedLine::F.kved, kved);
        put_flag(&mut row, KvedLine::F.main, rows.is_empty());
        rows.push(row);
    }
    Ok(rows)
}

/// Saves and posts a document of the wizard and names it in «Підсумок»; `errors` moves the messages
/// of the fields to the paths of the draft.
fn save(
    ctx: &mut WriteCtx<'_>,
    state: &mut SetupState,
    doc: Document,
    errors: fn(Error) -> Error,
) -> Result<Document> {
    let saved = ctx.save_document(doc, true).map_err(errors)?;
    state.documents.push(saved.id);
    state.created.push(SetupCreated {
        kind: "document".into(),
        object_type: saved.doc_type.clone(),
        id: saved.id.to_string(),
        name: saved.number.clone(),
    });
    Ok(saved)
}

/// «Вступні дані єдиного податку» from `draft.modules.fop.opening`: `{quarters: [{quarter: "1",
/// income, incomeExcess}], singleTax, militaryLevy, startQuarterSingleTax, startQuarterMilitaryLevy,
/// esvFrom, esvChecked, esvMonths: [{period: "2026-01", base, exempt}]}`, dated on the first day of
/// accounting. Without `esvMonths` the
/// document fills ЄСВ за себе for the months before the start with the minimum base and the wizard
/// warns.
fn opening_data(
    ctx: &mut WriteCtx<'_>,
    draft: &SetupDraft,
    state: &mut SetupState,
    o: &FopOpening,
) -> Result<()> {
    let mut doc = Document::new(OPENING, state.org()?, draft.start);
    doc.comment = "Вступні дані єдиного податку (майстер «Нова організація»)".into();
    let oh = OpeningHeader::F;
    if let Some(a) = o.single_tax {
        doc.header.write(oh.single_tax, a);
    }
    if let Some(a) = o.military_levy {
        doc.header.write(oh.military_levy, a);
    }
    if let Some(a) = o.start_quarter_single_tax {
        doc.header.write(oh.start_quarter_single_tax, a);
    }
    if let Some(a) = o.start_quarter_military_levy {
        doc.header.write(oh.start_quarter_military_levy, a);
    }
    doc.tables.insert(
        OpeningTables::F.quarters.name().to_string(),
        o.quarters.iter().map(quarter_row).collect(),
    );
    // ЄСВ за себе of the months before the start
    if let Some(d) = o.esv_from {
        doc.header.write(oh.esv_from, d);
    }
    put_flag(&mut doc.header, oh.esv_checked, o.esv_checked == Some(true));
    doc.tables.insert(
        OpeningTables::F.esv_months.name().to_string(),
        o.esv_months.iter().map(esv_row).collect(),
    );
    let saved = save(ctx, state, doc, remap_opening)?;
    if let Some(notice) = start_quarter_tax_missing(&ctx.read(), &saved)? {
        state.notice(notice.at(format!(
            "{PATH}.opening.{}",
            oh.start_quarter_single_tax.name()
        )));
    }
    let months = crate::documents::stored_rows(&saved, OpeningTables::F.esv_months);
    let checked = saved.header.read_or_default(oh.esv_checked)?;
    if o.esv_months.is_empty()
        && !checked
        && let (Some(first), Some(last)) = (months.first(), months.last())
    {
        // The program wrote these rows itself; a blank month shows as blank in the warning.
        let label = |r: &Row| -> Result<String> {
            Ok(r.read(OpeningEsvLine::F.period)?
                .map_or_else(String::new, |p| p.label_ua()))
        };
        state.notice(Notice::new(FopNotice::SetupEsvMonthsDefault, format!(
                "ЄСВ за себе за {} — {} (до початку обліку) записано у «Вступні дані єдиного податку» {} з мінімальною базою кожного місяця: річний додаток 1 і рядок 21 декларації охоплюють увесь рік (п. 296.3 ПКУ). Якщо база була більшою або діяло звільнення, виправте місяці в документі й позначте «Бази ЄСВ до початку обліку звірено»",
                label(first)?,
                label(last)?,
                saved.number
            )).at(format!("{PATH}.opening.esvMonths")));
    }
    Ok(())
}

fn quarter_row(q: &FopOpeningQuarter) -> Row {
    let f = OpeningQuarterLine::F;
    let mut row = Row::new();
    // The code is kept as given: `doc.save` checks it and reports its own message.
    let code = q
        .quarter
        .as_ref()
        .map_or_else(String::new, FopRateValue::text);
    row.insert(f.quarter.name().to_string(), Value::String(code));
    // saturate: a blank field of a draft counts as zero, as in the form and in the recalculation
    row.write(f.income, q.income.unwrap_or(Amount::ZERO));
    // saturate: a blank field of a draft counts as zero, as in the form and in the recalculation
    row.write(f.income_excess, q.income_excess.unwrap_or(Amount::ZERO));
    row
}

fn esv_row(month: &FopOpeningEsvMonth) -> Row {
    let f = OpeningEsvLine::F;
    let mut row = Row::new();
    if let Some(p) = month.period {
        row.write(f.period, p);
    }
    // saturate: a blank field of a draft counts as zero, as in the form and in the recalculation
    row.write(f.base, month.base.unwrap_or(Amount::ZERO));
    let exempt = month
        .exempt
        .as_ref()
        // saturate: a blank exemption from ЄСВ means no exemption (the default of the field)
        .map_or(EsvExemption::NotExempt, |e| e.0);
    row.write(f.exempt, exempt);
    row
}

/// The messages of the fields of «Вступні дані єдиного податку» at the paths of the draft.
fn remap_opening(err: Error) -> Error {
    let Error::Validation { messages } = err else {
        return err;
    };
    Error::Validation {
        messages: messages
            .into_iter()
            .map(|m| FieldError::new(format!("{PATH}.opening.{}", m.field), m.message))
            .collect(),
    }
}

/// The step `fop.own_funds` of `org.create`: the difference of the opening balances of a ФОП is not
/// an error but the own funds of the entrepreneur. Закон № 996-XIV does not apply to an individual
/// entrepreneur (ст. 2: юридичні особи, представництва іноземних суб'єктів). The technical ledger
/// of a ФОП has no balance sheet to balance, but its auxiliary account 00 must still end at zero
/// (`engine.opening_account_zero`: технічні рахунки після закриття мають нульове сальдо). The step
/// answers the core ([`SetupStep::close_opening_difference`]): the difference goes to Кт 401 (Дт
/// 401 when the liabilities are larger) **in the same «Введення залишків»** (a second document with
/// that one entry would show up neither in «Підсумок» nor in the journal). The module already reads
/// this account as the own funds of the entrepreneur (`domain::classify`: 40–43, 46 are «власні
/// кошти»).
pub struct FopOwnFundsSetup;

/// The account of the entrepreneur's own funds in the technical ledger.
pub const OWN_FUNDS_ACCOUNT: &str = module_sdk_ledger::acc::SHARE_CAPITAL.code();

impl SetupStep for FopOwnFundsSetup {
    fn code(&self) -> &str {
        "fop.own_funds"
    }

    fn order(&self) -> u32 {
        // The step writes nothing itself: the core consults it from the step of the opening
        // document.
        85
    }

    fn run(
        &self,
        _ctx: &mut WriteCtx<'_>,
        _draft: &SetupDraft,
        _state: &mut SetupState,
    ) -> Result<()> {
        Ok(())
    }

    fn close_opening_difference(&self, draft: &SetupDraft) -> Option<OpeningClose> {
        draft.is_fop().then_some(OpeningClose {
            account: OWN_FUNDS_ACCOUNT,
            what: "власні кошти підприємця",
            why: "для ФОП це не помилка — бухгалтерський баланс ФОП не складає",
        })
    }
}

/// A class of the classifier `kved` by its id or by its code (`"62.01"`).
fn kved_class(ctx: &ReadCtx<'_>, given: &str) -> Result<Option<CatalogItem>> {
    if given.is_empty() {
        return Ok(None);
    }
    if let Ok(id) = Id::parse(given) {
        return Ok(ctx
            .catalog_item_opt(&id)?
            .filter(|c| c.catalog_type == KVED));
    }
    ctx.catalog_by_code(KVED, given)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_of_the_wizard() {
        assert_eq!(parse_rate("5"), Some(ThirdGroupRate::Five));
        assert_eq!(parse_rate("5 %"), Some(ThirdGroupRate::Five));
        assert_eq!(parse_rate("0,03"), Some(ThirdGroupRate::Three));
        assert_eq!(parse_rate("3"), Some(ThirdGroupRate::Three));
        assert_eq!(parse_rate("4"), None);
        assert_eq!(parse_rate(""), None);
    }

    /// The keys of `opening` are the field names of «Вступні дані єдиного податку»: the module's
    /// part describes the document in the document's own words (one source of the names).
    #[test]
    fn the_opening_of_the_part_names_the_fields_of_the_document() {
        let schema = module_sdk_ledger::usecase::inline_schema_of::<FopOpening>();
        let keys = |s: &Value| -> Vec<String> {
            let mut k: Vec<String> = s["properties"]
                .as_object()
                .map(|p| p.keys().cloned().collect())
                .unwrap_or_default();
            k.sort();
            k
        };
        let oh = OpeningHeader::F;
        let mut header: Vec<String> = [
            oh.single_tax.name(),
            oh.military_levy.name(),
            oh.start_quarter_single_tax.name(),
            oh.start_quarter_military_levy.name(),
            oh.esv_from.name(),
            oh.esv_checked.name(),
            OpeningTables::F.quarters.name(),
            OpeningTables::F.esv_months.name(),
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        header.sort();
        assert_eq!(keys(&schema), header);
        let ql = OpeningQuarterLine::F;
        let mut quarter: Vec<String> =
            [ql.quarter.name(), ql.income.name(), ql.income_excess.name()]
                .iter()
                .map(|s| s.to_string())
                .collect();
        quarter.sort();
        assert_eq!(
            keys(&module_sdk_ledger::usecase::inline_schema_of::<
                FopOpeningQuarter,
            >()),
            quarter
        );
        let el = OpeningEsvLine::F;
        let mut month: Vec<String> = [el.period.name(), el.base.name(), el.exempt.name()]
            .iter()
            .map(|s| s.to_string())
            .collect();
        month.sort();
        assert_eq!(
            keys(&module_sdk_ledger::usecase::inline_schema_of::<
                FopOpeningEsvMonth,
            >()),
            month
        );
    }

    #[test]
    fn error_paths_point_at_the_wizard_steps() {
        assert_eq!(draft_path("fixedRate"), "draft.modules.fop.fixedRate");
        assert_eq!(draft_path("group"), "draft.modules.fop.taxSystem");
        assert_eq!(draft_path("rate"), "draft.modules.fop.singleTaxRate");
        assert_eq!(draft_path("kveds"), "draft.organization.kved");
        assert_eq!(draft_path("vatPayer"), "draft.organization.vatPayer");
    }
}
