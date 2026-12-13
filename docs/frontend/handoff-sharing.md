# Frontend handoff: sharing (resume, keep awake, speed, free space, own address)

Types are in `/bindings` (`TransferState`, `InterruptReason`,
`TransferStateChanged`, `TransferProgress`, `Settings`, `SettingsPatch`,
`Capabilities`, `DeviceSelf`). Full contract notes:
`docs/contracts/0.7.0/sharing.md`.

## Send screen and Transfers & Inbox (both sides)

**New states.** `transfer://state` can now be `interrupted` or `resuming`.

```json
{ "transferId": "tx-1a2b3c4d", "state": "interrupted", "reason": "connectionLost",
  "error": { "code": "E_PEER_DISCONNECTED", "retryable": true,
             "message": "Lost contact with DESKTOP-OPS-02: nothing was heard for a while. It can continue where it stopped.",
             "details": { "reason": "connectionLost" } } }
{ "transferId": "tx-1a2b3c4d", "state": "resuming" }
```

- Show `interrupted` as paused, not failed: keep the progress bar at its last
  value, show `error.message`, and offer **Resume** (`transfer_resume`) and
  **Cancel** (`transfer_cancel`). Suggested short labels by `reason`:
  `connectionLost` "Connection lost", `networkLost` "Wi-Fi or network
  lost", `peerQuit` "The other computer closed FilePorter", `slept` "This
  computer slept", `appClosed` "FilePorter was closed".
- The sender retries by itself for 10 minutes (you'll see `resuming` then
  `interrupted` again while the other computer is away). Resume is still
  useful: it retries at once. It works on the receiving side too.
- `resuming`: "Reconnecting…" (indeterminate). Then `transferring` as usual.
- History rows (`transfers_list`) carry the same `reason` while
  `interrupted`; show the Resume button there too. After an app restart,
  transfers that were running come back as `interrupted` / `appClosed`.
- `transfer_resume` errors: `E_NOT_FOUND` "can't be resumed any more" →
  offer **Retry** instead (sends everything again); `E_PROTOCOL_MISMATCH`
  (other computer is older) → offer Retry; `E_PEER_DISCONNECTED` → "not
  reachable right now".

```ts
await invoke("transfer_resume", { req: { transferId } }); // -> null
```

**Progress.** `transfer://progress` now always carries a smoothed
`bytesPerSecond` and `secondsLeft` once data moves, and
`resumedFromBytes` on a resumed session:

```json
{ "transferId": "tx-1a2b3c4d", "deviceId": "dev-8b20e4f1",
  "bytesDone": 64424509440, "totalBytes": 75161927680, "filesDone": 0, "fileCount": 1,
  "bytesPerSecond": 61000000, "secondsLeft": 176, "resumedFromBytes": 64424509440,
  "currentItem": "Backups/disk.img" }
```

Show "48 MB/s · about 3 min left", and on resume "Resumed at 60 GB" (from
`resumedFromBytes`). The first event of a session may lack the speed; show
"Starting…".

**Keep awake note.** If `platform_capabilities().keepAwake` and the setting
are on, say on the Send and Transfers screens: "This computer stays awake
while files move. Closing the lid still puts it to sleep; the transfer
resumes when it wakes."

## Incoming card (receiver)

- `transfer_accept` can now fail with `E_DISK_FULL`; the card stays open.
  Show the message and let the user pick another folder or free space, then
  call `transfer_accept` again:

```json
{ "code": "E_DISK_FULL", "retryable": true,
  "message": "There isn't enough free space for this transfer: it needs 4.2 GB and 1.1 GB is free. Free up space or choose another folder.",
  "details": { "neededBytes": 4200000000, "freeBytes": 1100000000 } }
```

- Without `destFolderId`, files go to the default receive folder from
  Settings (or Downloads). `defaultDest` on the card already shows it.
- A transfer resumed more than 24 h after it was accepted shows the card
  again (same `transferId`). It always continues into its original folder,
  so hide the folder picker if you can tell (a card for a `transferId`
  already in history).

## Devices screen (manual add)

Show this computer's own address so the user can type it on the other one:

```ts
const me = await invoke("device_self");
// { deviceId: "dev-8b20e4f1", name: "Alex's MacBook Air",
//   addresses: ["192.168.1.24", "fd00::1c2b"], port: 47800 }
```

Display `addresses[0]` (and the rest under "Other addresses") with `port`
when it isn't 47800. `addresses` may be empty (no network).

## Settings screen

New fields in `settings_get` / `settings_set`:

```json
{ "keepAwakeDuringTransfers": true, "bandwidthLimitKbps": 0, "defaultReceiveFolderId": "fld-9c1d2e3f" }
```

- "Keep this computer awake during transfers" toggle →
  `keepAwakeDuringTransfers` (hide or disable when
  `capabilities.keepAwake` is false).
- "Limit upload speed" → `bandwidthLimitKbps` in kilobits per second
  (`0` = no limit). E.g. 10 MB/s = 80000. Applies to running transfers at
  once.
- "Save received files to" → `defaultReceiveFolderId`: a granted folder ID
  from `folders_list`, or `""` for Downloads (the field is then absent in
  the response). An unknown ID fails with `E_NOT_FOUND`.

## Capabilities

`resumableTransfers` is now `true`; new `keepAwake` (true on macOS and
Windows, on Linux when `systemd-inhibit` exists).
