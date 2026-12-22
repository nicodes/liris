liris audio new audio.json
liris audio set-tempo audio.json --bpm 108 --swing 0.35
liris audio set-beat-synth audio.json keys --waveform sine --attack-ms 5 --release-ms 110 --gain 0.58
liris audio add-pattern audio.json glass --name 'Glass current'
liris audio add-note audio.json glass drum --voice kick --start 0 --velocity 0.66
liris audio add-note audio.json glass tick --voice hat --start 120 --velocity 0.34 --pan -0.35
liris audio add-note audio.json glass drum-2 --voice kick --start 192 --velocity 0.52
liris audio add-note audio.json glass low --voice bass --start 0 --length 292 --key 45 --velocity 0.34
liris audio add-note audio.json glass a --voice keys --start 24 --length 90 --key 69 --pan -0.22
liris audio add-note audio.json glass c --voice keys --start 96 --length 80 --key 72 --pan 0.28
liris audio add-note audio.json glass e --voice keys --start 168 --length 116 --key 76 --pan -0.28
liris audio add-note audio.json glass b --voice keys --start 288 --length 66 --key 71 --pan 0.20
liris audio place-pattern audio.json first --pattern glass --start 0
liris audio place-pattern audio.json second --pattern glass --start 384
liris audio bounce audio.json audio.wav
