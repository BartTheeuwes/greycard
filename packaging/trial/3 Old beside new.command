#!/bin/sh
# Every Object mask made both ways; the last one's pictures are in
# `compared`, side_by_side.png the one to look at first.
. "$(dirname "$0")/common.sh"
export GREYCARD_AI_COMPARE="$here/compared"
mkdir -p "$GREYCARD_AI_COMPARE"
open "$GREYCARD_AI_COMPARE"
run
