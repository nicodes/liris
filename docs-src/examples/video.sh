liris video new video.json --width 360 --height 202
liris video set-timeline video.json --fps 12 --frames 24
liris draw apply video.json - <<'JSON'
[
  {"op":"create","kind":"rectangle","id":"space","x":0,"y":0,"width":360,"height":202,"fill":"#111a34"},
  {"op":"create","kind":"path","id":"stars","x":0,"y":0,"width":360,"height":202,"d":"M28 27 L30 27 M82 165 L84 165 M91 60 L93 60 M130 26 L132 26 M212 173 L214 173 M247 36 L249 36 M279 161 L281 161 M323 45 L325 45 M332 144 L334 144 M42 137 L44 137 M307 94 L309 94 M242 74 L244 74","fill":"none","stroke":"#8297bb","stroke_width":2},
  {"op":"create","kind":"ellipse","id":"orbit","x":45,"y":39,"width":270,"height":124,"fill":"none","stroke":"#778eb3","stroke_width":1},
  {"op":"create","kind":"ellipse","id":"planet","x":139,"y":60,"width":82,"height":82,"gradient":{"kind":"radial","cx":0.34,"cy":0.27,"fx":0.27,"fy":0.21,"r":0.76,"stops":[{"offset":0,"color":"#e3bfeb"},{"offset":0.48,"color":"#9465ba"},{"offset":1,"color":"#432b69"}]}},
  {"op":"create","kind":"path","id":"meridian","x":0,"y":0,"width":360,"height":202,"d":"M141 113 Q181 85 216 84 M148 125 Q189 100 221 99","fill":"none","stroke":"#ae95d0","stroke_width":1},
  {"op":"create","kind":"ellipse","id":"relay","x":0,"y":0,"width":12,"height":12,"fill":"#ffcb71"}
]
JSON
liris video set-key video.json relay --frame 0 --anchor-x 6 --anchor-y 6
liris video set-motion-path video.json relay --from 0 --to 23 \
  --d 'M45 101 C45 67 105 39 180 39 C255 39 315 67 315 101 C315 135 255 163 180 163 C105 163 45 135 45 101'
liris video render video.json video.gif --to 22
