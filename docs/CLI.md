# lanslice CLI and local control protocol

`lanslice control [OPTIONS] [DIR]` runs one share session and exposes it over
**JSON lines on stdin and stdout**. It is meant for scripts, agents and desktop
GUIs that want to own a child process instead of talking to a network control
port. All other human-oriented CLI commands keep their normal terminal output.

```sh
lanslice [OPTIONS] [DIR]                 # share: HTTPS web QR + Quick Share
lanslice send [OPTIONS] <FILE>...        # send via Quick Share from the CLI
lanslice control [OPTIONS] [DIR]         # JSON lines control session
```

Examples:

```sh
lanslice control ~/Photos
lanslice control --no-web --name "My Mac" ~/Photos
lanslice control --read-only --no-quick-share --port 8443 ~/Photos
```

## Options

`control` accepts the same sharing options as `lanslice [OPTIONS] [DIR]`:

| Option | Effect in `control` |
| --- | --- |
| `DIR` | Folder to share/receive into (default: current directory). Must exist and be a folder. |
| `--name <NAME>` | Quick Share device name (default: `lanslice (<hostname>)`). |
| `--read-only` | Disable browser uploads and Quick Share receive. |
| `--include-hidden` | Expose dotfiles (symlinks and `.lanslice-*` names stay hidden). |
| `--max-upload <SIZE>` | Per-file browser upload limit. |
| `--port <PORT>` / `-p <PORT>` | Fixed HTTPS web port (default: a free port). |
| `--host <IPV4>` | Address advertised in the QR URL. |
| `--no-quick-share` | Do not start the Quick Share receiver/service; HTTPS web only. |
| `--no-web`, `--receiver-only`, `--receive-only` | Start **only** the Quick Share receiver, without the HTTPS web server. |
| `--no-qr` | Accepted for symmetry; `control` never draws terminal QR codes. |
| `--verbose` | Engine debug logs go to stderr. |

`control` deliberately rejects `--yes` (and `--url-only`): incoming Quick Share
transfers are **never auto-accepted** in control mode; approve or reject each
request explicitly by id. With `--no-web`, `--no-quick-share`, `--read-only`,
`--port`, `--host` and `--max-upload` are rejected because there is no web
server to configure.

All diagnostics and engine logs go to **stderr**. Every stdout line is a single
JSON object (UTF-8, one line, `\n` terminated), including errors.

## Startup

On success the first stdout line is a `ready` event whose `data` has the same
shape as the `status` result. The control loop subscribes to Quick Share and
stats changes before emitting `ready`, and uses the same Quick Share snapshot
for `ready` and the `incoming` baseline, so requests queued around startup are
not missed:

```json
{"type":"event","event":"ready","data":{"protocol":1,"version":"0.2.0-alpha.10","ready":true,"webEnabled":true,"receiverOnly":false,"running":true,"root":"/Users/me/Photos","folderName":"Photos","deviceName":"lanslice (MacBook)","readOnly":false,"includeHidden":false,"maxUpload":null,"url":"https://192.168.1.24:45120/s/<token>/","token":"<token>","qrSvg":"<svg…","fingerprint":"<64 lowercase hex>","certDer":"<base64 DER>","port":45120,"ip":"192.168.1.24","iface":"en0","fallbackLoopback":false,"quickReady":true,"quickAvailable":true,"quickWarning":null,"incoming":[],"quick":{"available":true,"discovering":false,"qrUrl":null,"devices":[],"transfer":null,"incoming":[]}}}
```

In receiver-only mode (`--no-web`), `webEnabled` is `false`, `receiverOnly` is
`true`, and `url`, `token`, `qrSvg`, `fingerprint`, `certDer`, `port`, `ip`,
`iface` and `fallbackLoopback` are `null`; `quick` is the live Quick Share state.

If startup fails (missing folder, busy port, invalid device name, Quick Share
could not start in receiver-only mode), stdout gets one error response with
`id: null`, `ok: false`, `error.code: "start_failed"`, the process exits
non-zero and the error is also printed to stderr:

```json
{"type":"response","id":null,"ok":false,"error":{"code":"start_failed","message":"Directory not found: /tmp/missing"}}
```

## Requests and responses

Send one JSON object per stdin line. Empty lines are ignored. Invalid JSON,
non-object lines, unknown commands and bad parameters return an error response
and do **not** stop the session.

Request shape:

```json
{"id":"1","cmd":"status"}
```

- `id` is optional. Any JSON value is echoed on the matching response; use it
  to correlate concurrent commands. Responses with no matching request have
  `id: null`.
- `cmd` is the command name (case-insensitive; `_` and `-` are equivalent).
  `command` is accepted as an alias for `cmd`.
- Command parameters may be top-level fields or nested under `params` or
  `args`.

Success and error responses:

```json
{"type":"response","id":"1","ok":true,"result":{"…":"…"}}
{"type":"response","id":"1","ok":false,"error":{"code":"not_found","message":"…"}}
```

Unsolicited events are interleaved on stdout at any time:

```json
{"type":"event","event":"quick","data":{"…":"…"}}
```

Clients must ignore unknown event names, response fields and event fields, and
match responses by `id` if they sent one.

### Commands

Aliases are shown in parentheses. Parameter names are exact; boolean params also
accept `"true"`/`"false"`.

| Command | Parameters | Result |
| --- | --- | --- |
| `help` (`?`, `commands`) | optional `topic` (command name/alias) | `protocol`, `transport`, `description`, `commands`, `events`, `errors`, `text` (human-readable summary). With a known `topic`, `commands` is filtered to that entry. |
| `status` (`info`) | none | The `StatusView` shown in `ready` (live Quick Share snapshot, pending `incoming`, URL/QR/fingerprint, flags). |
| `qr` (`share-qr`, `qrcode`) | optional `scope`: `"share"` (default), `"quick"`, `"all"` | Share scope: `{scope:"share", url, svg, fingerprint, certDer}`. Quick scope: `{scope:"quick", url|null, svg|null, active}` from an active Quick Share discovery QR. All scope returns `{scope:"all", share:…|null, quick:…|null}`. Share scope in receiver-only mode returns `web_disabled`. |
| `fingerprint` (`certificate`, `cert`) | none | `{algorithm:"sha256", fingerprint:"<lowercase hex>", certDer:"<base64 DER>"}`. Receiver-only mode returns `web_disabled`. |
| `stats` (`statistics`, `metrics`) | optional `reset: true` | `StatsSnapshot` (`src/stats.rs`, camelCase): totals, rates, directions, active transfers, history and 60 one-second buckets. `reset:true` clears counters first (in-flight transfers survive with rebased bytes). `stats-reset` / `reset-stats` always reset. History paths are local-only and never serialized. |
| `progress` (`activity`) | none | `{quick: QuickStateView|null, stats: StatsSnapshot}`. |
| `quick` (`quick-state`, `state`) | none | Live `QuickStateView`: `available`, `discovering`, `qrUrl`, `devices`, `transfer`, `incoming`. |
| `discover` (`find`, `find-devices`, `discover-devices`, `search`) | optional `qr: true` | Starts nearby Quick Share discovery (clears a completed transfer) and returns the resulting `QuickStateView`. `discover-qr` (`qr-discover`, `find-qr`) forces QR discovery. |
| `stop-discovery` (`discover-stop`, `quick-stop`, `stop-quick`) | none | Stops discovery, clears QR/devices, returns `QuickStateView`. |
| `send` (`quick-send`) | `deviceId` **or** `to` (case-insensitive device name/label/id substring), `paths` (array of absolute file paths; string accepted for one file) | Starts an outbound Quick Share transfer and returns the resulting `QuickStateView` (`transfer` is populated). `paths` must be explicit absolute local file paths selected by the trusted local controller; relative paths are rejected. Symlinks, folders, missing files, >200 files and duplicate basenames (case-insensitive) are rejected. Transfer file entries use the basename, not the absolute path. The engine reopens these paths when sending, so only select files from trusted folders where other writers cannot swap paths between validation and send. |
| `cancel` (`quick-cancel`) | none | Requests cancellation of the active outbound transfer (`transfer.state` becomes `cancelling`, with the existing 6 s fallback to `cancelled`) and returns `QuickStateView`. |
| `approve` (`accept`, `approve-incoming`, `accept-incoming`) | `requestId` (required; aliases `approvalId`, `transferId`, `incomingId`; a correlation `id` is never used as the request id) | Accepts exactly that queued incoming request. Result: `{id, requestId, approved:true, accepted:true, quick}`. Missing/empty/non-string `requestId` → `invalid_request`. Unknown/already handled id → `not_found`. |
| `reject` (`decline`, `reject-incoming`, `decline-incoming`) | same required `requestId` parameter | Declines exactly that queued incoming request. Result: `{id, requestId, approved:false, rejected:true, accepted:false, quick}`. Missing/empty/non-string `requestId` → `invalid_request`. Unknown/already handled id → `not_found`. |
| `shutdown` (`quit`, `exit`, `close`) | none | Flushes final `quick`/`stats` state events, responds `{stopping:true}`, stops the HTTPS server/Quick Share engine and exits `0`. Closing stdin (EOF) or Ctrl+C also flushes final state and stops cleanly. |

When a command needs Quick Share and the engine is absent (`--no-quick-share`,
`--read-only`, or engine startup failure in web mode), it returns the
`quick_unavailable` error.

Approval ids come from the `incoming` array in `status`/`quick`/`ready` or from
`incoming` events. Each request has `{id, from, files, totalBytes, pin}`.
Approving by id is the only way to accept: there is no accept-all command and
`--yes` is rejected. The desktop GUI keeps its persisted trusted-network
auto-accept policy; control mode always asks.

### Events

Events are emitted unsolicited between responses. The control loop coalesces
Quick Share and stats changes and emits them on a ~100 ms tick, so
progress-bearing events are throttled to at most one update per 100 ms.
Commands are handled sequentially: while a command is running (for example
`discover` or `send` awaiting the engine), the loop is not ticking, so events
are best-effort and may be delayed until the command returns. Do not rely on an
event arriving within 100 ms during a command.

On `shutdown`, stdin EOF or Ctrl+C, the loop flushes the final `quick` (and
`incoming` if it changed) and `stats` snapshots before stopping the session.
For `shutdown`, those final events are emitted before the `{stopping:true}`
response.

| Event | `data` |
| --- | --- |
| `ready` | `StatusView` once after startup; subscriptions are established before it and its `incoming` list is the baseline for later `incoming` events. |
| `incoming` | `{incoming: [IncomingRequestView…], added: [IncomingRequestView…], removed: ["id"…]}` whenever the pending approval list changes (request queued/updated or accepted/rejected/expired). |
| `quick` | Full `QuickStateView` whenever discovery, QR, nearby devices, active transfer state/progress, or incoming approvals change. Includes `transfer` with `state`, `pin`, `done`, `ok`, `files`, `totalBytes`, `sentBytes`, `error`. |
| `stats` | Full `StatsSnapshot` whenever session statistics change (browser uploads/downloads and Quick Share sends/receives). |

For example, an agent watching progress receives `quick` events with updated
`transfer.sentBytes`/`state` and `stats` events with aggregate speeds and
history. Browser uploads/downloads only change `stats`.

### Errors

| Code | Meaning |
| --- | --- |
| `parse_error` | Input line was not valid JSON or not a JSON object. |
| `invalid_request` | Missing or malformed command/parameter (for example no `cmd`, `approve` without `requestId`, bad `paths`). |
| `unknown_command` | Unrecognized `cmd`. |
| `web_disabled` | A share QR/fingerprint was requested in receiver-only mode. |
| `quick_unavailable` | Quick Share is not running for this session. |
| `quick_error` | The engine refused to start discovery. |
| `not_found` | Unknown device, approval id, or file path. |
| `bad_request` | Non-absolute send path, invalid path, ambiguous device match, too many files, duplicate basenames, or empty path list. |
| `forbidden` | Symlink or permission denial for a send path. |
| `conflict` | A Quick Share transfer is already in progress. |
| `internal` | Unexpected internal failure (response encoding, QR rendering, file read). |
| `start_failed` | Startup failed before the protocol loop began (fatal, exit non-zero). |

## Session lifetimes and safety

- One session starts per process and stops on `shutdown`, stdin EOF, Ctrl+C or
  process exit. Shutdown is bounded and stops the web server with a short grace
  period and the Quick Share engine with a timeout, mirroring the GUI.
- Web mode reuses `session::start_share_with_stats`; receiver-only mode reuses
  `session::start_receiver_with_stats`; both share one `QuickService` and one
  `Stats` instance, and incoming requests use the same `ReceivePolicy::gui`
  approval queue as the GUI with an empty trusted-network list.
- The URL token, QR SVG, SHA-256 certificate fingerprint and base64 DER
  certificate are returned only to the local parent process over stdio. The
  certificate is generated per session in memory and is never written to the
  shared folder; receiver-only mode has no certificate or web server.
- `send` requires explicit absolute local file paths selected by the trusted
  local controller; relative paths are rejected, and symlinks are rejected.
  The Quick Share engine reopens the selected paths when the transfer starts,
  so there is a check-to-use window: only send files from trusted folders where
  other writers cannot swap paths between validation and send. Absolute paths
  are not echoed in transfer snapshots (file entries use the basename), and
  saved absolute paths stay in memory and are never serialized in `stats`
  events or snapshots.
- Approval decisions require an explicit `requestId` and only affect that
  pending incoming transfer; the request correlation `id` is never reused as
  the approval id.

## Small transcript

```text
> {"id":"1","cmd":"status"}
< {"type":"event","event":"ready","data":{...}}
< {"type":"response","id":"1","ok":true,"result":{"url":"https://…","fingerprint":"…",...}}
> {"id":"2","cmd":"fingerprint"}
< {"type":"response","id":"2","ok":true,"result":{"algorithm":"sha256","fingerprint":"…","certDer":"…"}}
> {"id":"3","cmd":"discover","qr":true}
< {"type":"response","id":"3","ok":true,"result":{"available":true,"discovering":true,"qrUrl":"…","devices":[],...}}
> {"id":"4","cmd":"send","deviceId":"192.168.1.5:4000","paths":["/Users/me/Photos/photo.jpg"]}
< {"type":"response","id":"4","ok":true,"result":{"transfer":{"state":"connecting",...},"devices":[],...}}
> {"id":"5","cmd":"shutdown"}
< {"type":"response","id":"5","ok":true,"result":{"stopping":true}}
```

A GUI can run `lanslice control --no-web --name "My Mac" ~/Downloads/Lanslice`
for a receiver-only process, read `ready`/`incoming`, and answer each request
with `{"id":"<correlation>","cmd":"approve","requestId":"<incoming id>"}` or
`{"cmd":"reject","requestId":"<incoming id>"}`.
