liris draw new draw.json --width 600 --height 338
liris draw apply draw.json - <<'JSON'
[
  {"op":"create","kind":"rectangle","id":"water","x":0,"y":0,"width":600,"height":338,"fill":"#0b3840"},
  {"op":"create","kind":"path","id":"currents","x":0,"y":0,"width":600,"height":338,"d":"M-24 88 C137 -12 317 155 621 39 M-16 106 C156 19 301 189 616 59 M-9 126 C169 53 322 212 609 81 M-24 265 C162 174 318 355 610 234 M-11 286 C151 215 303 372 618 256 M-18 311 C147 247 313 395 618 280","fill":"none","stroke":"#40777c","stroke_width":2},
  {"op":"create","kind":"path","id":"fins","x":0,"y":0,"width":600,"height":338,"d":"M273 183 Q298 122 353 113 Q335 153 343 181 Z M377 223 Q433 204 526 222 Q483 249 470 282 Q431 247 382 240 Z M215 188 Q211 230 250 254 Q258 221 294 204 Z","fill":"#f08047"},
  {"op":"create","kind":"path","id":"koi","x":0,"y":0,"width":600,"height":338,"d":"M95 143 C128 86 196 96 246 131 C316 180 362 204 447 228 C376 254 309 237 243 196 C190 163 144 182 95 143 Z","gradient":{"kind":"linear","x1":0,"y1":0,"x2":1,"y2":1,"stops":[{"offset":0,"color":"#fff2c9"},{"offset":0.62,"color":"#f7b464"},{"offset":1,"color":"#ed713f"}]}},
  {"op":"create","kind":"path","id":"markings","x":0,"y":0,"width":600,"height":338,"d":"M171 103 C223 108 244 131 265 146 Q253 173 226 180 Q196 164 176 165 C206 134 172 129 171 103 Z M291 164 Q324 184 351 195 Q336 211 343 232 Q315 227 285 215 Q317 193 291 164 Z","fill":"#d65338"},
  {"op":"create","kind":"ellipse","id":"eye","x":125,"y":136,"width":10,"height":10,"fill":"#17333a"},
  {"op":"create","kind":"path","id":"bubbles","x":0,"y":0,"width":600,"height":338,"d":"M86 148 C86 137 70 137 70 148 C70 159 86 159 86 148 Z M69 125 C69 118 59 118 59 125 C59 132 69 132 69 125 Z M51 145 C51 140 43 140 43 145 C43 150 51 150 51 145 Z","fill":"none","stroke":"#a7d4c6","stroke_width":2}
]
JSON
liris draw render draw.json draw.png
