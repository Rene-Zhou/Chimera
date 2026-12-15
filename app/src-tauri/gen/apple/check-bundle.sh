#!/bin/sh
# 即使上次命令留下发布用的 Info.plist，也不能用它构建调试应用。
set -eu
if [ -n "${TAURI_CHIMERA_READING_FLOW_ID+x}" ]; then
    echo "error: 仅 Xcode 校验实际配置后才能指定联调包标识" >&2
    exit 1
fi
if [ "${CHIMERA_READING_FLOW:-NO}" = YES ]; then
    test "$CONFIGURATION/$PRODUCT_BUNDLE_IDENTIFIER/$PLATFORM_NAME" = debug/io.github.rene.chimera.debug.readingflow/iphonesimulator || {
        echo "error: 联调工程只允许独立的 Debug 模拟器标识，请同时指定 readingflow.json" >&2
        exit 1
    }
    test "$TARGETED_DEVICE_FAMILY" = 2
    for key in UIFileSharingEnabled LSSupportsOpeningDocumentsInPlace; do
        plutil -extract "$key" raw "$INFOPLIST_FILE" | grep -qx true
    done
elif [ "$PRODUCT_BUNDLE_IDENTIFIER" = io.github.rene.chimera.debug.readingflow ]; then
    echo "error: 请先执行 prepare.sh --reading-flow" >&2
    exit 1
fi
case "$CONFIGURATION/$PRODUCT_BUNDLE_IDENTIFIER" in
    release/io.github.rene.chimera)
        plutil -extract CFBundleDocumentTypes.0.CFBundleTypeRole raw "$INFOPLIST_FILE" | grep -qx Viewer
        plutil -extract LSSupportsOpeningDocumentsInPlace raw "$INFOPLIST_FILE" | grep -qx false
        ;;
    debug/io.github.rene.chimera.debug|release/io.github.rene.chimera.debug|debug/io.github.rene.chimera.debug.readingflow)
        for key in CFBundleDocumentTypes UTImportedTypeDeclarations UTExportedTypeDeclarations; do
            if plutil -extract "$key" xml1 -o - "$INFOPLIST_FILE" >/dev/null 2>&1; then
                echo "error: 调试应用不能声明文档类型。请重新运行 tools/mobile-ios/prepare.sh" >&2
                exit 1
            fi
        done
        ;;
    *)
        echo "error: 未知的 iOS 配置或应用标识" >&2
        exit 1
        ;;
esac
