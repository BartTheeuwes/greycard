#!/bin/sh
# The newest build of the trial in place of this one; photos, settings,
# and models stay.
set -e
cd "$(dirname "$0")"
new=$(mktemp -d)
curl -fL "https://github.com/@REPO@/releases/download/mask-trial/greycard-mask-trial-$(uname -m).tar.gz" |
    tar xz -C "$new"
rm -rf greycard.app
cp -Rp "$new"/. .
rm -rf "$new"
echo "Updated."
