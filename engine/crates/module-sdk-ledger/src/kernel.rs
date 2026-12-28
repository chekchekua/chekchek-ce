//! The values of the program: money, quantities, dates, codes of the state registers, traces

// surface: A constant date `(year, month, day)`, checked at compile time
pub use kernel::date;
// surface: Whether a date is within the years `MIN_YEAR`..=`MAX_YEAR` that the engine accepts from
// users (from there, the date arithmetic of reports and closings never leaves chrono's range)
pub use kernel::date_in_range;
// surface: Formats an amount the way Ukrainian users read it in messages: thousands separated by
// spaces and a decimal comma (`-1250.5` → `-1 250,50`)
pub use kernel::format_amount_ua;
// surface: Formats a date as `DD.MM.YYYY` (the format Ukrainian users read in reports)
pub use kernel::format_date_ua;
// surface: Formats a quantity the way Ukrainian users read it in messages and printed forms
pub use kernel::format_qty_ua;
// surface: Parses a `YYYY-MM-DD` date with a year in `MIN_YEAR`..=`MAX_YEAR`
pub use kernel::parse_date;
// surface: A constant month `(year, month)` as a `Period`, checked at compile time like `date!`:
// `period!(2026, 13)` and non-constant parts do not compile
pub use kernel::period;
// surface: VAT charged on top of a net amount: `net × rate`
pub use kernel::vat_on_net;
// surface: An address: either an unparsed line (as stored by earlier versions) or parts
pub use kernel::Address;
// surface: Money in hryvnias, to the kopeck
pub use kernel::Amount;
// surface: The average number of staff in a month (середньооблікова кількість штатних працівників,
// Інструкція зі статистики кількості працівників, наказ Держкомстату від 28.09.2005 № 286, п. 3.2)
pub use kernel::AvgHeadcount;
// surface: A SWIFT code, the business identifier code of ISO 9362
pub use kernel::Bic;
// surface: The book value of a fixed asset (НП(С)БО 7): the cost less the depreciation of the books
pub use kernel::BookCost;
// surface: The price agreed in a contract: above zero, with or without VAT
pub use kernel::ContractPrice;
// surface: An amount in a currency: the number of units and the currency
pub use kernel::CurAmount;
// surface: The ISO 4217 letter code of a currency (`UAH`, `USD`, `EUR`)
pub use kernel::Currency;
// surface: The hours of one working day or shift, 0–24: the standard hours of a schedule
// (`dayHours`, `saturdayHours`) or the hours of a shift in a cycle
pub use kernel::DailyHours;
// surface: A day of a month 1..31
pub use kernel::DayOfMonth;
// surface: A calendar date
pub use kernel::Date;
// surface: A count of calendar days
pub use kernel::Days;
// surface: A decimal of arbitrary precision
pub use kernel::Decimal;
// surface: The code of a legal entity (ЄДРПОУ, 8 digits)
pub use kernel::Edrpou;
// surface: The code of a party that is a legal entity (ЄДРПОУ, 8 digits) or an individual (РНОКПП,
// 10 digits), told apart by length
pub use kernel::EdrpouOrRnokpp;
// surface: An intermediate value of a calculation that keeps all its digits
pub use kernel::Exact;
// surface: A form whose lines have codes; a marker type declared by the module that owns the form
pub use kernel::Form;
// surface: A line code of the form `F`
pub use kernel::FormLine;
// surface: A fraction of a whole: `num/den`, reduced, with `0 < num ≤ den`
pub use kernel::Fraction;
// surface: Calendar days with a fraction (see the module)
pub use kernel::FractionalDays;
// surface: The rate of a currency: hryvnias per one unit
pub use kernel::FxRate;
// surface: An amount with VAT: what the buyer pays, and the line amount of a document whose prices
// include VAT
pub use kernel::GrossAmount;
// surface: Hours of the timesheet, the monthly norm, overtime or night work
pub use kernel::Hours;
// surface: An IBAN that passes the program's shared IBAN policy (`requisites::check_iban`: ISO
// 13616, MOD 97-10; a Ukrainian IBAN has 29 characters)
pub use kernel::Iban;
// surface: Identifier of any stored object (catalog item, document, …): a UUIDv7
pub use kernel::Id;
// surface: The unit price without VAT in a row of a tax invoice or an adjustment (графа 7)
pub use kernel::InvoicePrice;
// surface: A VAT payer's ІПН: 12 digits for a legal entity, or the РНОКПП (10 digits) of a ФОП
pub use kernel::IpnVat;
// surface: The code of a place in КАТОТТГ
pub use kernel::Katottg;
// surface: Errors produced while parsing or computing kernel values
pub use kernel::KernelError;
// surface: The bank code (МФО, 6 digits)
pub use kernel::Mfo;
// surface: Position of a document (and its movements) on the timeline: the date, then a growing
// number
pub use kernel::Moment;
// surface: Bound for balance queries
pub use kernel::MomentBound;
// surface: A month of the year, `1..=12` (січень — 1)
pub use kernel::Month;
// surface: A count of whole months: a useful life, the months of depreciation of an asset, a length
// of service
pub use kernel::Months;
// surface: An amount without VAT: the base of VAT (п. 188.1 ПКУ), and the line amount of a document
// whose prices are without VAT
pub use kernel::NetAmount;
// surface: A value in force on a date: the result of reading a `Timeline` on that date
pub use kernel::OnDate;
// surface: The part of earnings that is paid, 0–100 %
pub use kernel::PayPercent;
// surface: An amount per calendar day: the daily average of Порядок № 1266, of a vacation
pub use kernel::PerDay;
// surface: An amount per hour: the hourly rate
pub use kernel::PerHour;
// surface: A rate in percent: `Percent::from_int(20)` is 20 %, and its `Percent::fraction` is `0.2`
pub use kernel::Percent;
// surface: Calendar month (`"YYYY-MM"`), the unit of closing and reporting
pub use kernel::Period;
// surface: A person's name
pub use kernel::PersonName;
// surface: An official form prescribed by a norm that names the person under its signatures
// differently from «Власне ім'я ПРІЗВИЩЕ»: the norm of the form decides, not the program
pub use kernel::PrescribedBlank;
// surface: A price of a unit, to 4 decimals
pub use kernel::Price;
// surface: The side of VAT of a `ContractPrice`: what the price is, for an exhaustive `match`
pub use kernel::PriceSide;
// surface: Where a previous-year value came from
pub use kernel::PriorYearSource;
// surface: A quantity
pub use kernel::Qty;
// surface: A rate as a fraction of one (`0.20`)
pub use kernel::Rate;
// surface: The code of an individual (РНОКПП, 10 digits)
pub use kernel::Rnokpp;
// surface: The rounding rule of a `ROUND` node
pub use kernel::Rounding;
// surface: A share of a whole: a fraction 0–1 (0–100 %)
pub use kernel::Share;
// surface: A person's name under a signature in a print form and in the XML for the ДПС
pub use kernel::SignatoryName;
// surface: A previous-year value and its source
pub use kernel::Sourced;
// surface: The number of staff units of a position in the staffing table (`1`, `1,5`, `0,75`): a
// decimal in steps of 0,25, not an employee's rate or a quantity of goods
pub use kernel::StaffUnits;
// surface: The tax value of a fixed asset (пп. 14.1.138 ПКУ), the base of tax depreciation
pub use kernel::TaxCost;
// surface: A reporting period: its kind and its last month
pub use kernel::TaxPeriod;
// surface: The kind of reporting period (`PERIOD_TYPE` of `DECLARHEAD`)
pub use kernel::TaxPeriodKind;
// surface: A presented value of a form: thousands of hryvnias in the step of the form (0,1 тис. грн
// for 1-м, 2-м, 1-мс, 2-мс, 1 тис. грн for forms 1–5)
pub use kernel::Thousands;
// surface: Versions of a value, each in force from its date until the next one
pub use kernel::Timeline;
// surface: A value that failed to parse: its kind, the input as given and the Ukrainian message for
// the accountant (the same text the engine gives for that check)
pub use kernel::ValueError;
// surface: A currency amount with its hryvnia value: a document line in dollars with its hryvnias
// at the document rate, or a balance with its book value
pub use kernel::Valued;
// surface: The share of taxable supplies under ст. 199 ПКУ in percent
pub use kernel::VatCreditCoef;
// surface: An amount split into its parts: `net + vat = gross`, to the kopeck
pub use kernel::VatSplit;
// surface: A count of working days
pub use kernel::WorkingDays;
// surface: A calendar year, `1..=9999` — the years a `Period` takes
pub use kernel::Year;
// surface: Latest year of a date accepted from users
pub use kernel::MAX_YEAR;
// surface: Earliest year of a date accepted from users
pub use kernel::MIN_YEAR;
// surface: The most decimals графа 7 has on the form
pub use kernel::PRICE_MAX_SCALE;
// surface: Rounding strategy used everywhere in the engine
pub use kernel::ROUNDING;

/// The business date and time: the accountant's calendar and clock, Europe/Kyiv
pub mod business_time {
    // surface: A UTC moment as the wall-clock time in Kyiv (`+02:00` or `+03:00`)
    pub use kernel::business_time::at;
}

/// Counts, lengths, line numbers and page bounds without `as` (`clippy::as_conversions`)
pub mod count {
    // surface: A collection's length as an `i64` for SQL, JSON or a register
    pub use kernel::count::len_i64;
    // surface: A collection's length as a JSON `u64`
    pub use kernel::count::len_u64;
    // surface: The 1-based line number of the table row at `index` (a GL entry, a movement, a
    // costing request, a print form line, a reference to a row)
    pub use kernel::count::line_no;
    // surface: The table index of the row with the 1-based line number `line` (`line_no`); a line
    // before the first gives the first row
    pub use kernel::count::row_index;
    // surface: Counts an iterator in the type of the count, so no conversion can truncate it
    pub use kernel::count::Tally;
}

/// Total operations on dates: no `Option` to unwrap and no panic at run time
pub mod dates {
    // surface: `date` moved by `days` (back if negative), saturating at the ends of chrono's range
    pub use kernel::dates::add_days;
    // surface: `date` moved by `months` (back if negative), with the day cut to the end of a
    // shorter month (31.01 + 1 = 28.02, 29.02 in a leap year
    pub use kernel::dates::add_months;
    // surface: `date` moved by whole years (back if negative): `add_months` with twelve months per
    // year, so 29.02 becomes 28.02 in a common year
    pub use kernel::dates::add_years;
    // surface: `date` moved forward by whole years, `None` past the end of chrono's range: the
    // checked form of `add_years` (`date.checked_add_months(Months::new(12 * years))`)
    pub use kernel::dates::checked_add_years;
    // surface: The days `from..=to`, in order; none when `to` is before `from`
    pub use kernel::dates::days_through;
    // surface: The first day of the month of `date`
    pub use kernel::dates::first_day_of_month;
    // surface: The first day of the quarter of `date` (1 January, 1 April, 1 July, 1 October)
    pub use kernel::dates::first_day_of_quarter;
    // surface: 1 January of the year of `date`
    pub use kernel::dates::first_day_of_year;
    // surface: Whether `year` has 366 days (29 February exists)
    pub use kernel::dates::is_leap_year;
    // surface: Whether `date` is Monday to Friday
    pub use kernel::dates::is_weekday;
    // surface: The last day of the month of `date` (28, 29, 30 or 31)
    pub use kernel::dates::last_day_of_month;
    // surface: 31 December of the year of `date`
    pub use kernel::dates::last_day_of_year;
    // surface: The day after `date`; `Date::MAX` stays unchanged (see the module doc)
    pub use kernel::dates::next_day;
    // surface: The end of an open date range in the books: the last day of the last year the engine
    // accepts (`MAX_YEAR`)
    pub use kernel::dates::open_end;
    // surface: A date of eight digits, the day first: `ДДММРРРР` (the electronic documents of the
    // ДПС)
    pub use kernel::dates::parse_day_first;
    // surface: A date as people and programs write it in a file: `ДД.ММ.РРРР`, `ДД.ММ.РР` or
    // `РРРР-ММ-ДД`, with the number of digits checked
    pub use kernel::dates::parse_written;
    // surface: The day before `date`; `Date::MIN` stays unchanged (see the module doc)
    pub use kernel::dates::prev_day;
    // surface: 31 December of `year`; `None` for a year outside chrono's range
    pub use kernel::dates::year_last_day;
    // surface: The first day of the first year the engine accepts from users (`MIN_YEAR`): «початок
    // часу» of a check of input and of a range read from the beginning of the books
    pub use kernel::dates::FIRST_ACCEPTED;
    // surface: The open end of a date range (9999-12-31, the last date with a four-digit year): «no
    // end» for a range that includes everything from its start on
    pub use kernel::dates::OPEN_END;
    // surface: The open start of a date range stored as text `РРРР-ММ-ДД` (0001-01-01)
    pub use kernel::dates::OPEN_START;
}

/// Check digits of Ukrainian identification codes: the ЄДРПОУ code of a legal entity, the РНОКПП of
/// an individual and the IBAN of a bank account
pub mod requisites {
    // surface: Checks an 8-digit ЄДРПОУ code (format and check digit)
    pub use kernel::requisites::check_edrpou;
    // surface: The IBAN check used everywhere in the program (ISO 13616, ISO 7064 MOD 97-10),
    // ignoring spaces and letter case
    pub use kernel::requisites::check_iban;
    // surface: Checks a 10-digit РНОКПП (format and check digit)
    pub use kernel::requisites::check_rnokpp;
    // surface: The 6-digit МФО (bank code) of a Ukrainian IBAN: characters 5–10, when they are six
    // digits
    pub use kernel::requisites::iban_bank_code;
    // surface: Describes in Ukrainian what is wrong with an IBAN and names the value (starts in
    // lower case, to follow «Поле «IBAN»
    pub use kernel::requisites::iban_problem;
    // surface: IBAN without spaces, in upper case
    pub use kernel::requisites::normalize_iban;
}

/// Algorithm R (moved from `mod-statements`) is the only rule for a presented value
pub mod thousands {
    // surface: Rounds one column of a form
    pub use kernel::thousands::round;
    // surface: How `units` units of a step print in thousands: one decimal for step 100 (`1200.5`),
    // whole thousands for step 1 000
    pub use kernel::thousands::units_decimal;
    // surface: How to round a value exactly halfway between two units of the step
    pub use kernel::thousands::Half;
    // surface: A line that absorbed the rounding difference of a total, so that the program can
    // show the accountant where the difference went
    pub use kernel::thousands::Moved;
    // surface: A difference that could not be apportioned
    pub use kernel::thousands::Residual;
    // surface: What the algorithm needs to know about a form column
    pub use kernel::thousands::RoundSpec;
    // surface: Presented values in units of the step: the result of algorithm R, the only maker of
    // a computed `Thousands` (`Rounded::presented`)
    pub use kernel::thousands::Rounded;
}

/// Calculation traces: arithmetic that records how a number was obtained
pub mod trace {
    // surface: Arithmetic that records itself
    pub use kernel::trace::Calc;
    // surface: A cell in a row: the canonical text of a value in the column's unit, or nothing
    pub use kernel::trace::Cell;
    // surface: A document an operand was read from, as it was at the moment of the calculation
    pub use kernel::trace::DocRef;
    // surface: A `Reason`, the code of a reason without parameters, or a closure that builds a
    // reason, called only while the recording is on
    pub use kernel::trace::IntoReason;
    // surface: A `Source` or a closure that builds one, called only while the recording is on
    pub use kernel::trace::IntoSource;
    // surface: A node of a formula with the value the calculation got at it
    pub use kernel::trace::Node;
    // surface: What a node is
    pub use kernel::trace::NodeKind;
    // surface: The operation of a node
    pub use kernel::trace::Op;
    // surface: Why the calculation took a branch: a code declared by the rule (`UPPER_SNAKE_CASE`)
    // and the values that decided the branch
    pub use kernel::trace::Reason;
    // surface: The date of the redaction of an act that a reference was checked against, `(year,
    // month, day)`
    pub use kernel::trace::Redaction;
    // surface: Where an operand's value came from
    pub use kernel::trace::Source;
    // surface: The stored fact of one calculation; see the module
    pub use kernel::trace::Trace;
    // surface: A table of a trace
    pub use kernel::trace::TraceTable;
    // surface: What a value of a trace measures
    pub use kernel::trace::Unit;
    // surface: A number in a calculation and, while recording is on, the node that produced it
    pub use kernel::trace::Val;
    // surface: A value with its unit: a trace's result, a node's value or a reason's parameter
    pub use kernel::trace::Value;
}

/// Ukrainian to Latin transliteration by the official table of the Cabinet of Ministers (постанова
/// КМУ від 27.01.2010 № 55 «Про впорядкування транслітерації українського алфавіту латиницею»,
/// <https://zakon.rada.gov.ua/laws/show/55-2010-п>)
pub mod translit {
    // surface: `text` in Latin letters: `latin("Андрій КРАВЕЦЬ")` → `Andrii KRAVETS`
    pub use kernel::translit::latin;
}

/// The agreement of a noun with a number
pub mod words {
    // surface: The number and the noun agreed with it: `counted(22, ["новий файл", "нові файли",
    // "нових файлів"])` → «22 нові файли»
    pub use kernel::words::counted;
    // surface: The form of a noun (or of an «adjective + noun» phrase) that follows the number `n`:
    // `forms = [one, few, many]`, where 1, 21 → one; 2–4, 22–24 → few; 0, 5–20, 25… → many
    pub use kernel::words::plural;
}
