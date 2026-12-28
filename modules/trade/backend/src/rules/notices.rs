//! The notice catalog of the `trade` module (the frame is `module_sdk_ledger::notice`): the
//! warnings of the trade documents, of the closing step `trade.settlements_check` and of the
//! package of form № 9-ЗЕЗ.

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

/// Why the program warns about the rate of a currency.
const NO_RATE: &str = "Без курсу НБУ на дату документа немає гривневих сум: документ не \
                       проведеться, доки курс не задано";
/// Set the NBU rate of the date.
const SET_RATE: Fix = Fix::method(
    "rates.set",
    "Задайте курс НБУ на дату документа в розділі «Банк і каса» → «Курси валют»",
);

module_sdk_ledger::notices! {
    /// The notices of the module `trade`.
    pub enum TradeNotice {
        // ── the closing ──────────────────────────────────────────────────────────────────────
        /// `trade.settlements_check`: a trade document of the month left as a draft.
        UnpostedDocument = "trade.unposted_document" => NoticeSpec {
            label: "Торговий документ не проведено",
            kind: NoticeKind::Warning,
            condition: "Реалізація, повернення від покупця, коригування реалізації, надходження, \
                        повернення постачальнику чи взаємозалік місяця збережено як чернетку і \
                        не позначено на вилучення",
            norm: NoticeNorm::Program {
                reason: "Суми чернетки не потрапили в облік і розрахунки: місяць закриється без \
                         них",
            },
            fix: Fix::method(
                "doc.post",
                "Відкрийте документ і проведіть його або позначте на вилучення",
            ),
        },
        /// The act of reconciliation with a counterparty that also has a balance on 374, 375, 377 or
        /// 685.
        ActOutsideBalance = "trade.act_outside_balance" => NoticeSpec {
            label: "Акт звірки не показує інших розрахунків",
            kind: NoticeKind::Warning,
            condition: "На кінець періоду акта звірки з контрагентом (і договором акта) є сальдо \
                        на рахунках 374, 375, 377 чи 685, яких акт не показує",
            norm: NoticeNorm::law(
                "Закон № 996-XIV",
                "ст. 9 ч. 3: дані аналітичних рахунків тотожні синтетичним",
            ),
            fix: Fix::report(
                "account_card",
                "Перевірте сальдо цих рахунків із контрагентом у «Картці рахунку» й додайте їх до звірки",
            ),
        },
        /// `trade.settlements_check`: on one side of a counterparty an advance under one contract
        /// and a debt under another.
        AdvanceAndDebt = "trade.advance_and_debt" => NoticeSpec {
            label: "Аванс за одним договором і борг за іншим",
            kind: NoticeKind::Info,
            condition: "На кінець місяця з одного боку розрахунків з контрагентом є аванс за \
                        одним договором і борг за іншим",
            norm: NoticeNorm::Program {
                reason: "Розрахунки ведуться за договорами: аванс одного договору не \
                         зараховується в борг іншого, тож сальдо контрагента може бути \
                         розгорнутим",
            },
            fix: Fix::report(
                "trade.reconciliation_act",
                "Перевірте договори в документах оплати й відвантаження або перенесіть аванс ручною операцією",
            ),
        },
        /// `trade.settlements_check`: the limit term for the settlements of an export or of an
        /// import advance has run out by the end of the month (Закон № 2473-VIII ст. 13 ч. 5,
        /// Постанова НБУ № 18 п. 14-2).
        FxSettlementTerm = "trade.fx_settlement_term" => NoticeSpec {
            label: "Сплив граничний строк розрахунків за ЗЕД",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця за експортом не надійшли кошти або за авансом за імпорт \
                        не поставлено товар, а граничний строк розрахунків уже сплив",
            norm: NoticeNorm::law("Постанова НБУ № 18", "п. 14-2"),
            fix: Fix::report(
                "trade.fx_settlement_terms",
                "Перевірте надходження коштів (поставку товару) або висновок про продовження строку; звіт «Контроль граничних строків розрахунків ЗЕД» показує всі операції",
            ),
        },
        /// An import advance under a contract with a nonresident supplier whose card has no value of
        /// «Імпорт: аванс під граничним строком» (written before the program derived it): its term
        /// is not watched (Закон № 2473-VIII ст. 13 ч. 3).
        FxImportUnmarked = "trade.fx_import_unmarked" => NoticeSpec {
            label: "Аванс за імпорт поза контролем граничних строків",
            kind: NoticeKind::Warning,
            condition: "Нерезиденту сплачено аванс, на який діє граничний строк розрахунків, а в \
                        картці договору не вирішено, чи контролювати його",
            norm: NoticeNorm::law("Постанова НБУ № 18", "п. 14-2"),
            fix: Fix::catalog(
                "contract",
                "Відкрийте договір і поставте позначку «Імпорт: аванс під граничним строком»; якщо операція — виняток п. 1 Постанови НБУ № 67, поставте й зніміть позначку, щоб програма не нагадувала",
            ),
        },
        /// `trade.settlements_check`: an advance of a buyer in a foreign currency has not moved
        /// since before the month.
        FxOverpaymentIdle = "trade.fx_overpayment_idle" => NoticeSpec {
            label: "Валютна переплата покупця без руху",
            kind: NoticeKind::Warning,
            condition: "На кінець місяця покупець має переплату за договором в іноземній валюті, \
                        а останній рух у валюті за цим договором був до початку місяця",
            norm: NoticeNorm::Reading,
            fix: Fix::document(
                "trade.refund_demand",
                "Якщо покупець вимагає повернути переплату або сторони так домовилися, оформіть «Вимогу про повернення переплати» датою цього документа; якщо переплату зарахують у наступну поставку, нічого робити не треба",
            ),
        },

        /// The posting of a return of paid goods by a contract in a foreign currency: the money of
        /// the buyer is an advance until the parties decide to refund it.
        ReturnOverpaymentIsAdvance = "trade.return_overpayment_is_advance" => NoticeSpec {
            label: "Валютна переплата після повернення товару — аванс на 681",
            kind: NoticeKind::Info,
            condition: "Проведено повернення оплаченого товару за договором в іноземній валюті, а \
                        позначки «Оплату повернутого товару зараховано в аванс» немає",
            norm: NoticeNorm::law("НП(С)БО 21", "п. 4, 6, 7"),
            fix: Fix::document(
                "trade.refund_demand",
                "Якщо гроші повертатимуть, оформіть «Вимогу про повернення переплати» датою вимоги покупця чи домовленості сторін; якщо переплату зарахують у наступну поставку, нічого робити не треба",
            ),
        },

        // ── № 9-ЗЕЗ ──────────────────────────────────────────────────────────────────────────
        /// № 9-ЗЕЗ for a quarter with no export or import of services: it is filed with the mark
        /// «відсутність даних» (ZERO_ZVIT).
        Stat9zezZeroReport = "trade.stat_9zez_zero_report" => NoticeSpec {
            label: "№ 9-ЗЕЗ без даних",
            kind: NoticeKind::Info,
            condition: "За квартал немає операцій з експорту чи імпорту послуг, тож файл № 9-ЗЕЗ \
                        має позначку «відсутність даних»",
            norm: NoticeNorm::law("Наказ Держстату № 132", "бланк № 9-ЗЕЗ"),
            fix: Fix::Informational,
        },
        /// № 9-ЗЕЗ: a row of the quarter with a sum of zero or less is not filed.
        Stat9zezRowNotPositive = "trade.stat_9zez_row_not_positive" => NoticeSpec {
            label: "Рядок № 9-ЗЕЗ з сумою не більше нуля не подається",
            kind: NoticeKind::Warning,
            condition: "Сума операцій кварталу за ключем рядка № 9-ЗЕЗ (код КЗЕП, країна, \
                        валюта) не більша за нуль",
            norm: NoticeNorm::Reading,
            fix: Fix::report(
                "trade.stat_9zez",
                "Перевірте коригування кварталу за звітом «№ 9-ЗЕЗ»: від'ємних рядків бланк не має",
            ),
        },
        /// № 9-ЗЕЗ with travel: chekchek does not count the people for the travel tables.
        Stat9zezTravelPersons = "trade.stat_9zez_travel_persons" => NoticeSpec {
            label: "Кількість осіб подорожей № 9-ЗЕЗ не пораховано",
            kind: NoticeKind::Warning,
            condition: "У кварталі є експорт чи імпорт послуг, пов'язаних з подорожами",
            norm: NoticeNorm::law("Наказ Держстату № 132", "бланк № 9-ЗЕЗ, розд. 3, 4"),
            fix: Fix::report(
                "trade.stat_9zez",
                "Заповніть кількість осіб у таблицях подорожей у програмі подання звіту",
            ),
        },

        /// The report «№ 9-ЗЕЗ» has rows: explains how to copy them by hand into the respondent's
        /// cabinet.
        Stat9zezManualTransfer = "trade.stat_9zez_manual_transfer" => NoticeSpec {
            label: "Як перенести рядки № 9-ЗЕЗ у «Кабінет респондента»",
            kind: NoticeKind::Info,
            condition: "Звіт «№ 9-ЗЕЗ» за квартал має рядки експорту чи імпорту послуг",
            norm: NoticeNorm::law("Наказ Держстату № 132", "бланк № 9-ЗЕЗ"),
            fix: Fix::Informational,
        },
        /// № 9-ЗЕЗ: a service of the quarter has no code by КЗЕП: its row has no columns А, Б.
        Stat9zezKzepMissing = "trade.stat_9zez_kzep_missing" => NoticeSpec {
            label: "Послуга № 9-ЗЕЗ без коду КЗЕП",
            kind: NoticeKind::Warning,
            condition: "У кварталі є експорт чи імпорт послуги, у картці номенклатури якої не \
                        заповнено код послуги за КЗЕП",
            norm: NoticeNorm::law("Наказ Держстату № 132", "бланк № 9-ЗЕЗ, гр. А, Б"),
            fix: Fix::field(
                "item",
                "kzep",
                "Заповніть «Код послуги за КЗЕП» у картці номенклатури",
            ),
        },
        /// № 9-ЗЕЗ: «Додаткові витрати на придбання» of a nonresident names no service, so its row has
        /// no columns А, Б.
        Stat9zezServiceMissing = "trade.stat_9zez_service_missing" => NoticeSpec {
            label: "Додаткові витрати нерезидента без послуги для № 9-ЗЕЗ",
            kind: NoticeKind::Warning,
            condition: "У кварталі є «Додаткові витрати на придбання» від нерезидента, у яких не \
                        вибрано послуги",
            norm: NoticeNorm::law("Наказ Держстату № 132", "бланк № 9-ЗЕЗ, гр. А, Б"),
            fix: Fix::document(
                "trade.additional_costs",
                "Виберіть у полі «Послуга» номенклатуру виду «Послуга» з кодом КЗЕП",
            ),
        },
        /// № 9-ЗЕЗ: an operation with a nonresident of the quarter is in a document that the form
        /// is not built from (a manual operation, a payment by card, an advance report abroad).
        Stat9zezOutsideOperation = "trade.stat_9zez_outside_operation" => NoticeSpec {
            label: "Операція з нерезидентом поза рядками № 9-ЗЕЗ",
            kind: NoticeKind::Warning,
            condition: "У кварталі витрати, вартість запасів без кількості чи дохід від послуг з \
                        нерезидентом проведено не реалізацією, коригуванням реалізації, \
                        надходженням чи додатковими витратами, або є авансовий звіт відрядження за кордон",
            norm: NoticeNorm::law(
                "Роз'яснення Держстату щодо показників форми № 9-ЗЕЗ від 09.06.2025",
                "розд. I п. 3, розд. II п. 1",
            ),
            fix: Fix::document(
                "manual_operation",
                "Якщо операцію проведено ручною операцією, проведіть її реалізацією чи надходженням послуг або допишіть у форму вручну",
            ),
        },
        /// Control of settlement terms: the books reach back before 07.02.2019, when the terms of
        /// Закон № 185/94-ВР applied; chekchek does not control those terms.
        FxTermsBefore2019 = "trade.fx_terms_before_2019" => NoticeSpec {
            label: "Строки розрахунків до 07.02.2019 не контролюються",
            kind: NoticeKind::Info,
            condition: "Початок обліку організації (або дата звіту, якщо вона раніша) — до \
                        07.02.2019, коли діяли строки Закону № 185/94-ВР",
            norm: NoticeNorm::law(
                "Закон від 23.09.1994 № 185/94-ВР «Про порядок здійснення розрахунків в іноземній валюті»",
                "ст. 1",
            ),
            fix: Fix::Informational,
        },
        /// The report on the terms leaves out the operations below the minor amount.
        FxMinorOperations = "trade.fx_minor_operations" => NoticeSpec {
            label: "Незначні операції ЗЕД поза граничним строком",
            kind: NoticeKind::Info,
            condition: "Є неоплачений експорт або аванс за імпорт, менший за 400 000 грн на свою дату \
                        чи з меншим залишком після оплати або поставки",
            norm: NoticeNorm::law("Постанова НБУ № 18", "п. 14-3 пп. 1"),
            fix: Fix::Informational,
        },

        // ── the profit from sales ────────────────────────────────────────────────────────────
        /// «Валовий прибуток за номенклатурою» of one buyer: a cost of the period that no sale
        /// carries (a delivery billed after the sale, a change of the purchase price, the closing).
        GrossProfitCostWithoutBuyer = "trade.gross_profit_cost_without_buyer" => NoticeSpec {
            label: "Собівартість, яка не належить жодному покупцеві",
            kind: NoticeKind::Info,
            condition: "Звіт «Валовий прибуток за номенклатурою» сформовано з відбором за \
                        контрагентом, а в періоді на рахунки 90 чи 943 записали суми документи без \
                        продажу: додаткові витрати на придбання, коригування надходження, закриття \
                        місяця",
            norm: NoticeNorm::law("Закон № 996-XIV", "ст. 9 ч. 3"),
            fix: Fix::report(
                "trade.sales_gross_profit",
                "Повну собівартість показує звіт без відбору за контрагентом",
            ),
        },

        // ── the VAT of the purchases ─────────────────────────────────────────────────────────
        /// A VAT payer's purchase from a nonresident: the document has no VAT, and the tax credit
        /// comes from the customs declaration; services are taxed by the recipient.
        NonresidentSupplierNoVat = "trade.nonresident_supplier_no_vat" => NoticeSpec {
            label: "Нерезидент: ПДВ у документі не виділяється",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ на дату документа, а постачальник — нерезидент",
            norm: NoticeNorm::law("ПКУ", "пп. «в» п. 185.1, п. 187.8, 201.12, 208.2, ст. 206"),
            fix: Fix::document(
                "trade.customs_declaration",
                "Для товарів створіть «Митна декларація (імпорт)» на підставі документа; на послуги нерезидента з місцем постачання в Україні — податкова накладна типу 14",
            ),
        },
        /// A purchase of a VAT payer from a resident non-payer under a contract with VAT: no tax
        /// credit without a registered tax invoice of a VAT payer (п. 198.6 ПКУ).
        NonPayerSupplierVatContract = "trade.non_payer_supplier_vat_contract" => NoticeSpec {
            label: "Постачальник не є платником ПДВ, а договір — з ПДВ",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ на дату документа, постачальник-резидент за \
                        карткою не є платником ПДВ, а договір передбачає ціни з ПДВ",
            norm: NoticeNorm::law("ПКУ", "п. 198.6"),
            fix: Fix::catalog(
                "counterparty",
                "Якщо постачальник зареєстрований платником ПДВ, позначте це в його картці",
            ),
        },
        /// Additional costs of a purchase from a VAT payer with no VAT rate: the debt and the tax
        /// credit would be booked without VAT.
        AdditionalCostsNoVatRate = "trade.additional_costs_no_vat_rate" => NoticeSpec {
            label: "Не вказано ставки ПДВ додаткових витрат",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, постачальник послуги на дату документа теж, а \
                        ставки ПДВ у «Додаткових витратах на придбання» не вказано",
            norm: NoticeNorm::law("ПКУ", "п. 193.1, 198.2, 198.6"),
            fix: Fix::document(
                "trade.additional_costs",
                "Вкажіть ставку ПДВ з податкової накладної постачальника; для звільненої від ПДВ послуги — «Без ПДВ (звільнено)»",
            ),
        },
        /// Forwarding services of a nonresident: the base of the recipient's VAT is the whole amount
        /// unless the invoice names the carriage apart.
        AdditionalCostsForwardingBase = "trade.additional_costs_forwarding_base" => NoticeSpec {
            label: "База ПДВ отримувача експедиторських послуг — уся сума",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, послуга в «Додаткових витратах на придбання» — \
                        транспортно-експедиторська від нерезидента, місце постачання — Україна",
            norm: NoticeNorm::law("ПКУ", "пп. «ж» п. 186.3, п. 186.4, 190.2, 208.2"),
            fix: Fix::document(
                "trade.additional_costs",
                "Якщо рахунок окремо називає перевезення й є документи перевізника, введіть перевезення окремим документом, а тут залиште винагороду експедитора",
            ),
        },
        /// A nonresident's carriage over the territory of Ukraine: the recipient charges VAT by the
        /// reading of the tax authority.
        AdditionalCostsDomesticCarriage = "trade.additional_costs_domestic_carriage" => NoticeSpec {
            label: "Перевезення нерезидентом територією України: місце постачання",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, послуга в «Додаткових витратах на придбання» — \
                        перевезення територією України від нерезидента, місце постачання — Україна",
            norm: NoticeNorm::law("ПКУ", "пп. «в» пп. 186.2.1, п. 186.4, 208.2"),
            fix: Fix::document(
                "trade.additional_costs",
                "Перевірте місце постачання: якщо ви вважаєте ним місце реєстрації перевізника, поставте позначку «Місце постачання послуг — за межами України»",
            ),
        },
        /// The same purchase under the recipient VAT option: the calculation of the liabilities and
        /// its deadlines (п. 208.4 ПКУ).
        RecipientVatCalculationDue = "trade.recipient_vat_calculation_due" => NoticeSpec {
            label: "Розрахунок ПДВ отримувача послуг нерезидента",
            kind: NoticeKind::Info,
            condition: "Організація без ПДВ купує послуги нерезидента з місцем постачання в \
                        Україні, і документ нараховує ПДВ отримувача: юридична особа на загальній \
                        системі — завжди, платник єдиного податку груп 1–3 — за обліковою політикою",
            norm: NoticeNorm::law("ПКУ", "п. 208.2, 208.4"),
            fix: Fix::Informational,
        },
        /// The recipient's VAT that a purchase of a nonresident's services does not charge.
        RecipientVatNotCharged = "trade.recipient_vat_not_charged" => NoticeSpec {
            label: "ПДВ отримувача послуг нерезидента не нараховано",
            kind: NoticeKind::Warning,
            condition: "Неплатник ПДВ на загальній системі купує послуги нерезидента \
                        з місцем постачання в Україні, а програма ПДВ не \
                        нараховує: покупець — підприємець, або місяць закрито чи подано до оновлення",
            norm: NoticeNorm::law("ПКУ", "п. 208.1, 208.2, 208.4"),
            fix: Fix::document(
                "manual_operation",
                "Проведіть ПДВ ручною операцією (Дт рахунка послуг Кт 641) і подайте розрахунок податкових зобов'язань за місяць послуг",
            ),
        },
        /// The price mode of a document differs from the one its contract has now.
        ContractVatModeChanged = "trade.contract_vat_mode_changed" => NoticeSpec {
            label: "Режим цін документа і договору різний",
            kind: NoticeKind::Warning,
            condition: "Документ записано з режимом цін, який тоді мав договір, а в договорі \
                        тепер інший режим цін",
            norm: NoticeNorm::Program {
                reason: "Документ буде проведено за власним режимом цін, а не за поточними \
                         умовами договору: екран не має показувати одне, а проводити інше",
            },
            fix: Fix::catalog(
                "contract",
                "Якщо умови договору змінилися й для цього документа, змініть поле «Ціни» документа",
            ),
        },
        /// A document in the foreign currency of its contract with no NBU rate on its date: posting
        /// will be rejected with the same text.
        CurrencyRateMissing = "trade.currency_rate_missing" => NoticeSpec {
            label: "Немає курсу НБУ на дату документа",
            kind: NoticeKind::Warning,
            condition: "Документ в іноземній валюті договору, а курсу НБУ цієї валюти на дату \
                        документа немає",
            norm: NoticeNorm::Program { reason: NO_RATE },
            fix: SET_RATE,
        },
        /// A posted import receipt with goods while no posted customs declaration is based on it.
        CustomsDeclarationMissing = "trade.customs_declaration_missing" => NoticeSpec {
            label: "Митну декларацію на імпорт не створено",
            kind: NoticeKind::Warning,
            condition: "Проведене надходження імпорту з товарами, а проведеної митної декларації \
                        на його підставі немає",
            norm: NoticeNorm::law("ПКУ", "пп. «в» п. 185.1, п. 187.8, 198.2, 201.12, ст. 206"),
            fix: Fix::document(
                "trade.customs_declaration",
                "Створіть «Митна декларація (імпорт)» на підставі цього надходження",
            ),
        },
        /// A VAT payer's purchase (or return) of a nonresident's services with the place of supply
        /// in Ukraine: the «На підставі» menu of the VAT module answers whether to draw up a tax
        /// invoice of type 14 on it.
        ReverseChargeInvoice = "trade.reverse_charge_invoice" => NoticeSpec {
            label: "Податкова накладна типу 14 на послуги нерезидента",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, документ має послуги нерезидента з місцем \
                        постачання в Україні",
            norm: NoticeNorm::law("ПКУ", "п. 208.2"),
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::TaxInvoice(module_sdk_ledger::settlements::Side::Customer).code(),
                "Складіть податкову накладну типу 14 на підставі документа, якщо її ще не складено на першу подію",
            ),
        },

        // ── the returns ──────────────────────────────────────────────────────────────────────
        /// A sales return at a price that matches none of the item's prices in the sale (п. 192.1
        /// ПКУ: a return reverses the supply at its price).
        CustomerReturnPriceDiffers = "trade.customer_return_price_differs" => NoticeSpec {
            label: "Ціна повернення від покупця відрізняється від ціни реалізації",
            kind: NoticeKind::Warning,
            condition: "Ціна рядка повернення від покупця не дорівнює жодній ціні цього товару в \
                        проведеній реалізації-підставі (з урахуванням її коригувань)",
            norm: NoticeNorm::law("ПКУ", "п. 192.1"),
            fix: Fix::field(
                "trade.customer_return",
                "goods.price",
                "Поверніть товар за ціною реалізації; зміну ціни за домовленістю сторін оформіть «Коригуванням реалізації»",
            ),
        },
        /// A return to the supplier at a price that matches none of the item's prices in the
        /// receipt.
        SupplierReturnPriceDiffers = "trade.supplier_return_price_differs" => NoticeSpec {
            label: "Ціна повернення постачальнику відрізняється від ціни надходження",
            kind: NoticeKind::Warning,
            condition: "Ціна рядка повернення постачальнику не дорівнює жодній ціні цього товару \
                        в проведеному надходженні-підставі",
            norm: NoticeNorm::law("ПКУ", "п. 192.1"),
            fix: Fix::field(
                "trade.supplier_return",
                "goods.price",
                "Поверніть товар за ціною надходження: розрахунок коригування має збігатися з податковою накладною",
            ),
        },
        /// A posted return to the supplier whose goods did not all come from the batch of its
        /// receipt: the rest was valued by the inventory method, and the difference went to 719 /
        /// 949.
        ReturnFromOtherBatch = "trade.return_from_other_batch" => NoticeSpec {
            label: "Повернення не з партії надходження",
            kind: NoticeKind::Info,
            condition: "Проведене повернення постачальнику списало частину товару не з партії \
                        свого надходження: партію вже продано або списано",
            norm: NoticeNorm::Program {
                reason: "Різницю між ціною повернення і собівартістю за методом оцінки запасів \
                         віднесено на 719 чи 949",
            },
            fix: Fix::Informational,
        },

        // ── the customs declaration ──────────────────────────────────────────────────────────
        /// A customs declaration from an import receipt without an NBU rate of its currency on its
        /// date (ст. 3¹ Митного кодексу, п. 39¹.1 ПКУ).
        CustomsRateMissing = "trade.customs_rate_missing" => NoticeSpec {
            label: "Немає курсу НБУ на дату митної декларації",
            kind: NoticeKind::Warning,
            condition: "Митна декларація за надходженням у валюті, а курсу НБУ цієї валюти на \
                        дату декларації немає",
            norm: NoticeNorm::law("ПКУ", "п. 39¹.1"),
            fix: SET_RATE,
        },
        /// A customs declaration valued at the last known rate older than the last working day
        /// before its date.
        CustomsRateStale = "trade.customs_rate_stale" => NoticeSpec {
            label: "Курс НБУ на дату митної декларації не завантажено",
            kind: NoticeKind::Warning,
            condition: "Останній відомий курс НБУ валюти митної декларації встановлено раніше за \
                        останній робочий день перед датою декларації",
            norm: NoticeNorm::Reading,
            fix: SET_RATE,
        },
        /// A customs declaration dated differently from its receipt, at a different NBU rate: the
        /// customs value is at the rate of the day of the declaration.
        CustomsRateDiffers = "trade.customs_rate_differs" => NoticeSpec {
            label: "Курс митної декларації відрізняється від курсу надходження",
            kind: NoticeKind::Warning,
            condition: "Дата митної декларації відрізняється від дати надходження, а курс НБУ \
                        валюти на ці дати різний",
            norm: NoticeNorm::law("ПКУ", "п. 39¹.1, 190.1"),
            fix: Fix::field(
                "trade.customs_declaration",
                "rate",
                "Перевірте дату декларації — зазвичай це дата митного оформлення, якою оприбутковано товар",
            ),
        },

        // ── «Коригування реалізації» ─────────────────────────────────────────────────────────
        /// A sales adjustment without the basis of the change (ст. 9 Закону № 996-XIV, п. 192.1
        /// ПКУ).
        AdjustmentBasisMissing = "trade.adjustment_basis_missing" => NoticeSpec {
            label: "Не вказано підставу зміни ціни",
            kind: NoticeKind::Warning,
            condition: "У коригуванні реалізації не заповнено підставу зміни ціни",
            norm: NoticeNorm::law("Закон № 996-XIV", "ст. 9"),
            fix: Fix::field(
                "trade.sales_adjustment",
                "basis",
                "Вкажіть підставу — додаткову угоду чи протокол погодження ціни",
            ),
        },
        /// A price decrease on a sale to a buyer who was not a VAT payer on the sale date: the
        /// liabilities are not decreased (п. 192.2 ПКУ).
        AdjustmentNonPayerNoDecrease = "trade.adjustment_non_payer_no_decrease" => NoticeSpec {
            label: "Зменшення ціни неплатнику не зменшує ПЗ",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, коригування зменшує ціну, а покупець не був \
                        платником ПДВ на дату реалізації",
            norm: NoticeNorm::law("ПКУ", "п. 192.2"),
            fix: Fix::document(
                "trade.customer_return",
                "Якщо товар повертають, оформіть «Повернення товарів від покупця»",
            ),
        },
        /// A price of goods lowered below their purchase price: the tax base of the supply may not
        /// be lower than the purchase price (п. 188.1 ПКУ).
        AdjustmentBelowPurchasePrice = "trade.adjustment_below_purchase_price" => NoticeSpec {
            label: "Ціна після коригування нижча за ціну придбання",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, вартість рядка товарів без ПДВ після \
                        коригування нижча за його собівартість у реалізації",
            norm: NoticeNorm::law("ПКУ", "п. 188.1"),
            fix: Fix::field(
                "trade.sales_adjustment",
                "goods.price",
                "Перевірте ціну: на різницю з ціною придбання програма нараховує податкові зобов'язання",
            ),
        },
        /// A manual decrease of the liabilities under the contract: the generator does not see it
        /// and issues its own adjustment for this document.
        AdjustmentManualTaxAdjustment = "trade.adjustment_manual_tax_adjustment" => NoticeSpec {
            label: "За договором є ручний розрахунок коригування",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, а за договором коригування реалізації після \
                        дати реалізації є проведений розрахунок коригування на зменшення без \
                        документа-підстави",
            norm: NoticeNorm::Program {
                reason: "Генератор податкових документів складе розрахунок коригування і за цим \
                         коригуванням реалізації: зменшення може задвоїтися",
            },
            fix: Fix::method(
                "doc.markDeleted",
                "Якщо ручний розрахунок коригування зменшує ту саму суму, позначте на вилучення новий",
            ),
        },
        /// An increase of the price takes a payment received before its day: the VAT of the payment
        /// falls after the buyer registers the decreasing adjustment.
        IncreaseAdvanceWaitsBuyer = "trade.increase_advance_waits_buyer" => NoticeSpec {
            label: "Зобов'язання за доплатою зменшиться після реєстрації РК покупцем",
            kind: NoticeKind::Warning,
            condition: "Збільшення ціни поставленого товару зараховує доплату з ПДВ, одержану \
                        після поставки, але раніше за дату збільшення",
            norm: NoticeNorm::law("ПКУ", "пп. 192.1.1"),
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::TaxInvoice(module_sdk_ledger::settlements::Side::Customer).code(),
                "Складіть обидва розрахунки коригування й надішліть покупцеві розрахунок на зменшення: зобов'язання зменшиться датою його реєстрації",
            ),
        },

        // ── the settlements by contract ──────────────────────────────────────────────────────
        /// The money of returned goods credited as an advance without an invoice (п. 187.1 «а», 192.1
        /// ПКУ).
        AdvanceCreditedWithoutInvoice = "trade.advance_credited_without_invoice" => NoticeSpec {
            label: "Аванс за повернутий товар зараховано без рахунку",
            kind: NoticeKind::Info,
            condition: "У поверненні товару, проданого чи придбаного за рахунком на оплату, \
                        зараховано оплату в аванс, а рахунку, за яким її зараховано, не вказано",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "trade.customer_return",
                "creditInvoice",
                "Якщо домовлено про заміну товару чи про оплату конкретного рахунку, вкажіть цей рахунок у полі «Зарахувати за рахунком»",
            ),
        },
        /// An advance moved between two contracts of one counterparty: the tax authority reads a
        /// refund and a new payment (п. 187.1 «а», 192.1 ПКУ).
        AdvanceMovedAsRefund = "trade.advance_moved_as_refund" => NoticeSpec {
            label: "Аванс на іншому договорі — повернення і нова оплата",
            kind: NoticeKind::Warning,
            condition: "«Коригування боргу» переносить аванс між договорами одного контрагента, \
                        а оплата за договором є першою подією з ПДВ",
            norm: NoticeNorm::Reading,
            fix: Fix::field(
                "trade.debt_adjustment",
                "amount",
                "Перевірте, чи складено розрахунок коригування до податкової накладної на аванс і нову податкову накладну за новим договором",
            ),
        },
        /// A debt written off while its limitation period runs (ЦКУ ст. 257; Інструкція № 291,
        /// 717: «після закінчення строку позовної давності»).
        WriteOffBeforeLimitation = "trade.write_off_before_limitation" => NoticeSpec {
            label: "Позовна давність списаного боргу ще не минула",
            kind: NoticeKind::Warning,
            condition: "Документ списує борг постачальникові, три роки за яким ще не минули з \
                        урахуванням підтверджених визнань боргу",
            norm: NoticeNorm::law("ЦКУ", "ст. 257"),
            fix: Fix::field(
                "trade.payable_write_off",
                "payables.amount",
                "Зменште суму до частини боргу, давність якої минула, або вкажіть у підставі, чим іще припинено борг",
            ),
        },
        /// An advance written off whose VAT is not on 643 (п. 187.1 «а» ПКУ: the liabilities arise
        /// with the money, with a tax invoice or without one).
        WrittenOffAdvanceWithoutVat = "trade.written_off_advance_without_vat" => NoticeSpec {
            label: "Списаний аванс — без ПДВ на рахунку 643",
            kind: NoticeKind::Warning,
            condition: "Документ списує одержаний аванс, оплата за договором є першою подією з ПДВ, а \
                        залишку «ПДВ авансу» на рахунку 643 за договором немає",
            norm: NoticeNorm::law("ПКУ", "пп. «а» п. 187.1"),
            fix: Fix::field(
                "trade.payable_write_off",
                "payables.amount",
                "Перевірте період, у якому одержано аванс: чи нараховано за ним податкові зобов'язання",
            ),
        },
        /// An acknowledgement of more than the debt in the books.
        AcknowledgedAboveDebt = "trade.acknowledged_above_debt" => NoticeSpec {
            label: "Визнано більше, ніж борг в обліку",
            kind: NoticeKind::Warning,
            condition: "Визнана сума більша за борг за договором на дату документа",
            norm: NoticeNorm::law("ЦКУ", "ст. 264"),
            fix: Fix::field(
                "trade.debt_acknowledgement",
                "amount",
                "Звірте розрахунки з контрагентом: визнання діє в межах боргу",
            ),
        },
        /// An acknowledgement after the limitation period ran out does not interrupt it.
        AcknowledgedAfterLimitation = "trade.acknowledged_after_limitation" => NoticeSpec {
            label: "Борг визнано після спливу позовної давності",
            kind: NoticeKind::Warning,
            condition: "Дата визнання пізніша за останній день позовної давності боргу чи його частини",
            norm: NoticeNorm::law("ЦКУ", "ст. 264"),
            fix: Fix::field(
                "trade.debt_acknowledgement",
                "acknowledgedOn",
                "Перевірте дату визнання: перервати можна лише давність, яка ще триває",
            ),
        },

        // ── the sale ─────────────────────────────────────────────────────────────────────────
        /// An export of goods of a VAT payer without the number of the customs declaration
        /// (пп. 195.1.1 ПКУ).
        ExportCustomsNumberMissing = "trade.export_customs_number_missing" => NoticeSpec {
            label: "Не вказано номер митної декларації експорту",
            kind: NoticeKind::Warning,
            condition: "Організація — платник ПДВ, реалізація на експорт з товарами, вивезеними з \
                        України, а номер митної декларації не заповнено",
            norm: NoticeNorm::law("ПКУ", "пп. 195.1.1"),
            fix: Fix::field(
                "trade.sales_invoice",
                "customsDeclarationNumber",
                "Вкажіть номер митної декларації — він потрапить у податкову накладну типу 07",
            ),
        },
        /// A service in a sale marked «Безоплатно»: no revenue, and liabilities on the minimum
        /// base.
        FreeService = "trade.free_service" => NoticeSpec {
            label: "Безоплатна послуга",
            kind: NoticeKind::Info,
            condition: "Організація — платник ПДВ, рядок послуги реалізації позначено «Безоплатно»",
            norm: NoticeNorm::law("ПКУ", "п. 188.1"),
            fix: Fix::Informational,
        },

        /// A service row under a contract of an operating lease with another account than the
        /// contract's.
        LeaseIncomeElsewhere = "trade.lease_income_elsewhere" => NoticeSpec {
            label: "Дохід за договором оренди не на рахунку договору",
            kind: NoticeKind::Warning,
            condition: "Реалізація за договором операційної оренди, де організація — орендодавець, а \
                        рахунок доходу в рядку послуги інший, ніж у договорі",
            norm: NoticeNorm::law("НП(С)БО 14 «Оренда»", "розд. III п. 8"),
            fix: Fix::field(
                "trade.sales_invoice",
                "services.revenueAccount",
                "Для орендної плати оберіть у рядку рахунок доходу договору",
            ),
        },

        /// A service row with a cost object and the income outside 70: the entry has no cost object.
        CostObjectNotPosted = "trade.cost_object_not_posted" => NoticeSpec {
            label: "Об'єкт витрат послуги не потрапить у проводку",
            kind: NoticeKind::Warning,
            condition: "У рядку послуги реалізації (або в шапці) указано об'єкт витрат, а рахунок \
                        доходу — не 703, а 713, 719 чи інший рахунок поза 70",
            norm: NoticeNorm::Program {
                reason: "Об'єкт витрат мають рахунки доходу від реалізації (70), а рахунки інших \
                         доходів його не мають: дохід за об'єктом видно лише в документі",
            },
            fix: Fix::field(
                "trade.sales_invoice",
                "services.revenueAccount",
                "Якщо це послуга основної діяльності, оберіть у рядку рахунок 703. Якщо дохід справді інший операційний, нічого робити не треба",
            ),
        },

        /// A resold service whose purchases have different prices, without the receipt named.
        ResoldServicePurchaseNotNamed = "trade.resold_service_purchase_not_named" => NoticeSpec {
            label: "Не вказано, яким актом придбано перевиставлену послугу",
            kind: NoticeKind::Warning,
            condition: "Послугу придбано за різними цінами, у рядку реалізації вона дешевша за \
                        одну з них, а «Акт придбання» не заповнено",
            norm: NoticeNorm::law("ПКУ", "п. 188.1"),
            fix: Fix::field(
                "trade.sales_invoice",
                "services.purchaseAct",
                "Вкажіть надходження, яким придбано перевиставлену послугу",
            ),
        },
        /// The sales name a receipt for more of a resold service than it holds.
        ResoldServiceActExceeded = "trade.resold_service_act_exceeded" => NoticeSpec {
            label: "За одним актом перевиставлено більше послуг, ніж ним придбано",
            kind: NoticeKind::Warning,
            condition: "Кількість послуги в рядках реалізацій з тим самим «Актом придбання» більша \
                        за її кількість у цьому надходженні",
            norm: NoticeNorm::law("ПКУ", "п. 188.1"),
            fix: Fix::field(
                "trade.sales_invoice",
                "services.purchaseAct",
                "Для кількості понад акт вкажіть надходження, яким її придбано",
            ),
        },

        // ── the other documents ──────────────────────────────────────────────────────────────
        /// A purchase adjustment of goods sold in an earlier year: the change goes to other income
        /// or expenses and may be an event after the balance date (НП(С)БО 6).
        PurchaseAdjustmentEarlierYear = "trade.purchase_adjustment_earlier_year" => NoticeSpec {
            label: "Зміна ціни товару, проданого в попередніх роках",
            kind: NoticeKind::Warning,
            condition: "Частину товару з надходження, ціну якого змінює коригування, продано в \
                        попередніх роках",
            norm: NoticeNorm::law("НП(С)БО 6", "п. 9"),
            fix: Fix::field(
                "trade.purchase_adjustment",
                "goods.amount",
                "Перевірте, чи не є зміна ціни подією після дати балансу",
            ),
        },
        /// A purchase adjustment of goods gone by an issue that is not a sale or an expense.
        PurchaseAdjustmentOtherIssue = "trade.purchase_adjustment_other_issue" => NoticeSpec {
            label: "Зміна ціни товару, що вибув не реалізацією",
            kind: NoticeKind::Warning,
            condition: "Частина товару з надходження, ціну якого змінює коригування, вибула не \
                        реалізацією й не на витрати: повернення постачальнику, передача на \
                        комісію чи в переробку",
            norm: NoticeNorm::Program {
                reason: "Зміну ціни такої частини віднесено на інші операційні доходи чи \
                         витрати, а не на рахунок того вибуття",
            },
            fix: Fix::document(
                "manual_operation",
                "За потреби перенесіть суму на рахунок того вибуття ручною операцією",
            ),
        },
        /// A share of a batch's additional costs for goods that left in an earlier year, or by an
        /// issue whose account cannot take it, goes to 949 (НП(С)БО 9 п. 9).
        AdditionalCostsUnfollowed = "trade.additional_costs_unfollowed" => NoticeSpec {
            label: "Частку додаткових витрат віднесено на інші витрати",
            kind: NoticeKind::Warning,
            condition: "Частина партії, на яку розподілено додаткові витрати, вибула в минулому \
                        році або так, що частку витрат не можна віднести на рахунок того вибуття",
            norm: NoticeNorm::law("НП(С)БО 9", "п. 9"),
            fix: Fix::document(
                "manual_operation",
                "За потреби перенесіть частку витрат з рахунку 949 ручною операцією",
            ),
        },
        /// A transport note row with no gross weight whose item has no unit mass.
        TransportUnitWeightMissing = "trade.transport_unit_weight_missing" => NoticeSpec {
            label: "Не зазначено масу одиниці товару",
            kind: NoticeKind::Warning,
            condition: "У рядку товарно-транспортної накладної маса брутто порожня, а в картці \
                        номенклатури немає маси одиниці",
            norm: NoticeNorm::Program {
                reason: "Масу брутто рядка рахує програма з маси одиниці товару; без неї масу \
                         треба ввести вручну",
            },
            fix: Fix::field(
                "trade.transport_note",
                "goods.grossWeightKg",
                "Введіть масу брутто в рядку або масу одиниці в картці номенклатури",
            ),
        },
        /// An assignment of the right to an advance where the debtor is a VAT payer: the tax
        /// invoice on the advance stays with the first buyer.
        AdvanceDebtorInvoiceStays = "trade.advance_debtor_invoice_stays" => NoticeSpec {
            label: "ПН на аванс лишається на первісного покупця",
            kind: NoticeKind::Info,
            condition: "Організація — платник ПДВ, документ відступлення переводить на нового \
                        покупця аванс, що його отримала організація",
            norm: NoticeNorm::Reading,
            fix: Fix::Informational,
        },
        /// The organization is the debtor of an assignment without the notice of the debtor (ЦКУ
        /// ст. 516 ч. 2).
        AssignmentNoticeMissing = "trade.assignment_notice_missing" => NoticeSpec {
            label: "Немає повідомлення про заміну кредитора",
            kind: NoticeKind::Warning,
            condition: "Організація — боржник у відступленні права вимоги, а номер і дату \
                        письмового повідомлення про заміну кредитора не заповнено",
            norm: NoticeNorm::law("ЦКУ", "ст. 516 ч. 2"),
            fix: Fix::field(
                "trade.claim_assignment",
                "notice",
                "Зазначте номер і дату повідомлення про заміну кредитора",
            ),
        },
        /// The assignor of the right to an advance whose VAT is not yet in the tax credit: it is
        /// not compensated.
        AdvanceAssignorCreditWaiting = "trade.advance_assignor_credit_waiting" => NoticeSpec {
            label: "ПДВ відступленого авансу без податкового кредиту",
            kind: NoticeKind::Warning,
            condition: "Організація відступає право на аванс, ПДВ якого ще не в податковому \
                        кредиті: зареєстрованої податкової накладної постачальника немає або \
                        вона покриває не все",
            norm: NoticeNorm::Reading,
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::TaxInvoice(module_sdk_ledger::settlements::Side::Supplier).code(),
                "Зареєструйте вхідну податкову накладну постачальника на аванс",
            ),
        },
        /// An offset with a nonresident that settles a debt for an export of goods: the currency
        /// supervision is not ended by the offset (п. 14-6 Постанови НБУ № 18).
        OffsetKeepsFxSupervision = "trade.offset_keeps_fx_supervision" => NoticeSpec {
            label: "Взаємозалік не завершує валютного нагляду",
            kind: NoticeKind::Warning,
            condition: "Взаємозалік з нерезидентом погашає борг за експортом товарів під валютним \
                        наглядом, з 06.09.2022",
            norm: NoticeNorm::law("Постанова НБУ № 18", "п. 14-6"),
            fix: Fix::report(
                "trade.fx_settlement_terms",
                "Стежте за граничним строком розрахунків за звітом «Контроль граничних строків розрахунків ЗЕД»",
            ),
        },
    }
}
