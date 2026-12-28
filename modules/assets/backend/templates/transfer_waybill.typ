// transfer_waybill — «Накладна на внутрішнє переміщення необоротних активів» (asset_transfer).
// Data: mod_assets::documents::asset_transfer::print::transfer_waybill. Blocks: /lib.typ, /assets.typ.
#import "/assets.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date)

#info(..d.info.map(i => (i.at(0), i.at(1))))

#data-table(d.objects)
#object-count(d.count)

#keep({
  if present(d.comment) { info(("Примітка", d.comment)) }
  signatures(d.signatures, columns: 2)
})
