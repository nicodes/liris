liris photo new photo.json --width 600 --height 338 --background '#17122d'
liris photo add-layer photo.json ribbons
liris photo paint photo.json ribbons --size 146 --hardness 0.1 --color '#5036b8' \
  --points '[[43,275],[78,258],[114,232],[141,190],[162,148],[189,116],[226,98],[262,88],[297,88],[335,104],[378,136],[419,187],[455,228],[500,239],[555,232]]'
liris photo paint photo.json ribbons --size 90 --hardness 0.35 --pressure both --color '#ec5669' \
  --points '[[35,263,0.16],[78,250,0.35],[115,227,0.56],[149,178,0.78],[174,131,0.95],[202,104,0.98],[245,91,1],[281,91,0.96],[318,103,0.9],[352,127,0.82],[386,160,0.7],[416,192,0.58],[453,213,0.5],[500,225,0.32],[550,229,0.12]]'
liris photo paint photo.json ribbons --size 45 --hardness 0.66 --pressure size --color '#ffd39a' \
  --points '[[49,256,0.1],[90,237,0.24],[124,208,0.42],[155,166,0.64],[184,126,0.8],[211,104,0.86],[251,91,0.9],[287,94,0.79],[322,107,0.64],[356,128,0.5],[385,156,0.4],[418,185,0.32],[457,206,0.23],[500,215,0.15],[542,217,0.08]]'
liris photo paint photo.json ribbons --size 82 --hardness 0.28 --pressure both --color '#59d6df' \
  --points '[[27,210,0.04],[68,191,0.22],[108,180,0.45],[150,187,0.63],[192,206,0.75],[230,231,0.77],[270,249,0.78],[315,264,0.77],[359,261,0.75],[398,246,0.69],[437,217,0.61],[467,183,0.55],[500,151,0.45],[537,132,0.24],[573,125,0.04]]'
liris photo add-mask photo.json ribbons --from reveal
liris photo paint photo.json ribbons --target mask --color '#000000' --size 28 --hardness 0.25 --opacity 0.62 \
  --points '[[382,0],[356,65],[330,130],[304,195],[278,260],[246,340]]'
liris photo adjust photo.json ribbons --exposure 0.28
liris photo render photo.json photo.png
