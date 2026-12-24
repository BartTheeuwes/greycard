#!/bin/sh
# Object masks made as they were before this trial, by the small model.
. "$(dirname "$0")/common.sh"
export GREYCARD_OBJECT_LEGACY=1
run
