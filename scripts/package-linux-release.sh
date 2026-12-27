#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
choice="${1:-all}"
case "$choice" in
  fedora|arch|ubuntu) distros=("$choice") ;;
  all) distros=(fedora arch ubuntu) ;;
  *) echo "usage: $0 [fedora|arch|ubuntu|all]" >&2; exit 2 ;;
esac
# A light default that leaves the computer usable; raise it for a faster build.
cpus="${SMALLTALKAI_BUILD_CPUS:-2}"
memory="${SMALLTALKAI_BUILD_MEMORY:-4g}"
out=${SMALLTALKAI_PACKAGE_OUTPUT:-"$root/artifacts/linux-release"}
mkdir -p "$out"
if [[ "$(uname -m)" != x86_64 ]]; then
  echo 'Linux packages are currently built for x86_64 only' >&2
  exit 1
fi
version="$(awk '/^\[package\]/{pkg=1; next} pkg && /^version = /{gsub(/["\r]/, "", $3); print $3; exit}' "$root/Cargo.toml")"
snapshot="$out/.build-source"
source_archive_tmp="$out/.smalltalkai-$version-source.tar.gz"
source_archive=""
source_hash_file="$out/.source-sha256"

cleanup() {
  python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1], ignore_errors=True)' "$snapshot"
}
trap cleanup EXIT

mkdir -p "$snapshot"
source_date_epoch="${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct 2>/dev/null || date +%s)}"
# Use tracked paths so release archives cannot absorb local configuration,
# downloads, or other files from the working directory.
git -C "$root" ls-files --cached --deduplicate -z -- . \
  ':!target' ':!external' ':!.codex' ':!.agents' ':!.claude' ':!.vscode' ':!.idea' \
  ':!lcov.info' ':!.env' ':!artifacts' \
  ':!desktop/settings/gen' ':!resources/bin' | tar -C "$root" \
  --mtime="@$source_date_epoch" --no-recursion \
  --owner=0 --group=0 --numeric-owner \
  --exclude='__pycache__' --exclude='*.pyc' \
  -czf "$source_archive_tmp" --null -T -
tar -xzf "$source_archive_tmp" -C "$snapshot"
sha256sum "$source_archive_tmp" | awk '{print $1}' > "$source_hash_file"
source_archive="$out/smalltalkai-$version-source-$(cut -c1-12 "$source_hash_file").tar.gz"
mv -f "$source_archive_tmp" "$source_archive"

if ! command -v podman >/dev/null 2>&1; then
  echo 'podman is required; install rootless Podman and retry' >&2
  exit 1
fi

build_one() {
  local distro="$1"
  local image="localhost/smalltalkai-linux-builder-$distro"
  local source_volume="smalltalkai-linux-$distro-work"
  local -a runtime_args=()
  local -a build_args=(--env "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-$cpus}")
  printf 'Source archive: %s sha256=%s\n' \
    "$(basename "$source_archive")" "$(cat "$source_hash_file")" > "$out/BUILD-INFO-$distro.txt"
  printf 'Runtimes: bundled Parakeet Vulkan, Sherpa CPU, and Dawn. NVIDIA runtimes are optional.\n' >> "$out/BUILD-INFO-$distro.txt"
  if [[ -n "${SMALLTALKAI_PATCHED_ORT:-}" ]]; then
    local ort_library
    ort_library="$(realpath -e -- "$SMALLTALKAI_PATCHED_ORT")"
    test -f "$ort_library"
    runtime_args=(--mount "type=bind,source=$ort_library,target=/patched-onnxruntime.so,ro")
    printf 'Patched ONNX Runtime sha256=%s\n' "$(sha256sum "$ort_library" | cut -d' ' -f1)" >> "$out/BUILD-INFO-$distro.txt"
  fi
  if [[ -n "${SMALLTALKAI_BUILD_CORE:-}" ]]; then
    build_args=(--env "CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-1}" --env "SMALLTALKAI_BUILD_CORE=$SMALLTALKAI_BUILD_CORE")
  fi
  if [[ "${SMALLTALKAI_REUSE_BUILDER:-0}" == 1 ]] && podman image exists "$image"; then
    echo "Reusing local builder: $image"
  else
    podman build --pull=always "--memory=$memory" --cpu-period=100000 --cpu-quota="$((cpus * 100000))" --jobs=1 \
      -f "$root/packaging/linux/$distro/Containerfile" \
      -t "$image" "$root"
  fi
  podman volume inspect "$source_volume" >/dev/null 2>&1 || podman volume create "$source_volume" >/dev/null
  podman run --rm "--memory=$memory" "--cpus=$cpus" --userns=keep-id:uid=1000,gid=1000 --user 1000:1000 \
    --security-opt label=disable \
    "${runtime_args[@]}" "${build_args[@]}" \
    -v "$source_volume:/work:rw" \
    -v "$snapshot:/source:ro" -v "$out:/out:rw" \
    --entrypoint /usr/bin/bash "$image" /source/packaging/linux/container-build.sh "$distro"

  local package package_mount smoke_image install
  local -a smoke_images
  case "$distro" in
    fedora)
      package="$out/smalltalkai-$version-$(awk '/^Release:/{print $2}' "$root/packaging/linux/fedora/smalltalkai.spec" | sed 's/%{?dist}/.fc44/').x86_64.rpm"
      package_mount=/package.rpm
      smoke_images=(quay.io/fedora/fedora:44)
      install="dnf -y install python3 binutils shadow-utils util-linux $package_mount" ;;
    arch)
      package="$out/smalltalkai-$version-$(sed -n 's/^pkgrel=//p' "$root/packaging/linux/arch/PKGBUILD")-x86_64.pkg.tar.zst"
      package_mount=/package.pkg.tar.zst
      smoke_images=(docker.io/library/archlinux:base)
      install="pacman -Syu --noconfirm python binutils shadow util-linux && pacman -U --noconfirm $package_mount" ;;
    ubuntu)
      package="$out/smalltalkai_$(sed -n 's/^Version: //p' "$root/packaging/linux/ubuntu/control")_amd64.deb"
      package_mount=/package.deb
      # One package for all of them, so it is installed on each.
      smoke_images=(docker.io/library/ubuntu:24.04 docker.io/library/ubuntu:26.04 docker.io/library/debian:13)
      install="apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends python3 binutils $package_mount" ;;
  esac
  test -f "$package"
  for smoke_image in "${smoke_images[@]}"; do
    podman run --rm "--memory=$memory" "--cpus=$cpus" --user 0:0 \
      --security-opt label=disable \
      -v "$package:$package_mount:ro" \
      -v "$snapshot/scripts/test-linux-package.py:/smoke/scripts/test-linux-package.py:ro" \
      -v "$snapshot/scripts/settings_api.py:/smoke/scripts/settings_api.py:ro" \
      --entrypoint /usr/bin/bash "$smoke_image" -lc "$install && useradd -m tester && runuser -u tester -- python3 /smoke/scripts/test-linux-package.py"
    echo "Smoke test passed on $smoke_image"
  done

  local image_id toolchain package_hash
  image_id="$(podman image inspect --format '{{.Id}}' "$image")"
  toolchain="$(podman run --rm "--memory=$memory" "--cpus=$cpus" --userns=keep-id:uid=1000,gid=1000 --user 1000:1000 \
    --entrypoint rustc "$image" --version)"
  package_hash="$(sha256sum "$package" | cut -d' ' -f1)"
  printf '%s\n' \
    "$distro image=$image" \
    "$distro image_id=$image_id" \
    "$distro toolchain=$toolchain" \
    "$distro package=$(basename "$package") sha256=$package_hash" \
    "$distro smoke=PASS (${smoke_images[*]})" >> "$out/BUILD-INFO-$distro.txt"
}

for distro in "${distros[@]}"; do
  build_one "$distro" 2>&1 | tee "$out/$distro-build.log"
done

for distro in fedora arch ubuntu; do
  if [[ -f "$out/BUILD-INFO-$distro.txt" ]]; then
    cat "$out/BUILD-INFO-$distro.txt"
  fi
done > "$out/BUILD-INFO.txt"

find "$out" -maxdepth 1 -type f \( -name 'smalltalkai-*.rpm' -o -name 'smalltalkai-*.pkg.tar.zst' \
  -o -name 'smalltalkai_*.deb' -o -name 'smalltalkai-*-source-*.tar.gz' \) -printf '%f\n' | sort |
while IFS= read -r filename; do
  (cd "$out" && sha256sum "$filename")
done > "$out/SHA256SUMS"

printf 'Linux packages are in %s\n' "$out"
