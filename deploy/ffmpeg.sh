#!/bin/sh
# Builds the ffmpeg grain-serve reads stories' clips' frames with
# (crates/grain-serve/src/clip/frames.rs) into $1: FFmpeg $VERSION from its
# release tarball, held to its SHA-256, configured with nothing but what
# that needs. It reads a file (or a pipe), demuxes MP4/MOV and Matroska/
# WebM, decodes H.264, HEVC, VP8 and VP9, scales, keeps a frame a second,
# and writes PPM images to a pipe: no network, no other codec, no device,
# no external library. The Dockerfile builds it into grain-serve's image;
# the test check builds it into its cache (.knotless/workflows/test.yml).
#
#   deploy/ffmpeg.sh /opt/ffmpeg   # then /opt/ffmpeg/bin/ffmpeg
#
# A prefix built by this script as it is now is left as it is. It needs a
# C compiler, make, curl and xz; on x86-64, nasm, for the decoders'
# assembly, which they are several times slower without: installed with
# apt-get where it is missing and apt-get is there.
set -eu

VERSION=7.1.1
SHA256=733984395e0dbbe5c046abda2dc49a5544e7e0e1e2366bba849222ae9e3a03b1

prefix=${1:?usage: deploy/ffmpeg.sh <prefix>}
mkdir -p "$prefix"
prefix=$(cd "$prefix" && pwd)
stamp=$(cksum <"$0")
if [ -x "$prefix/bin/ffmpeg" ] && [ "$(cat "$prefix/.built" 2>/dev/null)" = "$stamp" ]; then
	exit 0
fi
if [ "$(uname -m)" = x86_64 ] && ! command -v nasm >/dev/null && command -v apt-get >/dev/null; then
	apt-get update -qq && apt-get install -y -qq --no-install-recommends nasm >/dev/null
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"
curl -fsSL -o ffmpeg.tar.xz "https://ffmpeg.org/releases/ffmpeg-$VERSION.tar.xz"
echo "$SHA256  ffmpeg.tar.xz" | sha256sum -c - >/dev/null 2>&1 ||
	echo "$SHA256  ffmpeg.tar.xz" | shasum -a 256 -c - >/dev/null
tar xf ffmpeg.tar.xz
cd "ffmpeg-$VERSION"
./configure \
	--prefix="$prefix" \
	--disable-everything \
	--disable-autodetect \
	--disable-network \
	--disable-doc \
	--disable-debug \
	--disable-ffplay \
	--disable-ffprobe \
	--disable-avdevice \
	--disable-swresample \
	--enable-static \
	--disable-shared \
	--enable-protocol=file,pipe \
	--enable-demuxer=mov,matroska \
	--enable-parser=h264,hevc,vp8,vp9 \
	--enable-decoder=h264,hevc,vp8,vp9 \
	--enable-filter=fps,scale,format,null \
	--enable-encoder=ppm \
	--enable-muxer=image2pipe
make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)"
make install
echo "$stamp" >"$prefix/.built"
