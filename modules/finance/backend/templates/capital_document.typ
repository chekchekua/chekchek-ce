// capital_document — the accounting notes of the documents of the authorized capital: «Зміна
// статутного капіталу», «Внесок майна до статутного капіталу», «Вихід учасника». The facts of the
// document, its table, the entries; the requisites of ст. 9 Закону № 996-XIV.
// Data: mod_finance::print::capital. Blocks: /lib.typ.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date)
#info(..d.info.map(i => (i.at(0), i.at(1))))

#if d.rows != none { data-table(d.rows) }

#if d.entries.len() > 0 {
  section("Бухгалтерські проводки")
  for e in d.entries [#e \ ]
}

#keep({
  amount-words(d.words, label: "Усього")
  note(d.note)
  signatures(d.signatures, columns: 2)
})
