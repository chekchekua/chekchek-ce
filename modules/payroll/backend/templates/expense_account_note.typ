// Form `hr.expense_account_note` — «Бухгалтерська довідка про рахунок витрат зарплати», the document
// `hr.transfer` of the kind «Рахунок витрат зарплати (без кадрового наказу)».
// No standard form: requisites of ст. 9 Закону № 996-XIV. The expense account is no term of work,
// so there is no order of the head and no acknowledgement of the employee.
// Data: mod_payroll::hr::documents::hr_transfer::print::expense_note. Blocks: /lib.typ, /payroll.typ.
#import "/lib.typ": *
#import "/payroll.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#official-head(d.org, ())
#hr-title("БУХГАЛТЕРСЬКА ДОВІДКА", "про рахунок витрат зарплати", d.number, d.date, subtitle: d.subtitle)

#grid(
  columns: (1fr, 30mm),
  column-gutter: 6mm,
  on-line(text(weight: "bold", val(d.employee, "name")), "прізвище, ім'я, по батькові"),
  on-line(val(d.employee, "tabNumber"), "табельний номер"),
)
#labeled([з], d.from, caption: "усю нараховану зарплату та ЄСВ за дні від цієї дати, у гривнях, відносити на рахунок:")
#v(2mm)
#data-table(d.address)
#note("Умови праці не змінюються, тому кадровий наказ не потрібен")
#labeled([Підстава], d.basis, caption: "зміна роботи, на яку відносять зарплату, рішення про розподіл витрат тощо")

#v(4mm)
#signatures(d.signatures, columns: 2)
