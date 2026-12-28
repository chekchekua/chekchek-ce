// adjustment_act — «Акт коригування вартості поставки» / Price Adjustment Act (sales_adjustment), in
// Ukrainian, English or both.
// Data: mod_trade::documents::sales_adjustment::print::adjustment_act. Blocks: /lib.typ.
// Requisites: ст. 9 Закону № 996-XIV, п. 2.3 Положення № 88; basis of the РК (п. 192.1 ПКУ).
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#doc-titles(d.titles, subtitle: d.subtitle)

#parties(..d.parties.map(p => (p.at(0), p.at(1))))
#info(..d.info.map(i => (i.at(0), i.at(1))))

#data-table(d.lines)

#keep({
  totals(..d.totals.map(t => (t.at(0), t.at(1))))
  [#d.countLabel: #d.count]
  amount-words(d.words, label: d.wordsLabel, vat: d.vatWords)
  texts(d.statement, below: 6pt)
  if present(d.comment) { info((d.commentLabel, d.comment)) }
  signatures(d.signatures, columns: 2)
  note(d.footnote)
})
