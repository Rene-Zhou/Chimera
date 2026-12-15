#!/bin/sh
# 即使上次命令留下发布用的 Info.plist，也不能用它构建调试应用。
set -eu
case "$CONFIGURATION/$PRODUCT_BUNDLE_IDENTIFIER" in
    release/io.github.rene.chimera)
        plutil -extract CFBundleDocumentTypes.0.CFBundleTypeRole raw "$INFOPLIST_FILE" | grep -qx Viewer
        plutil -extract LSSupportsOpeningDocumentsInPlace raw "$INFOPLIST_FILE" | grep -qx false
        ;;
    debug/io.github.rene.chimera.debug|release/io.github.rene.chimera.debug)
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
