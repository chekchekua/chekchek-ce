//! Notices of the personnel cards and the personnel policy (`hr.*`): the warnings on employee,
//! position and person cards (`Checks::notice` of the extensions) and on section 10 of the
//! accounting policy (`PolicyIssues::notice`).

use module_sdk_ledger::notice::{Fix, NoticeKind, NoticeNorm, NoticeSpec};

module_sdk_ledger::notices! {
    /// The notices of the personnel cards and of the personnel policy.
    pub enum HrCardNotice {
        /// The days of the right to the leave of ст. 16-2 or the Chornobyl leave are not the days
        /// of the law.
        EmployeeRightDaysNotLaw = "hr.employee_right_days_not_law" => NoticeSpec {
            label: "Дні права на відпустку не відповідають закону",
            kind: NoticeKind::Warning,
            condition: "У праві картки на відпустку за ст. 16-2 Закону «Про відпустки» чи на \
                        «чорнобильську» відпустку кількість днів не та, що встановлена законом на дату права",
            norm: NoticeNorm::law("Закон «Про відпустки»; Закон № 796-XII", "ст. 16-2 Закону «Про відпустки»; п. 22 ч. 1 ст. 20 Закону № 796-XII"),
            fix: Fix::field("employee", "vacationRights.days", "Перевірте дні права: залиште поле порожнім, щоб програма взяла дні закону"),
        },
        /// An annual additional vacation has more days than the legal maximum.
        EmployeeAdditionalRightOverMax = "hr.employee_additional_right_over_max" => NoticeSpec {
            label: "Право на щорічну додаткову відпустку понад межу закону",
            kind: NoticeKind::Warning,
            condition: "У праві картки на щорічну додаткову відпустку (ст. 7, 8 Закону «Про \
                        відпустки») днів більше, ніж найбільша тривалість, установлена законом",
            norm: NoticeNorm::law("Закон «Про відпустки»", "ст. 7, 8"),
            fix: Fix::field("employee", "vacationRights.days", "Більшу тривалість за колективним чи трудовим договором заведіть окремим правом «За колективним або трудовим договором»"),
        },
        /// A schedule longer than the normal week does not say what week the salaries are set for.
        ScheduleSalaryWeekNotStated = "hr.schedule_salary_week_not_stated" => NoticeSpec {
            label: "Не вказано, за яку тривалість тижня встановлено оклади",
            kind: NoticeKind::Warning,
            condition: "У графіку об'єкта критичної інфраструктури з тижнем понад 40 годин не                         заповнено «Оклад установлено за»: чи збільшувати оклад пропорційно нормі,                         програма не знає",
            norm: NoticeNorm::law("Закон № 2136-IX", "ч. 7 ст. 6"),
            fix: Fix::field("hr.work_schedule", "salaryWeek", "Виберіть у графіку «Оклад установлено за»: звичайний тиждень чи весь тиждень графіка"),
        },
        /// The annual vacations of the card together above the maximum of ч. 3 ст. 10.
        EmployeeAnnualTotalOverMax = "hr.employee_annual_total_over_max" => NoticeSpec {
            label: "Загальна тривалість щорічних відпусток понад межу",
            kind: NoticeKind::Warning,
            condition: "Щорічна основна відпустка з чинними щорічними додатковими правами картки \
                        довша за найбільшу загальну тривалість ч. 3 ст. 10 Закону «Про відпустки»",
            norm: NoticeNorm::law("Закон «Про відпустки»", "ч. 3 ст. 10"),
            fix: Fix::catalog("employee", "Перевірте права на щорічні додаткові відпустки: понад закон — лише за колективним чи трудовим договором, окремим правом"),
        },
        /// The expense account of the card is not the typical account of its division.
        EmployeeAccountNotDivision = "hr.employee_account_not_division" => NoticeSpec {
            label: "Рахунок витрат не відповідає підрозділу",
            kind: NoticeKind::Warning,
            condition: "Рахунок витрат картки працівника інший, ніж типовий рахунок витрат його \
                        підрозділу",
            norm: NoticeNorm::Program {
                reason: "Зарплату працівника віднесуть на рахунок картки, а не підрозділу: розбіжність буває помилкою",
            },
            fix: Fix::field("employee", "expense", "Перевірте, куди відносити зарплату працівника"),
        },
        /// The new terms of the card would move the wages of a closed month.
        EmployeeWagePlaceClosed = "hr.employee_wage_place_closed" => NoticeSpec {
            label: "Рахунок витрат зарплати закритих місяців у картці не змінюють",
            kind: NoticeKind::Error,
            condition: "У картці змінено рахунок, статтю чи аналітику витрат або підрозділ, а нове \
                        значення діяло б і в закритому місяці, зарплату якого проведено інакше",
            norm: NoticeNorm::law("Закон № 996-XIV", "ст. 9 ч. 5, 7"),
            fix: Fix::document("hr.transfer", "Проведіть «Кадрове переведення» виду «Рахунок витрат зарплати (без кадрового наказу)» з дати, від якої діє новий рахунок; помилку в картці виправляйте, відкривши ці місяці"),
        },
        /// The wages are posted on other accounts than the terms in force give.
        EmployeeWagePlacePosted = "hr.employee_wage_place_posted" => NoticeSpec {
            label: "Зарплату проведено на інший рахунок витрат, ніж у картці",
            kind: NoticeKind::Warning,
            condition: "Проведена зарплата працівника стоїть на рахунку, підрозділі чи статті \
                        витрат, яких на дні того місяця немає ні в картці, ні в кадрових переведеннях",
            norm: NoticeNorm::law("Закон № 996-XIV", "ст. 9 ч. 3"),
            fix: Fix::field("employee", "expense", "Поверніть у картці попередній рахунок і проведіть «Кадрове переведення» або проведіть документи відкритих місяців повторно"),
        },
        /// An employee hired by the date of the card alone after the start of accounting.
        EmployeeHiredByCardOnly = "hr.employee_hired_by_card_only" => NoticeSpec {
            label: "Працівника прийнято лише карткою",
            kind: NoticeKind::Warning,
            condition: "«Дата прийняття» картки не раніше за початок обліку в програмі, а наказу \
                        «Прийняття на роботу» немає",
            norm: NoticeNorm::Program {
                reason: "Без наказу немає повідомлення ДПС про прийняття (J3001005), наказу в кадровій історії й номера документа в Д5",
            },
            fix: Fix::document("hr.hire", "Оформіть «Прийняття на роботу» з датою початку роботи"),
        },
        /// A gig specialist without the date from which the documents offer the person.
        GigHireDateMissing = "hr.gig_hire_date_missing" => NoticeSpec {
            label: "Гіг-спеціаліст без дати прийняття",
            kind: NoticeKind::Warning,
            condition: "У картці з видом зайнятості «Гіг-спеціаліст» не заповнено «Дату прийняття»",
            norm: NoticeNorm::Program {
                reason: "Документи пропонують у виборі лише тих, хто працює на дату документа",
            },
            fix: Fix::field("employee", "hireDate", "Вкажіть дату, з якої діє гіг-контракт"),
        },
        /// A position named not by a professional title without the profession.
        PositionProfessionMissing = "hr.position_profession_missing" => NoticeSpec {
            label: "Посада без професії за класифікатором",
            kind: NoticeKind::Warning,
            condition: "У картці посади не вибрано професії, а назва посади — не професійна назва \
                        роботи (латинськими літерами)",
            norm: NoticeNorm::law("Порядок № 4", "розд. II, підрозд. 2, п. 5"),
            fix: Fix::field("position", "profession", "Оберіть професію за класифікатором ДК 003:2010"),
        },
        /// The day of the ВОД is far later than the date of the military registration.
        PersonVodDateLate = "hr.person_vod_date_late" => NoticeSpec {
            label: "Дата ВОД набагато пізніша за «Діє з»",
            kind: NoticeKind::Warning,
            condition: "Дата військово-облікового документа в рядку військового обліку пізніша за \
                        «Діє з» більше, ніж на проміжок, визначений у налаштуваннях",
            norm: NoticeNorm::Program {
                reason: "Така різниця дат — найчастіше помилка введення: дату ВОД звіряють з документом",
            },
            fix: Fix::field("person", "military.vodDate", "Перевірте дату ВОД"),
        },
        /// The summarized-accounting overtime rate is taken from the norm of the last month.
        SummarizedRateLastMonth = "hr.summarized_rate_last_month" => NoticeSpec {
            label: "Ставка надурочних за нормою останнього місяця",
            kind: NoticeKind::Warning,
            condition: "В обліковій політиці годинна ставка надурочних за підсумованого обліку — за \
                        нормою останнього місяця облікового періоду",
            norm: NoticeNorm::Reading,
            fix: Fix::policy("hr.summarizedRateMonth", "Перевірте, чи це передбачено колективним договором"),
        },
    }
}
