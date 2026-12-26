# Throw-away: builds the two project files the site pictures are taken from.
set -eu
dir=tests/shots/site213
gh release download v2.1.1 --repo "$GITHUB_REPOSITORY" --pattern '*windows-x64.zip' -D rel
7z x rel/*.zip -orel/app -bso0 -bsp0
ddc=$(find rel/app -name ddc.exe | head -1)
"$ddc" gen --brief $dir/brief_office.json --out office.ddc
"$ddc" tool edit_keynotes '{"action":"define","code":"21.21","text":"Exterior wall, reinforced concrete with mineral-wool insulation","title":"Keynote"}' --project office.ddc --out k1.ddc
"$ddc" tool edit_keynotes '{"action":"assign","code":"21.21","refs":["wall:4"],"title":"Keynote"}' --project k1.ddc --out $dir/office.ddc --force
