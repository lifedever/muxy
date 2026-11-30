#!/usr/bin/env bash
set -euo pipefail

NAME="Muxy Dev Local"
KEYCHAIN="$HOME/Library/Keychains/login.keychain-db"
OPENSSL=/usr/bin/openssl

if security find-identity -v -p codesigning | grep -q "\"$NAME\""; then
    echo "already set up: $NAME"
    exit 0
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

echo "==> create certificate: $NAME"
"$OPENSSL" req -x509 -newkey rsa:2048 -sha256 -days 7300 -nodes \
    -keyout "$TMP/key.pem" -out "$TMP/cert.pem" -subj "/CN=$NAME" \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" 2>/dev/null

PASS="muxy-$$-$RANDOM"
"$OPENSSL" pkcs12 -export -out "$TMP/cert.p12" -name "$NAME" \
    -inkey "$TMP/key.pem" -in "$TMP/cert.pem" -passout "pass:$PASS"

echo "==> import into the login keychain"
security import "$TMP/cert.p12" -k "$KEYCHAIN" -P "$PASS" \
    -T /usr/bin/codesign -T /usr/bin/security

echo "==> trust it for code signing (macOS asks for your password)"
security add-trusted-cert -r trustRoot -p codeSign -k "$KEYCHAIN" "$TMP/cert.pem"

security find-identity -v -p codesigning | grep "\"$NAME\""
echo "done: local/build-install.sh now signs with $NAME"
