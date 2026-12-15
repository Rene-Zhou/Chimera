#!/bin/sh
set -eu
cd "$(dirname "$0")"
case "${1:-}" in
    "")
        xcodegen generate
        ;;
    --distribution)
        xcodegen generate --spec distribution.yml
        plist=chimera-app_iOS/DistributionInfo.plist
        cp chimera-app_iOS/Info.plist "$plist"
        /usr/libexec/PlistBuddy -c "Merge Distribution.plist" "$plist"
        ;;
    *)
        echo "用法：prepare.sh [--distribution]" >&2
        exit 2
        ;;
esac
