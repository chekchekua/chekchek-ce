//! `print::sheet`: a document no blank is approved for prints every detail ст. 9 ч. 2 Закону
//! № 996-XIV names.

use engine::PrintCtx;
use kernel::{Amount, CurAmount, Id, SignatoryName};
use print::data::{Col, Signature, Table};
use print::sheet::Sheet;
use print::testing::{RenderedForm, assert_text, render_checked};

use crate::generic_forms;

const TITLE: &str = "Акт перевірки аркуша";

/// The sheet of a posted (or a draft) delivery with every block filled.
fn sheet(post: bool) -> RenderedForm {
    let mut t = generic_forms::app();
    let f = generic_forms::fx(&mut t);
    let id: Id = generic_forms::delivery(&mut t, &f, 2, post);
    let source = t.read(|ctx| {
        let doc = ctx.document(&id)?;
        let pc = PrintCtx::new(*ctx);
        let mut lines = Table::new(vec![Col::text("Вантаж", 1), Col::number("Сума, грн")]);
        lines.row(vec!["Цукор".into(), "20,50".into()]);
        lines.row(vec!["Цукор".into(), "22,50".into()]);
        let mut s = Sheet::of(&pc, &doc, TITLE)?;
        s.approved()
            .info("Підрозділ", "Склад № 1")
            .info("Договір", "")
            .text("Перший абзац.")
            .text("Другий абзац.")
            .lines(lines)
            .total("Разом", "43,00")
            .in_words("Усього", CurAmount::uah(Amount::from_int(43)))
            .note("Висновок: вантаж прийнято.")
            .sign(Signature::new("Прийняв", "", &SignatoryName::BLANK))
            .accountant("Перевірив")
            .entries(&pc, &doc)?;
        s.source(&doc)
    });
    render_checked(source)
}

/// The renders of `sheet.typ` for the audit of the templates.
pub(crate) fn rendered() {
    sheet(true);
}

#[test]
fn a_sheet_prints_the_details_of_a_primary_document() {
    let form = sheet(true);
    assert_eq!(form.pages, 1);
    assert_text(
        &form.text,
        &[
            "ЗАТВЕРДЖУЮ",
            "Товариство з обмеженою відповідальністю «Друк»",
            "Ідентифікаційний код за ЄДРПОУ: 12345678",
            "Акт перевірки аркуша № ДС-",
            "від 15 березня 2026 р.",
            "Підрозділ:",
            "Склад № 1",
            "Перший абзац.",
            "Другий абзац.",
            "Вантаж",
            "Разом:",
            "43,00",
            "Сорок три гривні 00 копійок",
            "Висновок: вантаж прийнято.",
            "Бухгалтерські записи",
            "281 Товари на складі",
            "Прийняв",
            "Головний бухгалтер",
            "Ганна КОВАЛЬ",
        ],
    );
    assert!(!form.text.contains("Договір"), "{}", form.text);
    assert_eq!(
        form.source.data["frame"]["watermark"],
        serde_json::Value::Null
    );
}

#[test]
fn the_sheet_of_a_draft_says_so() {
    let form = sheet(false);
    assert_text(&form.text, &["НЕ ПРОВЕДЕНО"]);
}
