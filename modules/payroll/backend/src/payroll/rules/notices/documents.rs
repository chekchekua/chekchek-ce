//! The notices of the payroll documents (`payroll.*`): the warnings of their form and of their
//! posting (`DocChecks::notice`).

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

module_sdk_ledger::notices! {
    /// The notices of the payroll documents.
    pub enum PayrollDocNotice {
        /// The withholdings stored behind the rows of a separate accrual document.
        InterimTaxesStale = "payroll.interim_taxes_stale" => NoticeSpec {
            label: "ПДФО і військовий збір документа застаріли",
            kind: NoticeKind::Warning,
            condition: "Збережені ПДФО і військовий збір окремого документа нарахування не \
                        відповідають його рядкам за чинними ставками (змінився статус резидента \
                        Дія Сіті чи ставка після запису)",
            norm: NoticeNorm::Program {
                reason: "У проведенні такого документа програма відмовить тим самим текстом: утримання треба перерахувати",
            },
            fix: Fix::method("doc.recalculate", "Перерахуйте документ і запишіть його"),
        },
        /// The period of the pay by the average has no working day of the employee, so the sum is 0.
        AveragePaymentNoWorkingDays = "payroll.average_payment_no_working_days" => NoticeSpec {
            label: "У періоді оплати за середнім немає робочих днів",
            kind: NoticeKind::Warning,
            condition: "Усі дні періоду «Оплати за середнім заробітком» — вихідні за графіком \
                        працівника, тож сума документа 0,00",
            norm: NoticeNorm::law(
                "Порядок № 100",
                "Порядок № 100, п. 8 абз. 1 (робочі дні, які мають бути оплачені за середнім заробітком)",
            ),
            fix: Fix::field("payroll.average_payment", "startDate", "Перевірте дати періоду й графік роботи працівника"),
        },
        /// The pay by the average for the days of a trip next to piece-rate orders of the month
        /// that do not name the trip, or name it after the payroll that paid it.
        PieceWorkTripUnnamed = "payroll.piece_work_trip_unnamed" => NoticeSpec {
            label: "Наряди й середній заробіток за відрядження в одному місяці",
            kind: NoticeKind::Warning,
            condition: "Працівникові нараховано середній заробіток за дні відрядження і відрядну \
                        оплату за нарядами того самого місяця, у яких відрядження не вказано, або \
                        наряд відрядження проведено після розрахунку зарплати того місяця",
            norm: NoticeNorm::law(
                "КЗпП",
                "КЗпП, ч. 5 ст. 121 (оплата за виконану роботу — за умовами договору, не нижче середнього заробітку)",
            ),
            fix: Fix::document("payroll.piece_work_order", "Вкажіть у наряді відрядження працівника і заповніть зарплату знову"),
        },
        /// The percent of the revenue of the days worked, and no timesheet of the month.
        RevenueWithoutTimesheet = "payroll.revenue_without_timesheet" => NoticeSpec {
            label: "Відсоток від виручки без табеля",
            kind: NoticeKind::Warning,
            condition: "Працівник отримує відсоток від виручки магазину за дні, коли працював, а \
                        проведеного табеля за місяць немає: враховано виручку всіх днів, крім \
                        відсутностей",
            norm: NoticeNorm::law(
                "Закон № 108/95-ВР",
                "Закон № 108/95-ВР, ч. 2 ст. 30 (роботодавець веде достовірний облік виконаної роботи)",
            ),
            fix: Fix::document("hr.time_sheet", "Проведіть табель місяця і заповніть зарплату знову"),
        },
        /// The first half of a month without the percent of the revenue: no timesheet.
        FirstHalfWithoutRevenue = "payroll.first_half_without_revenue" => NoticeSpec {
            label: "Перша половина місяця без відсотка від виручки",
            kind: NoticeKind::Warning,
            condition: "Відсоток від виручки того самого дня належить кільком працівникам або \
                        ділиться між ними, а проведеного табеля немає: у нарахуванні за першу \
                        половину місяця цього відсотка немає",
            norm: NoticeNorm::law(
                "КЗпП",
                "КЗпП, ч. 3 ст. 115 (за першу половину місяця — не менше оплати за фактично відпрацьований час з розрахунку тарифної ставки, посадового окладу)",
            ),
            fix: Fix::document("hr.time_sheet", "Проведіть табель за 1–15 число і заповніть нарахування знову або залиште відсоток зарплаті за місяць"),
        },
        /// The pay by a rate of the card for a past month whose payroll is posted.
        PastPieceWorkNotAccrued = "payroll.past_piece_work_not_accrued" => NoticeSpec {
            label: "Оплату за показниками за минулий місяць не нараховано",
            kind: NoticeKind::Warning,
            condition: "За розцінкою картки належить оплата за минулий місяць, зарплату якого вже \
                        проведено: подорожній лист чи Z-звіт проведено до неї, тож роботу могли \
                        оплатити, або Z-звіт проведено пізніше, а без табеля невідомо, хто працював",
            norm: NoticeNorm::law(
                "КЗпП; Закон № 108/95-ВР",
                "КЗпП, ч. 1, 2 ст. 97 (розцінки встановлює підприємство); Закон № 108/95-ВР, ч. 2 ст. 30 (роботодавець веде достовірний облік виконаної роботи)",
            ),
            fix: Fix::document("payroll.accrual", "Якщо роботу не оплачено, додайте рядок нарахування з місяцем дії; якщо оплачено, змініть «Діє з» розцінки. Без табеля — проведіть табель і заповніть документ знову"),
        },
        /// A posted dismissal keeps the percent of the revenue it was posted with.
        DismissalRevenueKept = "payroll.dismissal_revenue_kept" => NoticeSpec {
            label: "Відсоток від виручки в проведеному звільненні не перераховано",
            kind: NoticeKind::Warning,
            condition: "Звільнення проведено з відсотком від виручки, а потім відсоток за ті самі дні \
                        отримав ще один працівник або за ці дні проведено Z-звіт; табеля за місяць \
                        немає, тож невідомо, хто працював",
            norm: NoticeNorm::law(
                "КЗпП; Закон № 108/95-ВР",
                "КЗпП, ч. 1 ст. 116 (усі суми виплачують у день звільнення); Закон № 108/95-ВР, ч. 2 ст. 30 (роботодавець веде достовірний облік виконаної роботи)",
            ),
            fix: Fix::document("hr.time_sheet", "Проведіть табель місяця звільнення і запишіть звільнення знову"),
        },
        /// A waybill without the number of trips paid as one trip.
        TripsNotStated = "payroll.trips_not_stated" => NoticeSpec {
            label: "Подорожні листи без кількості рейсів",
            kind: NoticeKind::Warning,
            condition: "Водій отримує оплату за рейс, а в проведеному подорожньому листі кількості \
                        рейсів не вказано: нараховано один рейс",
            norm: NoticeNorm::law(
                "Закон № 108/95-ВР",
                "Закон № 108/95-ВР, ч. 2 ст. 30 (роботодавець веде достовірний облік виконаної роботи)",
            ),
            fix: Fix::document("payroll.accrual", "Впишіть кількість рейсів у подорожні листи й заповніть зарплату знову"),
        },
        /// The payroll month and the document date disagree.
        AccrualMonthOtherDate = "payroll.accrual_month_other_date" => NoticeSpec {
            label: "Місяць нарахування не збігається з датою документа",
            kind: NoticeKind::Warning,
            condition: "Дата документа «Нарахування зарплати» не в місяці нарахування",
            norm: NoticeNorm::Program {
                reason: "«Заповнити» нараховує зарплату за місяць нарахування, а не за датою: записати документ можна лише з датою в цьому місяці",
            },
            fix: Fix::field("payroll.accrual", "period", "Перевірте «Місяць нарахування» або дату документа"),
        },
        /// A payroll of one-off sums only takes the month of the salary.
        OneOffTakesMonth = "payroll.one_off_takes_month" => NoticeSpec {
            label: "Разова сума займає «Нарахування зарплати» місяця",
            kind: NoticeKind::Warning,
            condition: "У «Нарахуванні зарплати» лише суми, внесені вручну (премія, винагорода), а \
                        на останній день місяця є працівники",
            norm: NoticeNorm::Program {
                reason: "За місяць в організації проводиться одне «Нарахування зарплати»: зарплату місяця після цього вносять у той самий документ",
            },
            fix: Fix::document("payroll.accrual", "Нарахуйте в цьому ж документі зарплату за місяць («Заповнити»)"),
        },
        /// The income of a nonresident is taxed at the rates of residents.
        NonresidentAsResident = "payroll.nonresident_taxed_as_resident" => NoticeSpec {
            label: "Дохід нерезидента оподатковано за ставками для резидентів",
            kind: NoticeKind::Warning,
            condition: "У картці фізичної особи на останній день місяця (для акта — на дату акта) \
                        діє податковий статус «Податковий нерезидент», а ставки міжнародного \
                        договору немає або довідка підтверджує інший рік",
            norm: NoticeNorm::law("ПКУ", "пп. 170.10.1, 170.10.3, п. 103.2, 103.4, 103.8, 103.10"),
            fix: Fix::catalog(
                "person",
                "Перевірте податковий статус і довідку в картці фізичної особи. Якщо діє міжнародний договір, внесіть його ставку для зарплати, рік довідки і статтю",
            ),
        },
        /// The wages of a nonresident are taxed at the rate of a treaty stated in his card.
        WageTreatyRate = "payroll.wage_treaty_rate" => NoticeSpec {
            label: "ПДФО із зарплати нерезидента — за міжнародним договором",
            kind: NoticeKind::Warning,
            condition: "У картці фізичної особи на останній день місяця діє статус «Податковий \
                        нерезидент» зі ставкою міжнародного договору для зарплати, а довідка \
                        підтверджує рік доходу або попередній",
            norm: NoticeNorm::law("ПКУ", "п. 103.1, 103.2, 103.4, 103.8"),
            fix: Fix::catalog(
                "person",
                "Перевірте в картці фізичної особи статтю договору та її умови і рік, який підтверджує довідка",
            ),
        },
        /// The services of a nonresident performer under a civil-law contract: the recipient charges
        /// VAT.
        NonresidentServicesVat = "payroll.nonresident_services_vat" => NoticeSpec {
            label: "ПДВ на послуги виконавця-нерезидента",
            kind: NoticeKind::Warning,
            condition: "Виконавець за договором ЦПХ на дату акта — податковий нерезидент, у договорі \
                        немає ознаки «Місце постачання послуг — за межами України». Гіг-контракту це \
                        не стосується",
            norm: NoticeNorm::law("ПКУ", "п. 180.2, 187.8, 208.2, 208.4, 208.7, пп. 14.1.122"),
            fix: Fix::document_with(
                module_sdk_ledger::caps::Cap::TaxInvoice(module_sdk_ledger::settlements::Side::Customer).code(),
                "Складіть податкову накладну типу 14 на підставі акта",
            ),
        },
        /// The indexation of an external combined job without the certificate of the main place.
        IndexationComboNoCertificate = "payroll.indexation_combo_no_certificate" => NoticeSpec {
            label: "Індексацію за сумісництвом не нараховано: немає довідки",
            kind: NoticeKind::Warning,
            condition: "Працівник — зовнішній сумісник, а в картці немає довідки з основного місця \
                        роботи про дохід, що підлягає індексації",
            norm: NoticeNorm::law("Порядок № 1078", "п. 7"),
            fix: Fix::catalog("employee", "Внесіть у картку працівника довідку з основного місця роботи"),
        },
        /// No base month: the budget law's month is used, although accounting in the program began
        /// later.
        IndexationAssumedBudgetBase = "payroll.indexation_assumed_budget_base" => NoticeSpec {
            label: "Базовий місяць індексації взято із закону про бюджет",
            kind: NoticeKind::Warning,
            condition: "Базового місяця індексації працівника не задано, взято місяць, установлений \
                        законом про бюджет, а облік у програмі почався пізніше за нього",
            norm: NoticeNorm::law("Порядок № 1078", "п. 5"),
            fix: Fix::field("employee", "indexationBaseMonth", "Задайте базовий місяць індексації в картці працівника"),
        },
        /// A new hire has no base month: the budget law's month is used.
        IndexationAssumedHireBase = "payroll.indexation_assumed_hire_base" => NoticeSpec {
            label: "Базовий місяць індексації новоприйнятого не задано",
            kind: NoticeKind::Warning,
            condition: "Базового місяця індексації новоприйнятого працівника не задано, взято \
                        місяць, установлений законом про бюджет",
            norm: NoticeNorm::law("Порядок № 1078", "п. 10-2"),
            fix: Fix::field("employee", "indexationBaseMonth", "Задайте базовий місяць — місяць останнього підвищення окладу за посадою — у картці працівника"),
        },
        /// A new hire's base month is the month of hiring, because the position is treated as new.
        IndexationNewPositionBase = "payroll.indexation_new_position_base" => NoticeSpec {
            label: "Базовий місяць індексації — місяць прийняття на нову посаду",
            kind: NoticeKind::Warning,
            condition: "Штатного розпису в програмі немає, а посаду новоприйнятого в базі раніше \
                        ніхто не обіймав: базовий місяць — місяць прийняття",
            norm: NoticeNorm::law("Порядок № 1078", "п. 10-2"),
            fix: Fix::catalog("position", "Зазначте в картці посади місяць установлення (підвищення) окладу або задайте базовий місяць у картці працівника"),
        },
        /// A storno of the vacation pay for days granted in advance leaves a debt.
        AdvanceVacationDebt = "payroll.advance_vacation_debt" => NoticeSpec {
            label: "Борг за оплату відпустки за дні, надані авансом",
            kind: NoticeKind::Warning,
            condition: "При звільненні сторно відпускних за дні, надані авансом, більше, ніж можна \
                        утримати з заробітної плати до виплати",
            norm: NoticeNorm::law("КЗпП", "ч. 1 ст. 128"),
            fix: Fix::document_with(module_sdk_ledger::caps::Cap::MoneyReceipt(module_sdk_ledger::cash::HolderKind::Cash).code(), "Решту боргу працівник повертає добровільно або її стягують у встановленому порядку"),
        },
        /// A storno of the vacation pay for days granted in advance makes the month negative.
        AdvanceVacationNegativeMonth = "payroll.advance_vacation_negative_month" => NoticeSpec {
            label: "Сторно оплати відпустки більше за дохід місяця звільнення",
            kind: NoticeKind::Warning,
            condition: "Сторно відпускних за дні, надані авансом, більше за нараховане в місяці \
                        звільнення: у 4ДФ дохід і податки місяця — нуль, решта — борг працівника",
            norm: NoticeNorm::Program {
                reason: "Податковий розрахунок (4ДФ) від'ємного доходу не передбачає: дохід зменшено до нуля, а борг програма сама не списує й не стягує",
            },
            fix: Fix::report("payroll.tax_report", "Перевірте 4ДФ місяця звільнення й борг працівника на рахунку 661"),
        },
        /// The pay for the first half of the month is more than the pay of the whole month.
        FirstHalfAboveMonth = "payroll.first_half_above_month" => NoticeSpec {
            label: "Перша половина місяця більша за зарплату місяця",
            kind: NoticeKind::Warning,
            condition: "За першу половину місяця нараховано більше, ніж працівник заробив за весь \
                        місяць: різниця після податків — його борг на дебеті рахунку 661",
            norm: NoticeNorm::law("КЗпП", "п. 1 ч. 2 ст. 127, ч. 1 ст. 128"),
            fix: Fix::document("payroll.deduction_order", "Видайте наказ про утримання не пізніше місяця з дня закінчення строку, встановленого для повернення авансу, або домовтеся з працівником про добровільне повернення"),
        },
        /// Employees without a salary worked in the first half of the month and have no row.
        FirstHalfNotAccrued = "payroll.first_half_not_accrued" => NoticeSpec {
            label: "За першу половину місяця нараховано не всім",
            kind: NoticeKind::Warning,
            condition: "Працівник без окладу працював з 1 до 15 число, а нарядів, подорожніх листів \
                        чи Z-звітів за ці дні не проведено і рядка в документі немає",
            norm: NoticeNorm::law("КЗпП", "ст. 115"),
            fix: Fix::document("payroll.piece_work_order", "Проведіть наряди, подорожні листи чи Z-звіти за 1–15 число й повторіть «Заповнити» або додайте рядок із сумою за відпрацьований час"),
        },
        /// State budget compensation for the Chornobyl vacation is recognized.
        ChornobylBudgetCompensation = "payroll.chornobyl_budget_compensation" => NoticeSpec {
            label: "Компенсація «чорнобильської» відпустки з бюджету",
            kind: NoticeKind::Warning,
            condition: "У місяці нараховано відпускні «чорнобильської» відпустки: компенсацію з \
                        державного бюджету визнано дебіторською заборгованістю ПФУ",
            norm: NoticeNorm::law("Закон № 796-XII", "ст. 63"),
            fix: Fix::document_with(module_sdk_ledger::caps::Cap::MoneyReceipt(module_sdk_ledger::cash::HolderKind::Bank).code(), "Відобразіть надходження компенсації від ПФУ (Дт 311 Кт 377)"),
        },
        /// The «стаж менше 6 місяців» flag disagrees with the tenure of the last 12 months.
        SickShortTenureMark = "payroll.sick_short_tenure_mark" => NoticeSpec {
            label: "Позначка «Страховий стаж менше 6 місяців» не відповідає стажу",
            kind: NoticeKind::Warning,
            condition: "Страховий стаж за останні 12 місяців у листку менше 6 місяців, а позначки \
                        немає, або не менше 6 місяців, а позначку поставлено",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 4 ст. 12"),
            fix: Fix::field("payroll.sick_leave", "shortTenure", "Поставте або зніміть позначку «Страховий стаж менше 6 місяців» за стажем з реєстру застрахованих осіб"),
        },
        /// The employer's first days of a sick leave fall after the dismissal.
        SickEmployerDaysAfterDismissal = "payroll.sick_employer_days_after_dismissal" => NoticeSpec {
            label: "Дні коштом роботодавця після звільнення",
            kind: NoticeKind::Warning,
            condition: "Частина перших днів непрацездатності, які оплачує роботодавець, припадає на \
                        дні після звільнення працівника",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 1 ст. 12"),
            fix: Fix::field("payroll.sick_leave", "employerDays", "Перевірте дні коштом роботодавця: програма оплачує їх роботодавцем, бо право на допомогу виникло в період роботи"),
        },
        /// A care flag is set for a cause it does not apply to.
        SickCareMarkOtherCause = "payroll.sick_care_mark_other_cause" => NoticeSpec {
            label: "Позначка листка не діє для цієї причини",
            kind: NoticeKind::Warning,
            condition: "Позначку «Дитина, постраждала внаслідок Чорнобильської катастрофи» чи «Дитина \
                        на стаціонарному лікуванні» поставлено не для догляду за хворою дитиною, \
                        а «Винятковий випадок догляду» — не для догляду за хворим членом сім'ї",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 3, 4 ст. 15"),
            fix: Fix::field("payroll.sick_leave", "cause", "Перевірте причину непрацездатності або зніміть позначку"),
        },
        /// The 75 days of a year of a seasonal or temporary work cut the benefit (until 2023).
        SickSeasonalYearLimit = "payroll.sick_seasonal_year_limit" => NoticeSpec {
            label: "Межа днів допомоги на сезонних і тимчасових роботах",
            kind: NoticeKind::Warning,
            condition: "Працівник на сезонних чи тимчасових роботах, і з іншими листками року дні \
                        непрацездатності перевищують межу днів допомоги за календарний рік \
                        (до 31.12.2022)",
            norm: NoticeNorm::law("Закон № 1105-XIV", "абз. 4 ч. 2 ст. 22 (ред. до 31.12.2022)"),
            fix: Fix::field("payroll.sick_leave", "endDate", "Перевірте дні листка понад межу: їх не оплачують"),
        },
        /// Care days beyond the legal limit are not paid.
        SickCareDaysLimit = "payroll.sick_care_days_limit" => NoticeSpec {
            label: "Дні догляду понад межу закону без оплати",
            kind: NoticeKind::Warning,
            condition: "Дні догляду за хворою дитиною чи членом сім'ї за весь період догляду з \
                        продовженнями більші за межу днів допомоги, установлену законом",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 3, 4 ст. 15"),
            fix: Fix::field("payroll.sick_leave", "childInpatient", "Якщо дитина на стаціонарному лікуванні разом з особою, що доглядає, — поставте позначку; інакше дні понад межу не оплачують"),
        },
        /// The leaves before a continuation are not in the program, and their average and paid days
        /// are not entered.
        SickPrimaryOutside = "payroll.sick_primary_outside" => NoticeSpec {
            label: "Первинного листка немає в програмі",
            kind: NoticeKind::Warning,
            condition: "Листок позначено як продовження, попереднього листка цього випадку в \
                        програмі немає, а середньоденну чи кількість уже оплачених днів не внесено",
            norm: NoticeNorm::law("Порядок № 1266", "п. 25"),
            fix: Fix::field("payroll.sick_leave", "caseAvgDaily", "Внесіть середньоденну й уже оплачені дні з первинного листка або проведіть попередній листок"),
        },
        /// The values of a primary leave outside the program are entered but not needed.
        SickPrimaryNotUsed = "payroll.sick_primary_not_used" => NoticeSpec {
            label: "Дані первинного листка не враховуються",
            kind: NoticeKind::Warning,
            condition: "Середньоденну за первинним листком чи вже оплачені дні внесено, а листок \
                        первинний або попередній листок випадку є в програмі",
            norm: NoticeNorm::Program {
                reason: "Продовження бере середньоденну й дні з попереднього листка, коли він є в програмі",
            },
            fix: Fix::field("payroll.sick_leave", "caseAvgDaily", "Приберіть внесені середньоденну й дні"),
        },
        /// The decision about a benefit is later than the law allows.
        BenefitAssignmentLate = "payroll.benefit_assignment_late" => NoticeSpec {
            label: "Рішення про призначення допомоги запізніло",
            kind: NoticeKind::Warning,
            condition: "Дата рішення пізніша за строк: 10 робочих днів (для вагітності та пологів — 3) \
                        з дня, коли листок вважається виданим",
            norm: NoticeNorm::law("Закон № 1105-XIV; наказ МОЗ № 1234", "ч. 1 ст. 24 Закону; розд. II п. 3, розд. III п. 1 Порядку"),
            fix: Fix::field("payroll.sick_leave", "commissionDate", "Звірте дату рішення з протоколом комісії (рішенням уповноваженого)"),
        },
        /// The benefit of a sick leave is accrued by the payroll of a month before its decision.
        BenefitAccruedBeforeDecision = "payroll.benefit_accrued_before_decision" => NoticeSpec {
            label: "Допомогу за листком непрацездатності нараховано раніше за місяць рішення про її призначення",
            kind: NoticeKind::Warning,
            condition: "Проведене «Нарахування зарплати» за місяць, раніший за місяць рішення про \
                        призначення допомоги, має рядки цього листка непрацездатності",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 3 ст. 22, п. 1 ч. 2 ст. 24"),
            fix: Fix::document(
                "payroll.accrual",
                "Якщо місяць відкритий і не поданий, розрахуйте ще раз його зарплату, потім зарплату місяця рішення; інакше звірте дату рішення",
            ),
        },
        /// The month cap of the benefit cut the sum at the expense of the Pension Fund because of
        /// the employer's days.
        SickMonthCapEmployerDays = "payroll.sick_month_cap_employer_days" => NoticeSpec {
            label: "Допомогу ПФУ зменшено місячною межею разом з днями роботодавця",
            kind: NoticeKind::Warning,
            condition: "Сума допомоги за календарний місяць з оплатою перших днів роботодавцем \
                        більша за максимальну базу ЄСВ, і допомогу коштом ПФУ зменшено",
            norm: NoticeNorm::Reading,
            fix: Fix::field("payroll.sick_leave", "pfuAmount", "Перевірте суму коштом ПФУ: межу місяця рахують разом з днями роботодавця"),
        },
        /// A percent of the sick pay below the full one that rests on the tenure alone.
        SickPercentByTenure = "payroll.sick_percent_by_tenure" => NoticeSpec {
            label: "Відсоток оплати листка непрацездатності — за страховим стажем",
            kind: NoticeKind::Info,
            condition: "У картці працівника відсотка немає, у лікарняному — менше 100 %, а категорії, \
                        якій закон дає 100 % незалежно від стажу, за даними бази не видно",
            norm: NoticeNorm::law("Закон № 1105-XIV", "п. 5 ч. 1 ст. 17"),
            fix: Fix::field("payroll.sick_leave", "percent", "Звірте стаж із реєстром застрахованих осіб; пільговій категорії вкажіть 100 %"),
        },
        /// A self-isolation paid at the percent of the norm though the quarantine has ended.
        SickIsolationWithoutQuarantine = "payroll.sick_isolation_without_quarantine" => NoticeSpec {
            label: "Самоізоляцію оплачено без карантину КМУ",
            kind: NoticeKind::Warning,
            condition: "Причина листка — самоізоляція, обсервація; карантину, встановленого Кабінетом \
                        Міністрів України, на перший день непрацездатності немає, а чинна редакція \
                        закону не ставить умови карантину: відсоток незалежно від стажу",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 2 ст. 17"),
            fix: Fix::field("payroll.sick_leave", "cause", "Перевірте причину непрацездатності в ЕЛН"),
        },
        /// A self-isolation without the quarantine of the Cabinet the law in force requires.
        SickIsolationTenurePercent = "payroll.sick_isolation_tenure_percent" => NoticeSpec {
            label: "Самоізоляція без карантину КМУ — відсоток за стажем",
            kind: NoticeKind::Warning,
            condition: "Причина листка — самоізоляція, обсервація; чинна редакція закону платить \
                        незалежно від стажу лише на період карантину Кабінету Міністрів України, а \
                        на перший день непрацездатності карантину немає",
            norm: NoticeNorm::law("Закон № 1105-XIV", "ч. 2 ст. 17"),
            fix: Fix::field("payroll.sick_leave", "cause", "Перевірте причину непрацездатності в ЕЛН"),
        },
        /// The damage recovery order is issued more than two weeks after the damage was found.
        DeductionDamageOrderLate = "payroll.deduction_damage_order_late" => NoticeSpec {
            label: "Строк розпорядження про покриття шкоди минув",
            kind: NoticeKind::Warning,
            condition: "Розпорядження про покриття шкоди (дата документа-підстави чи документа) \
                        пізніше двох тижнів з дня виявлення шкоди",
            norm: NoticeNorm::law("КЗпП", "ч. 2, 3 ст. 136"),
            fix: Fix::field("payroll.deduction_order", "basisDate", "Після строку шкоду стягують лише через суд або за згодою працівника, який покриває її добровільно"),
        },
        /// A damage recovery order without the date the employee was notified.
        DeductionDamageNoticeDateMissing = "payroll.deduction_damage_notice_date_missing" => NoticeSpec {
            label: "Немає дати повідомлення працівника про розпорядження",
            kind: NoticeKind::Warning,
            condition: "Утримання шкоди за розпорядженням роботодавця без дати повідомлення працівника",
            norm: NoticeNorm::law("КЗпП", "ч. 2 ст. 136"),
            fix: Fix::field("payroll.deduction_order", "notifiedOn", "Вкажіть дату повідомлення працівника: розпорядження виконують не раніше семи днів від неї"),
        },
        /// An alimony share above the maximum of a court order.
        DeductionAlimonyCourtOrderShare = "payroll.deduction_alimony_court_order_share" => NoticeSpec {
            label: "Частка аліментів більша за межу судового наказу",
            kind: NoticeKind::Warning,
            condition: "Аліменти частиною заробітку, і частка більша за найбільшу частку, яку \
                        встановлює судовий наказ на дату документа",
            norm: NoticeNorm::law("СК", "ч. 5 ст. 183"),
            fix: Fix::field("payroll.deduction_order", "share", "Перевірте виконавчий документ: більшу частку встановлює лише рішення суду"),
        },
        /// An alimony share or percentage above the limit on alimony deductions.
        DeductionAlimonyOverLimit = "payroll.deduction_alimony_over_limit" => NoticeSpec {
            label: "Частка аліментів перевищує межу утримань",
            kind: NoticeKind::Warning,
            condition: "Частка чи відсоток аліментів більші за межу утримань за аліментами на дату \
                        документа: програма утримує в межах",
            norm: NoticeNorm::law("Закон № 1404-VIII", "ч. 1, 3 ст. 70"),
            fix: Fix::field("payroll.deduction_order", "share", "Перевірте частку: програма утримуватиме в межах утримань за аліментами"),
        },
        /// A decimal share a few thousandths off a simple fraction.
        DeductionShareApproximation = "payroll.deduction_share_approximation" => NoticeSpec {
            label: "Частка — десяткове наближення звичайного дробу",
            kind: NoticeKind::Warning,
            condition: "Частку введено десятковим дробом, близьким до звичайного дробу без скінченного \
                        десяткового запису (0,3333 замість 1/3)",
            norm: NoticeNorm::law("СК", "ст. 183"),
            fix: Fix::field("payroll.deduction_order", "share", "Якщо в рішенні суду звичайний дріб — введіть його"),
        },
        /// A deduction for overpaid wages without the day of the overpayment.
        DeductionOverpaidDateMissing = "payroll.deduction_overpaid_date_missing" => NoticeSpec {
            label: "Немає дати виплати зайвої суми",
            kind: NoticeKind::Warning,
            condition: "Утримання зайво виплаченої заробітної плати без дати виплати зайвої суми",
            norm: NoticeNorm::law("КЗпП", "ч. 2 ст. 127"),
            fix: Fix::field("payroll.deduction_order", "debtDate", "Вкажіть дату виплати зайвої суми"),
        },
        /// The order of a deduction is later than a month from the day the debt arose.
        DeductionOrderLate = "payroll.deduction_order_late" => NoticeSpec {
            label: "Наказ про відрахування пізніше місячного строку",
            kind: NoticeKind::Warning,
            condition: "Наказ про відрахування (дата документа-підстави чи документа) пізніше одного \
                        місяця від дня виплати зайвої суми чи закінчення строку повернення боргу",
            norm: NoticeNorm::law("КЗпП", "п. 1 ч. 2 ст. 127"),
            fix: Fix::field("payroll.deduction_order", "basisDate", "Після строку борг утримують лише за згодою працівника або через суд"),
        },
        /// A payment for a month whose payroll tax return is already exported.
        PaymentAfterTaxReturnExport = "payroll.payment_after_tax_return_export" => NoticeSpec {
            label: "Виплата після вивантаження розрахунку 4ДФ",
            kind: NoticeKind::Warning,
            condition: "Виплату введено чи змінено після того, як податковий розрахунок за її місяць \
                        вивантажено",
            norm: NoticeNorm::law("ПКУ", "п. 50.1"),
            fix: Fix::report("payroll.tax_report", "Після проведення сформуйте «звітний новий» або «уточнюючий» розрахунок"),
        },
        /// After a payment, a dismissed employee is still owed money.
        PaymentDismissedUnpaid = "payroll.payment_dismissed_unpaid" => NoticeSpec {
            label: "Звільненому лишається невиплачена заробітна плата",
            kind: NoticeKind::Warning,
            condition: "Працівника звільнено в місяці виплати чи до її дати, а після виплати на \
                        рахунках 661, 663 за ним лишається борг організації",
            norm: NoticeNorm::law("КЗпП", "ст. 116"),
            fix: Fix::document("payroll.salary_payment", "Додайте належні суми до виплати або оформіть виплату за ті місяці"),
        },
        /// An advance of a civil-law fee before the act: the single contribution by the act.
        PaymentGphAdvanceEsv = "payroll.payment_gph_advance_esv" => NoticeSpec {
            label: "ЄСВ з авансу за цивільно-правовим договором — лише актом",
            kind: NoticeKind::Warning,
            condition: "Виплата виконавцю за цивільно-правовим договором до акта (аванс): ЄСВ \
                        нараховує акт, а ДПС вважає, що ЄСВ сплачують з кожною виплатою",
            norm: NoticeNorm::Reading,
            fix: Fix::document("payroll.gph_act", "Оформіть акт: ЄСВ з винагороди нараховує акт у своїй даті"),
        },
        /// A payment beyond the credit balance of the settlement account of the employee.
        PaymentOverBalance = "payroll.payment_over_balance" => NoticeSpec {
            label: "Виплата більша, ніж до виплати на рахунку",
            kind: NoticeKind::Warning,
            condition: "Виплата працівникові на рахунку розрахунків більша за кредитове сальдо \
                        рахунку за ним перед виплатою, і місяць виплати цього не пояснює",
            norm: NoticeNorm::Program {
                reason: "Переплата законна (аванс), але зазвичай це помилка: виплату могли вже провести раніше",
            },
            fix: Fix::field("payroll.salary_payment", "payments.amount", "Перевірте, чи не виплачено це раніше"),
        },
        /// A payment within what is due for its month, but more than the balance.
        PaymentBalanceShort = "payroll.payment_balance_short" => NoticeSpec {
            label: "Виплата за місяць більша за сальдо розрахунків",
            kind: NoticeKind::Warning,
            condition: "Виплата за місяць у межах нарахованого до виплати за місяць, але більша за \
                        кредитове сальдо розрахунків з працівником: є виплати без місяця, \
                        лікарняні, уже виплачені за попередній місяць, або борг працівника за \
                        інші місяці",
            norm: NoticeNorm::law("КЗпП", "ч. 1, п. 1 ч. 2 ст. 127, ч. 1 ст. 128"),
            fix: Fix::document("payroll.deduction_order", "Якщо виплату без місяця зроблено за цей місяць — зменште суму рядка; лікарняних, уже виплачених за попередній місяць, удруге не виплачуйте; борг за інші місяці утримують лише за наказом роботодавця («Утримання з працівника», вид «зайво виплачена зарплата»)"),
        },
        /// A payment «за місяць» beyond what is accrued to pay for the month.
        PaymentOverMonthAccrued = "payroll.payment_over_month_accrued" => NoticeSpec {
            label: "Виплата понад нараховане за місяць",
            kind: NoticeKind::Warning,
            condition: "Виплата «За місяць» з іншими проведеними виплатами того самого місяця більша \
                        за нараховане до виплати за місяць",
            norm: NoticeNorm::Program {
                reason: "Повторна виплата місяця — найчастіше помилка; переплату утримують чи повертають за ст. 127 КЗпП",
            },
            fix: Fix::field("payroll.salary_payment", "payments.amount", "Перевірте, чи не виплачено цей місяць раніше"),
        },
        /// The advances a posted act takes changed after the act was written.
        GphActAdvanceChanged = "payroll.gph_act_advance_changed" => NoticeSpec {
            label: "Аванси виконавцю змінилися після запису акта",
            kind: NoticeKind::Warning,
            condition: "Зарахування авансів виконавцю за обліком відрізняється від сум авансу, ПДФО \
                        і військового збору, записаних у проведеному акті",
            norm: NoticeNorm::Program {
                reason: "Проводки зарахування вже перераховано, а поля акта — ні: друк і форма акта показують старі суми",
            },
            fix: Fix::method("doc.save", "Запишіть акт, щоб оновити суми зарахування авансу"),
        },
        /// The idle time of a timesheet posted after the payroll of its month: no decision yet.
        LateIdleOverpayment = "payroll.late_idle_overpayment" => NoticeSpec {
            label: "Простій внесено після розрахунку зарплати: немає рішення про переплату",
            kind: NoticeKind::Warning,
            condition: "Табель минулого місяця з днями простою (код П) проведено після розрахунку \
                        зарплати за цей місяць, оклад за ці дні більший за оплату простою, а графа \
                        «Переплата за дні простою» порожня",
            norm: NoticeNorm::law("КЗпП", "ч. 1 ст. 113, ст. 127"),
            fix: Fix::field("hr.time_sheet", "rows.idleOverpayment", "Запишіть у табелі рішення: утримується за згодою працівника чи залишено працівникові; далі розрахуйте зарплату поточного місяця"),
        },
        /// A piece-rate order posted after the payroll of its month: the top-up of the month is
        /// above what is due.
        PieceTopupAboveDue = "payroll.piece_topup_above_due" => NoticeSpec {
            label: "Наряд за минулий місяць: доплата до мінімальної зарплати завелика",
            kind: NoticeKind::Warning,
            condition: "Наряд на відрядну роботу за минулий місяць проведено після розрахунку \
                        зарплати за цей місяць, у якому є доплата до мінімальної зарплати",
            norm: NoticeNorm::law("Закон № 108/95-ВР", "ст. 3¹"),
            fix: Fix::field("payroll.accrual", "accruals.amount", "Якщо працівник згоден на утримання, додайте від'ємний рядок доплати до мінімальної зарплати з місяцем дії минулого місяця"),
        },
        /// The social tax benefit of a person who lost the status of a resident.
        PspAfterResidenceLoss = "payroll.psp_after_residence_loss" => NoticeSpec {
            label: "Втрата статусу резидента: податкова соціальна пільга",
            kind: NoticeKind::Warning,
            condition: "У картці працівника є заява про застосування податкової соціальної пільги, а статус \
                        резидента втрачено в попередньому місяці або відновлено в місяці нарахування",
            norm: NoticeNorm::law("ПКУ", "пп. 169.3.4, 169.2.2"),
            fix: Fix::field("person", "taxStatuses.from", "Перевірте дати податкового статусу в картці фізичної особи; після відновлення статусу отримайте нову заяву про застосування пільги"),
        },
        /// The salary of the idle days is left to the employee, and no document keeps the full pay.
        IdleLeftWithoutOrder = "payroll.idle_left_without_order" => NoticeSpec {
            label: "Повну оплату простою залишено без наказу",
            kind: NoticeKind::Warning,
            condition: "У табелі минулого місяця з днями простою вибрано «Залишено працівникові», а \
                        графа «Наказ про оплату простою в повному розмірі» порожня",
            norm: NoticeNorm::law("КЗпП", "ч. 1 ст. 113"),
            fix: Fix::field("hr.time_sheet", "rows.idleOverpaymentOrder", "Оформіть наказ про збереження повної оплати за дні простою і запишіть у табелі його номер і дату"),
        },
        /// A bonus order of the month names a person who got a civil-law or a gig contract.
        BonusOfContractorNotAccrued = "payroll.bonus_of_contractor_not_accrued" => NoticeSpec {
            label: "Премію за наказом не нараховано: особа працює не за трудовим договором",
            kind: NoticeKind::Warning,
            condition: "Проведений наказ «Заохочення» має премію за місяць відомості, а вид \
                        зайнятості цієї особи в картці — договір ЦПХ або гіг-контракт",
            norm: NoticeNorm::law("КЗпП; Закон № 1667-IX", "ч. 4 ст. 3, ст. 143 КЗпП; ч. 2 ст. 19 Закону № 1667-IX"),
            fix: Fix::field("hr.incentive_order", "rows.employee", "Внесіть суму окремим рядком у документ «Акт виконаних робіт» і приберіть рядок премії з наказу або виправте «Вид зайнятості» в картці працівника"),
        },
        /// The salary of a longer week whose schedule does not say what week the salary is set for:
        /// raised as an earlier release did, or paid as set.
        SalaryWeekNotStated = "payroll.salary_week_not_stated" => NoticeSpec {
            label: "Не вказано, за яку тривалість тижня встановлено оклад",
            kind: NoticeKind::Warning,
            condition: "Працівник графіка об'єкта критичної інфраструктури з тижнем понад 40 \
                        годин, а в графіку не заповнено «Оклад установлено за»: чи має програма \
                        збільшити оклад пропорційно нормі, не встановлено",
            norm: NoticeNorm::law("Закон № 2136-IX", "ч. 7 ст. 6"),
            fix: Fix::field("hr.work_schedule", "salaryWeek", "Виберіть у графіку «Оклад установлено за» і розрахуйте зарплату ще раз"),
        },
        /// A dismissal posted after the payroll of its month: the vacation pay of the days granted in
        /// advance is not reversed.
        LateDismissalStorno = "payroll.late_dismissal_storno" => NoticeSpec {
            label: "Зарплату місяця звільнення нараховано без сторно оплати відпустки",
            kind: NoticeKind::Warning,
            condition: "Звільнення з днями відпустки, наданими авансом, проведено після розрахунку \
                        зарплати місяця звільнення, і жодна проведена зарплата їх не сторнувала",
            norm: NoticeNorm::law("КЗпП", "п. 2 ч. 2 ст. 127"),
            fix: Fix::method("payroll.calculate", "Розрахуйте зарплату місяця звільнення ще раз; виплату скасовувати не потрібно"),
        },
        /// The per diem above the norm of an advance report posted after the payroll of its month.
        LatePerDiemIncome = "payroll.late_per_diem_income" => NoticeSpec {
            label: "Добові понад норму минулого місяця нараховано в цьому",
            kind: NoticeKind::Info,
            condition: "Авансовий звіт минулого місяця проведено після розрахунку зарплати за його \
                        місяць, тож дохід нараховує ця зарплата",
            norm: NoticeNorm::law("ПКУ", "пп. 164.1.2, 170.9.1, 169.4.3; п. 125-1.1"),
            fix: Fix::method("payroll.calculate", "Якщо дохід фактично нараховано в місяці авансового звіту, розрахуйте зарплату того місяця ще раз"),
        },
        /// The days of the annual break of a gig specialist above the contract and the law.
        GigBreakDaysOver = "payroll.gig_break_days_over" => NoticeSpec {
            label: "Щорічна перерва гіг-спеціаліста довша за передбачену",
            kind: NoticeKind::Warning,
            condition: "Робочих днів перерви в проведених актах виконавця за календарний рік більше, \
                        ніж у картці гіг-контракту, а коли в ній порожньо — ніж за законом",
            norm: NoticeNorm::law("Закон № 1667-IX", "ч. 4 ст. 21"),
            fix: Fix::field("payroll.gph_act", "breaks.days", "Перевірте дні перерви або вкажіть довшу перерву в картці гіг-контракту"),
        },
        /// The annual break of a gig specialist before the months of continuous work.
        GigBreakTooEarly = "payroll.gig_break_too_early" => NoticeSpec {
            label: "Щорічна перерва гіг-спеціаліста раніше строку",
            kind: NoticeKind::Warning,
            condition: "Перерва починається раніше, ніж минуло місяців безперервної роботи за \
                        гіг-контрактом (за карткою договору, а коли в ній порожньо — за законом)",
            norm: NoticeNorm::law("Закон № 1667-IX", "ч. 5 ст. 21"),
            fix: Fix::field("payroll.gph_act", "breaks.dateFrom", "Перевірте дати перерви або вкажіть коротший строк у картці гіг-контракту"),
        },
        /// The fee of an act of a gig contract by the hour is not the hours × the rate.
        GigHoursDiffer = "payroll.gig_hours_differ" => NoticeSpec {
            label: "Винагорода не дорівнює годинам за ставкою",
            kind: NoticeKind::Warning,
            condition: "Гіг-контракт оплачується за годинами, а сума робіт акта відрізняється від годин \
                        проведеного обліку часу за період акта, помножених на ставку",
            norm: NoticeNorm::law("Закон № 1667-IX", "ч. 1, 2 ст. 19"),
            fix: Fix::document("hr.time_allocation", "Перевірте години виконавця в обліку часу або суму акта; збільшення винагороди за умовами контракту залиште як є"),
        },
        /// Overtime over two consecutive days exceeds the norm.
        OvertimeTwoDaysMax = "payroll.overtime_two_days_max" => NoticeSpec {
            label: "Надурочні понад межу за два дні підряд",
            kind: NoticeKind::Warning,
            condition: "Надурочні працівника протягом двох днів підряд більші за межу, а межі \
                        ч. 1 ст. 65 КЗпП на дату діють (не воєнний стан)",
            norm: NoticeNorm::law("КЗпП", "ч. 1 ст. 65"),
            fix: Fix::field("payroll.extra_work", "rows.hours", "Перевірте години надурочної роботи"),
        },
        /// Annual overtime exceeds the norm.
        OvertimeYearMax = "payroll.overtime_year_max" => NoticeSpec {
            label: "Надурочні понад річну межу",
            kind: NoticeKind::Warning,
            condition: "Надурочні працівника за календарний рік до дати рядка більші за річну межу, а \
                        межі ч. 1 ст. 65 КЗпП на дату діють (не воєнний стан)",
            norm: NoticeNorm::law("КЗпП", "ч. 1 ст. 65"),
            fix: Fix::field("payroll.extra_work", "rows.hours", "Перевірте години надурочної роботи: робота понад межу все одно оплачується"),
        },
        /// Compensation for late wages needs a CPI that is not entered yet.
        DelayCompensationCpiMissing = "payroll.delay_compensation_cpi_missing" => NoticeSpec {
            label: "Немає ІСЦ для компенсації за затримку зарплати",
            kind: NoticeKind::Warning,
            condition: "Зарплату попереднього місяця виплачено в місяці відомості із затримкою, а \
                        індексу споживчих цін за місяць періоду невиплати в нормах немає",
            norm: NoticeNorm::law("Закон № 2050-III; Порядок № 159", "ст. 2–4 Закону № 2050-III; п. 4 Порядку № 159"),
            fix: Fix::method("norms.series.import", "Оновіть програму: ІСЦ Держстату за місяць додає оновлення, — і перерахуйте зарплату"),
        },
        /// A day off of an order «Робота понад норму» the posted timesheet does not confirm.
        ExtraWorkWeekendNotInTimesheet = "payroll.extra_work_weekend_not_in_timesheet" => NoticeSpec {
            label: "Робота у вихідний за наказом без годин у табелі",
            kind: NoticeKind::Warning,
            condition: "За наказом «Робота понад норму» — робота у вихідний день, а в проведеному табелі \
                        місяця цього дня немає відпрацьованих годин: день не оплачено",
            norm: NoticeNorm::Reading,
            fix: Fix::document("hr.time_sheet", "Перевірте первинні документи: якщо працівник працював — внесіть години в табель; якщо ні — скасуйте наказ"),
        },
        /// The ЄСВ is charged on the making of a work by an order.
        AuthorCreationContribution = "payroll.author_creation_contribution" => NoticeSpec {
            label: "ЄСВ на створення твору за замовленням",
            kind: NoticeKind::Warning,
            condition: "Акт за авторським договором оплачує створення твору — усе, що не названо платою \
                        за право використання, — і на цю суму нараховано ЄСВ; позиції податкової розходяться",
            norm: NoticeNorm::law("Закон № 2464-VI; Інструкція № 5", "п. 1 ч. 1 ст. 7 Закону; п. 3.14 Інструкції"),
            fix: Fix::field(
                "payroll.gph_contract",
                "authorContract",
                "Якщо договір — лише про право на готовий твір, оберіть «Ліцензія»; у змішаному вкажіть суму за право використання",
            ),
        },
        /// The PDFO of an act is withheld at the rate of a treaty.
        GphTreatyRate = "payroll.gph_treaty_rate" => NoticeSpec {
            label: "ПДФО з винагороди нерезидента — за міжнародним договором",
            kind: NoticeKind::Warning,
            condition: "В акті за договором ЦПХ чи гіг-контрактом позначено «Міжнародний договір (ст. 103 ПКУ)»",
            norm: NoticeNorm::law("ПКУ", "п. 3.2, п. 103.1, п. 103.2, п. 103.4"),
            fix: Fix::field(
                "payroll.gph_act",
                "treatyExemption",
                "Перевірте договір з країною виконавця й довідку про резидентство; якщо меншої ставки договір не дає — зніміть позначку",
            ),
        },
        /// The salary amount typed by hand is less than the calculation gives.
        SalaryAmountBelowDue = "payroll.salary_amount_below_due" => NoticeSpec {
            label: "Сума окладу, введена вручну, менша за розрахункову",
            kind: NoticeKind::Warning,
            condition: "Бухгалтер увів суму рядка окладу вручну, і вона менша за оклад за відпрацьований час",
            norm: NoticeNorm::law("КЗпП; Закон «Про оплату праці»", "ст. 94 КЗпП; ст. 1 Закону"),
            fix: Fix::field("payroll.accrual", "accruals.amount", "Перевірте суму або очистьте клітинку «Сума»: програма поверне розрахункову"),
        },
        /// The salary amount is typed by hand.
        SalaryAmountTyped = "payroll.salary_amount_typed" => NoticeSpec {
            label: "Суму окладу введено вручну",
            kind: NoticeKind::Info,
            condition: "Бухгалтер увів суму рядка окладу вручну, і вона більша за розрахункову",
            norm: NoticeNorm::Program {
                reason: "Введену суму програма не змінює: вона лишається в рядку і після «Заповнити»",
            },
            fix: Fix::field("payroll.accrual", "accruals.amount", "Щоб повернути розрахункову суму, очистьте клітинку «Сума»"),
        },
        /// A salary amount typed above the calculated one stays with the employee after its month.
        TypedSalaryAboveKept = "payroll.typed_salary_above_kept" => NoticeSpec {
            label: "Введене вручну понад розрахунковий оклад лишилося працівникові",
            kind: NoticeKind::Warning,
            condition: "За минулий місяць нараховано більше, ніж належить, бо суму рядка окладу введено \
                        вручну понад розрахункову; перерахунок цієї різниці не знімає",
            norm: NoticeNorm::law("КЗпП", "ст. 127"),
            fix: Fix::field("payroll.accrual", "accruals.amount", "Перевірте суму в «Нарахуванні зарплати» того місяця; якщо вона помилкова, вирішіть з працівником, як її повернути"),
        },
        /// The timesheet of the month still has absences for a reason not known.
        TimesheetUnexplainedAbsence = "payroll.timesheet_unexplained_absence" => NoticeSpec {
            label: "У табелі лишилися нез'ясовані неявки (НЗ)",
            kind: NoticeKind::Warning,
            condition: "У проведеному табелі місяця є дні або години з кодом «НЗ»: оклад за них не нараховано",
            norm: NoticeNorm::law("Закон «Про оплату праці»; Наказ Держкомстату № 489", "ч. 2 ст. 30 Закону; форма № П-5, код 28"),
            fix: Fix::document("hr.time_sheet", "З'ясуйте причину неявки: виправте код у табелі або введіть документ відсутності й перерахуйте нарахування"),
        },
        /// The burial aid was paid before the date of its document.
        BurialAidPaidBefore = "payroll.burial_aid_paid_before" => NoticeSpec {
            label: "Допомогу на поховання видано раніше за дату документа",
            kind: NoticeKind::Warning,
            condition: "Гроші отримувачеві з рахунку 685 без договору видано до дати «Допомоги на \
                        поховання», і вони більші за попередній борг перед ним",
            norm: NoticeNorm::law("ПКУ; Порядок № 4", "пп. 164.1.2 ПКУ; розд. II підрозд. 2 п. 4 пп. 2 Порядку"),
            fix: Fix::document("payroll.burial_aid", "Поставте дату рішення про допомогу, не пізнішу за дату виплати"),
        },
        /// The premiums of the medical insurance above the limit are taxed.
        InsuranceAboveLimit = "payroll.insurance_above_limit" => NoticeSpec {
            label: "Страхові платежі понад неоподатковувану межу",
            kind: NoticeKind::Warning,
            condition: "Платежі за договорами медичного страхування, сплачені за працівника чи \
                        гіг-спеціаліста в місяці, більші за 30 % нарахованої йому за цей місяць \
                        зарплати (винагороди)",
            norm: NoticeNorm::law("ПКУ", "пп. 164.2.16 «в», «г», п. 164.5, пп. 168.1.4"),
            fix: Fix::document("payroll.staff_insurance", "Перевірте частку особи в платежі й дату сплати: межу рахують від нарахованого за місяць сплати"),
        },
        /// The premium of a performer of a civil-law contract: taxed whole, no ЄСВ.
        InsuranceOfContractor = "payroll.insurance_of_contractor" => NoticeSpec {
            label: "Страховий платіж за виконавця за цивільно-правовим договором",
            kind: NoticeKind::Warning,
            condition: "У місяці акта сплачено страховий платіж за виконавця за договором ЦПХ: його \
                        оподатковано повністю, а ЄСВ не нараховано",
            norm: NoticeNorm::law("ПКУ; Закон № 2464-VI", "пп. 164.2.16, п. 164.5 ПКУ; п. 1 ч. 1 ст. 7 Закону № 2464-VI"),
            fix: Fix::document("payroll.gph_act", "Перевірте договір: якщо страхування — частина оплати, з'ясуйте, чи нараховувати на платіж ЄСВ"),
        },
        /// The limit of the premiums of a gig specialist changed after an act of the month.
        InsuranceLimitChanged = "payroll.insurance_limit_changed" => NoticeSpec {
            label: "Оподаткована частина страхових платежів в акті змінилася",
            kind: NoticeKind::Warning,
            condition: "За місяць проведено кілька актів виконавця або страховий платіж внесено після \
                        акта: неоподатковувана частина платежів за всіма актами не та, з якою \
                        проведено акт",
            norm: NoticeNorm::law("ПКУ", "пп. 164.2.16 «г» ПКУ (30 % нарахованої винагороди гіг-спеціаліста), п. 164.5 ПКУ"),
            fix: Fix::document("payroll.gph_act", "Перерахуйте названий акт і запишіть його"),
        },
        /// The taxes of an act above its fee.
        GphActDebt = "payroll.gph_act_debt" => NoticeSpec {
            label: "Податки акта більші за винагороду",
            kind: NoticeKind::Warning,
            condition: "Податки з винагороди й зі страхових платежів за виконавця більші за винагороду \
                        акта: «До виплати» від'ємне",
            norm: NoticeNorm::law("ПКУ", "пп. 168.1.1 ПКУ (податковий агент утримує податок із доходу, який нараховує), п. 164.5 ПКУ"),
            fix: Fix::document("payroll.gph_act", "Домовтеся з виконавцем про повернення суми або зарахуйте її в рахунок наступного акта"),
        },
        /// The date of the income before the start of accounting is not the first day of it.
        DiiaLimitOpeningNotStartDate = "payroll.diia_limit_opening_not_start_date" => NoticeSpec {
            label: "Дата вступних даних ліміту — не перший день обліку",
            kind: NoticeKind::Warning,
            condition: "Дата документа доходу до початку обліку не дорівнює першому дню обліку в програмі",
            norm: NoticeNorm::Program {
                reason: "Дохід до першого дня обліку не повинен бути також у документах програми: інакше ліміт Дія Сіті порахує його двічі",
            },
            fix: Fix::document("payroll.diia_limit_opening", "Введіть вступні дані з датою першого дня обліку в програмі"),
        },
        /// The income before the start of accounting is entered in a closed month.
        DiiaLimitOpeningClosedMonth = "payroll.diia_limit_opening_closed_month" => NoticeSpec {
            label: "Вступні дані ліміту в закритому місяці",
            kind: NoticeKind::Warning,
            condition: "Місяць дати документа доходу до початку обліку вже закрито",
            norm: NoticeNorm::Program {
                reason: "Документ рухів не робить, але дата заборони змін не дасть його записати в закритому місяці",
            },
            fix: Fix::method("period.lock.set", "Тимчасово зніміть дату заборони змін, запишіть і проведіть документ, потім поверніть дату"),
        },
    }
}
