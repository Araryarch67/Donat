#!/usr/bin/env bash
# cargo-apk cannot pack Java code. Compiles android/java into the finished APK and signs it again.
#   ANDROID_HOME=... KEYSTORE_PASS=... android/pack-dex.sh app.apk keystore
set -euo pipefail
apk=$1 ks=$2
here=$(cd "$(dirname "$0")" && pwd)
tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
jar=$(ls -d "$ANDROID_HOME"/platforms/android-[0-9]*/android.jar | sort -V | tail -1)
lib=$(ls -d "$tools"/lib)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
javac --release 8 -Xlint:-options -nowarn -cp "$jar" -d "$tmp/classes" "$here"/java/dev/donat/*.java
java -cp "$lib/d8.jar" com.android.tools.r8.D8 --release --min-api 26 --lib "$jar" --output "$tmp" "$tmp"/classes/dev/donat/*.class
cp "$apk" "$tmp/in.apk"
(cd "$tmp" && "$tools/aapt" add in.apk classes.dex >/dev/null && "$tools/zipalign" -f -p 4 in.apk out.apk)
java -jar "$lib/apksigner.jar" sign --ks "$ks" --ks-pass env:KEYSTORE_PASS --out "$apk" "$tmp/out.apk"
rm -f "$apk.idsig"
