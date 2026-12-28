// count_comparison — «Звіряльна відомість необоротних активів» (asset_count), landscape.
// Data: mod_assets::documents::asset_count::print::count_comparison. Blocks: /lib.typ, /assets.typ.
#import "/assets.typ": *
#let d = json("/data.json")
#show: form.with(d.frame)

#org-line(d.org)
#doc-title(d.title, number: d.number, date: d.date)

#info(..d.info.map(i => (i.at(0), i.at(1))))

#if d.differences != none {
  data-table(d.differences)
} else {
  para(text(weight: "bold", d.noDifferences))
}
#note(d.unchecked)

#keep({
  if present(d.comment) { info(("Примітка", d.comment)) }
  signatures(d.signatures, columns: 3)
})
