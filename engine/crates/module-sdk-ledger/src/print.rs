//! The print forms: declared through the engine, laid out by the crate `print`

// surface: The name of the bank with the МФО `mfo` (from the `engine.banks` set)
pub use engine::print::bank_by_mfo;
// surface: The МФО of a Ukrainian IBAN (`UAkk` + 6 digits of the bank code + account), taken only
// from an IBAN that passes the shared IBAN policy (`Iban`) and read from its bytes (`mfo`)
pub use engine::print::iban_mfo;
// surface: A file name safe for every OS: `/\:*?"<>|` and control characters become `_`, spaces are
// collapsed, `.pdf` is appended when missing
pub use engine::print::pdf_file_name;
// surface: The kind of a party's code: a closed list, never compared as a string
pub use engine::print::PartyCode;
// surface: Where a party on a print form comes from (`Party::kind`): an organization, a
// counterparty of a given kind, or an item of another catalog (an employee, an individual)
pub use engine::print::PartyKind;
// surface: What a party is in law, for the caption of its name (`Party::name_caption`) and the
// flags that templates test (`Party::person`)
pub use engine::print::PartyPerson;
// surface: The print module: generic forms and the `print.*` RPC methods
pub use print::PrintModule;

/// The commission of an act (inventory lists, write-off, surplus and revaluation acts, defect acts,
/// the fuel write-off act, the assessment of doubtful debts)
pub mod commission {
    // surface: The commission and the order that appointed it, for an act nobody answers for
    // materially (the settlements, the money in a bank)
    pub use print::commission::convened;
    // surface: The members of a document's commission (`CommissionMember`), chairman first
    // (`in_order`), each with the name from their individual card and their position on the
    // document date `on` (`signatory`)
    pub use print::commission::members_of;
    // surface: The opening sentence of a commission act
    pub use print::commission::opening;
    // surface: The order that appointed the commission, inside the opening sentence: «наказом
    // № 15-І від 20.12.2026»
    pub use print::commission::order;
    // surface: The same order as the basis of a count, or a line for writing it in by hand
    pub use print::commission::order_basis;
    // surface: The commission's signatures: the chairman, then the members, padded with blank lines
    // up to a chairman and two members, to be signed by hand
    pub use print::commission::signatures;
    // surface: A member of a commission
    pub use print::commission::Member;
}

/// The receipts of the materially responsible person after a count, one text for the lists of the
/// goods and of the non-current assets (Положення № 879 розд. II п. 18)
pub mod count_receipt {
    // surface: The receipts after a count: one, or the handover and the receipt when the
    // responsible person changes (named by the reason of the count, or no longer working on the
    // date)
    pub use print::count_receipt::after_count;
    // surface: A receipt: its text and the signature under it (`count-receipts` of `lib.typ`)
    pub use print::count_receipt::CountReceipt;
    // surface: The receipts after a count of the money a person answers for
    pub use print::count_receipt::money_after;
    // surface: The receipt of the materially responsible person before the money is counted
    pub use print::count_receipt::money_before;
}

/// The account correspondence that a form prints, taken only from the document's entries
pub mod correspondence {
    // surface: An account a field of the document names, with its name in the chart (the expense
    // account of a requisition the closing writes 801 off to): «23 «Виробництво»»
    pub use print::correspondence::account;
    // surface: The pairs of accounts of a set of entries, grouped by debit and credit in the order
    // of the entries
    pub use print::correspondence::Correspondence;
    // surface: The amount that a counter account brings into (positive) or takes out of (negative)
    // an account according to the entries (`Correspondence::against`)
    pub use print::correspondence::Leg;
}

/// Building blocks of form data (the JSON a template reads from `/data.json`)
pub mod data {
    // surface: `Видаткова накладна № РН-000012 від 15.03.2026` (footer and PDF title)
    pub use print::data::document_caption;
    // surface: `Видаткова накладна РН-000012 від 15.03.2026`: the file name without its extension
    // (`new` adds `.pdf`)
    pub use print::data::document_file_name;
    // surface: The page frame of a document form (`#show: form.with(d.frame)`): PDF title, footer
    // and the watermark of the document state
    pub use print::data::document_frame;
    // surface: The signature of the party's chief accountant for a role; `null`, which the block
    // `signatures` leaves out, for an individual entrepreneur without an accountant
    pub use print::data::accountant_signature;
    // surface: The position of the head who signs for the party
    pub use print::data::head_position;
    // surface: The signature of the party's head for the role `role` («Від постачальника*»): its
    // `head_position` and the signature name of the director (of the entrepreneur for a ФОП)
    pub use print::data::head_signature;
    // surface: Whether the party is an individual entrepreneur: a counterparty of kind ФОП, or an
    // organization of kind ФОП (`is_entrepreneur`, by the `person` kind that `identify` set)
    pub use print::data::is_entrepreneur;
    // surface: The page frame of a report form
    pub use print::data::report_frame;
    // surface: `Signature::of` as JSON
    pub use print::data::signatory_signature;
    // surface: A signature of the `signatures` block: role («Від постачальника»), position
    // («Директор») and name («Олег БОНДАРЕНКО»); empty values leave blank lines to fill in by hand
    pub use print::data::signature;
    // surface: `signature` with a note printed under it («за довіреністю № ____ від ________»)
    pub use print::data::signature_with_note;
    // surface: The `PrintSource` of a form from its data structure: `template` reads it from
    // `/data.json`
    pub use print::data::source;
    // surface: Alignment of a table column
    pub use print::data::Align;
    // surface: A column of a `Table`
    pub use print::data::Col;
    // surface: A form's page frame (`#show: form.with(d.frame)` in `lib.typ`): the PDF title,
    // footer, document state watermark, orientation and paper
    pub use print::data::Frame;
    // surface: Someone in the organization named in a line of a form's requisites: «Власне ім'я
    // ПРІЗВИЩЕ, посада» (the name as under a signature)
    pub use print::data::PersonLine;
    // surface: A signature in the `signatures` block of `lib.typ`: role («Від постачальника»),
    // position («Директор»), name («Олег БОНДАРЕНКО», a `SignatoryName`) and a note under it
    pub use print::data::Signature;
    // surface: A table for `data-table` in `lib.typ`
    pub use print::data::Table;
    // surface: Width of a table column
    pub use print::data::Width;
    // surface: The position printed under the signature of the head of a legal entity
    pub use print::data::DIRECTOR_POSITION;
    // surface: Same for landscape
    pub use print::data::LANDSCAPE_WIDTH_MM;
    // surface: Width of the text area of an A4 page with the margins of `lib.typ` (20 + 15 mm),
    // portrait
    pub use print::data::PORTRAIT_WIDTH_MM;
}

/// The form of a primary document no blank is approved for (ст. 9 Закону № 996-XIV)
pub mod sheet {
    // surface: The form of a primary document no blank is approved for: a place for every detail of
    // ст. 9 Закону № 996-XIV, so a module fills the content and lays nothing out
    pub use print::sheet::Sheet;
}

/// Formatting of values for print forms: amounts `1 234,50`, quantities with up to 3 decimals and
/// no trailing zeros, dates `15.03.2026` or `15 березня 2026 р.`, months
pub mod format {
    // surface: Amount `1 234,50` (always two decimals; `-1 234,50` for negative amounts)
    pub use print::format::amount;
    // surface: Amount the English way `1,234.50`, for the English text of a form (`number_en`)
    pub use print::format::amount_en;
    // surface: Amount, or an empty string for zero (blank cells of tables and reports)
    pub use print::format::amount_or_blank;
    // surface: The value of a field, or an empty cell for a field a draft leaves blank
    pub use print::format::blank_or;
    // surface: An amount with its currency code: `1 250,50 USD`
    pub use print::format::cur_amount;
    // surface: Date `15.03.2026`
    pub use print::format::date;
    // surface: Date for titles: `15 березня 2026 р.`
    pub use print::format::date_long;
    // surface: Range of dates: `01.01.2026 – 31.03.2026`, a single date when both are equal
    pub use print::format::date_range;
    // surface: Formats a decimal with spaces between thousands, a decimal comma, and at least
    // `min_scale` and at most `max_scale` decimals
    pub use print::format::decimal;
    // surface: Adapts a label for use inside a sentence
    pub use print::format::in_sentence;
    // surface: Integer with thousands separated: `12 345`
    pub use print::format::int;
    // surface: Month name in the genitive case (1 → `січня`)
    pub use print::format::month_genitive;
    // surface: Month name in the nominative case (1 → `січень`)
    pub use print::format::month_name;
    // surface: Month `березень 2026 р.`
    pub use print::format::period;
    // surface: Price with 2 to 4 decimals: `10,25`, `10,1234`, `1 200,00`
    pub use print::format::price;
    // surface: Quantity with up to 3 decimals and no trailing zeros: `2`, `1,5`, `1 200,125`
    pub use print::format::qty;
    // surface: Quantity, or an empty string for zero
    pub use print::format::qty_or_blank;
    // surface: Exchange rate with at least 4 decimals and all the significant ones: `41,2500`,
    // `0,0017576`
    pub use print::format::rate;
}

/// Forms that are always available
pub mod generic {
    // surface: Postings as a table: №, Дт with analytics, Кт with analytics, quantity, currency,
    // amount, content, fitted to a portrait page
    pub use print::generic::entries_table;
    // surface: Display text of a report cell by the column type
    pub use print::generic::report_cell;
    // surface: Signatures of the persons responsible for the operation and for its correct
    // recording (Art. 9 of Law 996-XIV)
    pub use print::generic::responsible_signatures;
}

/// Forms printed in Ukrainian, English or both (`PrintFormMeta::multilingual`)
pub mod lang {
    // surface: The chief accountant signing for `role`; `None` for an individual entrepreneur
    // without an accountant (as `mod-trade` `accountant_signature`)
    pub use print::lang::accountant_signature;
    // surface: An amount in the form's language: `21,000.00` in an English form, `21 000,00`
    // otherwise
    pub use print::lang::amount;
    // surface: `amount`, or an empty string for zero
    pub use print::lang::amount_or_blank;
    // surface: A blank signature of the other party for `role` (signed by hand)
    pub use print::lang::blank_signature;
    // surface: The English caption of a document: `Invoice No. RP-000001 dated 15.10.2026`
    pub use print::lang::caption_en;
    // surface: The file name of a document form: «Рахунок на оплату РП-1 від 15.10.2026», «Invoice
    // RP-1 dated 15.10.2026», «Рахунок на оплату (Invoice) РП-1 від 15.10.2026»
    pub use print::lang::document_file_name;
    // surface: The page frame of a multilingual document form, as the JSON of `DocumentFrame::new`
    pub use print::lang::document_frame;
    // surface: The head of the organization signing for `role` in the language
    pub use print::lang::head_signature;
    // surface: A value that has an English variant: two lines (`uk\nen`) in a bilingual form, one
    // of the two otherwise
    pub use print::lang::lines;
    // surface: A document or contract number for an English text
    pub use print::lang::number_en;
    // surface: The paragraphs of a long text: `[uk]`, `[en]` or `[uk, en]`
    pub use print::lang::paragraphs;
    // surface: A price in the language of a form (`amount`)
    pub use print::lang::price;
    // surface: A quantity in the language of a form (`amount`)
    pub use print::lang::qty;
    // surface: An exchange rate in the language of a form (`amount`)
    pub use print::lang::rate;
    // surface: The page frame of a multilingual report form
    pub use print::lang::report_frame;
    // surface: The name under a signature in the form's language: «Ірина КЕЙСЕНКО», «Iryna
    // KEISENKO» or both
    pub use print::lang::signatory;
    // surface: A short label in the language: `uk`, `en` or `uk / en`
    pub use print::lang::t;
    // surface: Paragraphs as the JSON of the form: one string, or the array `[uk, en]` of a
    // bilingual form (`texts`, `amount-words` of `lib.typ` take both)
    pub use print::lang::text_value;
    // surface: The title lines of a document: «Рахунок на оплату № РП-1 від 15 жовтня 2026 р.» and
    // / or «Invoice No
    pub use print::lang::title_lines;
    // surface: The amount in words in its own currency: `[uk]`, `[en]` or both lines
    pub use print::lang::words;
    // surface: The amount in words in its own currency, lowercase for use inside a sentence: (uk,
    // en)
    pub use print::lang::words_lower;
}

/// Print forms of the accounting registers
pub mod registers {
    // surface: Builds the print source of the enterprise's own register from a report, in the
    // layout of «Регістр обліку (наказ № 356)», with `note` (the norm the register is kept under)
    // below the title
    pub use print::registers::own_register;
}

/// Sample documents of a module for the print samples (`ledgerd print-samples`, the server test
/// `every_print_form_prints_on_the_demo_year`)
pub mod samples {
    // surface: The card `id` of the catalog `catalog_type` (`catalog.get`)
    pub use print::samples::catalog_item;
    // surface: The whole document `id` (`doc.get`)
    pub use print::samples::document;
    // surface: The first posted document of `doc_type` of `org`, the earliest (the whole document)
    pub use print::samples::first_posted;
    // surface: A module's sample group title, as a contribution to `SampleGroups`
    pub use print::samples::group;
    // surface: The `id` of a response (`{"id": …}`)
    pub use print::samples::id_of;
    // surface: A builder, as a contribution to `Samples`, that runs on demand
    pub use print::samples::on_demand;
    // surface: Up to `limit` posted documents of `doc_type` for `org`, as the `items` of `doc.list`
    // (`ascending` puts the earliest first; `None` keeps the method's default order)
    pub use print::samples::posted;
    // surface: The contribution of a builder of sample documents of `doc_types` (to `Samples`)
    pub use print::samples::sample;
    // surface: The groups of the sample catalog (`Many`, one per module, declared by
    // `PrintModule`): the title under which the contributing module's forms are listed, in module
    // order
    pub use print::samples::SampleGroups;
    // surface: What a module contributes to `Samples`: the document types it builds and the builder
    pub use print::samples::SampleSet;
    // surface: The extension point for sample document builders (`Many`), declared by `PrintModule`
    pub use print::samples::Samples;
}

/// Test helpers for print forms, in pure Rust (no poppler): the text and page count of a PDF, and
/// rendering of the documents and reports of an `TestApp`
#[cfg(feature = "test-stubs")]
pub mod testing {
    // surface: Asserts that the text (normalized: whitespace collapsed) contains every needle; the
    // panic message lists the missing ones and the extracted text
    pub use print::testing::assert_text;
    // surface: Number of (non-overlapping) occurrences of `needle` in the normalized text
    pub use print::testing::count;
    // surface: Builds the source of a document form inside the test app (`None` picks the default
    // form)
    pub use print::testing::document_source;
    // surface: Texts written over one another in a PDF (such as the caption «прізвище, ім'я, по
    // батькові» over the department line in П-1)
    pub use print::testing::overlapping_texts;
    // surface: Text of all pages separated by a form feed line
    pub use print::testing::pdf_text;
    // surface: Renders a source, failing the test on template errors and on Typst warnings (missing
    // glyphs, unknown fonts); writes the PDF to `PRINT_DUMP_DIR` when it is set
    pub use print::testing::render_checked;
    // surface: Builds and renders a document form (`render_checked`)
    pub use print::testing::render_document;
    // surface: Builds and renders a report form (`render_checked`)
    pub use print::testing::render_report;
    // surface: Builds the source of a report form
    pub use print::testing::report_source;
    // surface: The first run of a page whose (normalized) text equals `text`
    pub use print::testing::run_of;
    // surface: Text runs of each page with their positions, to check the layout of a form: lines of
    // signatures on one level, a cell on the baseline of its row
    pub use print::testing::text_runs;
    // surface: A rendered form with everything tests look at
    pub use print::testing::RenderedForm;
}

/// A form's totals by currency: an amount is added only to amounts in its own currency, and every
/// currency gets its own total line and its own line in words
pub mod totals {
    // surface: The totals of a form by currency, in the order of the currency codes (`EUR`, `UAH`,
    // `USD`)
    pub use print::totals::CurrencyTotals;
}

/// Amounts in words («сума прописом»)
pub mod words {
    // surface: A non-negative integer in words (lowercase), agreeing with a noun of `gender`:
    // `number_in_words(21_000, Gender::Feminine)` → `двадцять одна тисяча`
    pub use print::words::number_in_words;
    // surface: The form of a noun (or of an «adjective + noun» phrase) that follows the number `n`:
    // `forms = [one, few, many]`, where 1, 21 → one; 2–4, 22–24 → few; 0, 5–20, 25… → many
    pub use print::words::plural;
    // surface: The VAT line under an amount in words, in the currency of the VAT: `у т. ч
    pub use print::words::vat_words;
    // surface: The VAT line under an amount in English words, in the currency of the VAT
    pub use print::words::vat_words_en;
    // surface: The VAT line of a VAT in hryvnias: `у т. ч
    pub use print::words::vat_words_uah;
    // surface: An amount in words in its own currency, capitalized: `Одна тисяча двісті доларів США
    // 50 центів`; negative amounts start with `Мінус`
    pub use print::words::words;
    // surface: `words` in lowercase, inside a sentence
    pub use print::words::words_lower;
    // surface: Hryvnias in words, capitalized: `Одна тисяча двісті гривень 50 копійок`
    pub use print::words::words_uah;
    // surface: `words_uah` in lowercase, inside a sentence
    pub use print::words::words_uah_lower;
    // surface: Grammatical gender of a counted noun
    pub use print::words::Gender;
}

/// Who signs a warehouse act and whether it has a commission, by the kind of the organization (an
/// entrepreneur is bound by neither Закон № 996-XIV nor Положення № 879)
pub mod signers {
    // surface: The signatories of an act that a commission draws up
    pub use print::signers::ActSigners;
    // surface: The only signature of a form where the entrepreneur does everything himself
    pub use print::signers::alone;
    // surface: Who answers for the goods: the employee named, otherwise the entrepreneur himself
    pub use print::signers::responsible;
}
