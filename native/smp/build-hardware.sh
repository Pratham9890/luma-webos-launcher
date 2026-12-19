#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
if [ -z "${WEBOS_NDK:-}" ]; then WEBOS_NDK="$ROOT/.build/toolchain/arm-webos-linux-gnueabi_sdk-buildroot"; fi
SYSROOT="$WEBOS_NDK/arm-webos-linux-gnueabi/sysroot"
CC="$WEBOS_NDK/bin/arm-webos-linux-gnueabi-gcc"
OUT="$ROOT/.build/hardware-wallpaper"
mkdir -p "$OUT"
# Two players with one C interface. The Starfish pipeline (the one LG's own apps
# use) puts B-frames back into display order. NDL is a low-latency path that shows
# frames in decode order, so clips with B-frames jump back and forth on it; it stays
# as the fallback for firmware where Starfish freezes after one frame (seen on a C1).
SDL_DIR=${WEBOS_SDL_RUNTIME:-"$ROOT/.build/sdl-webos"}
V="$ROOT/native/smp/vendor"
OBJ="$OUT/smp-objects"
mkdir -p "$OBJ"
for source in "$ROOT/native/smp/luma_hwplayer.c" "$V/json_scan.c" "$V/pacer.c" \
    "$V/smp_payload.c" "$V/smp_player.c" "$V/strbuf.c"; do
    "$CC" --sysroot="$SYSROOT" -O2 -fPIC -D__WEBOS__ -I"$SDL_DIR/include/SDL2" -I"$V" \
        -c "$source" -o "$OBJ/$(basename "$source" .c).o"
done
CXX="$WEBOS_NDK/bin/arm-webos-linux-gnueabi-g++"
"$CXX" --sysroot="$SYSROOT" -O2 -fPIC -std=c++17 -I"$V" \
    -I"$SYSROOT/usr/include/starfish-media-pipeline" -c "$V/smp_api.cpp" -o "$OBJ/smp_api.o"
"$CXX" --sysroot="$SYSROOT" -shared -Wl,-soname,libluma_smpplayer.so \
    -o "$OUT/libluma_smpplayer.so" "$OBJ"/*.o \
    -L"$SYSROOT/usr/lib" -L"$SDL_DIR/lib" -lplayerAPIs -lSDL2 -lpthread -ldl \
    -Wl,-rpath,\$ORIGIN
"$CC" --sysroot="$SYSROOT" -O2 -fPIC -D__WEBOS__ \
    -I"$SYSROOT/usr/include/libndl-media" \
    -shared -Wl,-soname,libluma_hwplayer.so \
    -o "$OUT/libluma_hwplayer.so" "$ROOT/native/smp/luma_ndlplayer.c" \
    -L"$SYSROOT/usr/lib" -lNDL_directmedia -lpthread -ldl
export PKG_CONFIG_SYSROOT_DIR="$SYSROOT"
export PKG_CONFIG_LIBDIR="$SYSROOT/usr/lib/pkgconfig:$SYSROOT/usr/share/pkgconfig"
GST_CFLAGS=$(pkg-config --cflags gstreamer-app-1.0)
GST_LIBS=$(pkg-config --libs gstreamer-app-1.0)
"$CC" --sysroot="$SYSROOT" -O2 $GST_CFLAGS "$ROOT/native/smp/luma_demux.c" -o "$OUT/luma-demux" $GST_LIBS
file "$OUT/libluma_hwplayer.so" "$OUT/libluma_smpplayer.so" "$OUT/luma-demux"
