# What the launchers beside this share. The trial keeps its settings,
# library, and models in this folder's `home`, apart from an installed
# greycard's; only the edits saved beside a photo are common to both.
here=$(cd "$(dirname "$0")" && pwd)
export XDG_CONFIG_HOME="$here/home/config"
export XDG_DATA_HOME="$here/home/data"
export XDG_CACHE_HOME="$here/home/cache"
export XDG_STATE_HOME="$here/home/state"
unset GREYCARD_OBJECT_LEGACY GREYCARD_AI_COMPARE
photos="$here/photos"
mkdir -p "$photos"
run() {
    "$here/greycard.app/Contents/MacOS/greycard-ui" -v "$photos"
}
