#!/bin/zsh -f
# 仅签本机调试包。用法：tools/macos-debug/sign.sh /absolute/path/Chimera.app
set -euo pipefail
export PATH=/usr/bin:/bin LC_ALL=C
umask 077

fail() { print -ru2 -- "调试签名失败：$1"; exit 1; }

[[ $# == 1 && $1 == /*.app && -d $1 && ! -L $1 ]] || fail '请指定本地 .app 目录的绝对路径'
app=${1:A}
contents=$app/Contents
plist=$contents/Info.plist
identifier=io.github.rene.chimera.debug
[[ -f $plist && ! -L $plist && ! -L $contents && ! -L $contents/MacOS &&
   ! -L $contents/_CodeSignature && ! -L $contents/_CodeSignature/CodeResources ]] ||
    fail '无效的应用包结构'
plutil -extract CFBundleIdentifier raw -expect string "$plist" | cmp -s - <(print -r -- "$identifier") ||
    fail '只接受 Chimera 调试包'
if plutil -type CFBundlePackageType "$plist" &>/dev/null; then
    [[ $(plutil -extract CFBundlePackageType raw "$plist") == APPL ]] || fail '不是应用程序包'
fi
for field in CFBundleDocumentTypes UTImportedTypeDeclarations UTExportedTypeDeclarations; do
    if plutil -type "$field" "$plist" &>/dev/null; then
        fail '调试包不能声明文档关联'
    fi
done
name=$(plutil -extract CFBundleExecutable raw -expect string "$plist")
binary=$contents/MacOS/$name
[[ -n $name && $name != */* && -f $binary && -x $binary && -O $binary && ! -L $binary &&
   $(stat -f %l "$binary") == 1 && $(file -b "$binary") == Mach-O*executable* ]] ||
    fail '主程序必须是包内独立的 Mach-O 可执行文件'

# 逐架构检查。遇到证书签名只允许验证原签名，不能用 --force 替换。
architectures=$(lipo -archs "$binary")
[[ -n $architectures ]] || fail '无法识别主程序架构'
verify_only=0
for arch in ${=architectures}; do
    if info=$(codesign -dvv --arch "$arch" "$binary" 2>&1); then
        if [[ $info == *'Signature size='* ]] || ! grep -qx 'Signature=adhoc' <<<"$info"; then
            verify_only=1
        fi
    elif [[ $info != *'code object is not signed at all' ]]; then
        fail '无法判断已有签名'
    fi
done

dir=${CHIMERA_DEBUG_SIGNING_DIR-"$HOME/Library/Application Support/Chimera Debug Signing"}
[[ $dir == /* && ! -L $dir ]] || fail '签名目录必须使用独立目录的绝对路径'
dir=${dir:A}
parent=$dir
while [[ $parent != / ]]; do
    [[ ! -e $parent/.git && ${parent:t:l} != *.app && ${parent:t:l} != login.keychain* &&
       ${parent:t:l} != keychains ]] || fail '签名目录不能位于仓库、应用包或系统钥匙串目录中'
    parent=${parent:h}
done
keychain=$dir/signing.keychain-db
if (( verify_only )) && [[ ! -f $keychain ]]; then fail '拒绝覆盖已有证书签名'; fi
mkdir -p "$dir"
[[ -O $dir && $(stat -f %Lp "$dir") == 700 ]] || fail '签名目录必须归当前用户所有，权限为 700'
[[ $(ls -ldeq "$dir") != *$'\n'* ]] || fail '签名目录不能带额外访问控制条目'

# 锁定首次初始化和签名，避免并发构建轮换身份，或在另一个构建签名时锁回钥匙串。
zmodload zsh/system
[[ ! -L $dir/.lock && ( ! -e $dir/.lock || -f $dir/.lock ) ]] || fail '签名目录无效'
: >> "$dir/.lock"
zsystem flock "$dir/.lock"
work=$(mktemp -d "$(getconf DARWIN_USER_TEMP_DIR)/chimera-sign.XXXXXXXX")
unlocked=0
cleanup() {
    if (( unlocked )); then security lock-keychain "$keychain"; fi
    rm -rf "$work"
}
trap cleanup EXIT
clang -fobjc-arc -Wall -Wextra -Werror -Wno-deprecated-declarations \
    -framework Security -framework Foundation "${0:A:h}/identity.m" -o "$work/identity"

# 仅当目录里只有刚取得的锁时初始化，任何残留材料都视为已有身份。
files=("$dir"/*(DN))
initialize=$(( ${#files} == 1 ))
if (( initialize )); then
    # 未加密私钥只经管道传入 Security.framework。口令由辅助程序生成并读取。
    printf '[req]\ndistinguished_name=dn\n[dn]\n' |
        openssl req -config /dev/stdin -newkey rsa:3072 -sha256 -x509 -days 7300 \
            -subj '/CN=Chimera Local Debug' -addext 'basicConstraints=critical,CA:FALSE' \
            -addext 'keyUsage=critical,digitalSignature' -addext 'extendedKeyUsage=critical,codeSigning' \
            -nodes -keyout /dev/stdout -out /dev/stdout 2>/dev/null |
        "$work/identity" create "$keychain" "$dir/unlock"
else
    [[ -f $dir/fingerprint && ! -L $dir/fingerprint ]] || fail '签名材料不完整，请恢复原目录'
    "$work/identity" unlock "$keychain" "$dir/unlock"
fi
unlocked=1
# codesign 用叶证书的 SHA-1 指纹选择身份和构造 DR。证书及代码签名本身使用 SHA-256。
fingerprint=$(security find-certificate -p -c 'Chimera Local Debug' "$keychain" |
    openssl x509 -outform der | shasum -a 1 | cut -d' ' -f1)
[[ $fingerprint =~ '^[0-9a-f]{40}$' ]] || fail '本机签名证书无效'
if (( initialize )); then
    print -r -- "$fingerprint" > "$dir/fingerprint"
elif [[ $(<"$dir/fingerprint") != $fingerprint ]]; then
    fail '本机签名身份已改变，请恢复原目录'
fi
requirement="identifier \"$identifier\" and certificate leaf = H\"$fingerprint\""
if (( ! verify_only )); then
    codesign --force --keychain "$keychain" --sign "$fingerprint" --timestamp=none \
        -r="designated => $requirement" "$app"
fi
codesign --verify --strict -R="$requirement" "$app"
for arch in ${=architectures}; do
    [[ $(codesign -d -r- --arch "$arch" "$app" 2>/dev/null) == "designated => $requirement" ]] ||
        fail '签名的指定要求未绑定本机调试证书'
done
