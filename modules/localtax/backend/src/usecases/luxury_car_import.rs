//! `localtax.luxuryCar.import {year, file, replace?}`: imports the Ministry of Economy's list of
//! passenger cars for a tax year (пп. 267.2.1 ПКУ: the Ministry publishes it on its site by 1
//! February) into the catalog `localtax.luxury_car_entry`.
//!
//! The file is a CSV (UTF-8, the separator `;` or `,`, a header row) with the columns «марка»,
//! «модель», «рік випуску», «об'єм циліндрів двигуна» and «тип пального», found by their headers.
//! Rows without a brand or a model are skipped, with the reason.

use crate::model::catalogs::LuxuryEntry;

/// The params of a notice about a line of the file (numbered from 1); the answer reads them back.
#[derive(Serialize, serde::Deserialize)]
struct LineOfFile {
    line: usize,
}
use base64::Engine as _;
use module_sdk_ledger::access::CatAction;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DryRun, Messages};
use schemars::JsonSchema;
use serde::Serialize;

use crate::model::catalogs::LUXURY_ENTRY;
use module_sdk_ledger::typed::TypedRow;

use crate::model::catalogs::luxury_car_entry::{LuxuryEntryData, LuxuryFuel};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct LuxuryImportInput {
        year: ["required", "positive_integer"],
        file: ["required", "string"],
        fileName: "string",
        replace: [{"default": false}, "boolean"],
    }
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "LuxuryImportSkipped")]
pub struct Skipped {
    pub line: usize,
    pub reason: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "LuxuryImportResult")]
pub struct ImportResult {
    pub added: usize,
    pub removed: usize,
    pub skipped: Vec<Skipped>,
}

module_sdk_ledger::receipt! {
    /// What `localtax.luxuryCar.import` wrote: the counts and the skipped lines with their reasons,
    /// which the response cannot read again after the commit (`params.line` is the line of the
    /// file).
    pub struct Imported {
        pub added: usize,
        pub removed: usize,
        pub skipped: Messages,
    }
}

impl Imported {
    /// The response: [`ImportResult`].
    fn result(&self) -> Result<ImportResult> {
        Ok(ImportResult {
            added: self.added,
            removed: self.removed,
            skipped: self
                .skipped
                .iter()
                .map(|n| {
                    let LineOfFile { line } = n.params_as()?;
                    Ok(Skipped {
                        line,
                        reason: n.message.clone(),
                    })
                })
                .collect::<Result<_>>()?,
        })
    }
}

pub struct LuxuryCarImport;

/// The fuel of a text of the list (`бензин`, `дизель`, `електро`, `гібрид` …).
fn fuel_of(text: &str) -> Option<LuxuryFuel> {
    let t = text.to_lowercase();
    let has = |s: &str| t.contains(s);
    let petrol = has("бенз");
    let diesel = has("диз");
    let electric = has("елек") || has("гібр");
    let gas = has("газ");
    Some(match (petrol, diesel, electric, gas) {
        (true, _, true, _) => LuxuryFuel::PetrolElectric,
        (_, true, true, _) => LuxuryFuel::DieselElectric,
        (true, _, _, true) => LuxuryFuel::PetrolGas,
        (_, true, _, true) => LuxuryFuel::DieselGas,
        (true, ..) => LuxuryFuel::Petrol,
        (_, true, ..) => LuxuryFuel::Diesel,
        (_, _, true, _) => LuxuryFuel::Electric,
        (_, _, _, true) => LuxuryFuel::Gas,
        (false, false, false, false) => return None,
    })
}

fn split(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c == sep && !quoted => out.push(std::mem::take(&mut cur).trim().to_string()),
            c => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

impl Command for LuxuryCarImport {
    const NAME: &'static str = "localtax.luxuryCar.import";
    /// The method creates entries of the Мінекономіки car list, so it needs `CREATE` of the
    /// catalog.
    const ACCESS: Access = Access::cat::<LuxuryEntry>(CatAction::Create);
    /// Why there is no screen for it (`x-apiOnly`).
    const API_ONLY: Option<&'static str> = Some(
        "Імпорту переліку легкових автомобілів з файлу на екрані ще немає (обмеження довідки «Місцеві податки»): записи додають у довіднику по одному; файл — через API",
    );
    const DESCRIPTION: &'static str = "Імпорт переліку легкових автомобілів на податковий рік (CSV) у довідник «Перелік автомобілів (транспортний податок)»";
    const LABELS: &'static [(&'static str, &'static str)] = &[
        ("year", "Податковий рік"),
        ("file", "Файл переліку"),
        ("fileName", "Ім'я файлу"),
        ("replace", "Замінити перелік року"),
    ];
    /// The group «Імпорт» comes from the verb. The import fills a catalog, so its effect is data
    /// (as in `hr.profession.import`), not the ledger as for the other imports.
    const EFFECT: WriteEffect = WriteEffect::Data;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = LuxuryImportInput;
    type Output = Imported;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<ImportResult>()
    }

    fn respond(&self, done: &Imported, _ctx: &dyn InteractiveReads) -> Result<Value> {
        Ok(serde_json::to_value(done.result()?)?)
    }

    fn execute(&self, input: LuxuryImportInput, ctx: &mut WriteCtx<'_>) -> Result<Imported> {
        let year = super::year(input.year)?;
        let text = text_of(&input.file)?;
        let list = ListText::read(&text)?;
        let origin = format!(
            "{} (імпорт {})",
            input
                .file_name
                .unwrap_or_else(|| "перелік Мінекономіки".into()),
            module_sdk_ledger::kernel::format_date_ua(ctx.today())
        );

        let removed = if input.replace {
            remove_year(ctx, year)?
        } else {
            0
        };
        let mut added = 0;
        let mut skipped = Vec::new();
        for (line, cells) in &list.lines {
            let Some(mut entry) = list.columns.entry(cells, year) else {
                skipped.push(
                    FieldError::new("file", "немає марки або моделі")
                        .with_params(&LineOfFile { line: *line })?,
                );
                continue;
            };
            entry.origin = Some(origin.clone());
            create(ctx, entry)?;
            added += 1;
        }
        Ok(Imported {
            added,
            removed,
            skipped: Messages::new(skipped),
        })
    }
}

/// The text of the file sent in base64.
fn text_of(file: &str) -> Result<String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(file.trim())
        .map_err(|_| Error::field("file", "Файл має бути переданий у base64"))?;
    let text = String::from_utf8(bytes).map_err(|_| {
        Error::field(
            "file",
            "Файл переліку має бути CSV у кодуванні UTF-8 (збережіть таблицю як «CSV UTF-8»)",
        )
    })?;
    let text = text.trim_start_matches('\u{feff}');
    module_sdk_ledger::text_list::check_length("file", text)?;
    Ok(text.to_string())
}

/// The list read from the file: its columns and the cells of every line that is not blank, with
/// the number of the line in the file.
struct ListText {
    columns: Columns,
    lines: Vec<(usize, Vec<String>)>,
}

impl ListText {
    fn read(text: &str) -> Result<Self> {
        let mut lines = text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty());
        let Some((_, header)) = lines.next() else {
            return Err(Error::field("file", "Файл порожній"));
        };
        let separator = if header.matches(';').count() >= header.matches(',').count() {
            ';'
        } else {
            ','
        };
        Ok(ListText {
            columns: Columns::of_header(&split(header, separator))?,
            lines: lines
                .map(|(index, line)| (index + 1, split(line, separator)))
                .collect(),
        })
    }
}

/// The places of the columns, found by the words of the headings.
struct Columns {
    brand: usize,
    model: usize,
    made: Option<usize>,
    engine_cc: Option<usize>,
    fuel: Option<usize>,
}

impl Columns {
    fn of_header(header: &[String]) -> Result<Self> {
        let header: Vec<String> = header.iter().map(|h| h.to_lowercase()).collect();
        let place = |words: &[&str]| {
            header
                .iter()
                .position(|h| words.iter().any(|word| h.contains(word)))
        };
        let (Some(brand), Some(model)) = (place(&["марка"]), place(&["модель"])) else {
            return Err(Error::field(
                "file",
                "У першому рядку файлу немає колонок «Марка» і «Модель»",
            ));
        };
        Ok(Columns {
            brand,
            model,
            made: place(&["рік"]),
            // term-exception: apostrof-typohrafskyi: the headings of the ministry's file, as typed there
            engine_cc: place(&["об'єм", "об’єм", "обєм", "куб"]),
            fuel: place(&["пальн"]),
        })
    }

    /// The entry of a line; `None` without the brand or the model.
    fn entry(
        &self,
        cells: &[String],
        year: module_sdk_ledger::kernel::Year,
    ) -> Option<LuxuryEntryData> {
        let filled = |place: usize| cells.get(place).filter(|cell| !cell.is_empty());
        let optional = |place: Option<usize>| place.and_then(filled);
        Some(LuxuryEntryData {
            year,
            brand: filled(self.brand)?.clone(),
            model: filled(self.model)?.clone(),
            manufacture_year: optional(self.made).and_then(|cell| whole_number(cell)),
            engine_cc: optional(self.engine_cc).and_then(|cell| whole_number(cell)),
            fuel: optional(self.fuel).and_then(|cell| fuel_of(cell)),
            origin: None,
        })
    }
}

/// A whole number of the list, with or without spaces between the thousands.
fn whole_number(cell: &str) -> Option<i64> {
    // saturate: a cell that is not a whole number leaves this detail blank; the entry stays in the
    // list by its brand and model
    cell.replace([' ', '\u{a0}'], "").parse::<i64>().ok()
}

/// Marks the entries of the year as deleted; returns how many there were.
fn remove_year(ctx: &mut WriteCtx<'_>, year: module_sdk_ledger::kernel::Year) -> Result<usize> {
    let mut removed = 0;
    for entry in ctx.read().catalog_items(LUXURY_ENTRY, None)? {
        if entry.data.read(LuxuryEntryData::F.year)? == Some(year) {
            ctx.mark_catalog_deleted(LUXURY_ENTRY, &entry.id, true)?;
            removed += 1;
        }
    }
    Ok(removed)
}

/// Creates the entry. A blank detail is not written, so it leaves no key in the card.
fn create(ctx: &mut WriteCtx<'_>, entry: LuxuryEntryData) -> Result<()> {
    let name = format!("{} {}", entry.brand, entry.model);
    let f = LuxuryEntryData::F;
    let mut data = Row::new();
    data.write(f.year, entry.year);
    data.write(f.brand, entry.brand);
    data.write(f.model, entry.model);
    data.write_opt(f.origin, entry.origin);
    data.write_opt(f.manufacture_year, entry.manufacture_year);
    data.write_opt(f.engine_cc, entry.engine_cc);
    data.write_opt(f.fuel, entry.fuel);
    ctx.create_catalog_item(LUXURY_ENTRY, "", &name, Value::Object(data))?;
    Ok(())
}
