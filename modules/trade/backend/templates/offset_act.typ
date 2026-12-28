// offset_act — «Акт взаємозаліку» зустрічних однорідних вимог / Offset Act (debt_offset), in
// Ukrainian, English or both.
// Data: mod_trade::documents::debt_offset::print::offset_act. Blocks: /lib.typ.
#import "/lib.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#doc-titles(d.titles, subtitle: d.subtitle)

#parties(..d.parties.map(p => (p.at(0), p.at(1))))

#texts(d.preamble, below: 6pt)
#block(below: 8pt, enum(..d.points.map(p => texts(p, below: 4pt))))

#data-table(d.lines)

#keep({
  totals(..d.totals.map(t => (t.at(0), t.at(1))))
  amount-words(d.words, label: d.wordsLabel)
  if present(d.comment) { info((d.commentLabel, d.comment)) }
  signatures(d.signatures, columns: 2)
})
