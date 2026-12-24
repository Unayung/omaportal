# Linux video decoding

The [packages](install.md#linux) of a release have their own **libavcodec and
libavutil**, with FFmpeg’s native `h264` and `hevc` decoders and VAAPI. They only
serve Frostlight. If you [build it yourself](install.md#from-source), it uses
the libraries of your distribution, which need the same two decoders. A
command-line FFmpeg executable may use different libraries.

## Which format a mirror uses

The viewer asks the Mac for HEVC if FFmpeg has a native `hevc` decoder, and
gets H.264 if either side lacks it. On the Mac, HEVC takes a fraction of the
time to compress and stays smooth on slow networks. It also has no trouble
with windows larger than H.264 allows. Set `FROSTLIGHT_CODEC=h264` to do
without it, for example if a graphics driver decodes it badly.

Both formats usually keep color at half the resolution of brightness. Thin
colored text gets softer from that. **Settings → Sharp colors** or `--sharp`
asks for all colors of all pixels. Few graphics chips decode that, so expect
your processor to do it.

Started from a terminal, the viewer prints what VAAPI decodes, such as
`HEVC VAAPI decoded 3024x1964`.

## From the decoder to the screen

With VAAPI, a decoded picture stays in graphics memory. The viewer draws it
from there with OpenGL ES or OpenGL 3 and later, which SDL picks by default.
If the driver can’t share pictures that way, the viewer copies them. SDL’s
other renderers work, too, with one more copy.

If the graphics chip fails, your processor takes over. It needs every picture
since the last complete one for that, so the viewer keeps up to 120 of them or
32 MiB. The Mac may send more than that in one go, for example while a video
plays. Then the viewer reconnects, which takes a moment longer.

## Checking your FFmpeg

The installer runs the viewer’s `--test` check without a display, login or
connection. To repeat it after installation, run

```sh
"$HOME/.local/lib/frostlight/frostlight" --test
```

Success prints `Logical key mapping OK` after checking the keys and decoding
a synthetic BT.709 frame in software. The viewer needs a picture immediately
from the first packet so it can acknowledge that frame. On Fedora 44 we saw
OpenH264 buffer the first frame and lose color metadata. A build offering
only `libopenh264` cannot pass this check. Forcing software decoding with
`FROSTLIGHT_DECODER=software` bypasses VAAPI but still needs the native
decoders.

## Private software decoder for a local source install

If matching packages are unavailable, build a minimal shared FFmpeg in a
dedicated, permanent directory owned by your user. The following recipe was
tested with FFmpeg 7.1.6 on ARM64. Use a maintained release from a trusted
source and verify the archive before unpacking. You need a C toolchain,
Make and, on x86, NASM. This build omits hardware acceleration and programs.

Start in a fresh FFmpeg source directory. Use an absolute prefix with no
spaces, commas or colons. Keep the prefix and its parents protected from
writes by other users. Do not use a shared or temporary directory.

```sh
prefix="$HOME/.local/opt/frostlight-ffmpeg"
mkdir -p -m 700 "$prefix"
./configure --prefix="$prefix" --disable-autodetect --disable-everything \
  --disable-programs --disable-doc --disable-network --disable-avfilter \
  --disable-avformat --disable-avdevice --disable-swscale --disable-swresample \
  --enable-decoder=h264,hevc --enable-shared --disable-static
make -j2 && make install
```

Then, from the Frostlight **source** directory, use a clean build environment
with the normal [build prerequisites](install.md). The subshell selects the
headers and libraries at build time and embeds the directory for later desktop
launches. No system library replacement or global `LD_LIBRARY_PATH` is needed.

```sh
(
  prefix="$HOME/.local/opt/frostlight-ffmpeg"
  unset CARGO_ENCODED_RUSTFLAGS LD_LIBRARY_PATH
  export PKG_CONFIG_PATH="$prefix/lib/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}"
  export RUSTFLAGS="-C link-arg=-Wl,-rpath,$prefix/lib"
  pkg-config --variable=prefix libavcodec
  pkg-config --variable=prefix libavutil
  ./install-linux
)
"$HOME/.local/lib/frostlight/frostlight" --test
```

Both prefixes printed by `pkg-config` should point to your private build.
`CARGO_ENCODED_RUSTFLAGS` takes precedence over `RUSTFLAGS`, so the example
clears it locally. The embedded path is specific to this machine. For
packages, [`packaging/linux`](install.md#the-linux-package) does this instead. Keep that directory
available, update FFmpeg for security fixes, and rebuild Frostlight if you
move the prefix or change library majors.
