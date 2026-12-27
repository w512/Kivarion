#!/bin/bash
# Signs the app with Developer ID and a provisioning profile, so Touch ID can
# keep passwords in the data protection keychain.
#
#   SIGN_IDENTITY="Developer ID Application: …" \
#   PROVISION_PROFILE=path/to/profile.provisionprofile ./scripts/sign-app.sh
#
# The profile decides the App ID. The bundle identifier is that of Kivarion 1.8,
# but the keychain group is this client's own (….native), never the one of Kivarion 1.8 (846SRM4STF.us.blokhin.kivarion).
set -euo pipefail
cd "$(dirname "$0")/.."
: "${SIGN_IDENTITY:?Set SIGN_IDENTITY}"
: "${PROVISION_PROFILE:?Set PROVISION_PROFILE}"
bundle="target/Kivarion.app"
[ -d "$bundle" ] || ./scripts/build-app.sh
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
security cms -D -i "$PROVISION_PROFILE" > "$work/profile.plist"
# The profile names the certificates it allows; another one is killed at launch.
# SIGN_IDENTITY may be the SHA-1 of the certificate: two Developer ID
# certificates of one team share a name.
if [[ "$SIGN_IDENTITY" =~ ^[0-9A-Fa-f]{40}$ ]]; then
    signer=$(echo "$SIGN_IDENTITY" | tr a-f A-F)
else
    signer=$(security find-certificate -c "$SIGN_IDENTITY" -Z | awk '/SHA-1/ {print $3; exit}')
fi
allowed=$(plutil -extract DeveloperCertificates raw -o - "$work/profile.plist")
found=no
for i in $(seq 0 $((allowed - 1))); do
    plutil -extract "DeveloperCertificates.$i" raw -o - "$work/profile.plist" | base64 -d > "$work/cert.der"
    [ "$(shasum -a 1 "$work/cert.der" | awk '{print toupper($1)}')" = "$signer" ] && found=yes
done
if [ "$found" != yes ]; then
    echo "The profile does not include the certificate of $SIGN_IDENTITY ($signer)." >&2
    echo "Create a profile for this certificate in the developer portal." >&2
    exit 1
fi
if ! security find-identity -v -p codesigning | grep -q "$signer"; then
    echo "No private key for certificate $signer in the keychain." >&2
    exit 1
fi
app_id=$(plutil -extract Entitlements.com\\.apple\\.application-identifier raw -o - "$work/profile.plist")
team=$(plutil -extract TeamIdentifier.0 raw -o - "$work/profile.plist")
group="$team.$(plutil -extract CFBundleIdentifier raw -o - macos/Resources/Info.plist).native"
if [ "$group" = "$team.us.blokhin.kivarion" ]; then
    echo "Refusing the keychain group of Kivarion 1.8" >&2
    exit 1
fi
cat > "$work/entitlements.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>com.apple.application-identifier</key><string>$app_id</string>
    <key>com.apple.developer.team-identifier</key><string>$team</string>
    <key>keychain-access-groups</key><array><string>$group</string></array>
</dict>
</plist>
PLIST
# Sparkle comes with an ad hoc signature. Its helpers have to be of the same
# team as the app, signed from the inside out.
framework="$bundle/Contents/Frameworks/Sparkle.framework"
for item in "$framework"/Versions/B/{XPCServices/*.xpc,Autoupdate,Updater.app} "$framework"; do
    codesign --force --options runtime --timestamp --preserve-metadata=entitlements \
        --sign "$SIGN_IDENTITY" "$item"
done
cp "$PROVISION_PROFILE" "$bundle/Contents/embedded.provisionprofile"
codesign --force --options runtime --timestamp --entitlements "$work/entitlements.plist" \
    --sign "$SIGN_IDENTITY" "$bundle"
codesign --verify --deep --strict "$bundle"
echo "$PWD/$bundle ($app_id, keychain group $group)"
