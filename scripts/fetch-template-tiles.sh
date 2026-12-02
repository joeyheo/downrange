#!/usr/bin/env bash
# Replaced by scripts/build-template-imagery.sh, which builds one compact pack per template
# (templates/<id>/imagery.pmtiles). Kept so old instructions still work.
exec "$(dirname "$0")/build-template-imagery.sh" "$@"
