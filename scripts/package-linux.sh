#!/bin/bash
# Builds the Debian package and the AppImage on Ubuntu and tries them out.
# scripts/linux-deps.sh installs what the build needs.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/kivarion-desktop/Cargo.toml | head -1)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
cargo +stable build --locked --release -p kivarion-desktop
mkdir -p target/dist
work=$(mktemp -d "$PWD/target/linux.XXXXXX")
trap 'rm -rf "$work"' EXIT
root="$work/AppDir"
dist="$PWD/target/dist"
id=us.blokhin.kivarion
desktop="$root/usr/share/applications/$id.desktop"
install -Dm755 target/release/kivarion-desktop "$root/usr/bin/kivarion"
install -Dm644 crates/kivarion-desktop/assets/icon.png "$root/usr/share/icons/hicolor/256x256/apps/$id.png"
install -Dm644 LICENSE "$root/usr/share/doc/kivarion/copyright"
python3 scripts/licenses.py "$root/usr/share/kivarion/Licenses.json" linux
chmod 644 "$root/usr/share/kivarion/Licenses.json"
mkdir -p "$(dirname "$desktop")"
cat > "$desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Kivarion
Comment=Password manager for KeePass databases
Exec=kivarion %f
Icon=$id
Terminal=false
Categories=Utility;Security;
Keywords=password;keepass;kdbx;
MimeType=application/x-keepass2;
StartupWMClass=$id
DESKTOP
desktop-file-validate "$desktop"

# The app ends by itself only if it cannot open a window.
starts() {
    local answer status=0
    answer=$("$@" --version)
    echo "$answer"
    [[ $answer =~ ^"Kivarion $version, "[1-9][0-9]+" components"$ ]]
    HOME="$work/home" XDG_CONFIG_HOME="$work/home" timeout 10 \
        dbus-run-session -- xvfb-run -a "$@" || status=$?
    [[ $status == 124 ]] || { echo "$* ended with $status" >&2; return 1; }
}
mkdir "$work/home"

cd "$work"
mkdir debian
printf 'Source: kivarion\n\nPackage: kivarion\nArchitecture: amd64\n' > debian/control
deps=$(dpkg-shlibdeps -O -e"$root/usr/bin/kivarion")
mkdir "$root/DEBIAN"
# The name is that of Kivarion 1.8, which this package replaces.
cat > "$root/DEBIAN/control" <<CONTROL
Package: kivarion
Version: $version
Architecture: amd64
Section: utils
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Maintainer: Nick Blokhin <w512@users.noreply.github.com>
Homepage: https://github.com/w512/Kivarion
Depends: ${deps#shlibs:Depends=}, libvulkan1, xdg-desktop-portal
Recommends: mesa-vulkan-drivers
Description: Password manager for KeePass databases
 Kivarion opens and edits KDBX files. There is no account and no cloud.
CONTROL
deb="$dist/Kivarion-${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$root" "$deb"
dpkg-deb --info "$deb"
rm -r "$root/DEBIAN"

curl --fail --location --retry 3 -o linuxdeploy \
    https://github.com/linuxdeploy/linuxdeploy/releases/download/1-alpha-20251107-1/linuxdeploy-x86_64.AppImage
echo 'c20cd71e3a4e3b80c3483cef793cda3f4e990aca14014d23c544ca3ce1270b4d  linuxdeploy' | sha256sum -c -
chmod +x linuxdeploy
export OUTPUT="$dist/Kivarion-$version-x86_64.AppImage"
# The graphics libraries have to match the driver of the system. Bundled ones
# broke the AppImage of 1.8 on newer systems.
exclude=()
for lib in 'wayland-*' gbm 'drm*' EGL GL 'GLX*' GLdispatch vulkan; do
    exclude+=(--exclude-library "lib$lib.so*")
done
APPIMAGE_EXTRACT_AND_RUN=1 ./linuxdeploy --appdir "$root" "${exclude[@]}" --output appimage
"$OUTPUT" --appimage-extract >/dev/null
if find squashfs-root -name 'libwayland-*' -o -name 'libvulkan*' -o -name 'libEGL*' -o -name 'libgbm*' | grep .; then
    echo "Graphics libraries are in the AppImage" >&2
    exit 1
fi
starts squashfs-root/AppRun

# From here on it changes the system.
if [[ -z ${CI:-} ]]; then echo "The package was not installed: this is not a CI runner"; exit; fi
# Over the last version made with Tauri.
curl --fail --location --retry 3 -o old.deb \
    https://github.com/w512/Kivarion/releases/download/v1.8.1/Kivarion_1.8.1_amd64.deb
echo 'ed6755fa3c9eaa7393dcfc880cdc190c2390af377eea78e311e9b6046a69ac9c  old.deb' | sha256sum -c -
sudo apt-get install -y ./old.deb >/dev/null
test -x /usr/bin/Kivarion
sudo apt-get install -y "$deb"
test ! -e /usr/bin/Kivarion
[[ $(dpkg-query -W -f '${Version}' kivarion) == "$version" ]]
starts /usr/bin/kivarion
sudo apt-get remove -y kivarion >/dev/null
test ! -e /usr/bin/kivarion
ls -l "$dist"
