//! `print::render`: virtual files, errors with template positions, warnings, determinism,
//! embedded fonts.

use engine::PrintSource;
use pretty_assertions::assert_eq;
use print::testing::{assert_text, page_count, pdf_text, pdf_title};
use serde_json::json;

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
