#import <Foundation/Foundation.h>
#import <LocalAuthentication/LocalAuthentication.h>
#import <Security/Security.h>
#import <TargetConditionals.h>

int32_t chimera_ai_key(int32_t op, const char *account, const uint8_t *input, size_t len, uint8_t *output) {
    @autoreleasepool {
        NSString *name = [NSString stringWithUTF8String:account];
        if (!name) return -2;
        NSData *data;
        NSMutableDictionary *query = [@{
            (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
            (__bridge id)kSecAttrService: @"io.github.rene.chimera.agent",
            (__bridge id)kSecAttrAccount: name
        } mutableCopy];
        if (op == 3) {
            OSStatus status = SecItemDelete((__bridge CFDictionaryRef)query);
            return status == errSecSuccess || status == errSecItemNotFound ? 0 : -2;
        }
        if (op == 2) {
            NSDictionary *attributes = @{
                (__bridge id)kSecValueData: [NSData dataWithBytes:input length:len],
#if TARGET_OS_IOS
                (__bridge id)kSecAttrAccessible: (__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly,
#endif
            };
            OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)attributes);
            if (status == errSecItemNotFound) {
                [query addEntriesFromDictionary:attributes];
                status = SecItemAdd((__bridge CFDictionaryRef)query, NULL);
            }
            return status == errSecSuccess ? 0 : -2;
        }
        if (op == 4) {
            query[(__bridge id)kSecReturnAttributes] = @YES;
            LAContext *context = [LAContext new];
            context.interactionNotAllowed = YES;
            query[(__bridge id)kSecUseAuthenticationContext] = context;
            CFTypeRef metadata = NULL;
            OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &metadata);
            if (metadata) CFRelease(metadata);
            if (status == errSecItemNotFound) return -1;
            return status == errSecSuccess ? 0 : -2;
        }
        query[(__bridge id)kSecReturnData] = @YES;
        CFTypeRef result = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        if (status == errSecItemNotFound) return -1;
        if (status != errSecSuccess) return -2;
        data = CFBridgingRelease(result);
        if (data.length == 0 || data.length > 4096) return -2;
        memcpy(output, data.bytes, data.length);
        return (int32_t)data.length;
    }
}

#if TARGET_OS_IOS
// 目录先排除备份，再创建数据库、WAL 和共享内存文件。
int32_t chimera_exclude_history(const char *path) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithPath:[NSString stringWithUTF8String:path] isDirectory:YES];
        return [url setResourceValue:@YES forKey:NSURLIsExcludedFromBackupKey error:nil] ? 1 : 0;
    }
}
#endif
