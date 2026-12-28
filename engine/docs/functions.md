# Як має виглядати функція

Функцію читають частіше, ніж пишуть, і читає її той, хто відповідає за кожен рядок. Тому вона — перелік кроків, названих словами обліку: що взяли, що порахували, що записали. Подробиці кожного кроку — в окремій функції, куди заходять лише за потреби.

Ця сторінка — для людей і для ШІ-агентів, що пишуть код chekchek.

## Було — стало

Проведення виплати зарплати. **Було** одне тіло на 131 рядок. Ось його цикл, скорочений:

```rust
for (i, row) in doc.rows(T_PAYMENTS).iter().enumerate() {
    let emp = Employee::load(ctx, &pay::employee_req(row)?)?;
    let account = pay::account_opt(row)?.unwrap_or_else(|| engine::acc::WAGES.code().into());
    let amount = pay::amount(row, PaymentLine::F.amount)?;
    total += amount;
    // … 10 рядків: контрагент договору …
    let dr = SubValues { employee: Some(emp.id), counterparty, ..Default::default() };
    for (field, tax_code, label) in [("pdfo", PDFO_ITEM, "ПДФО"), /* … */] {
        // … 30 рядків: утримані податки, кожен своєю проводкою …
    }
    push(
        &mut set,
        &chart,
        crate::payroll::documents::posting::explained(
            entry(&chart, &account, &dr, &credit, &cr, amount, format!("Виплата зарплати {}: {}", doc.number, emp.name))?,
            cell(i, "amount", amount)?.as_ref(),
        ),
    );
}
```

**Стало.** Головна функція має 21 рядок коду, і її видно всю:

```rust
/// Dr 661 / 663 / 685 — Cr 301 / 311 for every row, the taxes an advance of a civil-law fee
/// withholds, and one movement of the money register.
fn post_payment(ctx: &PostingCtx<'_>, doc: &Document) -> Result<MovementSet> {
    let chart = ctx.chart()?;
    let source = MoneySource::of(ctx, doc)?;

    let mut set = MovementSet::new();
    let mut total = Amount::ZERO;
    // The expense book of a single tax payer names whom the wages were paid to.
    let mut by_employee: Vec<(Id, Amount)> = Vec::new();
    for (index, row) in doc.rows(T_PAYMENTS).iter().enumerate() {
        let paid = PaidRow::read(ctx, doc, index, row)?;
        for entry in paid.withheld_taxes(ctx, &chart)? {
            push(&mut set, &chart, entry);
        }
        // This entry also lowers the debt to the employee in `payroll.settlements`.
        push(&mut set, &chart, paid.wages(&chart, &source)?);

        total += paid.amount;
        match by_employee.iter_mut().find(|(e, _)| *e == paid.employee.id) {
            Some((_, sum)) => *sum += paid.amount,
            None => by_employee.push((paid.employee.id, paid.amount)),
        }
    }

    set.regs.extend(source.paid_out(total, by_employee)?);
    Ok(set)
}
```

Що змінилося:

- **Кроки мають імена:** прочитати рядок, утримати податки, виплатити, записати рух грошей. Те, як саме рахується податок, — у `withheld_taxes`.
- **Дані, що ходять разом, стали типом:** `PaidRow` замість семи змінних, `MoneySource` замість пари «каса чи банк» і рахунка.
- **Порожній рядок відділяє** підготовку, цикл і підсумок.
- **Коментар каже, чому,** а не що: проводка зменшує ще й борг у регістрі, а з коду цього не видно.
- **Поведінка та сама:** порядок проводок, рядків і помилок не змінився.

## Правила

| Правило | Межа | Перевірка `cargo xtask check-deps` |
|---|---|---|
| Функція коротка | до 100 рядків коду; коментарі й порожні рядки не рахуються | `long-functions` |
| Кроки відділено порожнім рядком | функція від 40 рядків і 5 кроків має хоча б один | `dense-functions` |
| Шлях у тілі короткий | до 3 частин: `capture::method(…)`, а решта — в `use` | `long-paths` |
| Два ідентифікатори не переплутати | не `(Id, Id)`, а `Ref<Contract>` і `Ref<Document>` або структура з полями | `raw-id-params`, `raw-id-tuples` |
| Відсутнє значення не стає нулем мовчки | `?` або `Option`; `// saturate:` — лише коли порожнє значення справді правильне | `silent-fallbacks`, `saturate-marks` |
| Пояснення не копіюють | один текст — до 5 разів у ділянці; далі — одна функція з іменем | `saturate-repeats` |

Чого перевірка не бачить, те дивиться рецензент:

- **Імена — з предметної області:** `withheld`, а не `w`; `paid_out`, а не `process`. Коротке ім'я годиться для замикання на три рядки.
- **Один рівень подробиць.** Функція або веде кроки, або робить один із них.
- **Коментар — ціле речення** про причину: норма, виняток, пастка. Норму із закону називай точно.
- **Чотири й більше параметрів одного кроку** — ознака, що бракує типу.

## Як ділити довгу функцію

1. Знайди кроки: після кожного є результат, який можна назвати.
2. Винеси крок у функцію, коли в нього є ім'я й результат. Кілька кроків над тими самими даними — у методи структури.
3. Порядок проводок, рядків звіту, попереджень і помилок залиш, як був: від нього залежать книга й тексти.
4. `match` за переліком лишай повним, розбір структури — повним: нове поле чи новий вид має зламати компіляцію.
5. Прожени тести, не змінюючи очікуваних чисел.

**Не ділити заради числа.** Функція на п'ять рядків, викликана один раз, з вісьмома параметрами читається гірше за довгу. Таблиця значень чи один великий `match` можуть бути довгими, якщо в них немає кроків: тоді частини виносять у константи.

## Переліки

Код, написаний до цих правил, перелічено за ділянками в `engine/xtask/allow/<перевірка>/<ділянка>.txt`. Переліки лише скорочуються: нова довга функція зупинить перевірку, а виправлена — попросить прибрати запис.

```sh
cargo xtask places long-functions modules/vat/        # усі місця ділянки, з рядками й розміром
cargo xtask check-deps --write-allowlists long-functions   # після виправлення: коротший перелік
```
