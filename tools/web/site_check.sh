#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
# Serves a bundle as the web site does (Apache, tools/web/site.htaccess) and checks that each packed
# copy arrives with its encoding and type and unpacks to the file itself. Ubuntu runners only.
#   bash tools/web/site_check.sh dist/web-editor
set -euo pipefail
WEB="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DIST="$1"
sudo apt-get install -y -q --no-install-recommends apache2 brotli > /dev/null
python3 -m pip install -q --break-system-packages brotli
# not under /tmp: the Apache service has a /tmp of its own
W="$(sudo mktemp -d /var/www/ddc.XXXX)"
sudo chown "$USER" "$W"
v=$(python3 -c "import json,sys; print(json.load(open(sys.argv[1]))['version'])" "$DIST/manifest.json")
python3 "$WEB/bundle_manifest.py" release "$DIST" --tag "v$v" --out "$W/rel"
mkdir -p "$W/www/app/samples"
cp -r "$DIST" "$W/www/app/editor"
head -c 300000 /dev/zero > "$W/www/app/samples/a.ddc"
python3 "$WEB/bundle_manifest.py" site "$W/rel/OpenConstructionDesign-v$v-web.zip" "$W/www/app"
chmod -R a+rX "$W"
sudo a2enmod -q rewrite headers deflate setenvif
# a host that packs everything on the fly: the packed copies must pass untouched
echo 'AddOutputFilterByType DEFLATE application/wasm application/octet-stream application/json text/javascript' \
  | sudo tee /etc/apache2/conf-enabled/ddc-deflate.conf > /dev/null
printf 'Listen 8099\n<VirtualHost *:8099>\nDocumentRoot %s/www\n<Directory %s/www>\nAllowOverride All\nRequire all granted\n</Directory>\n</VirtualHost>\n' "$W" "$W" \
  | sudo tee /etc/apache2/sites-enabled/ddc.conf > /dev/null
sudo apache2ctl configtest
sudo systemctl restart apache2
bad=0
get() { # path, accepted encoding, expected Content-Encoding, expected type, unpacker
  curl -sS -D "$W/h" -o "$W/b" -H "Accept-Encoding: $2" "http://127.0.0.1:8099/app/$1?v=1"
  local enc type
  enc=$(tr -d '\r' < "$W/h" | awk -F': ' 'tolower($1)=="content-encoding" {print $2}')
  type=$(tr -d '\r' < "$W/h" | awk -F': ' 'tolower($1)=="content-type" {print $2}')
  if [ "$enc" = "$3" ] && [[ "$type" == "$4"* ]] && $5 < "$W/b" | cmp -s - "$W/www/app/$1"; then r=ok; else r=WRONG; bad=1; fi
  echo "$r $1 [$2]: $(stat -c %s "$W/b") bytes, encoding '$enc', type '$type'"
}
for e in "br, gzip|br|brotli -dc" "gzip|gzip|gzip -dc" "identity||cat"; do
  IFS='|' read -r accept enc unpack <<< "$e"
  get editor/ddc_web_editor_bg.wasm "$accept" "$enc" application/wasm "$unpack"
  get editor/ddc_web_editor.js "$accept" "$enc" text/javascript "$unpack"
  get editor/i18n/de.json "$accept" "$enc" application/json "$unpack"
  get samples/a.ddc "$accept" "$enc" "" "$unpack"
done
python3 "$WEB/bundle_manifest.py" site-check "$W/www/app" --url http://127.0.0.1:8099/app --version 1 || bad=1
exit $bad
