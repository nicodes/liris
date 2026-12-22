liris sculpt new sculpt.json
liris sculpt edit-geometry sculpt.json --spec - --if-revision 0 <<'JSON'
{
  "action":"create","id":"vessel","name":"Fluted ceramic",
  "graph":{
    "version":1,
    "parameters":[
      {"id":"height","label":"Height (m)","value":{"type":"length","value":0.28}},
      {"id":"radius","label":"Radius (m)","value":{"type":"length","value":0.105}},
      {"id":"flutes","label":"Flute count","value":{"type":"count","value":16}}
    ],
    "nodes":[
      {"id":"profile","effect":{"kind":"vase_profile","height":{"kind":"parameter","id":"height"},"radius":{"kind":"parameter","id":"radius"},"wall":{"kind":"value","value":{"type":"length","value":0.005}}}},
      {"id":"ridges","effect":{"kind":"radial_flutes","profile":"profile","count":{"kind":"parameter","id":"flutes"},"depth":{"kind":"value","value":{"type":"ratio","value":0.14}},"seed":{"kind":"value","value":{"type":"seed","value":0}}}},
      {"id":"surface","effect":{"kind":"revolve","profile":"ridges","rings":{"kind":"value","value":{"type":"count","value":24}},"sides":{"kind":"value","value":{"type":"count","value":96}}}}
    ],
    "output":"surface"
  }
}
JSON
liris sculpt create-texture sculpt.json --material surface --tile 1001 \
  --width 32 --height 32 --background '#6bbdb0' --if-revision 1
liris sculpt render sculpt.json sculpt.png --view material --projection perspective \
  --yaw 28 --pitch 24 --zoom 1.23 --width 600 --height 338 --background '#222037'
