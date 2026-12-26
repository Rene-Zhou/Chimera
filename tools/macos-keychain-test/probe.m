#import <Foundation/Foundation.h>
#import <LocalAuthentication/LocalAuthentication.h>
#import <Security/Security.h>

static SecKeychainRef temporary;
static OSStatus readStatus;

static void check(OSStatus status, const char *step) {
    if (status != errSecSuccess) {
        fprintf(stderr, "%s %s失败，OSStatus=%d\n", BUILD, step, (int)status);
        exit(1);
    }
}

// 复用产品代码的查询条件和数据处理，只给 Security 调用限定私有文件钥匙串。
static NSDictionary *scoped(CFDictionaryRef query, BOOL adding) {
    NSMutableDictionary *copy = [(__bridge NSDictionary *)query mutableCopy];
    if (adding) {
        copy[(__bridge id)kSecUseKeychain] = (__bridge id)temporary;
    } else {
        copy[(__bridge id)kSecMatchSearchList] = @[(__bridge id)temporary];
    }
    return copy;
}

static OSStatus copyMatching(CFDictionaryRef query, CFTypeRef *result) {
    readStatus = SecItemCopyMatching((__bridge CFDictionaryRef)scoped(query, NO), result);
    return readStatus;
}

static OSStatus addItem(CFDictionaryRef query, CFTypeRef *result) {
    OSStatus status = SecItemAdd((__bridge CFDictionaryRef)scoped(query, YES), result);
    check(status, "写入");
    return status;
}

// 每轮只在新建空库里新增一条，禁用修改和删除。
#define SecItemUpdate(query, changes) errSecItemNotFound
#define SecItemDelete(query) errSecParam
#define SecItemAdd addItem
#define SecItemCopyMatching copyMatching
#include "../../app/src-tauri/src/commands/agent/credentials/apple.m"
#undef SecItemCopyMatching
#undef SecItemAdd
#undef SecItemDelete
#undef SecItemUpdate

int main(int argc, char **argv) {
    @autoreleasepool {
        Boolean allowed = true;
        check(SecKeychainSetUserInteractionAllowed(false), "禁止交互");
        check(SecKeychainGetUserInteractionAllowed(&allowed), "检查交互状态");
        if (allowed || argc != 2) return 1;

        NSArray<NSString *> *sample = [[[NSString alloc]
            initWithData:NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile
            encoding:NSASCIIStringEncoding] componentsSeparatedByString:@"\n"];
        if (sample.count != 4) return 1;
        for (NSUInteger i = 0; i < 3; i++) {
            if (![[NSUUID alloc] initWithUUIDString:sample[i]]) return 1;
        }
        const char *password = sample[0].UTF8String;
        const char *account = sample[1].UTF8String;
        NSData *expected = [sample[2] dataUsingEncoding:NSASCIIStringEncoding];
        NSString *dir = NSBundle.mainBundle.bundlePath.stringByDeletingLastPathComponent;
        if (![dir hasPrefix:@"/private/tmp/chimera-keychain."] ||
            ![dir.stringByDeletingLastPathComponent isEqual:@"/private/tmp"]) return 1;
        NSString *file = [dir stringByAppendingPathComponent:@"probe.keychain"];

        if (!strcmp(BUILD, "A") && !strcmp(argv[1], "write")) {
            check(SecKeychainCreate(file.fileSystemRepresentation, (UInt32)strlen(password),
                                    password, false, NULL, &temporary),
                  "创建临时钥匙串");
            if (chimera_ai_key(2, account, expected.bytes, expected.length, NULL) != 0) return 1;
            puts("A 写入成功");
            return 0;
        }
        if (strcmp(argv[1], "read")) return 1;
        check(SecKeychainOpen(file.fileSystemRepresentation, &temporary), "打开临时钥匙串");
        check(SecKeychainUnlock(temporary, (UInt32)strlen(password), password, true), "解锁临时钥匙串");

        // 同库内 service + account 唯一。先只查属性，避免把查无此项当作授权失败。
        if (chimera_ai_key(4, account, NULL, 0, NULL) != 0) {
            check(readStatus, "查找条目");
            return 1;
        }
        uint8_t actual[4096];
        int32_t length = chimera_ai_key(1, account, NULL, 0, actual);
        if (readStatus == errSecInteractionNotAllowed || readStatus == errSecAuthFailed) {
            SecKeychainStatus state;
            check(SecKeychainGetStatus(temporary, &state), "检查临时钥匙串状态");
            if (!(state & kSecUnlockStateStatus)) {
                fputs("临时钥匙串已锁定，无法判断条目授权\n", stderr);
                return 1;
            }
            fprintf(stderr, "%s 命中条目，非交互读取被拒绝，OSStatus=%d\n", BUILD, (int)readStatus);
            return 3;
        }
        check(readStatus, "读取");
        if (length != (int32_t)expected.length || memcmp(actual, expected.bytes, expected.length)) {
            fprintf(stderr, "%s 凭据不匹配\n", BUILD);
            return 1;
        }
        printf("%s 命中条目，非交互读取一致\n", BUILD);
        return 0;
    }
}
