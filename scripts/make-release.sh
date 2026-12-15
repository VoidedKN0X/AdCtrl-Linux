#!/bin/sh
# Builds the phone release tarball: AdCtrl-Linux-<version>-aarch64-alpine.tar.gz
# (adctrl, icon, desktop entry, install.sh).
set -eu
cd "$(dirname "$0")/.."
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
sh scripts/build-phone.sh --release
R=target/release-pkg/AdCtrl-Linux-$V-aarch64-alpine
rm -rf "$R"; mkdir -p "$R"
cp target/aarch64-unknown-linux-musl/release/adctrl "$R/"
cp data/com.vknxworks.AdCtrl.desktop data/com.vknxworks.AdCtrl.metainfo.xml data/icons/com.vknxworks.AdCtrl.png LICENSE "$R/"
cat > "$R/install.sh" <<'INST'
#!/bin/sh
# Installs AdCtrl for the current user (no root). Run on the phone:  sh install.sh
# Needs: gtk4.0 libadwaita gnome-keyring
#   sudo apk add gtk4.0 libadwaita gnome-keyring
set -eu
cd "$(dirname "$0")"
mkdir -p ~/.local/bin ~/.local/share/applications ~/.local/share/icons/hicolor/256x256/apps
install -m 755 adctrl ~/.local/bin/
sed "s#^Exec=adctrl#Exec=$HOME/.local/bin/adctrl#" com.vknxworks.AdCtrl.desktop > ~/.local/share/applications/com.vknxworks.AdCtrl.desktop
install -m 644 com.vknxworks.AdCtrl.png ~/.local/share/icons/hicolor/256x256/apps/
pkill -x adctrl 2>/dev/null || true
gtk4-update-icon-cache -q -t -f ~/.local/share/icons/hicolor 2>/dev/null || true
update-desktop-database -q ~/.local/share/applications 2>/dev/null || true
echo "AdCtrl installed. Open it from the app grid."
INST
chmod +x "$R/install.sh"
tar -czf "$R.tar.gz" -C target/release-pkg "$(basename "$R")"
sha256sum "$R.tar.gz" | sed 's# .*/#  #' > "$R.tar.gz.sha256"
echo "$R.tar.gz"
