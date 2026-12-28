// Розрахунок мінімального податкового зобов'язання (mod-localtax): ділянки за графами додатка
// МПЗ-З, сплачені податки, різниця; реквізити ст. 9 Закону № 996-XIV.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date, subtitle: d.subtitle)
#info(..d.info.map(i => (i.at(0), i.at(1))))
#section("Земельні ділянки")
#data-table(d.plots)
#section("Сплачені податки")
#data-table(d.paid)
#keep({
  totals(..d.totals.map(t => (t.at(0), t.at(1))))
  if present(d.words) { amount-words(d.words, label: "Збільшення податку") }
  for n in d.notes { note(n) }
  signatures(d.signatures, columns: 2)
})
