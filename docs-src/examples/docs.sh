liris docs new docs.json
liris docs set-slide-theme docs.json midnight
liris docs add-slide docs.json opening --layout title --title 'After the rain' \
  --body 'A garden field guide' --notes 'Start with the puddles and leaves nearest the path.'
liris docs add-slide docs.json walk --layout two-column --title 'Look closely' \
  --body "$(printf 'Near the ground\nRipple rings\nTracks in mud\nDarkened bark')" \
  --secondary "$(printf 'At eye level\nBeads on leaves\nDrooping flowers\nMist on glass')"
liris docs add-slide-rectangle docs.json opening swatch --bounds 92,75,130,8 \
  --fill '#9de3c6' --name 'Mint accent' --if-revision 3
liris docs render-slide docs.json opening docs.png
