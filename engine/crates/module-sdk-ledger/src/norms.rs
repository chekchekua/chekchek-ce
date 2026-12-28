//! The norms of the law: typed keys, versions with their dates, the readers

// surface: Builds a value from several norms on `date` (the rates of a payroll, the terms of VAT):
// `f` reads them with `Gather::get` and `?`
pub use engine::norms::gather;
// surface: The version of a norm in force on `date`
pub use engine::norms::in_force_on;
// surface: Puts the descriptions of a module's list in the group `group`, except those that name
// their own (`NormDef::group`)
pub use engine::norms::in_group;
// surface: reads the built-in versions of the norms of a module from its data file
pub use engine::norms::parse_norm_data;
// surface: Legal basis of a parameter value (`status` in the API), not whether it applies today
// (that is `NormEffect`)
pub use engine::norms::BasisKind;
// surface: The norms read by one `gather`: on one date, from one source
pub use engine::norms::Gather;
// surface: Why `gather` stopped: a norm gap or a database error
pub use engine::norms::Halt;
// surface: A multiple of a base amount: «кількість мінімальних зарплат» (the maximum ЄСВ base is 15
// minimum wages, the income limit of single tax group 2 is 834)
pub use engine::norms::Multiple;
// surface: A norm of the legislation of the form «значення» with the type of its value: its
// description (`NormDef` of `norms.list`) and how its text is read
pub use engine::norms::Norm;
// surface: A norm of the form «варіант» over the variants `E`: «який варіант на дату»
pub use engine::norms::NormChoice;
// surface: A column of a row of a list
pub use engine::norms::NormColumn;
// surface: A data file of the built-in versions of a module (`norm_data!`): its path from the
// crates directory (for the messages of `build`) and its text, compiled in
pub use engine::norms::NormData;
// surface: Description of a norm of the legislation
pub use engine::norms::NormDef;
// surface: A family of norms whose codes follow a pattern (`statements.eur_avg_rate_<рік>`): the
// prefix and the typed key that describes and reads every member
pub use engine::norms::NormFamilyKey;
// surface: A norm without a version on a date: which norm and which date
pub use engine::norms::NormGap;
// surface: The accounting area of a norm
pub use engine::norms::NormGroup;
// surface: The type of a version's text
pub use engine::norms::NormKind;
// surface: A norm of the form «перелік» with rows `R`: «який перелік на дату»
pub use engine::norms::NormList;
// surface: A norm read on a date
pub use engine::norms::NormOn;
// surface: A row of a norm of the form «перелік»: a struct read from one object of a version's
// JSON, with the keys `NormRow::COLUMNS` (camelCase)
pub use engine::norms::NormRow;
// surface: Where a reading gets its norms
pub use engine::norms::NormSource;
// surface: A norm of the form «перемикач»: «чи діє на дату»
pub use engine::norms::NormSwitch;
// surface: The unit of the value
pub use engine::norms::NormUnit;
// surface: A variant of a choice
pub use engine::norms::NormVariant;
// surface: The variants of a norm of the form «варіант»: a Rust enum whose variants are the values
// of the versions
pub use engine::norms::NormVariants;
// surface: One version of a norm: its dates, value, kind and fields of its basis, layer, and the
// flag of a version the accountant withdrew
pub use engine::norms::NormVersion;
// surface: What a date without a version of a `Norm` means when the norm is read: «норма не діє»,
// so reading gives `None`, a branch the code handles (`Norm::or_not_in_force`)
pub use engine::norms::NotInForce;
// surface: The layer of a version
pub use engine::norms::Origin;
// surface: Norms known to the engine
pub use engine::norms::NORM_DEFS;
// surface: The kind of a numeric parameter that is not an amount (a rate, a share, a multiple, a
// rate of a currency): what a module declares its numbers with (`NUMBER`)
pub use engine::norms::NUMBER;

/// Typed keys of the norms of the legislation
pub mod keys {
    // surface: The description of a norm (`norms.list`): its code, its label, the kind of the text
    // of its versions and the maximum number of their decimal places
    pub use engine::norms::keys::def;
    // surface: A multiple of a base amount: «кількість мінімальних зарплат» (the maximum ЄСВ base
    // is 15 minimum wages, the income limit of single tax group 2 is 834)
    pub use engine::norms::keys::Multiple;
    // surface: A norm of the legislation of the form «значення» with the type of its value: its
    // description (`NormDef` of `norms.list`) and how its text is read
    pub use engine::norms::keys::Norm;
    // surface: A norm of the form «варіант» over the variants `E`: «який варіант на дату»
    pub use engine::norms::keys::NormChoice;
    // surface: A family of norms whose codes follow a pattern (`statements.eur_avg_rate_<рік>`):
    // the prefix and the typed key that describes and reads every member
    pub use engine::norms::keys::NormFamilyKey;
    // surface: A norm of the form «перелік» with rows `R`: «який перелік на дату»
    pub use engine::norms::keys::NormList;
    // surface: A row of a norm of the form «перелік»: a struct read from one object of a version's
    // JSON, with the keys `NormRow::COLUMNS` (camelCase)
    pub use engine::norms::keys::NormRow;
    // surface: A monthly series (`NormKind::MonthlySeries`): one value per month, valid exactly
    // within it
    pub use engine::norms::keys::NormSeries;
    // surface: A norm of the form «перемикач»: «чи діє на дату»
    pub use engine::norms::keys::NormSwitch;
    // surface: The variants of a norm of the form «варіант»: a Rust enum whose variants are the
    // values of the versions
    pub use engine::norms::keys::NormVariants;
    // surface: What a date without a version of a `Norm` means when the norm is read: «норма не
    // діє», so reading gives `None`, a branch the code handles (`Norm::or_not_in_force`)
    pub use engine::norms::keys::NotInForce;
    // surface: What a date without a version of a `Norm` means when the norm is read: «не задано»,
    // so reading is an error that names the norm and the date
    pub use engine::norms::keys::Unset;
    // surface: Current liabilities are those to be settled within this period from the balance
    // sheet date (НП(С)БО 11 п. 4 абз. 2), in months
    pub use engine::norms::keys::CURRENT_LIABILITY_MONTHS;
    // surface: A receivable is current if it will be settled within this many months after the
    // balance sheet date (НП(С)БО 10 п. 4)
    pub use engine::norms::keys::CURRENT_RECEIVABLE_MONTHS;
    // surface: Before 01.01.2018 (`ESV_MAX_BASE_MULT` not in force), the maximum ЄСВ base was a
    // multiple of the subsistence minimum, not of the minimum wage (п. 4 ч. 1 ст. 1 Закону №
    // 2464-VI in its versions of 01.01.2011, 01.10.2011, 01.01.2016)
    pub use engine::norms::keys::ESV_MAX_BASE_BEFORE_2018;
    // surface: The maximum ЄСВ base in minimum wages: from 01.01.2018 (п. 4 ч. 1 ст. 1 Закону №
    // 2464-VI у ред
    pub use engine::norms::keys::ESV_MAX_BASE_MULT;
    // surface: The single contribution that an employer accrues for a calendar month is due no
    // later than this day of the following month, inclusive (ч. 8 ст. 9 Закону № 2464-VI)
    pub use engine::norms::keys::ESV_PAYMENT_DAY;
    // surface: ЄСВ rate: 22 % from 01.01.2016 (ч. 5 ст. 8 Закону № 2464-VI у ред
    pub use engine::norms::keys::ESV_RATE;
    // surface: The ЄСВ of a FOP for himself before 01.01.2016 (`ESV_RATE` not in force): the rate
    // was that of ч. 5 ст. 8 Закону № 2464-VI before Закон № 909-VIII
    pub use engine::norms::keys::ESV_SELF_BEFORE_2016;
    // surface: The error text (`esv_self_quarter_day`) for the quarterly ЄСВ deadline of a FOP for
    // himself before 13.10.2012 (`ESV_SELF_QUARTER_DAY` not in force
    pub use engine::norms::keys::ESV_SELF_QUARTER_BEFORE;
    // surface: Martial law (the value 1 means in force): the condition «у період дії воєнного
    // стану» of every norm that a law switches on for martial law
    pub use engine::norms::keys::MARTIAL_LAW;
    // surface: Military levy rate: from 03.08.2014 (п. 16¹ підрозд. 10 розд
    pub use engine::norms::keys::MILITARY_LEVY_RATE;
    // surface: Мінімальна заробітна плата (місячна)
    pub use engine::norms::keys::MIN_WAGE;
    // surface: The payroll before 01.01.2016 (`ESV_RATE`, `PDFO_RATE` not in force): the text of
    // the refusal
    pub use engine::norms::keys::PAYROLL_BEFORE_2016;
    // surface: ПДФО rate: 18 % from 01.01.2016 (п. 167.1 ПКУ у ред
    pub use engine::norms::keys::PDFO_RATE;
    // surface: The general ПДФО rate outside the payroll before 01.01.2016 (`PDFO_RATE` not in
    // force
    pub use engine::norms::keys::PDFO_RATE_BEFORE_2016;
    // surface: the subsistence minimum of an able-bodied person
    pub use engine::norms::keys::SUBSISTENCE_MIN_ABLE;
    // surface: Строк давності (п. 102.1 ПКУ), календарних днів
    pub use engine::norms::keys::TAX_LIMITATION_DAYS;
    // surface: Штраф при виправленні помилки в податковій декларації наступного звітного періоду
    // (п. 50.1 абз. 4 пп. «б» ПКУ), частка суми недоплати
    pub use engine::norms::keys::TAX_NEXT_RETURN_CORRECTION_PENALTY_RATE;
    // surface: Штраф при самостійному виправленні (п. 50.1 абз. 4 пп. «а» ПКУ), частка суми
    // недоплати
    pub use engine::norms::keys::TAX_SELF_CORRECTION_PENALTY_RATE;
    // surface: Самостійне виправлення без штрафу п. 50.1 і пені під час воєнного стану (пп. 69.38
    // підрозд. 10 розд
    pub use engine::norms::keys::TAX_SELF_CORRECTION_RELIEF;
}
