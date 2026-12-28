// count_list — «Інвентаризаційний опис необоротних активів» (asset_count), landscape.
// Data: mod_assets::documents::asset_count::print::count_list. Blocks: /lib.typ, /assets.typ.
#import "/assets.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date)

#info(..d.info.map(i => (i.at(0), i.at(1))))

#keep({
  para(d.receiptBefore)
  signatures(d.responsible, columns: 2)
})

#data-table(d.objects)
#d.total

#if d.surpluses != none {
  section(d.surplusesTitle)
  data-table(d.surpluses)
}

#keep({
  if present(d.comment) { info(("Примітка", d.comment)) }
  signatures(d.commission, columns: 2)
})
#count-receipts(d.receiptsAfter)
#keep({
  para(d.checked)
  signatures(d.accounting, columns: 2)
})
