//! Notices of the tax form packages of the `closing` module: the profit tax return (J0100130) and
//! its appendices.

use module_sdk_ledger::notice::{Confirmation, Fix, NoticeKind, NoticeNorm, NoticeSpec};

module_sdk_ledger::notices! {
    /// Notices of the tax forms of the `closing` module.
    pub enum ClosingFormNotice {
        /// The row 2 of the appendix ДІЯ is not by its formula, the supplement is refused.
        SupplementRefused = "closing.supplement_refused" => NoticeSpec {
            label: "Доповнення до декларації не подається",
            kind: NoticeKind::Warning,
            condition: "Рядок 2 додатка ДІЯ не за формулою бланка, а бухгалтер обрав «Не подавати доповнення»",
            norm: NoticeNorm::Reading,
            fix: Fix::method("regforms.preview", "Зніміть «Не подавати доповнення», щоб подати пояснення за п. 46.4 ПКУ"),
        },
        /// The return is filed with the supplement that the program proposes; the accountant
        /// confirms its text.
        SupplementToConfirm = "closing.supplement_to_confirm" => NoticeSpec {
            label: "Доповнення до декларації потребує підтвердження",
            kind: NoticeKind::Confirm { confirmation: Confirmation::Param { method: "regforms.export", param: "confirmed" } },
            condition: "Рядок 2 додатка ДІЯ не за формулою бланка, власного тексту доповнення немає, і програма пропонує свій",
            norm: NoticeNorm::Reading,
            fix: Fix::method("regforms.preview", "Погодьте текст доповнення або змініть його в полі «Текст доповнення (п. 46.4 ПКУ)»"),
        },
        /// The field «Наявність рішення» cannot be filled: no year, number or date of the order.
        DifferencesDecisionMissing = "closing.differences_decision_missing" => NoticeSpec {
            label: "Поле «Наявність рішення» не заповнено",
            kind: NoticeKind::Warning,
            condition: "Платник не застосовує податкових різниць, а в обліковій політиці немає року рішення або, для першого року рішення, номера чи дати наказу",
            norm: NoticeNorm::Reading,
            fix: Fix::policy("closing.noDifferencesFromYear", "Вкажіть в обліковій політиці рік, з якого не застосовуються податкові різниці, номер і дату наказу"),
        },
        /// A clarifying return of a period without a filed one in the journal.
        ClarifiedReturnMissing = "closing.clarified_return_missing" => NoticeSpec {
            label: "Немає поданої декларації, яку уточнюють",
            kind: NoticeKind::Warning,
            condition: "Декларація з податку на прибуток — уточнююча, а в журналі поданих звітів немає декларації за цей період: різниці в рядках 29 і 30 немає з чим порахувати",
            norm: NoticeNorm::law("ПКУ", "п. 50.1"),
            fix: Fix::method("regforms.preview", "Порівняйте рядки 19 і 22 з поданою декларацією й упишіть різницю в рядки 29, 30 і штраф у рядок 33 під час подання"),
        },
        /// An original return of a period before the edition of the form.
        EditionPreviousForm = "closing.edition_previous_form" => NoticeSpec {
            label: "Для періоду діяла попередня редакція форми",
            kind: NoticeKind::Warning,
            condition: "Декларація «звітна» чи «звітна нова» за період, що закінчується раніше першого періоду чинної редакції форми",
            norm: NoticeNorm::Reading,
            fix: Fix::method("regforms.preview", "Після граничного строку подавайте уточнюючу декларацію — вона складається за чинною формою"),
        },
        /// The books start after 1 January and the turnovers before the start are not entered.
        PreStartMissing = "closing.pre_start_missing" => NoticeSpec {
            label: "Немає оборотів до початку обліку",
            kind: NoticeKind::Warning,
            condition: "Облік у програмі ведеться не з 1 січня, період декларації охоплює місяці до початку обліку, а документа «Обороти до початку обліку» немає",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.1"),
            fix: Fix::document("pre_start_turnovers", "Внесіть доходи й витрати до початку обліку документом «Обороти до початку обліку»"),
        },
        /// The previous return of the year was made before the start of the books and its tax is not
        /// entered: line 18 is zero and the closing accrues the tax of the whole year.
        PreStartProfitTaxMissing = "closing.pre_start_profit_tax_missing" => NoticeSpec {
            label: "Податок на прибуток до початку обліку не внесено",
            kind: NoticeKind::Warning,
            condition: "Квартальний платник почав облік у програмі після попереднього звітного періоду року, у документі «Обороти до початку обліку» є прибуток, а рахунка 98 немає",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.4"),
            fix: Fix::document("pre_start_turnovers", "Додайте в документ «Обороти до початку обліку» рахунок 981: оборот Дт — рядок 17 останньої декларації, поданої до початку обліку"),
        },
        /// The payer applies the tax differences, and those of the months before the start are not
        /// in the program.
        PreStartDifferencesMissing = "closing.pre_start_differences_missing" => NoticeSpec {
            label: "Податкових різниць до початку обліку немає",
            kind: NoticeKind::Warning,
            condition: "Платник застосовує податкові різниці, облік у програмі почато не з 1 січня, доходи й витрати до початку обліку внесено, а вкладка «Податкові різниці» порожня",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 134.1.1"),
            fix: Fix::document("pre_start_turnovers", "Внесіть на вкладці «Податкові різниці» документа «Обороти до початку обліку» рядки додатків РІ й АМ за місяці до початку обліку; 0 — різниці не було"),
        },
        /// Dividends were declared before the start of the books: the advance on them is unknown.
        PreStartDividendsMissing = "closing.pre_start_dividends_missing" => NoticeSpec {
            label: "Авансового внеску з дивідендів до початку обліку немає",
            kind: NoticeKind::Warning,
            condition: "У документі «Обороти до початку обліку» серед змін капіталу є дивіденди",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 57.1-1.2"),
            fix: Fix::method("regforms.preview", "Якщо авансовий внесок сплачено, додайте його до рядків 16, 20–22 і додатків АВ та ЗП за даними попередньої програми"),
        },
        /// The return on the special conditions of Дія Сіті of a year whose books started later.
        PreStartWithdrawalsMissing = "closing.pre_start_withdrawals_missing" => NoticeSpec {
            label: "Операцій з виведення капіталу до початку обліку немає",
            kind: NoticeKind::Warning,
            condition: "Декларація резидента Дія Сіті на особливих умовах охоплює місяці до початку обліку, за які внесено доходи й витрати",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 137.10, п. 141.10"),
            fix: Fix::method("regforms.preview", "Додайте операції місяців до початку обліку до рядків додатка ДІЯ за даними попередньої програми"),
        },
        /// A Дія Сіті resident's return on the general conditions for part of the year.
        GeneralPart = "closing.general_part" => NoticeSpec {
            label: "Декларація за частину року на загальних умовах",
            kind: NoticeKind::Info,
            condition: "Резидент Дія Сіті змінює режим у році, і декларація на загальних умовах — за частину року",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 141.10.2, пп. 137.10.8"),
            fix: Fix::Informational,
        },
        /// The tax depreciation of groups without a row in the appendix АМ.
        AmGroupsWithoutRow = "closing.am_groups_without_row" => NoticeSpec {
            label: "Амортизація груп без рядка в додатку АМ",
            kind: NoticeKind::Warning,
            condition: "Рядок 1.2.1 АМ додатка РІ включає податкову амортизацію груп, для яких у додатку АМ рядка немає",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 14.1.138"),
            fix: Fix::method("regforms.preview", "Перевірте рядки 1.1.1 і 1.2.1 АМ додатка РІ перед поданням"),
        },
        /// The annual return of a year with both regimes combines both parts (temporary decision).
        CombinedYear = "closing.combined_year" => NoticeSpec {
            label: "Річна декларація поєднує обидві частини року",
            kind: NoticeKind::Info,
            condition: "Резидент Дія Сіті змінював режим у році, і річна декларація поєднує загальні й особливі умови",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 137.10.8"),
            fix: Fix::Informational,
        },
        /// The line 06.1 КІК is filled by the books (temporary decision).
        CfcLine = "closing.cfc_line" => NoticeSpec {
            label: "Рядок 06.1 КІК заповнено за обліком",
            kind: NoticeKind::Warning,
            condition: "У періоді є операції виду «скоригований прибуток КІК»: рядок 06.1 декларації не нульовий",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 141.9¹.4"),
            fix: Fix::method("regforms.preview", "Додайте додаток КІК (J0114430) з розрахунком прибутку у програмі подання звітності"),
        },
        /// Operations of a kind without a row in the appendix ДІЯ.
        DiaKindUnmapped = "closing.dia_kind_unmapped" => NoticeSpec {
            label: "Вид операцій без рядка в додатку ДІЯ",
            kind: NoticeKind::Warning,
            condition: "У періоді є операції з виведення капіталу виду, якому в додатку ДІЯ рядка немає",
            norm: NoticeNorm::law("Податковий кодекс України", "п. 135.2"),
            fix: Fix::method("regforms.preview", "Внесіть ці операції у відповідний рядок додатка ДІЯ в програмі подання звітності"),
        },
        /// The loss of the status: the deadlines of the annual return of the special conditions.
        LossOfStatusDeadline = "closing.loss_of_status_deadline" => NoticeSpec {
            label: "Втрата статусу резидента Дія Сіті: строки декларації",
            kind: NoticeKind::Info,
            condition: "Організація втратила статус резидента Дія Сіті в році декларації",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 137.10.8 «б», пп. 49.18.3, п. 57.1"),
            fix: Fix::Informational,
        },
        /// Dividends paid to legal entities, but no advance payment accrued.
        AdvanceWithoutAdvance = "closing.advance_without_advance" => NoticeSpec {
            label: "Дивіденди виплачено без авансового внеску",
            kind: NoticeKind::Warning,
            condition: "У році виплачено дивіденди не фізичним особам без «Об'єкта оподаткування року прибутку» (поле виплати порожнє чи ручна операція) або без проведеного рішення, коли серед учасників з боргом є фізичні особи, а авансового внеску з дивідендів не нараховано",
            norm: NoticeNorm::law("Податковий кодекс України", "пп. 57.1-1.2"),
            fix: Fix::document_with(module_sdk_ledger::caps::Cap::MoneyPayment(module_sdk_ledger::cash::HolderKind::Bank).code(), "Вкажіть у виплаті дивідендів об'єкт оподаткування року прибутку або перевірте рядки 4–6 додатка АВ"),
        },
    }
}
