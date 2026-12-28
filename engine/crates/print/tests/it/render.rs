//! `print::render`: virtual files, errors with template positions, warnings, determinism,
//! embedded fonts.

use engine::PrintSource;
use engine::print::{Party, PartyPerson};
use pretty_assertions::assert_eq;
use print::testing::{assert_text, page_count, pdf_text, pdf_title};
use serde_json::{Value, json};

const PAGE: &str = r#"#import "/lib.typ": *
#import "/extra.typ": greet
#let d = json("/data.json")
#show: form.with(d.frame)
#doc-title(d.title, number: "1", date: "1 січня 2026 р.")
#greet(d.name)
"#;

const EXTRA: &str = r#"#let greet(name) = [Вітаю, #name! Ґанок, їжак, є, №, «лапки».]"#;

fn source() -> PrintSource {
    PrintSource::new(
        PAGE,
        json!({"frame": {"title": "Тест", "footer": "Тест № 1", "watermark": null, "landscape": false},
               "title": "Тест", "name": "Олена *не розмітка* #x"}),
        "Тест",
    )
    .with_file("/extra.typ", EXTRA)
}

#[test]
fn renders_extra_files_cyrillic_and_data_as_plain_text() {
    let r = print::render(&source()).unwrap();
    assert!(r.pdf.starts_with(b"%PDF"));
    assert_eq!(r.pages, 1);
    assert_eq!(page_count(&r.pdf), 1);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    // Data strings are text, not markup: `*` and `#` stay as they are.
    assert_text(
        &pdf_text(&r.pdf),
        &[
            "Тест № 1 від 1 січня 2026 р.",
            "Вітаю, Олена *не розмітка* #",
            "Ґанок, їжак, є, №, «лапки».",
            "Сторінка 1 з 1",
        ],
    );
    // No timestamps: the same source gives the same bytes.
    assert_eq!(r.pdf, print::render(&source()).unwrap().pdf);
}

#[test]
fn template_errors_name_the_file_and_line() {
    let src = PrintSource::new(
        "#import \"/lib.typ\": *\n\n#unknown-block()\n",
        json!({}),
        "Зламана",
    );
    let err = print::render(&src).unwrap_err();
    assert_eq!(err.code(), -32603);
    let text = err.to_string();
    assert!(text.contains("«Зламана.pdf»"), "{text}");
    assert!(text.contains("/main.typ:3:2"), "{text}");
    assert!(text.contains("unknown variable: unknown-block"), "{text}");

    let missing = PrintSource::new("#import \"/nope.typ\": *", json!({}), "Без файлу");
    let err = print::render(&missing).unwrap_err().to_string();
    assert!(err.contains("/nope.typ"), "{err}");

    let reserved = PrintSource::new("x", json!({}), "x").with_file("/lib.typ", "");
    assert!(print::render(&reserved).is_err());
    let relative = PrintSource::new("x", json!({}), "x").with_file("extra.typ", "");
    assert!(print::render(&relative).is_err());
}

#[test]
fn unknown_fonts_are_reported_as_warnings() {
    let src = PrintSource::new(
        "#set text(font: \"Comic Sans MS\", fallback: false)\nТекст",
        json!({}),
        "Шрифт",
    );
    let r = print::render(&src).unwrap();
    assert!(
        r.warnings.iter().any(|w| w
            .to_lowercase()
            .contains("unknown font family: comic sans ms")),
        "{:?}",
        r.warnings
    );
}

#[test]
fn only_the_embedded_family_is_available() {
    assert_eq!(print::FONT_FAMILY, "Liberation Sans");
    assert!(print::LIB_TYP.contains("font: \"Liberation Sans\""));
}

/// The browser's PDF viewer shows the `Title` of the PDF as the tab title:
/// the frame of a form sets it, a template without the frame gets the file name.
#[test]
fn the_pdf_title_is_the_caption_of_the_form_or_its_file_name() {
    let framed = print::render(&source()).unwrap();
    assert_eq!(pdf_title(&framed.pdf).as_deref(), Some("Тест"));

    let bare = PrintSource::new(
        "Текст без рамки форми",
        json!({}),
        "Акт звірки ТОВ «Альфа» від 01.03.2026",
    );
    let r = print::render(&bare).unwrap();
    assert_eq!(
        pdf_title(&r.pdf).as_deref(),
        Some("Акт звірки ТОВ «Альфа» від 01.03.2026")
    );

    // An empty title of the frame is replaced too.
    let empty = PrintSource::new("#set document(title: \"\")\nТекст", json!({}), "Звіт.PDF");
    assert_eq!(
        pdf_title(&print::render(&empty).unwrap().pdf).as_deref(),
        Some("Звіт")
    );
}

/// The head of an act (`act-header` → `org-identity`) for an organization of `person`.
fn act_header(person: PartyPerson, name: &str, code: &str) -> String {
    let mut org = Party {
        full_name: name.into(),
        address: "м. Київ, вул. Тестова, 1".into(),
        ..Party::default()
    };
    org.identify(person, code.into());
    let page = r#"#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)
#act-header(d.org, none)
"#;
    let frame = json!({"title": "Акт", "footer": "Акт № 1", "watermark": null, "landscape": false});
    let source = PrintSource::new(page, json!({"frame": frame, "org": org}), "Акт");
    pdf_text(&print::render(&source).unwrap().pdf)
}

/// A ФОП is not an enterprise and has no ЄДРПОУ (Положення про ЄДРПОУ, постанова КМУ № 118, п. 2;
/// ПКУ п. 70.12): the head of an act names its code РНОКПП and its name a surname.
#[test]
fn the_head_of_an_act_names_the_code_and_the_name_of_the_organization() {
    let legal = act_header(PartyPerson::Legal, "ТОВ «Основа»", "34554322");
    assert_text(
        &legal,
        &[
            "ТОВ «Основа»",
            "(найменування підприємства, установи, організації)",
            "Ідентифікаційний код за ЄДРПОУ: 34554322",
            "Адреса: м. Київ, вул. Тестова, 1",
        ],
    );
    let fop = act_header(PartyPerson::Entrepreneur, "ФОП Тестова Олена", "1234567890");
    assert_text(
        &fop,
        &[
            "ФОП Тестова Олена",
            "(прізвище, ім'я, по батькові ФОП)",
            "РНОКПП: 1234567890",
        ],
    );
    assert!(!fop.contains("ЄДРПОУ"), "{fop}");
    assert!(!fop.contains("підприємства"), "{fop}");
}

/// The page `body` for the organization `org`: the text of the PDF, or the error of the print.
fn page_of(body: &str, org: &Value) -> engine::prelude::Result<String> {
    let page = format!(
        "#import \"/lib.typ\": *\n#let d = json(\"/data.json\")\n#show: form.with(d.frame)\n{body}\n"
    );
    let frame = json!({"title": "Акт", "footer": "Акт № 1", "watermark": null, "landscape": false});
    let source = PrintSource::new(&*page.leak(), json!({"frame": frame, "org": org}), "Акт");
    print::render(&source).map(|r| pdf_text(&r.pdf))
}

/// A form that gives a block of its own instead of the party must not print a head with blank
/// captions («()», «: 34554322»): an absent field stops the print and is named. A blank code is
/// no error: the card has none.
#[test]
fn a_head_without_a_field_of_the_party_stops_the_print() {
    let mut party = Party {
        name: "ТОВ «Основа»".into(),
        full_name: "ТОВ «Основа»".into(),
        address: "м. Київ, вул. Тестова, 1".into(),
        ..Party::default()
    };
    party.identify(PartyPerson::Legal, "34554322".into());
    let org = serde_json::to_value(&party).unwrap();
    let head = "#act-header(d.org, none)";
    let caption = "#code-caption(d.org)#d.org.code";
    assert_text(
        &page_of(caption, &org).unwrap(),
        &["код за ЄДРПОУ 34554322"],
    );
    let fields = [
        "person",
        "name",
        "fullName",
        "nameCaption",
        "code",
        "codeCaption",
        "address",
    ];
    for (body, field) in fields
        .map(|f| (head, f))
        .into_iter()
        .chain([(caption, "codeCaption")])
    {
        let mut partial = org.clone();
        partial.as_object_mut().unwrap().remove(field);
        let error = page_of(body, &partial).unwrap_err().to_string();
        assert!(
            error.contains(&format!("у даних бланка немає поля «{field}»")),
            "{body} without {field}: {error}"
        );
    }

    party.identify(PartyPerson::Legal, String::new());
    let without_code = page_of(head, &serde_json::to_value(&party).unwrap()).unwrap();
    assert_text(
        &without_code,
        &["(найменування підприємства, установи, організації)"],
    );
    assert!(!without_code.contains("Ідентифікаційний"), "{without_code}");
}

/// A form of many pages; with `broken` its last block fails after the pages are laid out.
const LARGE: &str = r#"#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)
#table(columns: 4, ..d.rows.flatten())
#if d.broken { context panic("зламано") }
"#;

fn print_large(run: usize, broken: bool) {
    let rows: Vec<[String; 4]> = (0..1500)
        .map(|i| ["Рядок", "Товар", "Склад", "Сума"].map(|s| format!("{s} {run}-{i}")))
        .collect();
    let source = PrintSource::new(
        LARGE,
        json!({"frame": {"title": "Тест", "footer": "Тест", "watermark": null, "landscape": false},
               "rows": rows, "broken": broken}),
        "Великий звіт",
    );
    match print::render(&source) {
        Ok(r) => assert!(!broken && r.pages > 20, "{} pages", r.pages),
        Err(e) => assert!(broken && e.to_string().contains("зламано"), "{e}"),
    }
}

/// The resident memory of the process, KiB; `None` outside Linux.
fn held() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
    line.trim().strip_suffix("kB")?.trim().parse().ok()
}

/// A print leaves nothing of itself in the memory: after eight more prints of the same form, each
/// with other rows, the process holds about what it held after the first one.
fn prints_do_not_pile_up(broken: bool) {
    let before = held();
    print_large(0, broken);
    let first = held();
    (1..=8).for_each(|run| print_large(run, broken));
    let last = held();
    eprintln!("held before {before:?}, after the first {first:?}, after the last {last:?} KiB");
    let (Some(before), Some(first), Some(last)) = (before, first, last) else {
        return;
    };
    let (one, more) = (first.saturating_sub(before), last.saturating_sub(first));
    assert!(more < one, "eight prints added {more} KiB, one took {one}");
}

#[test]
fn repeated_prints_of_a_large_form_do_not_pile_up() {
    engine::testing::in_own_process(
        module_path!(),
        "repeated_prints_of_a_large_form_do_not_pile_up",
        || prints_do_not_pile_up(false),
    );
}

#[test]
fn failed_prints_of_a_large_form_do_not_pile_up() {
    engine::testing::in_own_process(
        module_path!(),
        "failed_prints_of_a_large_form_do_not_pile_up",
        || prints_do_not_pile_up(true),
    );
}
