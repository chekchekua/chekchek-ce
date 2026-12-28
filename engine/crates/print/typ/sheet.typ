// sheet — a primary document no blank is approved for: the details of ст. 9 Закону № 996-XIV.
// Data: print::sheet::Sheet.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#act-header(d.org, d.approve)
#doc-title(d.title, number: d.number, date: d.date)
#if present(d.info) { info(..d.info.map(i => (i.at(0), i.at(1)))) }
#for p in d.text { texts(p) }

#count-receipts(d.receipts_before)

#if present(d.lines) { data-table(d.lines) }
#if present(d.appendix) {
  section(d.appendix.title)
  data-table(d.appendix.table)
}

#keep({
  if present(d.totals) { totals(..d.totals.map(t => (t.at(0), t.at(1)))) }
  if present(d.words) { amount-words(d.words.text, label: d.words.label) }
  for p in d.notes { texts(p) }
  if present(d.comment) { info(("Примітка", d.comment)) }
})

#if present(d.entries) {
  section("Бухгалтерські записи")
  data-table(d.entries)
}

#keep(signatures(d.signatures, columns: 2))
#count-receipts(d.receipts_after)
