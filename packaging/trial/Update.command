#!/bin/sh
# The newest build of the trial in place of this one; photos, settings,
# and models stay.
set -e
cd "$(dirname "$0")"
# One function, so the shell has read all of it before the copy below
# puts a new file where this one is.
update() {
    new=$(mktemp -d)
    curl -fL -o "$new.tar.gz" "https://github.com/@REPO@/releases/download/mask-trial/greycard-mask-trial-$(uname -m).tar.gz"
    tar xzf "$new.tar.gz" -C "$new"
    rm -rf greycard.app
    cp -Rp "$new"/. .
    rm -rf "$new" "$new.tar.gz"
    echo "Updated."
}
update
exit
