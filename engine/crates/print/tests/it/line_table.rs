//! The table of the shared blocks (`/lib.typ`, `line-table`) over several pages: a row goes to the
//! next page whole, a row higher than a page is printed in full over as many as it takes.

use engine::PrintSource;
use print::testing::{RenderedForm, normalize, render_checked};
use serde_json::{Value, json};

const PAGE: &str = r#"#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)
#data-table(d.table)
"#;

/// A table of three columns; the text is in the second.
fn printed(landscape: bool, rows: &[(String, String)]) -> RenderedForm {
    let rows: Vec<Value> = rows
        .iter()
        .enumerate()
        .map(|(i, (name, text))| json!([(i + 1).to_string(), text, name]))
        .collect();
    render_checked(PrintSource::new(
        PAGE,
        json!({
            "frame": {"title": "Таблиця", "footer": "", "watermark": null, "landscape": landscape},
            "table": {
                "header": ["№", "Зміст", "Рядок"],
                "widths": ["8mm", "1fr", "30mm"],
                "aligns": ["right", "left", "left"],
                "rows": rows,
            },
        }),
        "Таблиця",
    ))
}

/// `words` numbered words of the row `name`: `р7с1 р7с2 …`.
fn words(name: &str, words: usize) -> String {
    (1..=words)
        .map(|w| format!("{name}с{w}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The pages (from 0) that hold a word of the row `name`.
fn pages_of(form: &RenderedForm, name: &str) -> Vec<usize> {
    let word = format!("{name}с");
    form.page_texts
        .iter()
        .enumerate()
        .filter(|(_, page)| normalize(page).split(' ').any(|w| w.starts_with(&word)))
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn a_row_goes_to_the_next_page_whole() {
    // Rows of different height, so that the end of a page falls inside a row.
    let rows: Vec<(String, String)> = (1..=60)
        .map(|i| {
            let name = format!("р{i}");
            let text = words(&name, 20 + i * 7 % 90);
            (name, text)
        })
        .collect();
    for landscape in [false, true] {
        let form = printed(landscape, &rows);
        assert!(form.pages > 2, "{} page(s)", form.pages);
        for (name, _) in &rows {
            let pages = pages_of(&form, name);
            assert_eq!(pages.len(), 1, "{name} is on the pages {pages:?}");
        }
        for (i, page) in form.page_texts.iter().enumerate() {
            assert!(page.contains("Зміст"), "the header on page {}", i + 1);
        }
    }
}

#[test]
fn a_row_higher_than_a_page_is_printed_in_full() {
    let long = ("р2".to_string(), words("р2", 2500));
    let short = |name: &str| (name.to_string(), words(name, 5));
    let form = printed(false, &[short("р1"), long, short("р3")]);
    assert!(pages_of(&form, "р2").len() > 1, "{} page(s)", form.pages);
    let text = normalize(&form.text);
    for w in 1..=2500 {
        let word = format!("р2с{w}");
        assert!(text.split(' ').any(|t| t == word), "{word} is lost");
    }
    assert_eq!(pages_of(&form, "р3").len(), 1);
}
