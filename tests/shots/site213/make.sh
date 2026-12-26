# Throw-away, runs on the GitHub runner: builds the project file the site pictures are taken from.
set -eu
dir=tests/shots/site213
cargo build -p ddc-cli --features link --locked > cli.log 2>&1 || { grep -E -A6 "^error" cli.log | head -40; exit 1; }
ddc=$(ls target/debug/ddc.exe target/debug/ddc 2>/dev/null | head -1)
"$ddc" gen --brief $dir/brief_office.json --out office.ddc
"$ddc" tool edit_keynotes '{"action":"define","code":"21.21","text":"Exterior wall, reinforced concrete with mineral-wool insulation","title":"Keynote"}' --project office.ddc --out k1.ddc
"$ddc" tool edit_keynotes '{"action":"assign","code":"21.21","refs":["wall:4"],"title":"Keynote"}' --project k1.ddc --out $dir/office.ddc --force
