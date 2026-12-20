# Live co-editing relay (`ddc-relay`)

The relay gives every edit one global order and forwards it to everyone in the session. It keeps
no database: only the ordered list of edits since it started. A small VPS (1 vCPU, 1–3 GB) is enough.

## Build

```sh
cargo build --release -p ddc-relay
sudo install target/release/ddc-relay /usr/local/bin/
```

## Tokens

`/etc/ddc-relay/tokens.txt`, one token per line with its role (`chmod 600`):

```text
# <token> editor|viewer
4f6c0b7e2d9a41c3b8e5a7d2c1f09e36 editor
a17e5c2b90d84f6ea3c1b7d5e2f8094c viewer
```

Generate tokens with `openssl rand -hex 16`. Viewers receive every edit and can submit none.

## Run as a service

`/etc/systemd/system/ddc-relay.service`:

```ini
[Unit]
Description=ddc-relay
After=network.target

[Service]
ExecStart=/usr/local/bin/ddc-relay --ws 127.0.0.1:8790 --tokens /etc/ddc-relay/tokens.txt
DynamicUser=yes
Restart=on-failure

[Install]
WantedBy=multi-user.target
```

`sudo systemctl enable --now ddc-relay`. The relay listens on localhost only; TLS is added by the proxy.

## TLS with nginx (WebSocket)

```nginx
server {
    listen 443 ssl;
    server_name relay.example.org;
    ssl_certificate     /etc/letsencrypt/live/relay.example.org/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/relay.example.org/privkey.pem;
    location / {
        proxy_pass http://127.0.0.1:8790;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 1h;
    }
}
```

Clients connect to `wss://relay.example.org`. Caddy works too: `relay.example.org { reverse_proxy 127.0.0.1:8790 }`.

## Plain TCP (LAN, optional)

`--tcp 0.0.0.0:8791` also serves newline-delimited frames for desktop peers on the local network.
Outside a trusted LAN put it behind a TLS stream proxy (nginx `stream { ... ssl ... }`) or do not open it.

## Restart

A restart drops the edit list. Peers keep their models; after a restart start a new session from
a saved project file.
