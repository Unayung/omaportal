# Source license and redistribution

## Omaportal source notice

Omaportal is based on [Frostlight](https://github.com/bgub/frostlight) by bgub
and keeps its license. The following notice applies to the original source of
both throughout this alpha, including its original native code, Rust packages,
scripts, tests and documentation. The [LICENSE](../LICENSE) file contains Mozilla's
[unmodified MPL 2.0](https://www.mozilla.org/en-US/MPL/). Third-party works
retain their own terms and notices. This notice makes no ownership claim
over dependencies, upstream patches or third-party compatibility code.

> This Source Code Form is subject to the terms of the Mozilla Public
> License, v. 2.0. If a copy of the MPL was not distributed with this
> file, You can obtain one at https://mozilla.org/MPL/2.0/.

Keep this notice with the source. Include it with individual files if
separated from the tree. For new source files, a comment with
`SPDX-License-Identifier: MPL-2.0` also identifies the license. See
[Mozilla's guidance](https://www.mozilla.org/en-US/MPL/2.0/FAQ/).
The optional Exhibit B restriction has not been applied.

## Source alpha

Distribute source only as a [reviewed export](source.md). It contains build
recipes and dependency references. It excludes the Cargo registry, native
library archives, compiled apps, experimental sign-in client and local research
patches. Vendoring dependencies or distributing [packages](#packages) adds
obligations.

- Run `python3 scripts/release-preflight --release` from a trusted checkout.
  Add `--tree PATH` to compare a fresh export against that checkout. This
  offline check verifies the MPL text, package license fields, Opus notice,
  selected regression files and lockfile origins. It looks for excluded
  paths, embedded credentials and workstation identifiers. Inspect findings
  locally. A clean result cannot prove authorship, detect every secret,
  check dependency advisories or clear binaries for release.
- Confirm rights for contributed code, inline graphics and fixtures. Keep
  third-party notices intact. The launcher draws inline paths and obtains
  app icons from the connected Mac. Do not bundle users' icons, previews
  or captures with a release.
- Review the lockfile on every dependency update. At this review it
  covered 711 distinct registry package/version pairs, including optional,
  build-only and other-platform dependencies. All had registry checksums
  and declared license metadata. This count is not a binary inventory.

### Local patch and Rust dependencies

`Cargo.toml` patches the old `xattr` dependency of
[zed-async-tar](https://docs.rs/crate/zed-async-tar/0.5.0-zed).
The [local package](../crates/omaportal-launcher/xattr-compat/Cargo.toml) occupies version
0.2.3 and [re-exports](../crates/omaportal-launcher/xattr-compat/src/lib.rs) the registry
[xattr 1.7.0](https://docs.rs/crate/xattr/1.7.0/source/Cargo.toml).
Its one-line adapter contains no upstream implementation. The local version
number alone does not establish provenance or license. Both upstream xattr
versions declare MIT or Apache-2.0. Preserve applicable notices for the
actual linked code. Recheck any change to the adapter separately.

The pinned [GPUI crate](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml)
declares Apache-2.0. Check the exact published crates, including bundled C,
assembly, fonts and data. Preserve [Apache licenses and applicable NOTICE
material](https://www.apache.org/licenses/LICENSE-2.0), MIT, BSD, ISC and
[Unicode](https://www.unicode.org/license.txt) notices as applicable.
Resolve alternative licenses explicitly and honor both sides of combined
licenses, including [ring](https://docs.rs/crate/ring/0.17.14) and
`unicode-ident`. The lockfiles include MPL-2.0 packages `option-ext`,
`cbindgen` and `dwrote`. Determine which actually ship for each target.

### Remote unlock (`omaportal-unlock`)

The optional remote Mac unlock crate (`crates/omaportal-unlock`), its password
prompt (`viewer/password.rs` of the Linux viewer), and the Mac console/modifier
probes (`crates/omaportal-host/mac/UnlockSession.h`, `Unlock.m`, `tests/unlock.m`)
are clean-room MPL-2.0 implementations written from a wire-protocol specification
using pure-Rust cryptographic crates (`aes`, `hmac`, `pbkdf2`, `rsa`, `sha1`,
`sha2`, `num-bigint`, `subtle`, `zeroize`) with no OpenSSL or AGPL dependencies.
The legacy excluded `apple-session/` development directory remains outside the
public manifest.

## Packages

What [`packaging/linux`](../packaging/linux), [`packaging/macos`](../packaging/macos)
and [`packaging/windows`](../packaging/windows) make already comes with

- `source.tar.gz`, the complete source that the programs were built from, as
  the MPL asks.
- `THIRD_PARTY_LICENSES.txt`, with the license files of every crate that Cargo
  links into the programs for that system.
  [`packaging/licenses`](../packaging/licenses) collects them, and lists crates
  that name their license without including its text. For Windows, it adds those of
  mingw-w64 and LLVM, whose startup code and runtime are in every program.
- the [Opus notice](../THIRD_PARTY_NOTICES.md).
- on Linux an FFmpeg of its own. [`packaging/ffmpeg`](../packaging/ffmpeg)
  builds it unchanged from the official archive, without GPL parts, so it is
  under the LGPL 2.1 or later. It is linked dynamically, and anybody can put
  another build of the two libraries in their place. The archive with its source
  has to be offered next to the package. The release workflow does that.

**Before publishing**, a person still has to go through the following. The
workflow only makes a draft.

1. Record exact build inputs, features and targets. Use
   `cargo tree --locked -e features` for each manifest, verbose link logs and the final library
   lists (`otool -L` on macOS or `readelf -d` on Linux). Include static and
   runtime-loaded code that a dynamic library list misses. Supply matching
   notices, licenses and source access for each artifact. Under
   [MPL §§3.1–3.4](https://www.mozilla.org/en-US/MPL/2.0/), preserve notices,
   keep covered source and modifications available under MPL, and tell
   recipients how to obtain that source when distributing executables.
2. **FFmpeg.** The Linux video decoder links libavcodec and libavutil.
   Inspect each real library's `*_license()` and `*_configuration()`
   [API](https://ffmpeg.org/doxygen/trunk/group__lavc__core.html). The ones in
   the package report **LGPL version 2.1 or later**. Check the [applicable
   terms](https://github.com/FFmpeg/FFmpeg/blob/master/COPYING.LGPLv2.1)
   on notices, library replacement or relinking, and source for shipped
   libraries. Those of distributions can differ: the reviewed ones (63.24.100
   and 61.19.100 respectively) reported **GPL version 3 or later** with
   `--enable-gpl` and `--enable-version3`. Never ship these. A package made with
   `./install-linux --package` alone uses them without containing them.
   Reject [nonfree builds](https://ffmpeg.org/doxygen/trunk/md_LICENSE.html).
   Review the patents on H.264 and HEVC in the distribution jurisdictions
   separately. See [FFmpeg's legal guidance](https://ffmpeg.org/legal.html).
3. **Audio.** The Mac links `libopus.a` directly. Linux uses the bundled
   static codec in `opusic-sys 0.7.9`. Its package
   includes a CMake patch. Check the actual bundled tree and options.
   The reviewed Mac and bundled Linux copies match
   [Opus 1.6.1](https://ftp.osuosl.org/pub/xiph/releases/opus/opus-1.6.1.tar.gz)
   COPYING byte for byte. Include that notice with binaries and reverify it
   on upgrades or custom builds. See [Opus licensing](https://opus-codec.org/license/).
4. **Other native components.** On macOS and Windows, `omaportal-sdl` compiles
   [SDL3](https://www.libsdl.org/license.php) (zlib) into the viewer, without
   its hidapi. Its license is in `THIRD_PARTY_LICENSES.txt`. The compiled shaders in
   `windows/shaders` are GPUI's (Apache-2.0). Windows decodes video
   with its own Media Foundation, so its packages have no decoder. On Linux and
   Windows, `openh264-sys2` compiles [OpenH264](https://github.com/cisco/openh264)
   (BSD 2-Clause) into the host, and its notice is in the same file. Cisco pays the
   patent fees only [for the binaries that it hands out
   itself](https://www.openh264.org/faq.html), not for this build. Check
   [Cairo](https://www.cairographics.org/) (LGPL 2.1 or MPL 1.1),
   FreeType, fontconfig, Wayland, xkbcommon, Vulkan and optional desktop
   tools separately. Distinguish system prerequisites from libraries or
   resources actually included. The excluded helper uses
   [OpenSSL](https://openssl-library.org/source/license/). On macOS, check
   [Apple's SDK and distribution agreements](https://developer.apple.com/support/terms/)
   and undocumented display, Accessibility and lock interfaces for the
   intended channel. Local signing does not establish distribution rights.
