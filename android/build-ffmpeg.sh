#!/usr/bin/env bash
# Builds a static ffmpeg program for one Android target, with mbedtls for https streams, and
# puts it at android/libs/<abi>/libffmpeg.so: Android only runs programs installed with the
# app, and it installs only files named lib*.so from the APK.
# Usage: android/build-ffmpeg.sh <rust target>   (needs ANDROID_NDK_ROOT, curl, cmake, make)
set -euo pipefail
FFMPEG=7.1.1
MBEDTLS=3.6.4
API=26
case "$1" in
  aarch64-linux-android)   ABI=arm64-v8a;   ARCH=aarch64; CC=aarch64-linux-android$API-clang; EXTRA="" ;;
  armv7-linux-androideabi) ABI=armeabi-v7a; ARCH=arm;     CC=armv7a-linux-androideabi$API-clang; EXTRA="--cpu=armv7-a --enable-neon" ;;
  x86_64-linux-android)    ABI=x86_64;      ARCH=x86_64;  CC=x86_64-linux-android$API-clang; EXTRA="--disable-x86asm" ;;
  *) echo "unknown target $1"; exit 1 ;;
esac
ROOT=$(pwd)
TC="$ANDROID_NDK_ROOT/toolchains/llvm/prebuilt/linux-x86_64/bin"
WORK="$ROOT/target/ffmpeg-build/$1"
PREFIX="$WORK/prefix"
mkdir -p "$WORK" && cd "$WORK"

curl -fsSL "https://github.com/Mbed-TLS/mbedtls/releases/download/mbedtls-$MBEDTLS/mbedtls-$MBEDTLS.tar.bz2" | tar xj
cmake -S "mbedtls-$MBEDTLS" -B mbedtls-build -DCMAKE_TOOLCHAIN_FILE="$ANDROID_NDK_ROOT/build/cmake/android.toolchain.cmake" \
  -DANDROID_ABI=$ABI -DANDROID_PLATFORM=$API -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$PREFIX" \
  -DENABLE_PROGRAMS=OFF -DENABLE_TESTING=OFF -DUSE_SHARED_MBEDTLS_LIBRARY=OFF > /dev/null
cmake --build mbedtls-build -j"$(nproc)" --target install > /dev/null

curl -fsSL "https://ffmpeg.org/releases/ffmpeg-$FFMPEG.tar.xz" | tar xJ
cd "ffmpeg-$FFMPEG"
./configure --target-os=android --arch=$ARCH --enable-cross-compile $EXTRA \
  --cc="$TC/$CC" --cxx="$TC/$CC++" --ar="$TC/llvm-ar" --nm="$TC/llvm-nm" --ranlib="$TC/llvm-ranlib" --strip="$TC/llvm-strip" \
  --pkg-config=false --extra-cflags="-I$PREFIX/include" --extra-ldflags="-L$PREFIX/lib" \
  --enable-static --disable-shared --enable-pic --enable-gpl --enable-version3 --enable-mbedtls \
  --disable-ffplay --disable-ffprobe --disable-doc --disable-debug --disable-avdevice --disable-vulkan --disable-indevs --disable-outdevs \
  > /dev/null
make -j"$(nproc)" ffmpeg > /dev/null
"$TC/llvm-strip" ffmpeg
mkdir -p "$ROOT/android/libs/$ABI"
cp ffmpeg "$ROOT/android/libs/$ABI/libffmpeg.so"
ls -la "$ROOT/android/libs/$ABI/libffmpeg.so"
