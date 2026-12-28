// surplus_act — «Акт оприбуткування лишків необоротних активів» (asset_surplus). Типової форми
// немає: реквізити ст. 9 Закону № 996-XIV, підстава — Положення № 879 розд. IV п. 4.
// Data: mod_assets::documents::asset_surplus::print::surplus_act. Blocks: /lib.typ, /assets.typ.
#import "/assets.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#act-header(d.org, d.approve)
#act-title(d.number, d.date, d.what)

#info(..d.info.map(i => (i.at(0), i.at(1))))

#data-table(d.objects)
#object-count(d.count)

#keep({
  para(d.conclusion)
  if present(d.comment) { info(("Примітка", d.comment)) }
  signatures(d.commission, columns: 2)
  signatures(d.signatures, columns: 2)
})
