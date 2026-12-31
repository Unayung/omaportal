# Security of the source alpha

Use Omaportal only between trusted accounts on computers you control.
The viewer operates your real login on the other one. A compromised viewer, an SSH key
holder with shell access or another process running as your user can have
much more access than the window on screen suggests.

## Before connecting

1. Limit Remote Login of a Mac to the intended account. On a computer with Linux, let
   SSH in with keys only. The SSH server of Windows takes the password of every account
   on that computer, but by default only from a network that you marked as private. A key
   that one administrator accepts there opens the accounts of all of them. Verify the SSH
   host fingerprint on the other computer before accepting it on the one that you sit at.
   Stop on a changed or unknown key. Check the destination and fingerprint independently.
2. Protect your login, SSH configuration, agent and keys on both. Prefer a
   dedicated passphrase-protected key. A separate key helps revocation.
   By default it still grants shell access. Keep both systems, the SSH
   client and media libraries up to date.
3. On a Mac, grant Screen & System Audio Recording only to the build you trust, and
   Accessibility only for control. Hyprland and Windows ask for no such permission, so
   whoever has a shell there can see and control the desktop. Test with a disposable
   document first. Avoid sensitive work on either device during the test.
4. Unlock the Mac locally, or opt in to remote unlock via `omaportal unlock`
   using Apple Screen Sharing over SSH. Never enter your Mac password into an
   unexpected prompt.

## Installing and updating

The one-line installer and `omaportal update` get a release from the GitHub
repository that published it, over HTTPS, and compare it with the checksums
there. That detects damage. It doesn't protect against somebody who can publish
releases in that repository. Each package contains the source that it was built from. To
rely on none of this, [build it yourself](docs/install.md#from-source).

Other computers get their programs from yours over SSH. A Mac signs its app with a key
that never leaves it. Whoever controls your account here can replace what is installed
there, just as they can run anything else in your account there.

## Trust boundaries

- **SSH.** Viewer traffic and queries run over OpenSSH. The client checks
  destinations and request words, uses batch mode and strict host-key
  checking, and disables agent, X11 and configured port forwarding.
  SSH configuration, proxy commands, executable search paths and the
  remote shell are still trusted. Never expose the bridge or its binary
  protocol through an unauthenticated listener. The peer supplies media,
  clipboard data, icons and other input to local parsers and native codecs.
- **QUIC.** Mirrors stream over UDP where they can, encrypted with TLS 1.3. The
  other computer opens a port for each of them on the address that SSH came to.
  Both sides recognize each other by what they exchanged over SSH: the viewer by
  the host's certificate, the host by a secret, which are new for each session.
  Nobody else gets an answer beyond that certificate. The host first sends a
  byte to the viewer's port, so a firewall that only lets answers in lets this
  viewer in, and nobody else. Mirrors use SSH alone where UDP doesn't get
  through, or with `OMAPORTAL_TRANSPORT=ssh`.
- **Local processes.** The Linux manager, Mac query and stream bridges, and
  optional remote-unlock pointer relay (`$XDG_RUNTIME_DIR/omaportal/unlock-<id>.sock`)
  use Unix sockets with private directories and same-user peer checks. The Linux
  manager can keep an authenticated SSH connection open and lend it to
  viewers. Treat its control sockets and any active unlock socket like the
  active SSH login. The tray uses the session D-Bus. These checks do not
  distinguish trusted programs from other programs running under the same
  account. Keep user directories, the runtime directory, service definitions
  and installed helpers private and writable only by trusted users.
- **Input.** Desktop control acts on the shared desktop. Window targeting
  checks process and window identity, geometry and focus where applicable.
  Focus can change between checking and delivering input. Menus, dialogs,
  keyboard shortcuts and drag operations can affect other windows. When
  `omaportal-unlock` is running, main-display desktop clicks and drags are
  delivered over Apple Screen Sharing's encrypted control channel, which can
  also interact with macOS TCC and Gatekeeper dialogs (set
  `OMAPORTAL_UNLOCK_INPUT=0` to keep clicks on `CGEventPost` only). Avoid
  concurrent local input. Use `--view-only` to suppress remote input
  and transfers. Opening an app or creating a virtual display can still
  change the desktop. An SSH user can request a different session.
- **Who is connected.** A viewer tells the other computer the name of yours. Linux shows
  it there with [a way to end the
  connection](docs/linux-computers.md#who-uses-your-computer), and macOS shows by itself
  that somebody sees the screen. Windows shows neither. That is information, not
  protection: anyone with a shell can leave the name out, give another one or stop the
  program that shows it.
- **Links.** If you choose so in the setup, the Mac can open pages in the
  Linux browser: one for each click or key in a mirror, within seconds of it,
  and only `http` and `https`. Linux can have the Mac open that page itself.
- **Clipboard and files.** Transfers are enabled by default for interactive
  streams. Either endpoint can replace clipboard contents. A connected
  viewer trusts incoming clipboard messages without asking separately for
  each one. The Mac sends what is copied within two seconds of input from
  the viewer, with a shortcut or from a menu. It announces other changes
  without their content, and never sends what a password manager marked as
  concealed. Linux content crosses when you paste it, or when an app on the
  Mac reads the clipboard after you opened a menu there. That can be one that
  watches the clipboard. Each such click offers what Linux has at that moment
  once, and never files. Copying something else on Linux ends the offer.
  Verify the selection before pasting and treat received files as untrusted.
  Disable **Clipboard and files** or use `--no-clipboard` when unnecessary.
- **Notifications.** While connected, the Mac sends the titles and texts of
  the notifications that it shows, over SSH. Linux shows those of apps that you
  used from there, drops the others unless you chose all apps, and stores none.
  Your desktop may keep a history or show them on its lock screen, and they can
  contain sign-in codes. **Settings → Notifications** turns them off for a
  Mac.
- **iPhone.** On a cable, `omaportal-iphone` uses the trust that the phone gave this
  computer, as any program of your account can. For the network, the two make keys of
  their own. This computer keeps them in `~/.local/share/omaportal/phones`, for your
  account only, until you remove the phone. Whoever has them can see and control the phone
  in the same network. What is copied on the phone while its window is open comes here
  without a question. All of this needs Developer Mode, which makes the phone less secure.
- **Physical access.** Anyone at the other computer can see or interfere with the shared
  login session. Closing a viewer does not lock it.

## If you suspect exposure

Disconnect viewers, secure both computers and verify the Mac lock locally.
End any remaining SSH connections and independent screen shares. Revoking
a key prevents future authentication with that key but leaves established
sessions to be closed separately. Revoke affected keys and permissions,
rotate exposed credentials from a trusted device, and check clipboard
history, staged files, logs and notifications on both ends.

## Reporting a security issue

This alpha has no published private reporting address. Use a verified
private maintainer channel if one is available. Otherwise, request a
private channel without posting sensitive details. Include the revision,
OS versions, affected mode, expected and observed behavior and a minimal
example using synthetic data. Omit credentials, SSH configuration, network
identifiers, personal paths, screenshots, clipboard contents and raw logs.
