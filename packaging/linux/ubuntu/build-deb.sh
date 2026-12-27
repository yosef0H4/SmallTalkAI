#!/usr/bin/env bash
# Turns the staged /usr folder into a .deb for Ubuntu and Debian.
set -euo pipefail

stage="$(realpath -e -- "${1:?expected the staged package folder}")"
out="$(realpath -e -- "${2:?expected the output folder}")"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/smalltalkai-deb.XXXXXXXX")"
trap 'rm -rf -- "$work"' EXIT
cp -a "$stage" "$work/root"
root="$work/root"

mkdir -p "$root/usr/share/doc" "$root/DEBIAN" "$work/debian"
mv "$root/usr/share/licenses/smalltalkai" "$root/usr/share/doc/smalltalkai"
rmdir "$root/usr/share/licenses"
mv "$root/usr/share/doc/smalltalkai/LICENSE" "$root/usr/share/doc/smalltalkai/copyright"

# The control file lists what the app starts or opens by name. Linked libraries,
# with the oldest version that has every function used, come from the files.
app="$root/usr/lib/smalltalkai"
mapfile -t files < <(find "$app" -type f \( -perm -u+x -o -name '*.so*' \) -exec sh -c \
  'for f; do [ "$(head -c 4 "$f" | tail -c 3)" = ELF ] && printf "%s\n" "$f"; done; true' _ {} +)
# The app loads its own libraries by path, so some files do not carry the name others ask for.
mkdir "$work/names"
private=("-l$work/names")
for file in "${files[@]}"; do
  name="$(objdump -p "$file" | sed -n 's/^ *SONAME *//p')"
  if [ -n "$name" ]; then ln -sf "$file" "$work/names/$name"; fi
  case "$file" in *.so*) private+=("-l${file%/*}") ;; esac
done
printf 'Source: smalltalkai\n\nPackage: smalltalkai\nArchitecture: amd64\n' > "$work/debian/control"
linked="$(cd "$work" && dpkg-shlibdeps -O --ignore-missing-info "${private[@]}" "${files[@]}")"
linked="${linked#shlibs:Depends=}"
test -n "$linked"

sed -e "s/^Depends: /&$linked, /" \
    -e "/^Architecture:/a Installed-Size: $(du -sk "$root/usr" | cut -f1)" "$here/control" > "$root/DEBIAN/control"
(cd "$root" && find usr -type f -print0 | sort -z | xargs -0 md5sum) > "$root/DEBIAN/md5sums"
cat "$root/DEBIAN/control"
version="$(sed -n 's/^Version: //p' "$here/control")"
dpkg-deb --root-owner-group --build "$root" "$out/smalltalkai_${version}_amd64.deb"
