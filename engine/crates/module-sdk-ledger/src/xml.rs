//! The XML of the forms for the tax service: the crate `regforms`

// surface: Whether the application has the journal of submissions, that is, `regforms` is among the
// platform crates of the composition root (`platform_modules`)
pub use regforms::in_app;
// surface: `round_uah` for an `Amount`
pub use regforms::round_amount_uah;
// surface: The «Регламентована звітність (XML для ДПС)» screen for the forms of `module` in its
// `section`
pub use regforms::screen;
// surface: An arithmetic control of a form
pub use regforms::Check;
// surface: State of a document (`C_DOC_STAN`) and its mark in the body (`HZ` / `HZN` / `HZU`)
// (наказ № 729; п. 50.1 ПКУ)
pub use regforms::DocState;
// surface: A field on the official form: its line (and graph) or table column, its name as the form
// gives it, its overrides of the XSD and the requirement of the form
pub use regforms::FieldSpec;
// surface: How a value is written
pub use regforms::FieldType;
// surface: A value a module puts into a field
pub use regforms::FieldValue;
// surface: What the fill function gets
pub use regforms::FillRequest;
// surface: What the fill function returns: the main document and its annexes
pub use regforms::Filled;
// surface: A tab of «Регламентована звітність»: a code (the filter `/regforms?module=<code>` of a
// section's screen) and its label
pub use regforms::FormArea;
// surface: The extension point for the tabs of «Регламентована звітність» on which modules place
// their forms (`m.contribute::<FormAreas>(area)`
pub use regforms::FormAreas;
// surface: Values of one document (main form or annex) by XSD tag
pub use regforms::FormData;
// surface: The cards of a catalog a form is made for besides its document (a gig contract for the
// notice of hire)
pub use regforms::CardBasis;
// surface: Description of a DPS or Derzhstat form as data: code, format, periods, validity,
// annexes, field descriptions and arithmetic controls
pub use regforms::FormPackage;
// surface: A kind of reporting period within a year: a form for a month or for a non-cumulative
// quarter
pub use regforms::InYear;
// surface: The tag of a line in a module's catalog of lines (`FormPackage::lines_from`): the XSD
// tag and, if the line has several graphs, the graph it is in
pub use regforms::LineTag;
// surface: An entry of a tax that the return declares in another month than its date
// (`FormPackage::accruals_moved_by`)
pub use regforms::MovedAccrual;
// surface: When a tax declared by a form is paid
pub use regforms::PayTerm;
// surface: The tax a payout of an income transfers and its last day of payment
// (`FormPackage::due_with_payouts`)
pub use regforms::package::PayoutTax;
// surface: The payer kind a form is for, when the DPS has a pair of forms, one for each kind
pub use regforms::PayerKind;
// surface: A new edition of an official form, approved by an order, whose electronic format (XSD)
// the ДПС has not published yet
pub use regforms::PendingEdition;
// surface: What a form for a year («з початку року») decides about a year whose books started after
// 1 January (`YearFrame::mid_year`)
pub use regforms::PreStart;
// surface: The values of one form (main or annex) of a filed document: `DECLARBODY` tags with their
// texts; table cells keep their `ROWNUM`
pub use regforms::PreviousForm;
// surface: The extension point for the forms of the DPS and Derzhstat (`Many`), declared by
// `RegformsModule`: problems of a package are D10, a code given twice is D02
pub use regforms::RegForms;
// surface: The regulated reports module: the journal of submissions, the `regforms.*` methods and
// the screen of all forms in «Звітність»
pub use regforms::RegformsModule;
// surface: A reporting period: its kind and its **last** month (`PERIOD_MONTH`)
pub use regforms::ReportPeriod;
// surface: Role of a file in the package
pub use regforms::Role;
// surface: A table of the official form (the `ROWNUM` rows of the XSD)
pub use regforms::TableSpec;
// surface: The kind of reporting period (`PERIOD_TYPE` of `DECLARHEAD`)
pub use regforms::TaxPeriodKind;
// surface: What a filing rule of a package reads (`DeadlineRule`): a norm of the module that owns
// the form, or the days of п. 49.18 ПКУ of one filing period
pub use regforms::Term;
// surface: `PreStart::Warn` where the form's fill gives the warning itself
pub use regforms::WarnedByFill;
// surface: The electronic document format of a form
pub use regforms::XmlFormat;
// surface: The code of the all-forms screen in «Звітність» (`reporting` + `.regforms` of
// `screen_of`)
pub use regforms::ALL_FORMS_SCREEN;

/// The `regform` object kind of the permission catalog
pub mod access {
    // surface: The permission `action` on the form `code`
    pub use regforms::access::perm;
    // surface: The action «Перегляд»: the list, the preview and the values of a form, its
    // submissions
    pub use regforms::access::VIEW;
}

/// Turns filled data into the files of a package
pub mod assemble {
    // surface: Assembles the package `pkg` from the filled data
    pub use regforms::assemble::assemble;
    // surface: Numbering decided by the journal
    pub use regforms::assemble::Numbering;
}

/// Who files a form and which tab of «Регламентована звітність» it is on
pub mod audience {
    // surface: The tax system of the profile is the general one (`organization.taxSystem` =
    // `GENERAL`)
    pub use regforms::audience::general_system;
    // surface: The tax system of the profile is the single tax of some group
    // (`organization.taxSystem`: `SINGLE_1` … `SINGLE_3`, ПКУ гл. 1 розд
    pub use regforms::audience::single_tax;
}

/// How the official form is described
pub mod blank {
    // surface: The descriptions of a part of the form `code` that is a grid of rows and graphs: the
    // rows `(line, name)` from the catalog the module already prints and computes by, and the tag of
    // each cell from its row and graph
    pub use regforms::blank::grid;
    // surface: The body tags of the XSD of form `code` in the package that are neither header
    // details nor described on the official form
    pub use regforms::blank::undescribed_xsd;
}

/// The calendar of the reporting: the tax calendar of a payer of the single tax extended to every
/// organization — what to file and what to pay by which date
pub mod calendar {
    // surface: Who has something in the calendar (a legal entity; a ФОП as an employer or a VAT
    // payer): the condition of the group on the «Потребує уваги» panel
    pub use regforms::calendar::applies;
    // surface: A line's deadline for the «Потребує уваги» panel: none for what is done (filed,
    // paid, not filed by the organization) and for a tax with nothing to pay
    pub use regforms::calendar::deadline_of;
    // surface: The calendar window (horizon) on `today`: from the first day of its month to the
    // last day of the next one
    pub use regforms::calendar::horizon;
    // surface: The calendar lines of `org` due in `from..=to`, ordered by last day
    pub use regforms::calendar::lines;
    // surface: What a line of the calendar is
    pub use regforms::calendar::LineKind;
    // surface: The state of a line on the business date
    pub use regforms::calendar::LineState;
    // surface: The point of `OverdueMonthsFn` (`Optional`), declared by `RegformsModule`
    pub use regforms::calendar::OverdueReports;
    // surface: The contribution of a module with a tax calendar of its own to «Календар звітності»
    pub use regforms::own_calendar::OwnCalendar;
    // surface: The point of `OwnCalendar` (`Many`), declared by `RegformsModule`
    pub use regforms::own_calendar::OwnCalendars;
    // surface: What is due by a line of a module's own calendar: a report or a tax with its sums
    pub use regforms::own_calendar::OwnDue;
    // surface: A deadline of a module's own calendar
    pub use regforms::own_calendar::OwnLine;
    // surface: The code of the screen «Календар звітності» in «Звітність»
    pub use regforms::calendar::SCREEN;
}

/// Arithmetic controls of a form package (`checks`)
pub mod checks {
    // surface: A package's forms by code, with every copy of an annex in order (a rent declaration
    // has an annex 5 for every water body code)
    pub use regforms::checks::Scope;
}

/// windows-1251 encoding of DPS files (наказ № 729: «кодування windows-1251»)
pub mod cp1251 {
    // surface: Encodes text that went through `prepare` (every character encodable)
    pub use regforms::cp1251::encode;
    // surface: Applies `substitute` and checks that the text can be encoded
    pub use regforms::cp1251::prepare;
}

/// The Derzhstat format of an electronic report (додаток 2 «Формат (стандарт) електронного
/// документа звітності респондентів» до Порядку подання електронної звітності до органів державної
/// статистики, затвердженого наказом Держкомстату від 12.01.2011 № 3, у ред. наказу Держстату від
/// 28.03.2023 № 124
pub mod derzhstat {
    // surface: The name of a month (1–12) in the genitive case: «на 1 листопада» (3-борг,
    // `MY_DATE`)
    pub use regforms::derzhstat::month_genitive;
    // surface: The reporting period's name as the heading of the official form writes it
    // (`REP_PERNM`)
    pub use regforms::derzhstat::period_name;
}

/// Form data and the XML serializer of a DPS document (наказ № 729) and of a Derzhstat document
/// (дод. 2 до наказу Держкомстату № 3)
pub mod document {
    // surface: Names of the body fields of a form in XSD order
    pub use regforms::document::body_tags;
    // surface: The XSD tag `tag` is a field of the body
    pub use regforms::document::has_body_tag;
    // surface: State of a document (`C_DOC_STAN`) and its mark in the body (`HZ` / `HZN` / `HZU`)
    // (наказ № 729; п. 50.1 ПКУ)
    pub use regforms::document::DocState;
}

/// Reads filed files back
pub mod filed {
    // surface: A number of the cell `row` of a column of a filed table (`number`)
    pub use regforms::filed::cell_number;
    // surface: A number of a filed value
    pub use regforms::filed::number;
    // surface: The body (`DECLARBODY`) of a filed file as form data of `code`
    pub use regforms::filed::read_form;
}

/// Whether a report is «подано» has one home, the submissions journal (`journal`), and one function
/// that reads it, `filing_state`
pub mod filing {
    // surface: Reads the journal of `org`
    pub use regforms::filing::book;
    // surface: How a filed report is corrected on `on` (п. 50.1 ПКУ)
    pub use regforms::filing::correction;
    // surface: Whether the document `doc` is filed (its mark is in the journal)
    pub use regforms::filing::document_filed;
    // surface: The `DocumentFiling` of `doc`; `None` if the type is not filed or no report is named
    // yet
    pub use regforms::filing::document_filing;
    // surface: The latest exported file of the form `form` made for the document `doc` that the DPS
    // did not reject, meaning the document has been given to the DPS (a form made for a document
    pub use regforms::filing::document_submission;
    // surface: The day the return of the period that ends with `month` was filed: the day of the
    // latest receipt «прийнято» or mark «подано» of one of the `forms` (пп. 49.9.1 ПКУ)
    pub use regforms::filing::filed_day;
    // surface: The day the return of the period that ends with `month` was drawn up as filed, by
    // its files of the `forms`, a rejected one left out (`None`
    pub use regforms::filing::drawn_up_as_filed;
    // surface: The VAT return of a legal entity and of a ФОП
    pub use regforms::filing::VAT_RETURNS;
    // surface: Writes `marks`, the marks of different reports of one organization (the demo
    // accountant files the reports of its months), reading the journal once
    pub use regforms::filing::mark_all;
    // surface: Replaces the facts of the opening document `doc` of `org` with `filings`, filed on
    // the day `filed_on` (the day before the start of accounting)
    pub use regforms::filing::set_opening;
    // surface: The filing state of a declaration document, as a module maps it to its report
    // (`FiledDocuments`)
    pub use regforms::filing::DocFiling;
    // surface: What the document shows of its filing (`extra.filing` of `doc.get`): the state of
    // the report and the document's own part in it
    pub use regforms::filing::DocumentFiling;
    // surface: A document type that is itself a report filed with the DPS (the declaration of the
    // single tax): it is filed by the mark of the document in the journal (`mark` with `doc`)
    pub use regforms::filing::FiledDocument;
    // surface: An amount of a declaration document and its tags in the file of the form, by which
    // the exported file is known to be the document's
    pub use regforms::filing::Figure;
    // surface: The extension point for `FiledDocument` (`Many`); a type contributed twice is D02
    pub use regforms::filing::FiledDocuments;
    // surface: What the journal says about a report of a period
    pub use regforms::filing::FilingKind;
    // surface: A «подано» mark of a report: `form` for `period` of `org` (`key` for one keyed
    // document), and the document `doc` when the report is a document (`FiledDocuments`)
    pub use regforms::filing::Mark;
    // surface: A report filed before the start of accounting, as the opening data of a module tell
    // it
    pub use regforms::filing::OpeningFiling;
}

/// Structures of the DPS and Derzhstat forms, generated from the official XSD of
/// `engine/crates/regforms/xsd` at build time (`build.rs`)
pub mod forms {
    // surface: The fields of the types enabled in `org` on `date` (under the rules in force),
    // ordered by code
    pub use regforms::forms::fields;
    // surface: A column of a table of the form (an element with the attribute `ROWNUM`): the values
    // by row number, from 1
    pub use regforms::forms::Column;
    // surface: `DGdecimal0`: a whole number, that is, whole hryvnias in tax returns and whole
    // thousands of hryvnias in the financial statements (forms 1–5)
    pub use regforms::forms::Dec0;
    // surface: `DGdecimal1`: one decimal place, for thousands of hryvnias in forms 1-м, 2-м, 1-мс,
    // 2-мс
    pub use regforms::forms::Dec1;
    // surface: `DGdecimal2`, `DGdecimal2_P`: hryvnias with kopecks
    pub use regforms::forms::Dec2;
    // surface: the mandatory fields of the form F0103309
    pub use regforms::forms::F0103309Required;
    // surface: the mandatory fields of the form F0103407
    pub use regforms::forms::F0103407Required;
    // surface: the mandatory fields of the form F0133109
    pub use regforms::forms::F0133109Required;
    // surface: the mandatory fields of the form F0134107
    pub use regforms::forms::F0134107Required;
    // surface: the lines of the form F0134207 by their code
    pub use regforms::forms::F0134207Code;
    // surface: the mandatory fields of the form F0500111
    pub use regforms::forms::F0500111Required;
    // surface: the mandatory fields of the form F0510111
    pub use regforms::forms::F0510111Required;
    // surface: the mandatory fields of the form F0510411
    pub use regforms::forms::F0510411Required;
    // surface: the mandatory fields of the form F0510511
    pub use regforms::forms::F0510511Required;
    // surface: `DGdecimal3` … `DGdecimal8` (exactly `N` decimals: areas in hectares, shares of a
    // month, rates of local taxes) and `DGpercentAlloc` (`N` = 2)
    pub use regforms::forms::Fixed;
    // surface: A form structure generated from its XSD
    pub use regforms::forms::Form;
    // surface: The codes of the forms that one structure serves (the J… editions for legal entities
    // and the F… editions for individuals have the same body, as do some editions of an annex)
    pub use regforms::forms::FormCode;
    // surface: An integer field (`xs:integer`, `xs:nonNegativeInteger`, `DGInom`, `DGHNPDV` …): a
    // count or a number, or a code of digits (ІПН, ZIP, КОАТУУ) that keeps its leading zeros
    pub use regforms::forms::Int;
    // surface: the mandatory fields of the form J0103507
    pub use regforms::forms::J0103507Required;
    // surface: the mandatory fields of the form J0103508
    pub use regforms::forms::J0103508Required;
    // surface: the mandatory fields of the form J0103509
    pub use regforms::forms::J0103509Required;
    // surface: the lines of the form J0200126 by their code
    pub use regforms::forms::J0200126Code;
    // surface: the lines of the form J0200526 by their code
    pub use regforms::forms::J0200526Code;
    // surface: the codes of the form J0209514 (J… and F…)
    pub use regforms::forms::J0209514Code;
    // surface: the lines of the form J0215226 by their code
    pub use regforms::forms::J0215226Code;
    // surface: the lines of the form J0215726 by their code
    pub use regforms::forms::J0215726Code;
    // surface: the lines of the form J0215826 by their code
    pub use regforms::forms::J0215826Code;
    // surface: the codes of the form J0295614 (J… and F…)
    pub use regforms::forms::J0295614Code;
    // surface: the lines of the form J0299326 by their code
    pub use regforms::forms::J0299326Code;
    // surface: the lines of the form J0299826 by their code
    pub use regforms::forms::J0299826Code;
    // surface: the mandatory fields of the form J0209514
    pub use regforms::forms::J0209514Required;
    // surface: the mandatory fields of the form J0295614
    pub use regforms::forms::J0295614Required;
    // surface: the mandatory fields of the form J0302006
    pub use regforms::forms::J0302006Required;
    // surface: the mandatory fields of the form J0302108
    pub use regforms::forms::J0302108Required;
    // surface: the mandatory fields of the form J0303604
    pub use regforms::forms::J0303604Required;
    // surface: the mandatory fields of the form J0312108
    pub use regforms::forms::J0312108Required;
    // surface: the mandatory fields of the form J0312208
    pub use regforms::forms::J0312208Required;
    // surface: the mandatory fields of the form J0320106
    pub use regforms::forms::J0320106Required;
    // surface: the mandatory fields of the form J0320206
    pub use regforms::forms::J0320206Required;
    // surface: the mandatory fields of the form J0320306
    pub use regforms::forms::J0320306Required;
    // surface: the mandatory fields of the form J0320506
    pub use regforms::forms::J0320506Required;
    // surface: the mandatory fields of the form J0500110
    pub use regforms::forms::J0500110Required;
    // surface: the mandatory fields of the form J0500111
    pub use regforms::forms::J0500111Required;
    // surface: the mandatory fields of the form J0510410
    pub use regforms::forms::J0510410Required;
    // surface: the mandatory fields of the form J0510411
    pub use regforms::forms::J0510411Required;
    // surface: the mandatory fields of the form J0602008
    pub use regforms::forms::J0602008Required;
    // surface: the mandatory fields of the form J0800108
    pub use regforms::forms::J0800108Required;
    // surface: the mandatory fields of the form J0810508
    pub use regforms::forms::J0810508Required;
    // surface: the lines of the form J1201016 by their code
    pub use regforms::forms::J1201016Code;
    // surface: the mandatory fields of the form J1201016
    pub use regforms::forms::J1201016Required;
    // surface: the lines of the form J1201216 by their code
    pub use regforms::forms::J1201216Code;
    // surface: the mandatory fields of the form J1201216
    pub use regforms::forms::J1201216Required;
    // surface: the mandatory fields of the form J3001005
    pub use regforms::forms::J3001005Required;
    // surface: `xs:decimal` without a format from `common_types.xsd`: quantities and prices (the
    // package says how many decimals: `FieldSpec::ty`)
    pub use regforms::forms::Number;
    // surface: An XSD tag of a field common to many forms (the standard fields of `autofill`) with
    // the type of its value
    pub use regforms::forms::Tag;
    // surface: the body of the form F0103309
    pub use regforms::forms::F0103309;
    // surface: the body of the form F0103407
    pub use regforms::forms::F0103407;
    // surface: the body of the form F0133109
    pub use regforms::forms::F0133109;
    // surface: the body of the form F0134107
    pub use regforms::forms::F0134107;
    // surface: the body of the form F0134207
    pub use regforms::forms::F0134207;
    // surface: the body of the form F0500111
    pub use regforms::forms::F0500111;
    // surface: the body of the form F0510111
    pub use regforms::forms::F0510111;
    // surface: the body of the form F0510411
    pub use regforms::forms::F0510411;
    // surface: the body of the form F0510511
    pub use regforms::forms::F0510511;
    // surface: the body of the form J0100130
    pub use regforms::forms::J0100130;
    // surface: the body of the form J0103203
    pub use regforms::forms::J0103203;
    // surface: the body of the form J0103507
    pub use regforms::forms::J0103507;
    // surface: the body of the form J0103508
    pub use regforms::forms::J0103508;
    // surface: the body of the form J0103509
    pub use regforms::forms::J0103509;
    // surface: the body of the form J0110630
    pub use regforms::forms::J0110630;
    // surface: the body of the form J0111430
    pub use regforms::forms::J0111430;
    // surface: the body of the form J0111630
    pub use regforms::forms::J0111630;
    // surface: the body of the form J0114830
    pub use regforms::forms::J0114830;
    // surface: the body of the form J0114930
    pub use regforms::forms::J0114930;
    // surface: the body of the form J0111830
    pub use regforms::forms::J0111830;
    // surface: the body of the form J0115030
    pub use regforms::forms::J0115030;
    // surface: the body of the form J0135709
    pub use regforms::forms::J0135709;
    // surface: the body of the form J0200126
    pub use regforms::forms::J0200126;
    // surface: the body of the form J0200526
    pub use regforms::forms::J0200526;
    // surface: the body of the form J0209514
    pub use regforms::forms::J0209514;
    // surface: the body of the form J0215226
    pub use regforms::forms::J0215226;
    // surface: the body of the form J0215726
    pub use regforms::forms::J0215726;
    // surface: the body of the form J0215826
    pub use regforms::forms::J0215826;
    // surface: the body of the form J0217026
    pub use regforms::forms::J0217026;
    // surface: the body of the form J0295614
    pub use regforms::forms::J0295614;
    // surface: the body of the form J0299326
    pub use regforms::forms::J0299326;
    // surface: the body of the form J0299826
    pub use regforms::forms::J0299826;
    // surface: the body of the form J0302006
    pub use regforms::forms::J0302006;
    // surface: the body of the form J0302108
    pub use regforms::forms::J0302108;
    // surface: the body of the form J0303604
    pub use regforms::forms::J0303604;
    // surface: the body of the form J0312108
    pub use regforms::forms::J0312108;
    // surface: the body of the form J0312208
    pub use regforms::forms::J0312208;
    // surface: the body of the form J0320106
    pub use regforms::forms::J0320106;
    // surface: the body of the form J0320206
    pub use regforms::forms::J0320206;
    // surface: the body of the form J0320306
    pub use regforms::forms::J0320306;
    // surface: the body of the form J0320506
    pub use regforms::forms::J0320506;
    // surface: the body of the form J0500110
    pub use regforms::forms::J0500110;
    // surface: the body of the form J0500111
    pub use regforms::forms::J0500111;
    // surface: the body of the form J0510110
    pub use regforms::forms::J0510110;
    // surface: the body of the form J0510111
    pub use regforms::forms::J0510111;
    // surface: the body of the form J0510410
    pub use regforms::forms::J0510410;
    // surface: the body of the form J0510411
    pub use regforms::forms::J0510411;
    // surface: the body of the form J0510510
    pub use regforms::forms::J0510510;
    // surface: the body of the form J0510511
    pub use regforms::forms::J0510511;
    // surface: the body of the form J0602008
    pub use regforms::forms::J0602008;
    // surface: the body of the form J0800108
    pub use regforms::forms::J0800108;
    // surface: the body of the form J0810508
    pub use regforms::forms::J0810508;
    // surface: the body of the form J0900108
    pub use regforms::forms::J0900108;
    // surface: the body of the form J0900207
    pub use regforms::forms::J0900207;
    // surface: the body of the form J0900904
    pub use regforms::forms::J0900904;
    // surface: the body of the form J0901005
    pub use regforms::forms::J0901005;
    // surface: the body of the form J0901107
    pub use regforms::forms::J0901107;
    // surface: the body of the form J0901205
    pub use regforms::forms::J0901205;
    // surface: the body of the form J0901602
    pub use regforms::forms::J0901602;
    // surface: the body of the form J1201016
    pub use regforms::forms::J1201016;
    // surface: the body of the form J1201216
    pub use regforms::forms::J1201216;
    // surface: the body of the form J3001005
    pub use regforms::forms::J3001005;
    // surface: the code of the form J3001005 or F3001005 (one body)
    pub use regforms::forms::J3001005Code;
    // surface: the body of the form S0110014
    pub use regforms::forms::S0110014;
    // surface: the body of the form S0111007
    pub use regforms::forms::S0111007;
    // surface: the body of the form S0400124
    pub use regforms::forms::S0400124;

    /// The fields every form has
    pub mod standard {
        // surface: the reporting month in the header of a form
        pub use regforms::forms::standard::HZM;
    }
}

/// Journal of submissions `tax_submissions`: every file given to the user, byte for byte, with its
/// counters `C_DOC_TYPE`, `C_DOC_CNT` and state
pub mod journal {
    // surface: The bytes of one exported file, read as a row of its organization
    pub use regforms::journal::file_bytes;
    // surface: Filed (not rejected) packages of an organization whose main form is one of `forms`,
    // in export order (oldest first): every file of a package with its bytes
    pub use regforms::journal::filed_packages;
    // surface: The file last exported for a document and not rejected, read back
    pub use regforms::journal::last_file_of_document;
    // surface: The journal's exported files (`EXPORT` rows), newest first
    pub use regforms::journal::list;
    // surface: Earlier filed documents of `form` for `period` with `C_DOC_CNT` = `cnt`
    pub use regforms::journal::prior;
    // surface: Sets the filling date (`D_FILL`) of every file of package `package_id` of `org`
    pub use regforms::journal::set_filled_on;
    // surface: Filter of `list`
    pub use regforms::journal::Filter;
    // surface: Status of a submission
    pub use regforms::journal::Status;
    // surface: A row of the journal (without the file bytes)
    pub use regforms::journal::Submission;
}

/// Reporting periods of DPS forms and their `DECLARHEAD` codes (наказ № 729)
pub mod period {
    // surface: A reporting period: its kind and its **last** month (`PERIOD_MONTH`)
    pub use regforms::period::ReportPeriod;
}

/// The presented values of a form in thousands of hryvnias
pub mod presented {
    // surface: The presented values of the money fields `exact` (tag → hryvnias) in units of `step`
    // (100: thousands with one decimal; 1 000: whole thousands), rounding halves by `half`
    pub use regforms::presented::present;
}

/// Registration of forms by modules:
/// `m.contribute::<RegForms>(regforms::registry::form(FormPackage, fill_fn))`
pub mod registry {
    // surface: The registration of form `code` in the application of `ctx`
    pub use regforms::registry::find;
    // surface: A contribution to `RegForms`: the form `package` with its fill function
    pub use regforms::registry::form;
    // surface: The registration of `code` or a «not found» error naming the registered forms
    pub use regforms::registry::require;
}

/// Embedded official XSD schemas of the DPS (`engine/crates/regforms/xsd/**`, register of
/// electronic forms as of 01.10.2026
pub mod schemas {
    // surface: The embedded schema file `code`
    pub use regforms::schemas::embedded;
    // surface: The loaded schema of the form `code` (parsed once per process and shared)
    pub use regforms::schemas::schema;
}

/// Domain operations behind the `regforms.*` use cases: build a package from the books, export it
/// into the journal, give back an exported file
pub mod service {
    // surface: Builds the package (a preview: nothing is written)
    pub use regforms::service::build;
    // surface: What to build
    pub use regforms::service::BuildParams;
}

/// The taxpayer's tax office (`C_REG`, `C_RAJ`, `C_STI_ORIG`, `HSTI` of a DPS form), read from a
/// card of the `tax_office` catalog in the database
pub mod tax_office {
    // surface: A tax office
    pub use regforms::tax_office::TaxOffice;
}

/// Taxpayer details for `DECLARHEAD` and the standard header fields of a form body, taken from the
/// organization card
pub mod taxpayer {
    // surface: The tax office that the value of a `taxOffice` field points to (a reference to the
    // catalog `tax_office` or a `C_STI` code)
    pub use regforms::taxpayer::tax_office_of;
    // surface: What the forms need to know about the organization
    pub use regforms::taxpayer::Taxpayer;
    // surface: Kind of the taxpayer: legal entity (`J…` forms) or individual entrepreneur (`F…`
    // forms)
    pub use regforms::taxpayer::TaxpayerKind;
}

/// JSON-RPC methods of `regforms`, one use case per file (the engine use-case layer
pub mod usecases {

    /// `regforms.validate {base64 | xml, fileName?, form?}`
    pub mod validate {
        // surface: Checks the bytes of a DPS file: the encoding of наказ № 729 (windows-1251, no
        // BOM), then `check_text`
        pub use regforms::usecases::validate::check_bytes;
    }
}

/// Values of form fields and their formatting by field type
pub mod values {
    // surface: A value a module puts into a field
    pub use regforms::values::FieldValue;
}

/// A small XML tree for the documents of this crate: XSD schemas of the DPS and the instance
/// documents (generated or uploaded by the user) that are validated against them
pub mod tree {
    // surface: Decodes the bytes of a DPS file: windows-1251 by default (наказ № 729), UTF-8 when
    // the declaration says so or the file starts with a UTF-8 BOM
    pub use regforms::xml::decode;
    // surface: Parses decoded text into a tree, within `MAX_DEPTH`, `MAX_ATTRIBUTES`,
    // `MAX_NAMESPACES` and `MAX_NODES`
    pub use regforms::xml::parse;
    // surface: An element with its attributes, child elements and own character data
    pub use regforms::xml::Node;
}

/// A pure-Rust validator for the XSD subset that the DPS schemas use
pub mod xsd {
    // surface: A loaded schema (the main file plus its includes)
    pub use regforms::xsd::Schema;
}

// surface: the codes of the state of a filed form (original, new, clarifying) in a schema
pub const FORM_STATE_CODES: &[&str] =
    <engine::platform::api::target::RegformState as engine::codes::CodeEnum>::CODES;
