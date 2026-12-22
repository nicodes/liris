liris canvas new canvas.json --width 640 --height 360
liris canvas start-publication canvas.json --width-mm 160 --height-mm 90 --layout single
liris canvas set-parent canvas.json parent-a --folios false
# Page 1 begins at (3072, 4096) in publication coordinates.
liris canvas apply canvas.json - <<'JSON'
[
  {"op":"create","kind":"rectangle","id":"paper","x":3072,"y":4096,"width":605,"height":341,"fill":"#f4ebd7"},
  {"op":"create","kind":"ellipse","id":"disc","x":3395,"y":4125,"width":261,"height":261,"fill":"#e96336"},
  {"op":"create","kind":"path","id":"grooves","x":3395,"y":4125,"width":261,"height":261,"d":"M6 92 L255 92 M2 110 L259 110 M0 128 L261 128 M1 146 L260 146 M5 164 L256 164 M12 182 L249 182 M22 200 L239 200 M38 218 L223 218 M59 236 L202 236 M92 254 L169 254","fill":"none","stroke":"#f4ebd7","stroke_width":4},
  {"op":"create","kind":"ellipse","id":"center-label","x":3479,"y":4209,"width":93,"height":93,"fill":"#e96336"},
  {"op":"create","kind":"ellipse","id":"spindle-hole","x":3515,"y":4245,"width":21,"height":21,"fill":"#f4ebd7"},
  {"op":"create","kind":"rectangle","id":"rule","x":3118,"y":4376,"width":257,"height":2,"fill":"#782d23"}
]
JSON
liris canvas add-story-style canvas.json title --name Headline --size 82 --fixed-leading 78 --fill '#231b19'
liris canvas add-story canvas.json signal --name 'Event title' --style title --text "$(printf 'Night\nSignal')"
liris canvas add-story-frame canvas.json headline --name Headline --page page-1 --rect-mm 12,15,76,51 --story signal
liris canvas add-story-style canvas.json details --name Details --size 17 --fill '#782d23'
liris canvas add-story canvas.json date --name 'Event details' --style details --text 'LIVE ELECTRONICS  /  24 OCT'
liris canvas add-story-frame canvas.json footer --name Details --page page-1 --rect-mm 12,77,76,11 --story date
liris canvas render canvas.json canvas.png --board page-1
