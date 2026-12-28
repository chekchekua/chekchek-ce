//! The notices of the VAT return in the response fields: the remarks of the return
//! (`vat.declaration.get` `notes`, the package of J0200126, the closing's report «Декларація з ПДВ»
//! through the port), the remarks of the plan of a clarifying calculation (`vat.correctionPlan.get`
//! `notes`) and of the report «Розшифровка декларації з ПДВ». One bookkeeping question has one
//! code: a remark that repeats a notice of a document or of the closing takes its code
//! (`crate::rules::VatNotice`).

use module_sdk_ledger::caps::Cap;
use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

module_sdk_ledger::notices! {
    /// The notices of the VAT return and of the clarifying calculation.
    pub enum VatReturnNotice {
        // ── the return ───────────────────────────────────────────────────────────────────────
        /// A decreasing adjustment of the month registered past its deadline: the decrease goes to
        /// the return of the month it was registered in.
        DecreaseRegisteredLate = "vat.decrease_registered_late" => NoticeSpec {
            label: "РК на зменшення зареєстровано після граничного строку",
            kind: NoticeKind::Info,
            condition: "Розрахунок коригування на зменшення, складений у періоді, зареєстровано \
                        пізніше граничного строку реєстрації",
            norm: NoticeNorm::law("ПКУ", "пп. 192.1.1"),
            fix: Fix::Informational,
        },
        /// A decreasing adjustment of the month not registered: the decrease is left out of the
        /// return.
        DecreaseNotRegistered = "vat.decrease_not_registered" => NoticeSpec {
            label: "РК на зменшення не зареєстровано",
            kind: NoticeKind::Warning,
            condition: "Розрахунок коригування на зменшення, складений у періоді, ще не \
                        зареєстровано: зменшення зобов'язань до декларації не включено",
            norm: NoticeNorm::Reading,
            fix: Fix::document(
                "vat.correction",
                "Подайте декларацію після реєстрації РК або виправте її уточнюючим розрахунком",
            ),
        },
        /// Line 15: a return, a decrease of the price or a refund without the supplier's
        /// adjustment registered by the filing.
        Line15Decrease = "vat.line15_decrease" => NoticeSpec {
            label: "Рядок 15: кредит зменшено без РК постачальника",
            kind: NoticeKind::Info,
            condition: "Повернення товару постачальнику, зниження ним ціни чи повернення передоплати \
                        періоду не має розрахунку коригування постачальника, зареєстрованого до \
                        подання декларації: кредит зменшено рядком 15",
            norm: NoticeNorm::law("ПКУ", "пп. «б» пп. 192.1.1"),
            fix: Fix::Informational,
        },
        /// Line 15: a payable to the supplier written off, the credit corrected by the option of the
        /// policy.
        Line15PayableWriteOff = "vat.line15_payable_write_off" => NoticeSpec {
            label: "Рядок 15: списано кредиторську заборгованість",
            kind: NoticeKind::Warning,
            condition: "Кредиторську заборгованість, ПДВ з якої був у податковому кредиті, списано \
                        на дохід (717), а облікова політика зменшує кредит рядком 15",
            norm: NoticeNorm::law("ПКУ", "п. 192.1"),
            fix: Fix::policy(
                "vat.payableWriteOffLiability",
                "Складіть бухгалтерську довідку до рядка 15; позицію ДПС (зведена ПН, рядок 4.1) вибирає п. 7.12 облікової політики",
            ),
        },
        /// Line 14: the supplier's adjustment registered after the period, but by the filing.
        Line14RegisteredByFiling = "vat.line14_registered_by_filing" => NoticeSpec {
            label: "Рядок 14: РК постачальника зареєстровано до подання декларації",
            kind: NoticeKind::Info,
            condition: "Розрахунок коригування постачальника на зменшення складено в періоді \
                        декларації, а зареєстровано після його кінця, але до дня подання \
                        декларації (без поданої — до граничного строку подання)",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 4 пп. 3"),
            fix: Fix::Informational,
        },
        /// Line 14 or 15: the day of the filing is not given, and the line depends on it.
        FilingDayNotGiven = "vat.filing_day_not_given" => NoticeSpec {
            label: "День подання декларації не вказано: рядок 14 чи 15 може змінитися",
            kind: NoticeKind::Info,
            condition: "Кредит періоду зменшено поверненням, зниженням ціни чи поверненням \
                        передоплати, РК постачальника зареєстровано після кінця періоду або ще \
                        можуть зареєструвати до граничного строку подання, а квитанції чи відмітки \
                        «подано» з днем подання декларації немає",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 4 пп. 3, 4"),
            fix: Fix::Informational,
        },
        /// Line 15 of a base of an earlier release, whose rule let a supply without a tax invoice make
        /// up for the returned goods.
        Line15FormerRule = "vat.line15_former_rule" => NoticeSpec {
            label: "Рядок 15: попередня версія програми показувала іншу суму",
            kind: NoticeKind::Warning,
            condition: "Базу вела попередня версія програми; за договором є повернення, зниження \
                        ціни чи повернення передоплати без зареєстрованого РК постачальника і \
                        водночас поставка, аванс чи борг без зареєстрованої податкової накладної",
            norm: NoticeNorm::law("ПКУ", "пп. «б» пп. 192.1.1, п. 50.1"),
            fix: Fix::document(
                "vat.correction",
                "Звірте рядок 15; якщо декларацію вже подано, перевірте, чи потрібен уточнюючий розрахунок",
            ),
        },
        /// Line 15: a change of the nomenclature after an advance without the supplier's adjustment.
        /// The duty to reduce the credit is settled, the way to show it in the return is not, so the
        /// accountant checks the line.
        Line15Nomenclature = "vat.line15_nomenclature" => NoticeSpec {
            label: "Рядок 15: зміна номенклатури після авансу",
            kind: NoticeKind::Warning,
            condition: "Товар надійшов за іншою ставкою, ніж ПН на аванс, а розрахунку \
                        коригування постачальника не зареєстровано: кредит зменшено рядком 15 \
                        лише в колонці Б",
            norm: NoticeNorm::Reading,
            fix: Fix::document(
                "vat.incoming_tax_adjustment",
                "Перевірте рядок 15 перед поданням; коли постачальник зареєструє розрахунок коригування, внесіть його",
            ),
        },
        /// A file of the return of the partial month of the registration, not marked as filed: the
        /// return of the first period takes the month in.
        FirstPeriodFileNotMarked = "vat.first_period_file_not_marked" => NoticeSpec {
            label: "Окремий файл декларації за неповний місяць реєстрації не позначено поданим",
            kind: NoticeKind::Warning,
            condition: "Платника зареєстровано не з 1 числа, за місяць реєстрації є окремий файл \
                        декларації без відмітки про подання, а декларація першого періоду \
                        охоплює й цей місяць",
            norm: NoticeNorm::law("ПКУ", "пп. «а» п. 202.1"),
            fix: Fix::method(
                "regforms.submission.setStatus",
                "Якщо файл за місяць реєстрації подано, позначте його прийнятим; якщо ні — подавайте лише декларацію першого періоду",
            ),
        },
        /// The return of the partial month of the registration is filed and gave tax to pay: the
        /// return of the first period takes the month in, and the filed one is corrected to zero.
        FirstPeriodTakesMonthIn = "vat.first_period_takes_month_in" => NoticeSpec {
            label: "Подану окремо декларацію за неповний місяць реєстрації треба звести до нуля",
            kind: NoticeKind::Warning,
            condition: "Платника зареєстровано не з 1 числа, декларацію за місяць реєстрації \
                        подано з податком до сплати, а декларація першого періоду охоплює й цей \
                        місяць; уточнюючого розрахунку, що зводить подану до нуля, ще немає",
            norm: NoticeNorm::law("ПКУ", "пп. «а» п. 202.1, п. 50.1"),
            fix: Fix::document(
                "vat.correction",
                "До подання декларації складіть уточнюючий розрахунок до поданої за місяць реєстрації, що зводить її до нуля",
            ),
        },
        /// The return of the partial month of the registration was filed apart: the month is not
        /// declared again.
        FirstPeriodFiledApart = "vat.first_period_filed_apart" => NoticeSpec {
            label: "Декларацію за неповний місяць реєстрації подано окремо",
            kind: NoticeKind::Warning,
            condition: "Платника зареєстровано не з 1 числа, декларацію за місяць реєстрації \
                        позначено поданою, вона від'ємна або так обрано в налаштуваннях, а \
                        декларацію за наступний місяць ще не подано",
            norm: NoticeNorm::law("ПКУ", "пп. «а» п. 202.1"),
            fix: Fix::method(
                "vat.declarationSettings.set",
                "Звірте рядок 16.1. Якщо подана за місяць реєстрації дала податок до сплати, спосіб змінюють у налаштуваннях декларації",
            ),
        },
        /// Both returns of the first period were filed apart.
        FirstPeriodBothFiled = "vat.first_period_both_filed" => NoticeSpec {
            label: "Перший звітний період подано двома деклараціями",
            kind: NoticeKind::Info,
            condition: "Платника зареєстровано не з 1 числа, декларації за місяць реєстрації й за \
                        наступний місяць позначено поданими",
            norm: NoticeNorm::law("ПКУ", "пп. «а» п. 202.1"),
            fix: Fix::Informational,
        },
        /// The balance of line 21 of an annulled registration: the first return of a new one does
        /// not take it in.
        PreviousRegistrationBalance = "vat.previous_registration_balance" => NoticeSpec {
            label: "Від'ємне значення попередньої реєстрації не перенесено",
            kind: NoticeKind::Info,
            condition: "Перша декларація після повторної реєстрації, а в останній декларації \
                        попередньої реєстрації є рядок 21",
            norm: NoticeNorm::law("ПКУ", "п. 184.6, 184.9"),
            fix: Fix::Informational,
        },
        /// The return of December of a year with the purchases of ст. 199 ПКУ without the
        /// recalculation of the share.
        ShareRecalcMissing = "vat.share_recalc_missing" => NoticeSpec {
            label: "Річний перерахунок частки не проведено",
            kind: NoticeKind::Warning,
            condition: "У році є вхідні ПН з використанням «Частково в оподатковуваних \
                        операціях», а перерахунку частки за рік у грудні не проведено",
            norm: NoticeNorm::law("ПКУ", "п. 199.4, 199.5"),
            fix: Fix::document(
                "vat.share_recalculation",
                "Проведіть «Річний перерахунок частки ПДВ (п. 199.4)» датою 31 грудня і сформуйте ПН за грудень",
            ),
        },
        /// The tax invoices and the increasing adjustments of the period not registered on the day
        /// of the filing: tables 1.1 and 1.2 of Д1.
        InvoiceUnregisteredAtFiling = "vat.invoice_unregistered_at_filing" => NoticeSpec {
            label: "ПН або РК на збільшення не зареєстровано на дату подання декларації",
            kind: NoticeKind::Info,
            condition: "Проведену ПН або РК на збільшення періоду не зареєстровано в ЄРПН на дату \
                        подання декларації: зобов'язання включено, ПН наводиться в таблиці 1.1 \
                        Д1, РК — у таблиці 1.2",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 3 пп. 2, 8"),
            fix: Fix::Informational,
        },
        /// The VAT paid at the customs by a manual entry, without a customs declaration.
        CustomsWithoutDeclaration = "vat.customs_without_declaration" => NoticeSpec {
            label: "ПДВ на митниці без митної декларації",
            kind: NoticeKind::Warning,
            condition: "ПДВ при ввезенні товарів відображено ручною операцією, без митної \
                        декларації: обсяг ввезених товарів у рядку 11.1 не заповнено",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 4 пп. 1"),
            fix: Fix::document_with(
                Cap::CustomsImport.code(),
                "Оформіть митну декларацію на підставі надходження імпортних товарів замість ручної операції",
            ),
        },
        /// The negative value of the period carried to the next one.
        NegativeValueCarried = "vat.negative_value_carried" => NoticeSpec {
            label: "Від'ємне значення переноситься на наступний період",
            kind: NoticeKind::Info,
            condition: "Рядок 21 декларації не нульовий",
            norm: NoticeNorm::law("ПКУ", "п. 200.4"),
            fix: Fix::Informational,
        },
        /// The amount of п. 200¹.3 ПКУ is estimated by the books: the one of the electronic cabinet
        /// is not entered.
        SeaAmountByBooks = "vat.sea_amount_by_books" => NoticeSpec {
            label: "Рядок 19.1: суму за п. 200¹.3 ПКУ взято з даних програми",
            kind: NoticeKind::Warning,
            condition: "У декларації є від'ємне значення, а суму за п. 200¹.3 ПКУ на момент подання \
                        не введено: програма взяла її за своїми даними",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 5 пп. 2, 3"),
            fix: Fix::method(
                "vat.declarationSettings.set",
                "Внесіть у «Налаштування декларації» суму з Електронного кабінету на день подання",
            ),
        },
        /// The same of a clarifying calculation.
        CorrectionSeaAmountByBooks = "vat.correction_sea_amount_by_books" => NoticeSpec {
            label: "Уточнюючий розрахунок: суму за п. 200¹.3 ПКУ взято з даних програми",
            kind: NoticeKind::Warning,
            condition: "В уточненій декларації є від'ємне значення, а суму за п. 200¹.3 ПКУ в \
                        уточнюючому розрахунку не введено: програма взяла її за своїми даними",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 5 пп. 2, 3"),
            fix: Fix::document(
                "vat.correction",
                "Внесіть в уточнюючий розрахунок суму з Електронного кабінету на день подання",
            ),
        },
        /// The requested budget refund exceeds the negative value within the amount of п. 200¹.3
        /// ПКУ.
        RefundAboveAvailable = "vat.refund_above_available" => NoticeSpec {
            label: "Бюджетне відшкодування більше за доступне",
            kind: NoticeKind::Error,
            condition: "Сума до бюджетного відшкодування (р. 20.2) більша за від'ємне значення в \
                        межах суми за п. 200¹.3 ПКУ за вирахуванням р. 20.1",
            norm: NoticeNorm::law("ПКУ", "п. 200.4"),
            fix: Fix::method(
                "vat.declarationSettings.set",
                "Зменште суму до бюджетного відшкодування в параметрах декларації",
            ),
        },
        /// A budget refund requested without a negative value.
        RefundWithoutNegative = "vat.refund_without_negative" => NoticeSpec {
            label: "Бюджетне відшкодування без від'ємного значення",
            kind: NoticeKind::Warning,
            condition: "У параметрах декларації заявлено бюджетне відшкодування, а від'ємного \
                        значення (р. 19) немає",
            norm: NoticeNorm::law("ПКУ", "п. 200.4"),
            fix: Fix::method(
                "vat.declarationSettings.set",
                "Приберіть суму до бюджетного відшкодування з параметрів декларації",
            ),
        },
        /// The rows of the negative value of the previous period not all found in the filed Д2.
        NegativeValueRowsIncomplete = "vat.negative_value_rows_incomplete" => NoticeSpec {
            label: "Розшифровку від'ємного значення знайдено не повністю",
            kind: NoticeKind::Info,
            condition: "Рядки таблиці 1 поданого додатка 2 попереднього періоду не покривають \
                        від'ємного значення, що переноситься",
            norm: NoticeNorm::law("Порядок № 21", "розд. V п. 5"),
            fix: Fix::Informational,
        },
        /// The report shows the lines of several reporting periods.
        SeveralReturnPeriods = "vat.several_return_periods" => NoticeSpec {
            label: "Розшифровка за кілька звітних періодів",
            kind: NoticeKind::Info,
            condition: "Інтервал розшифровки декларації охоплює більше одного звітного періоду",
            norm: NoticeNorm::law("ПКУ", "п. 202.1, 202.3"),
            fix: Fix::Informational,
        },

        // ── the plan of a clarifying calculation ────────────────────────────────────────────
        /// A plan for a period whose return is not filed.
        CorrectionReturnNotFiled = "vat.correction_return_not_filed" => NoticeSpec {
            label: "Декларацію за період не подано",
            kind: NoticeKind::Info,
            condition: "За період уточнюючого розрахунку немає поданої декларації з ПДВ",
            norm: NoticeNorm::law("ПКУ", "п. 50.1"),
            fix: Fix::Informational,
        },
        /// The error of a filed return found before the deadline: a «звітна нова» return.
        CorrectionByNewReturn = "vat.correction_by_new_return" => NoticeSpec {
            label: "Помилку виправляє звітна нова декларація",
            kind: NoticeKind::Info,
            condition: "Облік за поданий період відрізняється від поданої декларації, а \
                        граничний строк подання ще не минув",
            norm: NoticeNorm::law("ПКУ", "п. 50.1"),
            fix: Fix::Informational,
        },
        /// The change of line 21 changes lines 18 or 20.2 of the next periods.
        CorrectionChain = "vat.correction_chain" => NoticeSpec {
            label: "Потрібні уточнюючі розрахунки за наступні періоди",
            kind: NoticeKind::Warning,
            condition: "Уточнюючий розрахунок змінює рядок 21, а він впливає на рядок 18 або 20.2 \
                        наступних поданих періодів",
            norm: NoticeNorm::law("Порядок № 21", "розд. VI п. 6"),
            fix: Fix::document(
                "vat.correction",
                "Складіть уточнюючі розрахунки за наступні періоди",
            ),
        },
        /// The difference of line 21 goes to line 16.2 of the current return.
        CorrectionRouted = "vat.correction_routed" => NoticeSpec {
            label: "Різниця рядка 21 — у рядок 16.2 поточної декларації",
            kind: NoticeKind::Info,
            condition: "Різницю рядка 21 уточнюючого розрахунку включено до рядка 16.2 декларації \
                        за період його подання",
            norm: NoticeNorm::law("Порядок № 21", "розд. VI п. 5"),
            fix: Fix::Informational,
        },
        /// The interest forecast is not computed.
        CorrectionInterestNotComputed = "vat.correction_interest_not_computed" => NoticeSpec {
            label: "Прогноз пені не розраховано",
            kind: NoticeKind::Info,
            condition: "Дата уточнюючого розрахунку раніша за 01.01.2017 або на день у періоді \
                        нарахування пені не задано облікову ставку НБУ",
            norm: NoticeNorm::law("ПКУ", "пп. 129.1.3, п. 129.4"),
            fix: Fix::Informational,
        },
    }
}
