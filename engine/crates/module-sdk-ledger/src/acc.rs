//! The accounts of the chart of Наказ 291 by name: a module names an account by its constant, never
//! by its number

// surface: The entry Дт `dr` Кт `cr` of `amount`: the accounts and the subconto of the two sides
pub use engine::acc::entry;
// surface: A chart account in code without the kinds of its analytics, used as a member of a set of
// accounts (`AccountSet`)
pub use engine::acc::AnyAccount;
// surface: An account of the chart described in code: its code and, in `K`, its subconto kinds in
// order (`Analytics`: `()`, `(Counterparty, Option<Contract>)`, …)
pub use engine::acc::ChartAccount;
// surface: One side of an entry: a chart account with the stored values of its analytics, either
// typed by the constant (`ChartAccount::with`, `ChartAccount::side`) or placed by kind on an
// account read from data (`Side::by_kind`)
pub use engine::acc::Side;
// surface: account 372 «Розрахунки з підзвітними особами»
pub use engine::acc::ACCOUNTABLE_PERSONS;
// surface: account 373 «Розрахунки за нарахованими доходами»
pub use engine::acc::ACCRUED_INCOME;
// surface: account 684 «Розрахунки за нарахованими відсотками»
pub use engine::acc::ACCRUED_INTEREST;
// surface: account 423 «Накопичені курсові різниці»
pub use engine::acc::ACCUMULATED_EXCHANGE_DIFFERENCES;
// surface: account 42 «Додатковий капітал»
pub use engine::acc::ADDITIONAL_CAPITAL;
// surface: account 92 «Адміністративні витрати»
pub use engine::acc::ADMINISTRATIVE_EXPENSES;
// surface: account 371 «Розрахунки за виданими авансами»
pub use engine::acc::ADVANCES_ISSUED;
// surface: account 681 «Розрахунки за авансами одержаними»
pub use engine::acc::ADVANCES_RECEIVED;
// surface: account 807 «Витрати матеріалів сільськогосподарського призначення»
pub use engine::acc::AGRICULTURAL_MATERIAL_COSTS;
// surface: account 27 «Продукція сільськогосподарського виробництва»
pub use engine::acc::AGRICULTURAL_PRODUCTS;
// surface: account 83 «Амортизація»
pub use engine::acc::AMORTIZATION;
// surface: account 107 «Тварини»
pub use engine::acc::ANIMALS;
// surface: account 286 «Необоротні активи та групи вибуття, утримувані для продажу»
pub use engine::acc::ASSETS_HELD_FOR_SALE;
// surface: account 02 «Активи на відповідальному зберіганні»
pub use engine::acc::ASSETS_IN_CUSTODY;
// surface: account 944 «Сумнівні та безнадійні борги»
pub use engine::acc::BAD_DEBTS;
// surface: account 31 «Рахунки в банках»
pub use engine::acc::BANK_ACCOUNTS;
// surface: account 312 «Поточні рахунки в іноземній валюті»
pub use engine::acc::BANK_FOREIGN;
// surface: account 311 «Поточні рахунки в національній валюті»
pub use engine::acc::BANK_UAH;
// surface: account 134 «Накопичена амортизація довгострокових біологічних активів»
pub use engine::acc::BIOLOGICAL_ASSET_DEPRECIATION;
// surface: account 52 «Довгострокові зобов'язання за облігаціями»
pub use engine::acc::BONDS;
// surface: account 477 «Забезпечення матеріального заохочення»
pub use engine::acc::BONUS_PROVISION;
// surface: account 103 «Будинки та споруди»
pub use engine::acc::BUILDINGS;
// surface: account 151 «Капітальне будівництво»
pub use engine::acc::CAPITAL_CONSTRUCTION;
// surface: account 15 «Капітальні інвестиції»
pub use engine::acc::CAPITAL_INVESTMENTS;
// surface: account 30 «Готівка»
pub use engine::acc::CASH;
// surface: account 351 «Еквіваленти грошових коштів»
pub use engine::acc::CASH_EQUIVALENTS;
// surface: account 302 «Готівка в іноземній валюті»
pub use engine::acc::CASH_FOREIGN;
// surface: account 334 «Грошові кошти в дорозі в іноземній валюті»
pub use engine::acc::CASH_IN_TRANSIT_FOREIGN;
// surface: account 333 «Грошові кошти в дорозі в національній валюті»
pub use engine::acc::CASH_IN_TRANSIT_UAH;
// surface: account 301 «Готівка в національній валюті»
pub use engine::acc::CASH_UAH;
// surface: the account 308: hryvnia cash of the operations run through a РРО
pub use engine::acc::CASH_UAH_RRO;
// surface: account 374 «Розрахунки за претензіями»
pub use engine::acc::CLAIMS;
// surface: account 802 «Витрати купівельних напівфабрикатів та комплектуючих виробів»
pub use engine::acc::COMPONENT_COSTS;
// surface: account 805 «Витрати будівельних матеріалів»
pub use engine::acc::CONSTRUCTION_MATERIAL_COSTS;
// surface: account 125 «Авторське право та суміжні з ним права»
pub use engine::acc::COPYRIGHTS;
// surface: account 901 «Собівартість реалізованої готової продукції»
pub use engine::acc::COST_OF_FINISHED_GOODS_SOLD;
// surface: account 902 «Собівартість реалізованих товарів»
pub use engine::acc::COST_OF_GOODS_SOLD;
// surface: account 971 «Собівартість реалізованих фінансових інвестицій»
pub use engine::acc::COST_OF_INVESTMENTS_SOLD;
// surface: account 943 «Собівартість реалізованих виробничих запасів»
pub use engine::acc::COST_OF_MATERIALS_SOLD;
// surface: account 90 «Собівартість реалізації»
pub use engine::acc::COST_OF_SALES;
// surface: account 903 «Собівартість реалізованих робіт і послуг»
pub use engine::acc::COST_OF_SERVICES;
// surface: account 942 «Витрати на купівлю-продаж іноземної валюти»
pub use engine::acc::CURRENCY_TRADING_EXPENSES;
// surface: account 711 «Дохід від купівлі-продажу іноземної валюти»
pub use engine::acc::CURRENCY_TRADING_INCOME;
// surface: account 21 «Поточні біологічні активи»
pub use engine::acc::CURRENT_BIOLOGICAL_ASSETS;
// surface: account 35 «Поточні фінансові інвестиції»
pub use engine::acc::CURRENT_INVESTMENTS;
// surface: account 61 «Поточна заборгованість за довгостроковими зобов'язаннями»
pub use engine::acc::CURRENT_PORTION_OF_LONG_TERM_DEBT;
// surface: account 612 «Поточна заборгованість за довгостроковими зобов'язаннями в іноземній
// валюті»
pub use engine::acc::CURRENT_PORTION_OF_LONG_TERM_DEBT_FOREIGN;
// surface: account 611 «Поточна заборгованість за довгостроковими зобов'язаннями в національній
// валюті»
pub use engine::acc::CURRENT_PORTION_OF_LONG_TERM_DEBT_UAH;
// surface: account 36 «Розрахунки з покупцями та замовниками»
pub use engine::acc::CUSTOMERS;
// surface: account 363 «Розрахунки з учасниками промислово-фінансових груп»
pub use engine::acc::CUSTOMERS_IN_GROUPS;
// surface: account 375 «Розрахунки за відшкодуванням завданих збитків»
pub use engine::acc::DAMAGES_RECEIVABLE;
// surface: account 69 «Доходи майбутніх періодів»
pub use engine::acc::DEFERRED_INCOME;
// surface: account 504 «Відстрочені довгострокові кредити банків в іноземній валюті»
pub use engine::acc::DEFERRED_LONG_TERM_BANK_LOANS_FOREIGN;
// surface: account 503 «Відстрочені довгострокові кредити банків у національній валюті»
pub use engine::acc::DEFERRED_LONG_TERM_BANK_LOANS_UAH;
// surface: account 604 «Відстрочені короткострокові кредити банків в іноземній валюті»
pub use engine::acc::DEFERRED_SHORT_TERM_BANK_LOANS_FOREIGN;
// surface: account 603 «Відстрочені короткострокові кредити банків у національній валюті»
pub use engine::acc::DEFERRED_SHORT_TERM_BANK_LOANS_UAH;
// surface: account 17 «Відстрочені податкові активи»
pub use engine::acc::DEFERRED_TAX_ASSETS;
// surface: account 54 «Відстрочені податкові зобов'язання»
pub use engine::acc::DEFERRED_TAX_LIABILITIES;
// surface: account 662 «Розрахунки з депонентами»
pub use engine::acc::DEPOSITED_WAGES;
// surface: account 13 «Знос (амортизація) необоротних активів»
pub use engine::acc::DEPRECIATION;
// surface: account 671 «Розрахунки за нарахованими дивідендами»
pub use engine::acc::DIVIDENDS_PAYABLE;
// surface: account 731 «Дивіденди одержані»
pub use engine::acc::DIVIDENDS_RECEIVED;
// surface: account 361 «Розрахунки з вітчизняними покупцями»
pub use engine::acc::DOMESTIC_CUSTOMERS;
// surface: account 745 «Дохід від безоплатно одержаних активів»
pub use engine::acc::DONATED_ASSETS_INCOME;
// surface: account 718 «Дохід від безоплатно одержаних оборотних активів»
pub use engine::acc::DONATED_CURRENT_ASSETS_INCOME;
// surface: account 424 «Безоплатно одержані необоротні активи»
pub use engine::acc::DONATED_NONCURRENT_ASSETS;
// surface: account 38 «Резерв сумнівних боргів»
pub use engine::acc::DOUBTFUL_DEBTS_PROVISION;
// surface: account 335 «Електронні гроші, номіновані в національній валюті»
pub use engine::acc::ELECTRONIC_MONEY_UAH;
// surface: account 66 «Розрахунки за виплатами працівникам»
pub use engine::acc::EMPLOYEE_PAYMENTS;
// surface: account 72 «Дохід від участі в капіталі»
pub use engine::acc::EQUITY_PARTICIPATION_INCOME;
// surface: account 96 «Втрати від участі в капіталі»
pub use engine::acc::EQUITY_PARTICIPATION_LOSSES;
// surface: account 531 «Зобов'язання з фінансової оренди»
pub use engine::acc::FINANCE_LEASE_LIABILITIES;
// surface: account 413 «Дооцінка (уцінка) фінансових інструментів»
pub use engine::acc::FINANCIAL_INSTRUMENT_REVALUATION;
// surface: account 741 «Дохід від реалізації фінансових інвестицій»
pub use engine::acc::FINANCIAL_INVESTMENT_SALES_INCOME;
// surface: account 79 «Фінансові результати»
pub use engine::acc::FINANCIAL_RESULTS;
// surface: account 948 «Визнані штрафи, пені, неустойки»
pub use engine::acc::FINES_RECOGNIZED;
// surface: account 26 «Готова продукція»
pub use engine::acc::FINISHED_GOODS;
// surface: account 10 «Основні засоби»
pub use engine::acc::FIXED_ASSETS;
// surface: account 152 «Придбання (виготовлення) основних засобів»
pub use engine::acc::FIXED_ASSET_ACQUISITION;
// surface: account 131 «Знос основних засобів»
pub use engine::acc::FIXED_ASSET_DEPRECIATION;
// surface: account 411 «Дооцінка (уцінка) основних засобів»
pub use engine::acc::FIXED_ASSET_REVALUATION;
// surface: account 362 «Розрахунки з іноземними покупцями»
pub use engine::acc::FOREIGN_CUSTOMERS;
// surface: account 632 «Розрахунки з іноземними постачальниками»
pub use engine::acc::FOREIGN_SUPPLIERS;
// surface: account 203 «Паливо»
pub use engine::acc::FUEL;
// surface: account 803 «Витрати палива й енергії»
pub use engine::acc::FUEL_AND_ENERGY_COSTS;
// surface: account 28 «Товари»
pub use engine::acc::GOODS;
// surface: account 808 «Витрати товарів»
pub use engine::acc::GOODS_COSTS;
// surface: account 282 «Товари в торгівлі»
pub use engine::acc::GOODS_IN_RETAIL;
// surface: account 281 «Товари на складі»
pub use engine::acc::GOODS_IN_WAREHOUSE;
// surface: account 283 «Товари на комісії»
pub use engine::acc::GOODS_ON_COMMISSION;
// surface: account 19 «Гудвіл»
pub use engine::acc::GOODWILL;
// surface: account 972 «Втрати від зменшення корисності активів»
pub use engine::acc::IMPAIRMENT_LOSSES;
// surface: account 742 «Дохід від відновлення корисності активів»
pub use engine::acc::IMPAIRMENT_REVERSAL_INCOME;
// surface: account 98 «Податок на прибуток»
pub use engine::acc::INCOME_TAX;
// surface: account 981 «Податок на прибуток від звичайної діяльності»
pub use engine::acc::INCOME_TAX_ORDINARY;
// surface: account 124 «Права на об'єкти промислової власності»
pub use engine::acc::INDUSTRIAL_PROPERTY_RIGHTS;
// surface: account 654 «За індивідуальним страхуванням»
pub use engine::acc::INDIVIDUAL_INSURANCE;
// surface: account 65 «Розрахунки за страхуванням»
pub use engine::acc::INSURANCE_SETTLEMENTS;
// surface: account 12 «Нематеріальні активи»
pub use engine::acc::INTANGIBLE_ASSETS;
// surface: account 154 «Придбання (створення) нематеріальних активів»
pub use engine::acc::INTANGIBLE_ASSET_ACQUISITION;
// surface: account 133 «Накопичена амортизація нематеріальних активів»
pub use engine::acc::INTANGIBLE_ASSET_AMORTIZATION;
// surface: account 412 «Дооцінка (уцінка) нематеріальних активів»
pub use engine::acc::INTANGIBLE_ASSET_REVALUATION;
// surface: account 951 «Відсотки за кредит»
pub use engine::acc::INTEREST_EXPENSE;
// surface: account 732 «Відсотки одержані»
pub use engine::acc::INTEREST_RECEIVED;
// surface: account 946 «Втрати від знецінення запасів»
pub use engine::acc::INVENTORY_IMPAIRMENT;
// surface: account 100 «Інвестиційна нерухомість»
pub use engine::acc::INVESTMENT_PROPERTY;
// surface: account 135 «Знос інвестиційної нерухомості»
pub use engine::acc::INVESTMENT_PROPERTY_DEPRECIATION;
// surface: account 81 «Витрати на оплату праці»
pub use engine::acc::LABOR_COSTS;
// surface: account 101 «Земельні ділянки»
pub use engine::acc::LAND;
// surface: account 102 «Капітальні витрати на поліпшення земель»
pub use engine::acc::LAND_IMPROVEMENTS;
// surface: account 478 «Забезпечення відновлення земельних ділянок»
pub use engine::acc::LAND_RESTORATION_PROVISION;
// surface: account 01 «Орендовані необоротні активи»
pub use engine::acc::LEASED_ASSETS;
// surface: account 111 «Бібліотечні фонди»
pub use engine::acc::LIBRARY_FUNDS;
// surface: account 502 «Довгострокові кредити банків в іноземній валюті»
pub use engine::acc::LONG_TERM_BANK_LOANS_FOREIGN;
// surface: account 501 «Довгострокові кредити банків у національній валюті»
pub use engine::acc::LONG_TERM_BANK_LOANS_UAH;
// surface: account 51 «Довгострокові векселі видані»
pub use engine::acc::LONG_TERM_BILLS_ISSUED;
// surface: account 16 «Довгострокові біологічні активи»
pub use engine::acc::LONG_TERM_BIOLOGICAL_ASSETS;
// surface: account 14 «Довгострокові фінансові інвестиції»
pub use engine::acc::LONG_TERM_INVESTMENTS;
// surface: account 53 «Довгострокові зобов'язання з оренди»
pub use engine::acc::LONG_TERM_LEASE_LIABILITIES;
// surface: account 50 «Довгострокові позики»
pub use engine::acc::LONG_TERM_LOANS;
// surface: account 18 «Довгострокова дебіторська заборгованість та інші необоротні активи»
pub use engine::acc::LONG_TERM_RECEIVABLES;
// surface: account 22 «Малоцінні та швидкозношувані предмети»
pub use engine::acc::LOW_VALUE_ITEMS;
// surface: account 112 «Малоцінні необоротні матеріальні активи»
pub use engine::acc::LOW_VALUE_TANGIBLE_ASSETS;
// surface: account 104 «Машини та обладнання»
pub use engine::acc::MACHINERY;
// surface: account 642 «Розрахунки за обов'язковими платежами»
pub use engine::acc::MANDATORY_PAYMENTS;
// surface: account 20 «Виробничі запаси»
pub use engine::acc::MATERIALS;
// surface: account 206 «Матеріали, передані в переробку»
pub use engine::acc::MATERIALS_IN_PROCESSING;
// surface: account 80 «Матеріальні витрати»
pub use engine::acc::MATERIAL_COSTS;
// surface: The four money documents: receipts and payments of bank accounts and cash desks
pub use engine::acc::MONEY;
// surface: account 114 «Природні ресурси»
pub use engine::acc::NATURAL_RESOURCES;
// surface: account 121 «Права користування природними ресурсами»
pub use engine::acc::NATURAL_RESOURCE_RIGHTS;
// surface: account 975 «Уцінка необоротних активів і фінансових інвестицій»
pub use engine::acc::NONCURRENT_ASSET_MARKDOWN;
// surface: account 976 «Списання необоротних активів»
pub use engine::acc::NONCURRENT_ASSET_WRITE_OFF;
// surface: account 744 «Дохід від неопераційної курсової різниці»
pub use engine::acc::NON_OPERATING_EXCHANGE_GAINS;
// surface: account 974 «Втрати від неопераційних курсових різниць»
pub use engine::acc::NON_OPERATING_EXCHANGE_LOSSES;
// surface: account 00 «Допоміжний рахунок (введення залишків)»
pub use engine::acc::OPENING_BALANCES;
// surface: account 714 «Дохід від операційної курсової різниці»
pub use engine::acc::OPERATING_EXCHANGE_GAINS;
// surface: account 945 «Втрати від операційної курсової різниці»
pub use engine::acc::OPERATING_EXCHANGE_LOSSES;
// surface: account 713 «Дохід від операційної оренди активів»
pub use engine::acc::OPERATING_LEASE_INCOME;
// surface: account 314 «Інші рахунки в банку в іноземній валюті»
pub use engine::acc::OTHER_BANK_FOREIGN;
// surface: account 313 «Інші рахунки в банку в національній валюті»
pub use engine::acc::OTHER_BANK_UAH;
// surface: account 422 «Інший вкладений капітал»
pub use engine::acc::OTHER_CONTRIBUTED_CAPITAL;
// surface: account 685 «Розрахунки з іншими кредиторами»
pub use engine::acc::OTHER_CREDITORS;
// surface: account 712 «Дохід від реалізації інших оборотних активів»
pub use engine::acc::OTHER_CURRENT_ASSET_SALES_INCOME;
// surface: account 352 «Інші поточні фінансові інвестиції»
pub use engine::acc::OTHER_CURRENT_INVESTMENTS;
// surface: account 377 «Розрахунки з іншими дебіторами»
pub use engine::acc::OTHER_DEBTORS;
// surface: account 37 «Розрахунки з різними дебіторами»
pub use engine::acc::OTHER_DEBTORS_GROUP;
// surface: account 663 «Розрахунки за іншими виплатами»
pub use engine::acc::OTHER_EMPLOYEE_PAYMENTS;
// surface: account 97 «Інші витрати»
pub use engine::acc::OTHER_EXPENSES;
// surface: account 952 «Інші фінансові витрати»
pub use engine::acc::OTHER_FINANCIAL_EXPENSES;
// surface: account 73 «Інші фінансові доходи»
pub use engine::acc::OTHER_FINANCIAL_INCOME;
// surface: account 733 «Інші доходи від фінансових операцій»
pub use engine::acc::OTHER_FINANCIAL_OPERATIONS_INCOME;
// surface: account 109 «Інші основні засоби»
pub use engine::acc::OTHER_FIXED_ASSETS;
// surface: account 33 «Інші кошти»
pub use engine::acc::OTHER_FUNDS;
// surface: account 74 «Інші доходи»
pub use engine::acc::OTHER_INCOME;
// surface: account 717 «Дохід від списання кредиторської заборгованості»
pub use engine::acc::PAYABLES_WRITE_OFF_INCOME;
// surface: account 746 «Інші доходи»
pub use engine::acc::OTHER_INCOME_ITEMS;
// surface: account 127 «Інші нематеріальні активи»
pub use engine::acc::OTHER_INTANGIBLE_ASSETS;
// surface: account 55 «Інші довгострокові зобов'язання»
pub use engine::acc::OTHER_LONG_TERM_LIABILITIES;
// surface: account 506 «Інші довгострокові позики в іноземній валюті»
pub use engine::acc::OTHER_LONG_TERM_LOANS_FOREIGN;
// surface: account 505 «Інші довгострокові позики в національній валюті»
pub use engine::acc::OTHER_LONG_TERM_LOANS_UAH;
// surface: account 183 «Інша дебіторська заборгованість»
pub use engine::acc::OTHER_LONG_TERM_RECEIVABLES;
// surface: account 209 «Інші матеріали»
pub use engine::acc::OTHER_MATERIALS;
// surface: account 809 «Інші матеріальні витрати»
pub use engine::acc::OTHER_MATERIAL_COSTS;
// surface: account 84 «Інші операційні витрати»
pub use engine::acc::OTHER_OPERATING_COSTS;
// surface: account 94 «Інші витрати операційної діяльності»
pub use engine::acc::OTHER_OPERATING_EXPENSES;
// surface: account 949 «Інші витрати операційної діяльності»
pub use engine::acc::OTHER_OPERATING_EXPENSE_ITEMS;
// surface: account 71 «Інший операційний дохід»
pub use engine::acc::OTHER_OPERATING_INCOME;
// surface: account 719 «Інші доходи від операційної діяльності»
pub use engine::acc::OTHER_OPERATING_INCOME_ITEMS;
// surface: account 672 «Розрахунки за іншими виплатами»
pub use engine::acc::OTHER_PARTICIPANT_PAYMENTS;
// surface: account 474 «Забезпечення інших витрат і платежів»
pub use engine::acc::OTHER_PROVISIONS;
// surface: account 414 «Інший капітал у дооцінках»
pub use engine::acc::OTHER_REVALUATION_CAPITAL;
// surface: account 68 «Розрахунки за іншими операціями»
pub use engine::acc::OTHER_SETTLEMENTS;
// surface: account 11 «Інші необоротні матеріальні активи»
pub use engine::acc::OTHER_TANGIBLE_ASSETS;
// surface: account 153 «Придбання (виготовлення) інших необоротних матеріальних активів»
pub use engine::acc::OTHER_TANGIBLE_ASSET_ACQUISITION;
// surface: account 132 «Знос інших необоротних матеріальних активів»
pub use engine::acc::OTHER_TANGIBLE_ASSET_DEPRECIATION;
// surface: account 117 «Інші необоротні матеріальні активи»
pub use engine::acc::OTHER_TANGIBLE_NONCURRENT_ASSETS;
// surface: account 606 «Прострочені позики в іноземній валюті»
pub use engine::acc::OVERDUE_LOANS_FOREIGN;
// surface: account 605 «Прострочені позики в національній валюті»
pub use engine::acc::OVERDUE_LOANS_UAH;
// surface: account 91 «Загальновиробничі витрати»
pub use engine::acc::OVERHEADS;
// surface: account 804 «Витрати тари й тарних матеріалів»
pub use engine::acc::PACKAGING_COSTS;
// surface: account 472 «Додаткове пенсійне забезпечення»
pub use engine::acc::PENSION_PROVISION;
// surface: account 108 «Багаторічні насадження та плодоносні рослини»
pub use engine::acc::PERENNIAL_PLANTINGS;
// surface: account 162 «Довгострокові біологічні активи рослинництва, які оцінені за первісною
// вартістю»
pub use engine::acc::PLANT_BIOLOGICAL_ASSETS_AT_COST;
// surface: account 161 «Довгострокові біологічні активи рослинництва, які оцінені за справедливою
// вартістю»
pub use engine::acc::PLANT_BIOLOGICAL_ASSETS_AT_FAIR_VALUE;
// surface: account 39 «Витрати майбутніх періодів»
pub use engine::acc::PREPAID_EXPENSES;
// surface: account 23 «Виробництво»
pub use engine::acc::PRODUCTION;
// surface: account 24 «Брак у виробництві»
pub use engine::acc::PRODUCTION_DEFECTS;
// surface: account 443 «Прибуток, використаний у звітному періоді»
pub use engine::acc::PROFIT_USED;
// surface: account 122 «Права користування майном»
pub use engine::acc::PROPERTY_USE_RIGHTS;
// surface: account 47 «Забезпечення майбутніх витрат і платежів»
pub use engine::acc::PROVISIONS;
// surface: account 201 «Сировина й матеріали»
pub use engine::acc::RAW_MATERIALS;
// surface: account 801 «Витрати сировини й матеріалів»
pub use engine::acc::RAW_MATERIAL_COSTS;
// surface: account 40 «Зареєстрований (пайовий) капітал»
pub use engine::acc::REGISTERED_CAPITAL;
// surface: account 705 «Перестрахування»
pub use engine::acc::REINSURANCE;
// surface: account 116 «Предмети прокату»
pub use engine::acc::RENTAL_ITEMS;
// surface: account 43 «Резервний капітал»
pub use engine::acc::RESERVE_CAPITAL;
// surface: account 44 «Нерозподілені прибутки (непокриті збитки)»
pub use engine::acc::RETAINED_EARNINGS;
// surface: account 441 «Прибуток нерозподілений»
pub use engine::acc::RETAINED_PROFIT;
// surface: account 115 «Інвентарна тара»
pub use engine::acc::RETURNABLE_CONTAINERS;
// surface: account 41 «Капітал у дооцінках»
pub use engine::acc::REVALUATION_CAPITAL;
// surface: account 704 «Вирахування з доходу»
pub use engine::acc::REVENUE_DEDUCTIONS;
// surface: account 701 «Дохід від реалізації готової продукції»
pub use engine::acc::REVENUE_FINISHED_GOODS;
// surface: account 941 «Витрати на дослідження і розробки»
pub use engine::acc::RESEARCH_AND_DEVELOPMENT;
// surface: account 702 «Дохід від реалізації товарів»
pub use engine::acc::REVENUE_GOODS;
// surface: account 703 «Дохід від реалізації робіт і послуг»
pub use engine::acc::REVENUE_SERVICES;
// surface: account 70 «Доходи від реалізації»
pub use engine::acc::SALES_REVENUE;
// surface: account 93 «Витрати на збут»
pub use engine::acc::SELLING_EXPENSES;
// surface: account 25 «Напівфабрикати»
pub use engine::acc::SEMI_FINISHED_PRODUCTS;
// surface: account 401 «Статутний капітал»
pub use engine::acc::SHARE_CAPITAL;
// surface: account 421 «Емісійний дохід»
pub use engine::acc::SHARE_PREMIUM;
// surface: account 947 «Нестачі і втрати від псування цінностей»
pub use engine::acc::SHORTAGES_AND_SPOILAGE;
// surface: account 602 «Короткострокові кредити банків в іноземній валюті»
pub use engine::acc::SHORT_TERM_BANK_LOANS_FOREIGN;
// surface: account 601 «Короткострокові кредити банків у національній валюті»
pub use engine::acc::SHORT_TERM_BANK_LOANS_UAH;
// surface: account 34 «Короткострокові векселі одержані»
pub use engine::acc::SHORT_TERM_BILLS_RECEIVED;
// surface: account 341 «Короткострокові векселі, одержані в національній валюті»
pub use engine::acc::SHORT_TERM_BILLS_RECEIVED_UAH;
// surface: account 60 «Короткострокові позики»
pub use engine::acc::SHORT_TERM_LOANS;
// surface: account 82 «Відрахування на соціальні заходи»
pub use engine::acc::SOCIAL_CONTRIBUTIONS;
// surface: account 806 «Витрати запасних частин»
pub use engine::acc::SPARE_PART_COSTS;
// surface: account 378 «Розрахунки з державними цільовими фондами»
pub use engine::acc::STATE_FUNDS_RECEIVABLE;
// surface: account 631 «Розрахунки з вітчизняними постачальниками»
pub use engine::acc::SUPPLIERS;
// surface: account 63 «Розрахунки з постачальниками та підрядниками»
pub use engine::acc::SUPPLIERS_GROUP;
// surface: account 48 «Цільове фінансування і цільові надходження»
pub use engine::acc::TARGET_FINANCING;
// surface: account 641 «Розрахунки за податками»
pub use engine::acc::TAXES;
// surface: account 644 «Податковий кредит»
pub use engine::acc::TAX_CREDIT;
// surface: account 643 «Податкові зобов'язання»
pub use engine::acc::TAX_LIABILITIES;
// surface: account 64 «Розрахунки за податками й платежами»
pub use engine::acc::TAX_SETTLEMENTS;
// surface: account 113 «Тимчасові (нетитульні) споруди»
pub use engine::acc::TEMPORARY_STRUCTURES;
// surface: account 106 «Інструменти, прилади та інвентар»
pub use engine::acc::TOOLS_AND_INVENTORY;
// surface: account 123 «Права на комерційні позначення»
pub use engine::acc::TRADEMARK_RIGHTS;
// surface: account 285 «Торгова націнка»
pub use engine::acc::TRADE_MARKUP;
// surface: account 072 «Невідшкодовані нестачі і втрати від псування цінностей»
pub use engine::acc::UNCOMPENSATED_SHORTAGES;
// surface: account 442 «Непокриті збитки»
pub use engine::acc::UNCOVERED_LOSSES;
// surface: account 46 «Неоплачений капітал»
pub use engine::acc::UNPAID_CAPITAL;
// surface: account 404 «Внески до незареєстрованого статутного капіталу»
pub use engine::acc::UNREGISTERED_CAPITAL_CONTRIBUTIONS;
// surface: account 143 «Інвестиції непов'язаним сторонам»
pub use engine::acc::UNRELATED_INVESTMENTS;
// surface: account 471 «Забезпечення виплат відпусток»
pub use engine::acc::VACATION_PROVISION;
// surface: account 023 «Матеріальні цінності на відповідальному зберіганні»
pub use engine::acc::VALUABLES_IN_CUSTODY;
// surface: account 022 «Матеріали, прийняті для переробки»
pub use engine::acc::MATERIALS_FOR_PROCESSING;
// surface: account 024 «Товари, прийняті на комісію»
pub use engine::acc::GOODS_ON_CONSIGNMENT_RECEIVED;
// surface: account 105 «Транспортні засоби»
pub use engine::acc::VEHICLES;
// surface: account 661 «Розрахунки за заробітною платою»
pub use engine::acc::WAGES;
// surface: account 473 «Забезпечення гарантійних зобов'язань»
pub use engine::acc::WARRANTY_PROVISION;
// surface: account 45 «Вилучений капітал»
pub use engine::acc::WITHDRAWN_CAPITAL;
// surface: account 452 «Вилучені вклади й паї»
pub use engine::acc::WITHDRAWN_CONTRIBUTIONS;
// surface: account 716 «Відшкодування раніше списаних активів»
pub use engine::acc::WRITTEN_OFF_ASSETS_RECOVERED;
