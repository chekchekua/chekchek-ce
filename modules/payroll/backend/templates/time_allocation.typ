// time_allocation_print — «Облік часу за об'єктами витрат», document `hr.time_allocation`.
// No standard form: requisites of ст. 9 ч. 2 Закону № 996-XIV; «(перевірити)». The hours of the
// employees of a month by cost object or direction.
// Blocks: /lib.typ, /payroll.typ.
#import "/lib.typ": *
#import "/payroll.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#official-head(d.org, ())
#hr-title("ОБЛІК ЧАСУ ЗА ОБ'ЄКТАМИ ВИТРАТ", "за " + d.period, d.number, d.date, subtitle: d.subtitle)

#if present(d.division) { labeled([Підрозділ], d.division) }
#data-table(d.rows)

#head-sign(d.head)
#v(4mm)
#signatures(d.signatures, columns: 2)
