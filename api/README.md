# FilePorter API catalog

This directory contains a display-only Swagger UI catalog. FilePorter exposes
Tauri IPC commands, not an HTTP/REST API. The OpenAPI paths are virtual labels
for documentation, and Swagger's **Try it out** actions are disabled.

## View it

From the repository root, serve the static files:

```sh
python3 -m http.server 8080
```

Open <http://localhost:8080/api/>. Internet access is needed to load the pinned
Swagger UI assets; `openapi.json` itself is served locally.

## Keep it current

The generated OpenAPI catalog lists every command registered in
`src-tauri/src/lib.rs`, takes request/response metadata from
`docs/contracts/`, and includes explicitly proposed APIs as `planned`.

```sh
python3 scripts/generate_api_catalog.py
python3 scripts/generate_api_catalog.py --check
```

Implemented API details and Tauri events remain defined by
[`docs/contracts/commands.md`](../docs/contracts/commands.md) and
[`docs/contracts/events.md`](../docs/contracts/events.md).
