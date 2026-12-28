#!/bin/zsh -f
# 只编译、签名和验证合成包。测试不启动应用，也不读取应用凭据。
set -euo pipefail
export PATH=/usr/bin:/bin LC_ALL=C
umask 077
sign=${0:A:h}/sign.sh
root=$(mktemp -d "$(getconf DARWIN_USER_TEMP_DIR)/chimera-test.XXXXXXXX")
trap 'rm -rf "$root"' EXIT
export CHIMERA_DEBUG_SIGNING_DIR="$root/Signing A"
other="$root/Signing B"
count=0
pass() { print -- "通过 $((++count))  $1"; }
reject() {
    if "$@" > /dev/null 2>&1; then print -ru2 -- '预期失败，实际成功'; exit 1; fi
}
make_app() {
    local plist=$1/Contents/Info.plist
    mkdir -p "$1/Contents/MacOS" "$1/Contents/Resources"
    plutil -create xml1 "$plist"
    plutil -insert CFBundleIdentifier -string io.github.rene.chimera.debug "$plist"
    plutil -insert CFBundleExecutable -string Chimera "$plist"
    plutil -insert CFBundlePackageType -string APPL "$plist"
    print -r -- "int main(void) { return $2; }" | clang -x c - -o "$1/Contents/MacOS/Chimera"
    print -r -- "resource $2" > "$1/Contents/Resources/data"
}
requirement() { codesign -d -r- "$1" 2>&1 | sed -n 's/^designated => //p'; }
policy() { security list-keychains -d user; security default-keychain -d user; }

before=$(policy)
a="$root/Build A/Chimera.app"
b="$root/Build B/Chimera.app"
c="$root/Build C/Chimera.app"
make_app "$a" 1
make_app "$b" 2
make_app "$c" 1
reject cmp -s "$a/Contents/MacOS/Chimera" "$b/Contents/MacOS/Chimera"
pass '两次构建的二进制内容不同'

plist=$c/Contents/Info.plist
plutil -replace CFBundleIdentifier -string test.invalid "$plist"
reject "$sign" "$c"
plutil -replace CFBundleIdentifier -string io.github.rene.chimera.debug "$plist"
plutil -insert CFBundleDocumentTypes -array "$plist"
reject "$sign" "$c"
plutil -remove CFBundleDocumentTypes "$plist"
reject env CHIMERA_DEBUG_SIGNING_DIR="$c/Contents/signing" "$sign" "$c"
mkdir -p "$root/repo/.git"
reject env CHIMERA_DEBUG_SIGNING_DIR="$root/repo/key" "$sign" "$c"
[[ ! -e $root/repo/key ]]
[[ ! -e $CHIMERA_DEBUG_SIGNING_DIR && ! -e $c/Contents/signing ]]
pass '拒绝其他标识、文档关联、仓库和包内签名目录'

mv "$c/Contents/MacOS/Chimera" "$root/external"
ln -s "$root/external" "$c/Contents/MacOS/Chimera"
reject "$sign" "$c"
rm "$c/Contents/MacOS/Chimera"
mv "$root/external" "$c/Contents/MacOS/Chimera"
pass '拒绝链接到包外的主程序'

"$sign" "$a"
"$sign" "$b"
codesign --verify --strict "$a"
codesign --verify --strict "$b"
pass '两个调试包均通过严格验证'
ra=$(requirement "$a")
rb=$(requirement "$b")
codesign -d --extract-certificates="$root/leaf" "$a"
hash=$(shasum -a 1 "$root/leaf0" | cut -d' ' -f1)
[[ $ra == "$rb" && $ra == "identifier \"io.github.rene.chimera.debug\" and certificate leaf = H\"$hash\"" ]]
codesign --verify --strict -R="$ra" "$b"
codesign --verify --strict -R="$rb" "$a"
pass '两个包的 DR 一致，绑定实际叶证书，双向校验通过'

CHIMERA_DEBUG_SIGNING_DIR="$other" "$sign" "$c"
codesign --verify --strict "$c"
rc=$(requirement "$c")
[[ -n $rc && $rc != "$ra" ]]
reject codesign --verify --strict -R="$ra" "$c"
reject codesign --verify --strict -R="$rc" "$a"
pass '相同标识、不同证书的签名双向不匹配'
reject "$sign" "$c"
[[ $(requirement "$c") == "$rc" ]]
codesign --verify --strict "$c"
"$sign" "$a"
pass '保留外部签名，重复调用可验证本机签名'

print 'changed' >> "$b/Contents/Resources/data"
reject codesign --verify --strict "$b"
pass '篡改资源导致严格验证失败'

dir=$CHIMERA_DEBUG_SIGNING_DIR
[[ $(stat -f %Lp "$dir") == 700 && $(stat -f %Lp "$dir/unlock") == 600 &&
   $(stat -f %Lp "$dir/signing.keychain-db") == 600 ]]
pass '签名目录及材料权限仅限当前用户'

make_app "$root/new.app" 3
mv "$dir/unlock" "$root/saved"
reject "$sign" "$root/new.app"
[[ ! -e $dir/unlock ]]
openssl rand -base64 32 | tr -d '\n' > "$dir/unlock"
reject "$sign" "$root/new.app"
mv "$root/saved" "$dir/unlock"
mv "$dir/signing.keychain-db" "$root/saved"
reject "$sign" "$root/new.app"
[[ ! -e $dir/signing.keychain-db ]]
mv "$root/saved" "$dir/signing.keychain-db"
cp "$other/fingerprint" "$dir/fingerprint"
reject "$sign" "$root/new.app"
print -r -- "$hash" > "$dir/fingerprint"
"$sign" "$root/new.app"
[[ $(requirement "$root/new.app") == "$ra" ]]
pass '材料缺失、口令损坏、证书指纹异常时拒绝重建，恢复后身份不变'
[[ $(policy) == "$before" ]]
pass '默认钥匙串与搜索列表未改变'
print -- "共 $count 项通过"
