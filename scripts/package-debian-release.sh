#!/usr/bin/env bash
# Build a native Debian package from this checkout, without installing it.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
[[ "$(dpkg --print-architecture)" == amd64 ]] || { echo 'Only amd64 is supported' >&2; exit 1; }
version="$(sed -n 's/^version = "\([^"]*\)"/\1/p' Cargo.toml | head -1)"
stage="$(mktemp -d "${TMPDIR:-/tmp}/smalltalkai-debian.XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
python3 scripts/build-smalltalkai-paste.py
test -x resources/bin/smalltalkai-paste
cargo build --release --locked --jobs "${CARGO_BUILD_JOBS:-2}" --workspace --bins
app="$stage/usr/lib/smalltalkai"
mkdir -p "$app" "$stage/usr/bin" "$stage/DEBIAN"
for binary in smalltalkai-linux smalltalkai-capture smalltalkai-infer smalltalkai-ctl smalltalkai-settings smalltalkai-reader smalltalkai-readerctl smalltalkai-tts smalltalkai-ocr smalltalkai-reader-hud smalltalkai-vr; do
  install -m755 "${CARGO_TARGET_DIR:-target}/release/$binary" "$app/$binary"
done
"$app/smalltalkai-ctl" assets stage-bundled "$app/bundled-runtimes"
dawn_args=()
if [[ -n "${SMALLTALKAI_PATCHED_ORT:-}" ]]; then
  dawn_args=(--library "$SMALLTALKAI_PATCHED_ORT")
fi
python3 scripts/build-dawn-runtime.py --work artifacts/dawn-runtime-linux \
  --bundle "$app/bundled-runtimes/paddle-webgpu-linux" --jobs "${CARGO_BUILD_JOBS:-2}" "${dawn_args[@]}"
bash scripts/build-sherpa-webgpu.sh "$app/smalltalkai-ctl" "$app/sherpa-webgpu"
install -m755 resources/bin/smalltalkai-paste "$app/"
install -m755 packaging/linux/smalltalkai "$stage/usr/bin/"
ln -s ../lib/smalltalkai/smalltalkai-ctl "$stage/usr/bin/smalltalkai-ctl"
for file in fixtures/parakeet-smoke.wav fixtures/asr/arabic-sa.wav; do
  install -Dm644 "$file" "$app/$file"
done
for file in downloads.json; do install -m644 "assets/catalog/$file" "$app/"; done
install -m644 assets/language/lid.176.ftz "$app/"
for file in android/keyboard/src/main/assets/dict/*; do install -Dm644 "$file" "$app/words/$(basename "$file")"; done
printf 'Installed runtime root; models use the per-user data directory.\n' > "$app/linux-installation"
for file in packaging/linux/*.desktop; do install -Dm644 "$file" "$stage/usr/share/applications/$(basename "$file")"; done
install -d "$stage/usr/share/icons/hicolor"
cp -a icons/hicolor/. "$stage/usr/share/icons/hicolor/"
install -Dm644 packaging/linux/smalltalkai-linux.service "$stage/usr/lib/systemd/user/smalltalkai-linux.service"
install -Dm644 packaging/linux/smalltalkai-server.service "$stage/usr/lib/systemd/user/smalltalkai-server.service"
install -Dm644 LICENSE "$stage/usr/share/doc/smalltalkai/copyright"
install -m644 THIRD_PARTY_NOTICES.md assets/language/ATTRIBUTION.md assets/language/LICENSE-CC-BY-SA-3.0.txt assets/fonts/LICENSE-*.txt "$stage/usr/share/doc/smalltalkai/"
install -m644 android/keyboard/THIRD_PARTY_NOTICES.md "$stage/usr/share/doc/smalltalkai/Keyboard-NOTICES.md"
install -m644 android/keyboard/LICENSE "$stage/usr/share/doc/smalltalkai/Keyboard-LICENSE.txt"
cat > "$stage/DEBIAN/control" <<EOF
Package: smalltalkai
Version: $version
Architecture: amd64
Maintainer: SmallTalkAI contributors
Depends: libasound2t64, libcairo2, libpango-1.0-0, libpangocairo-1.0-0, libpipewire-0.3-0, libsecret-tools, libvulkan1, ffmpeg, xdg-utils, wl-clipboard, xclip, slurp, libatspi2.0-0t64, libxtst6, libxkbcommon0, libwayland-client0, libfontconfig1, libfreetype6
Description: Local speech, reading and OCR with a headless API
EOF
mkdir -p artifacts/linux-release
dpkg-deb --root-owner-group --build "$stage" "artifacts/linux-release/smalltalkai_${version}_amd64.deb"
