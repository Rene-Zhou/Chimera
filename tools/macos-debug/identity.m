// 文件钥匙串需要 SecKeychain API，所有操作均指定独立钥匙串。
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <sys/stat.h>
#include <unistd.h>

static void check(BOOL ok, NSString *action) {
    if (!ok) {
        fprintf(stderr, "调试签名失败：%s\n", action.UTF8String);
        exit(1);
    }
}

static void checkStatus(OSStatus status, NSString *action) {
    if (status != errSecSuccess) {
        check(NO, [NSString stringWithFormat:@"%@（OSStatus %d）", action, (int)status]);
    }
}

static void checkPrivateFile(const char *path) {
    struct stat st;
    check(lstat(path, &st) == 0 && S_ISREG(st.st_mode) && st.st_uid == getuid() &&
          st.st_nlink == 1 && (st.st_mode & 0777) == 0600, @"签名材料缺失或权限异常，请恢复原文件");
}

static void importIdentity(SecKeychainRef keychain, NSData *pem) {
    SecTrustedApplicationRef codesign;
    SecAccessRef access;
    checkStatus(SecTrustedApplicationCreateFromPath("/usr/bin/codesign", &codesign), @"无法识别 codesign");
    checkStatus(SecAccessCreate(CFSTR("Chimera Local Debug"), (__bridge CFArrayRef)@[(__bridge id)codesign],
                                &access), @"无法限制私钥访问");
    // 只允许签名，不设置 kSecAttrIsExtractable。
    SecItemImportExportKeyParameters params = {
        .version = SEC_KEY_IMPORT_EXPORT_PARAMS_VERSION,
        .accessRef = access,
        .keyUsage = (__bridge CFArrayRef)@[(__bridge id)kSecAttrCanSign],
        .keyAttributes = (__bridge CFArrayRef)@[(__bridge id)kSecAttrIsPermanent, (__bridge id)kSecAttrIsSensitive],
    };
    OSStatus status = SecItemImport((__bridge CFDataRef)pem, CFSTR("identity.pem"), NULL, NULL, 0,
                                    &params, keychain, NULL);
    if (status != errSecSuccess) SecKeychainLock(keychain);
    checkStatus(status, @"无法导入本机签名身份");
    CFRelease(access);
    CFRelease(codesign);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        check(argc == 4, @"调用参数不完整");
        checkStatus(SecKeychainSetUserInteractionAllowed(false), @"无法切换到非交互模式");
        SecKeychainRef keychain;
        NSString *file = [NSString stringWithUTF8String:argv[3]];
        if (!strcmp(argv[1], "create")) {
            NSData *pem = NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
            check(pem.length > 0, @"无法生成自签证书");
            uint8_t bytes[32];
            checkStatus(SecRandomCopyBytes(kSecRandomDefault, sizeof(bytes), bytes), @"无法生成随机口令");
            NSData *password = [[NSData dataWithBytes:bytes length:sizeof(bytes)] base64EncodedDataWithOptions:0];
            check([password writeToFile:file options:NSDataWritingWithoutOverwriting error:nil], @"无法保存随机口令");
            checkStatus(SecKeychainCreate(argv[2], (UInt32)password.length, password.bytes, false, NULL, &keychain),
                        @"无法创建专用钥匙串");
            importIdentity(keychain, pem);
        } else {
            check(!strcmp(argv[1], "unlock"), @"未知操作");
            checkPrivateFile(argv[2]);
            checkPrivateFile(argv[3]);
            NSData *password = [NSData dataWithContentsOfFile:file];
            check(password.length == 44, @"口令文件损坏，请恢复原文件");
            checkStatus(SecKeychainOpen(argv[2], &keychain), @"无法打开专用钥匙串");
            checkStatus(SecKeychainUnlock(keychain, (UInt32)password.length, password.bytes, true),
                        @"无法解锁专用钥匙串，请恢复原签名材料");
        }
        CFRelease(keychain);
    }
}
