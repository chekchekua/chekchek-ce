//! `regforms.validate {base64 | xml, fileName?, form?}`: checks any DPS or Derzhstat file (made
//! here or by other software) against the embedded official XSD and the format of its publisher
//! (наказ № 729; формат Держстату): the encoding, no whitespace between elements, the schema
//! reference, the file name against `DECLARHEAD`.

use base64::Engine as _;
use engine::usecase::Query;
use engine::{Error, Result};
use serde::Serialize;

use crate::cp1251::forbidden_in_xml;
use crate::derzhstat::StatFileName;
use crate::filename::FileName;
use crate::format::XmlFormat;
use crate::xml::{self, XSI_NS};
use crate::xsd::{self, Violation};
use crate::{filename, schemas};

engine::input! {
    pub struct ValidateInput {
        base64: "string",
        xml: "string",
        fileName: ["trim", "string", {"max_length": 255}],
        form: ["trim", "to_uc", {"like": "^[JFS][0-9]{7}$"}],
    }
}

/// `regforms.validate`.
pub struct RegformsValidate;

/// A format problem (not an XSD one).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformFormatProblem")]
pub struct FormatProblem {
    pub code: String,
    pub message: String,
}

/// Result of a check.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(rename = "RegformValidation")]
pub struct Validation {
    /// No XSD violations and no format problems.
    pub valid: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub violations: Vec<Violation>,
    pub format: Vec<FormatProblem>,
}

fn problem(code: &str, message: impl Into<String>) -> FormatProblem {
    FormatProblem {
        code: code.to_string(),
        message: message.into(),
    }
}

fn head_value<'a>(root: &'a xml::Node, tag: &str) -> Option<&'a str> {
    root.child("DECLARHEAD")?.child(tag).map(|n| n.text.trim())
}

/// Form code from `DECLARHEAD` (`C_DOC` + `C_DOC_SUB` + `C_DOC_VER` padded to 2).
fn code_of_head(root: &xml::Node) -> Option<String> {
    let ver: u32 = head_value(root, "C_DOC_VER")?.parse().ok()?;
    Some(format!(
        "{}{}{ver:02}",
        head_value(root, "C_DOC")?,
        head_value(root, "C_DOC_SUB")?
    ))
}

/// What a file name says about the head of its document.
struct NameOfHead<'a> {
    numbers: Vec<(&'static str, i64)>,
    c_doc: &'a str,
    c_doc_sub: &'a str,
    tin: &'a str,
}

/// A file name of the DPS (наказ № 729).
impl<'a> From<&'a FileName> for NameOfHead<'a> {
    fn from(name: &'a FileName) -> Self {
        NameOfHead {
            numbers: vec![
                ("C_REG", name.c_reg.into()),
                ("C_RAJ", name.c_raj.into()),
                ("C_DOC_VER", name.c_doc_ver.into()),
                ("C_DOC_STAN", name.c_doc_stan.into()),
                ("C_DOC_TYPE", name.c_doc_type.into()),
                ("C_DOC_CNT", name.c_doc_cnt.into()),
                ("PERIOD_TYPE", name.period_type.into()),
                ("PERIOD_MONTH", name.period_month.into()),
                ("PERIOD_YEAR", name.period_year.into()),
                ("C_STI_ORIG", name.c_sti_orig.into()),
            ],
            c_doc: &name.c_doc,
            c_doc_sub: &name.c_doc_sub,
            tin: &name.tin,
        }
    }
}

/// A file name of Derzhstat (п. 2 формату Держстату).
impl<'a> From<&'a StatFileName> for NameOfHead<'a> {
    fn from(name: &'a StatFileName) -> Self {
        NameOfHead {
            numbers: vec![
                ("C_REG", name.c_reg.into()),
                ("C_RAJ", name.c_raj.into()),
                ("C_DOC_VER", name.c_doc_ver.into()),
                ("C_DOC_TYPE", name.c_doc_type.into()),
                ("C_DOC_CNT", name.c_doc_cnt.into()),
                ("PERIOD_MONTH", name.period_month.into()),
                ("PERIOD_YEAR", name.period_year.into()),
            ],
            c_doc: &name.c_doc,
            c_doc_sub: &name.c_doc_sub,
            tin: &name.tin,
        }
    }
}

impl NameOfHead<'_> {
    /// Compares the name with the head of the document.
    fn compare(&self, root: &xml::Node, out: &mut Vec<FormatProblem>) {
        // saturate: a value of the head that is not a number differs from the name and is reported below
        let number = |t: &str| head_value(root, t).and_then(|v| v.parse::<i64>().ok());
        for (tag, v) in &self.numbers {
            if number(tag) != Some(*v) {
                out.push(problem(
                    "fileName",
                    format!(
                        "Ім'я файлу не відповідає заголовку: {tag} у файлі — {}, в імені — {v}",
                        // saturate: a message of a mismatch shows «(немає)» for a tag the head lacks
                        head_value(root, tag).unwrap_or("(немає)")
                    ),
                ));
            }
        }

        for (tag, v) in [("C_DOC", self.c_doc), ("C_DOC_SUB", self.c_doc_sub)] {
            if head_value(root, tag) != Some(v) {
                out.push(problem(
                    "fileName",
                    format!("Ім'я файлу не відповідає заголовку: {tag} в імені — {v}"),
                ));
            }
        }

        // saturate: a TIN that is not one compares as absent: both sides are reported by the checks of the name
        let as_named = |tin: &str| filename::tin_field(tin).ok();
        if let Some(tin) = head_value(root, "TIN")
            && as_named(tin) != as_named(self.tin)
        {
            out.push(problem(
                "fileName",
                format!(
                    "Ім'я файлу не відповідає заголовку: TIN у файлі — {tin}, в імені — {}",
                    self.tin
                ),
            ));
        }
    }
}

impl Query for RegformsValidate {
    const NAME: &'static str = "regforms.validate";
    /// Any signed-in user: checking a file against its XSD reads no data from the database (the
    /// baseline).
    const ACCESS: engine::usecase::Access = engine::usecase::Access::Public;
    const DESCRIPTION: &'static str = "Перевірити файл звітності ДПС або Держстату за офіційною XSD і форматом (наказ № 729, формат Держстату)";
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    type Speed = engine::usecase::Fast;
    type Input = ValidateInput;
    type Output = Validation;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(
        &self,
        input: ValidateInput,
        _ctx: &dyn engine::InteractiveReads,
    ) -> Result<Validation> {
        match (&input.base64, &input.xml) {
            (Some(b), None) => {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(b.trim())
                    .map_err(|_| {
                        Error::field("base64", "Вміст файлу має бути закодовано в Base64")
                    })?;
                Ok(check_bytes(
                    &bytes,
                    input.file_name.as_deref(),
                    input.form.as_deref(),
                ))
            }
            (None, Some(x)) => Ok(check_text(
                x,
                Vec::new(),
                input.file_name.as_deref(),
                input.form.as_deref(),
            )),
            (None, None) | (Some(_), Some(_)) => Err(Error::field(
                "base64",
                "Передайте вміст файлу: або base64 (байти файлу), або xml (текст)",
            )),
        }
    }
}

/// Checks the bytes of a DPS file: the encoding of наказ № 729 (windows-1251, no BOM), then
/// [`check_text`]. Also used by the import of the tax invoices of suppliers (`mod-vat`).
pub fn check_bytes(bytes: &[u8], file_name: Option<&str>, form: Option<&str>) -> Validation {
    let mut format = Vec::new();
    if bytes.starts_with(crate::xml::UTF8_BOM) {
        format.push(problem(
            "encoding",
            "Файл починається з BOM: для ДПС потрібне кодування windows-1251 без BOM",
        ));
    }
    let (text, enc) = match xml::decode(bytes) {
        Ok(v) => v,
        Err(e) => {
            format.push(problem("encoding", e.message));
            return Validation::unread(None, format);
        }
    };
    if !enc
        .as_deref()
        .is_some_and(|e| e.eq_ignore_ascii_case("windows-1251"))
    {
        format.push(problem(
            "encoding",
            "У директиві XML має бути encoding=\"windows-1251\" (наказ № 729)",
        ));
    }
    check_text(&text, format, file_name, form)
}

/// How many characters without a place in windows-1251 a problem names.
const NAMED_CHARACTERS: usize = 10;

/// Checks the text of a DPS file against the наказ № 729 format (the windows-1251 characters, the
/// declaration, no whitespace between elements, the schema reference, the file name against
/// `DECLARHEAD`) and the embedded XSD of its form.
pub fn check_text(
    text: &str,
    mut format: Vec<FormatProblem>,
    file_name: Option<&str>,
    form: Option<&str>,
) -> Validation {
    format.extend(charset_problem(text));
    let doc = match xml::parse(text) {
        Ok(d) => d,
        Err(e) => {
            format.push(problem("xml", e.message));
            return Validation::unread(None, format);
        }
    };
    format.extend(layout_problems(text, &doc));

    let declared = doc
        .root
        .attr_ns(XSI_NS, "noNamespaceSchemaLocation")
        .map(|s| s.trim().trim_end_matches(".xsd").to_ascii_uppercase());
    let code = form
        .map(str::to_string)
        .or_else(|| declared.clone())
        .or_else(|| code_of_head(&doc.root));
    let Some(code) = code else {
        format.push(problem(
            "form",
            "Не вдалося визначити форму: немає xsi:noNamespaceSchemaLocation і кодів у DECLARHEAD",
        ));
        return Validation::unread(None, format);
    };
    format.extend(schema_location_problem(declared.as_deref(), &code));
    let Some(embedded) = schemas::embedded(&code) else {
        format.push(problem(
            "form",
            format!("Схеми форми {code} немає серед вбудованих (реєстр ДПС від 01.10.2026)"),
        ));
        return Validation::unread(Some(code), format);
    };

    let violations = match schemas::schema(&code) {
        Ok(schema) => xsd::validate(&schema, &doc.root),
        Err(e) => {
            format.push(problem("form", format!("Схему {code} не завантажено: {e}")));
            Vec::new()
        }
    };
    if let Some(name) = file_name.filter(|n| !n.is_empty()) {
        file_name_problems(name, embedded.format, &doc.root, &mut format);
    }
    Validation {
        valid: violations.is_empty() && format.is_empty(),
        form: Some(code),
        title: Some(embedded.title.to_string()),
        violations,
        format,
    }
}

impl Validation {
    /// The result for a file that cannot be checked by a schema.
    fn unread(form: Option<String>, format: Vec<FormatProblem>) -> Self {
        Validation {
            valid: false,
            form,
            title: None,
            violations: Vec::new(),
            format,
        }
    }
}

/// Every character must exist in windows-1251 (наказ № 729). The first that do not are named; the
/// rest of the text is not read for more.
fn charset_problem(text: &str) -> Option<FormatProblem> {
    let mut bad: Vec<char> = Vec::new();
    for c in text.chars() {
        let mut buf = [0u8; 4];
        let (_, _, err) = encoding_rs::WINDOWS_1251.encode(c.encode_utf8(&mut buf));
        if (err || c == '\u{FFFD}' || forbidden_in_xml(c)) && !bad.contains(&c) {
            bad.push(c);
            if bad.len() == NAMED_CHARACTERS {
                break;
            }
        }
    }
    if bad.is_empty() {
        return None;
    }

    let named: Vec<String> = bad
        .iter()
        .map(|c| format!("«{c}» (U+{:04X})", u32::from(*c)))
        .collect();
    Some(problem(
        "charset",
        format!(
            "Текст містить символи, яких немає в кодуванні windows-1251: {} — такий файл ДПС не прийме",
            named.join(", ")
        ),
    ))
}

/// The declaration of the file, and nothing between its elements.
fn layout_problems(text: &str, doc: &xml::Document) -> Vec<FormatProblem> {
    let mut out = Vec::new();
    if !doc.has_declaration {
        out.push(problem(
            "declaration",
            "Файл має починатися з <?xml version=\"1.0\" encoding=\"windows-1251\"?>",
        ));
    }

    // наказ № 729: «між елементами не допускаються знаки пробілів, табуляцій тощо»
    let body = text.trim_end();
    let gap = body.as_bytes().windows(2).enumerate().any(|(i, w)| {
        w[0] == b'>'
            && char::from(w[1]).is_ascii_whitespace()
            && body
                .get(i + 1..)
                .is_some_and(|rest| rest.trim_start().starts_with('<'))
    });
    if gap {
        out.push(problem(
            "whitespace",
            "Між елементами є пробіли або переноси рядків: за наказом № 729 документ записується без них",
        ));
    }
    out
}

/// The schema the file names must be the one of its form.
fn schema_location_problem(declared: Option<&str>, code: &str) -> Option<FormatProblem> {
    let message = match declared {
        None => format!("Бракує атрибута xsi:noNamespaceSchemaLocation=\"{code}.xsd\""),
        Some(d) if d != code => {
            format!("Файл посилається на схему {d}.xsd, а перевіряється за {code}")
        }
        Some(_) => return None,
    };
    Some(problem("schemaLocation", message))
}

/// The file name by its own rules and against the head of the document.
fn file_name_problems(
    name: &str,
    format: XmlFormat,
    root: &xml::Node,
    out: &mut Vec<FormatProblem>,
) {
    match format {
        XmlFormat::Dps => match FileName::parse(name) {
            Ok(f) => NameOfHead::from(&f).compare(root, out),
            Err(e) => out.push(problem("fileName", e.0)),
        },
        XmlFormat::Derzhstat => match StatFileName::parse(name) {
            Ok(f) => NameOfHead::from(&f).compare(root, out),
            Err(e) => out.push(problem("fileName", e.0)),
        },
    }
}
