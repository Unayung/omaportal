# Omaportal stream transport

Omaportal keeps OpenSSH, one capture worker per mirror, H.264 or HEVC in Annex B form and Opus stereo at 48 kHz. SSH preserves byte order in each direction. Scheduling can improve application queueing, but it cannot bypass bytes already in the SSH or TCP buffers.

## Negotiation and recovery

Both endpoints require PORTAL2. Install the viewer and host together. Launches go directly to the worker. The bridge rejects unversioned streaming requests before creating a worker.

The request prefixes the existing arguments with `wire2 view` or `wire2 control`. View disables remote input and resize on the host. A pinned request still starts with TARGET or CHOOSE. No launch is replayed for feature discovery. The greeting is one line.

```text
PORTAL2 width height inputAllowed pointsWide pointsHigh reserved
```

`inputAllowed` is 0 or 1 and `reserved` is 0. Pre-greeting errors use `FAIL2 code detail`. The host translates existing native error text at the boundary into `locked`, `asleep`, or `failed`. The viewer treats `locked` and `asleep` as transient for an established stream. A reconnect authenticates a new worker, reconfirms its greeting and starts with fresh frame, geometry, transfer and input state.

## QUIC

A request that begins with `quic PORT` can stream over QUIC, with SSH open beside it. PORT is the viewer's own UDP port. The host opens another one on the address that SSH came to, sends a single byte from there to the viewer's port, and answers with one line. The viewer ignores that byte, and it may as well get lost. But a firewall on the host that only lets answers in now takes the viewer's packets for such, so nobody has to open a port. [`tests/firewall`](../tests/firewall) tries that.

```text
QUIC2 address port fingerprint secret
```

The firewall of a Mac is about programs. If the host's byte gets to a viewer there first, macOS may ask the user whether others can reach it, and it loses what the viewer sends meanwhile. So a viewer on a Mac asks with `quic 0`. When it knows the address, it opens its port, sends a byte to the host and writes `PORT n` to SSH. Only then does the host send its own byte. The viewer goes on when that arrives, and after 400 ms in any case.

The host only knows the address that it has for itself. Behind a NAT, or if somebody shares it with another Tailscale account, the viewer needs another one. So the viewer also tries the address that ssh goes to, at the same port, and keeps what gets through first. It doesn't if ssh goes through another computer.

The viewer connects with TLS 1.3 and accepts only the certificate with that SHA-256 fingerprint. It opens a bidirectional stream with `Q` and the 32 bytes of the secret, both of which the line has in hexadecimal digits. Before that the host sends nothing and takes in no more than a kilobyte. After that it answers to nobody else. Certificate and secret are new for each session. A viewer that isn't connected within 800 ms writes `FALLBACK` to SSH, and both go on there. After two such attempts in a row it asks for SSH right away, for an hour. `QUIC_UNAVAILABLE` means that the host can't listen.

| Stream | From the Mac | From the viewer |
|---|---|---|
| Control, first | The greeting and every record that has no other place | Commands |
| Transfers, last | CLP2, DRG2 and fil2 without files | X |
| Video | VID2 | |
| Pulse | | A and PING |
| Datagrams | AUD2. Lost ones stay lost, and the others get new IDs. | |

Streams can overtake each other, but both ends of a session expect what SSH gives them. So the viewer's side passes on nothing after the greeting until cap2 has come, and cursors use the control stream. Commands and chunks of a transfer begin with a number of eight bytes: how many frames of the other stream the host has to pass on before this one. It is zero for most commands, which don't wait for a large paste. COMMIT, CANCEL and GIVE wait for the chunks before them. Whatever comes after them waits, too. Chunks also wait for `I 0 C`, before which the host takes none.

The host closes the session when SSH ends. If SSH ends on the viewer's side first, that side sends an empty stream and closes the connection if the host doesn't confirm it within 800 ms. Otherwise only SSH lost its network, and the session goes on. A viewer that ends gives its last commands up to 200 ms to arrive. Then it closes the connection, so the host hears of it even without SSH. When either side closes it, the other one still passes on what had arrived by then.

## Forward records

All integers are unsigned big endian. A 44-byte header precedes each payload.

| Offset | Bytes | Field |
|---:|---:|---|
| 0 | 4 | ASCII kind |
| 4 | 4 | Payload bytes in this chunk |
| 8 | 8 | Record ID |
| 16 | 8 | Media presentation time in host microseconds, latest decode ACK turnaround on PNG2, or the number of the clipboard change on CLP2 |
| 24 | 8 | Capture geometry generation |
| 32 | 4 | Total record payload bytes |
| 36 | 4 | Chunk offset |
| 40 | 4 | Age in the writer queue when this chunk was selected, in microseconds |

VID2 carries one Annex B access unit up to 32,000,000 bytes. AUD2 carries one Opus packet up to 1,275 bytes. Its timestamp is the first sample's presentation time, with any offset within a capture buffer computed at 48 kHz. Each media type has an independent sequence starting at one. CUR2 carries remote bounds, cursor size, hotspot and RGBA pixels at twice the logical resolution. CLP2 and DRG2 carry typed clipboard or drag payloads up to 64 MiB. PNG2 echoes the ping ID. NAK2 and END2 are empty. ERR2 carries a typed terminal error. cap2 follows the greeting with the host's version and abilities as text. kpt2 says that the Mac's clipboard changed without sending its content: a byte that says why, 1 for too large and 2 for a folder, and the number of that change in four bytes. With a 3, there is nothing on it, which can also follow C. With a 4, it was copied on another device of the same person, and the Mac hasn't fetched it. ask2 asks for the clipboard that O offered, with the number of that change in four bytes. car2 says where the Mac types next: x, y, width and height in the units of a pointer move, two bytes each, all zero if the app doesn't say. awk2 says with one byte whether the mirrored app, or the one in front on a desktop, keeps the Mac's display on. Then the viewer keeps its own on, too. mnu2 carries a part of the app's menus: a byte with 1 in the first part and 2 in the last, then lines of UTF-8, one for each item, parents first. Tabs separate the depth, a sum of 1 if it can be used, 2 if it leads to more and 4 if it is checked, the modifiers of its shortcut as in K, the character of the shortcut or # and a virtual key code, and the title. lnk2 is a web address that the mirrored app opened, in ASCII. fil2 says that the app began to drag files, while the button is still down: a byte with their number, at most 255, then the first one's name. D asks for them once the pointer has left the window, which ends the drag on the Mac, and DRG2 brings them. If that is impossible, fil2 comes with a zero and a byte that says why: 1 for too large, 2 for a folder. Each D gets one of these answers, in order, so this fil2 waits for the transfers before it. ttl2 says in UTF-8 what the mirrored window is called, after the greeting and whenever that changes. If it changes faster than the viewer reads, only the last title is sent. Unknown lowercase extensions are skippable in a single chunk. Other unknown types fail closed.

Chunks are 16 KiB except for the last. A receiver checks offsets, identity, metadata, lengths and per-kind limits before assembly. At most one video, one cursor and one bulk record can be in assembly concurrently. The host uses a 64,000,000-byte media budget and a separate single bulk transfer. Audio, pongs and rejection notices have priority. A waiting bulk chunk gets a turn after eight non-bulk chunks unless higher priority traffic is pending. Ordinary writes use a dedicated thread with a two-second socket write timeout. Short startup and terminal messages use one nonblocking send. A terminal notice may be lost on a busy socket. Local teardown never depends on its delivery.

## Reverse commands

The reverse side uses newline-delimited commands with a 512-byte line bound. Only X is followed by binary data in PORTAL2.

| Line | Meaning |
|---|---|
| `PING id` | Starts at one and increments every second, independent of video. The viewer disconnects after eight unanswered pings. |
| `A frameID decodeUs` | ACK after decode. The host checks FIFO frame identity before returning credit. |
| `I geometry command` | Existing input or control command using the last presented geometry. Stale presses and pointer moves are ignored. Releases and reset remain valid. |
| `X id total offset length` | Bounded paste chunk followed by length bytes. One assembly per worker. |
| `CANCEL id` | Discard incomplete paste. |
| `COMMIT id geometry` | Require full assembly, matching geometry, active controls and target focus before clipboard import. Recheck focus before sending paste. |
| `GIVE id change` | Answer ask2 with a full assembly, for the change it asked for. An id of 0 answers that there is nothing. |

A host only accepts newer commands if cap2 lists them. `offer` stands for `O kinds change heard`, the packet type P and GIVE. O puts a promise on the Mac's clipboard: 1 for text or 2 for an image, plus 4 if it is a password. The viewer sends it before a click that may open a menu, if the newest copy was made on Linux. Both sides number the changes of their clipboard. O carries the number on Linux, and the last one that CLP2 or kpt2 brought from the Mac. If something newer was copied there, the host ignores the offer. The content follows when an app on the Mac asks for it. The viewer gives it once for each offer, and nothing if Linux's clipboard has changed since. If no app has asked by the end of the session, the Mac's clipboard gets back what was on it before, up to 16 MiB. `text` stands for `T hex` and `L`. `T hex` types up to 20 UTF-16 units of UTF-8 that no key on a US keyboard would, without control characters. `L` asks for car2, which also follows every T. `hevc` stands for `E kind`: 0 for H.264, 1 for HEVC and 2 for HEVC with all colors of all pixels. The next picture starts a new stream, with parameter sets. If the first one was sent before, it comes again. A Mac that can't encode what was asked for sends the next lower kind, so the viewer goes by what arrives. `menu` stands for `N row`. `N 0` asks for mnu2, and another number uses that line of the last list, counted from 1. The host looks up the item it listed there, so a menu that changed since can't make it use a different one. `links` stands for `H 1`, after which the host may send lnk2, and `H 2`, which opens the last one on the Mac after all. `drags` promises fil2. Hosts without it know `D`, too, but then the viewer sends it whenever a button is held outside its window, and only hears back if there are files. `phases` stands for the third number of `W up left phase modifiers`. It is 0 for a wheel. Fingers on a touchpad begin with 1 and go on with 2. Then, 4 says that they left, with their speed in points per second instead of a way. From there, the host lets the app coast by itself, until something else happens. 128 stops it when they are back on the touchpad. The whole gesture goes to the place where it began.

A separate worker prepares one paste at a time. Later typing waits behind its barrier. ACKs, pings and releases of already held controls can proceed. What ask2 asked for has no barrier, since the app that waits for it reads its keys afterwards. An upload for it goes before one for a paste. Focus reset cancels pending work except for an explicit file drop when the same window already has focus again. A separate bounded worker handles publication. Already running OS clipboard helpers can finish after disconnect. Queued and completed work is scoped to the old sender and cannot be replayed into the new session.

Capture keeps its generation through asynchronous encoding and idle refinement. Mapping updates wait for filter and configuration completion. Buffers with mismatched stream identity, dimensions or earlier timestamps are noninteractive until a valid frame is presented. Decoder input is bounded to four queued access units. The decoder preserves reference order and publishes only the latest decoded frame. Queue overflow fails the session rather than skipping arbitrary compressed frames.

## Notifications

`wire2 control notifications` needs Accessibility, but no Screen Recording. It has a connection of its own without PORTAL2 records. The host greets with `NOTIFICATIONS 1` and then writes a line of JSON for each notification that the Mac shows from then on.

```json
{"n":1,"app":"com.apple.mail","name":"Mail","title":"Ann","text":"Lunch at one?"}
```

`n` counts them. If a number comes again, that notification says something else now. `app` is empty if the host can't tell which app it was. The title has up to 200 characters and the text up to 1000. `OPEN n` presses the notification on the Mac if it is still there. `wire2 view` ignores that. The host ends after 100 seconds without any line, so the other side sends `PING` more often than that. An older host answers with FAIL2.

A click then asks for `mirror BUNDLE rate front`. That takes the app's window in front instead of answering CHOOSE if there are several. Only hosts that know notifications know this word.

## Measurements and checks

The launcher still reads the two-number .stats file. A sibling .media file contains per-session counts and timing counters, updated once per second and removed on exit. ACK turnaround uses the host clock from first chunk selection through receipt. The decode mean and maximum queue times use viewer-local intervals. Audio trim and starvation are in milliseconds. No clock synchronization or display scanout timing is inferred.

Use isolated build directories. On Linux set SDL_VIDEO_DRIVER=offscreen and SDL_AUDIO_DRIVER=dummy. Run the Rust tests on both systems. The delayed_paste_does_not_starve_feedback test uses a socket pair and fake clipboard, gates preparation on a ping, throttles 2 MiB of data and checks that ACKs and pings pass before commit and typing. The decode_both_formats test feeds a synthetic IDR through both readers.

For synthetic audio only, set OMAPORTAL_PATTERN_AUDIO=1 in the isolated wire2 pattern worker environment. Set it in the benchmark viewer with SDL_AUDIO_DRIVER=dummy to exercise playout. The default pattern remains silent. No real screen or input is needed. These checks do not validate live ScreenCaptureKit resize behavior, audible quality or the effect of packet loss.
