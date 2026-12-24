// WKUserContentController 由主线程借入。异步编译回调不持有 Rust 对象。
#import <WebKit/WebKit.h>
#import <stdbool.h>

void chimera_install_reader_rules(void *controller, const uint8_t *bytes, size_t length,
                                  void (*done)(bool)) {
    WKUserContentController *content = (__bridge WKUserContentController *)controller;
    NSString *rules = [[NSString alloc] initWithBytes:bytes length:length encoding:NSUTF8StringEncoding];
    if (![NSThread isMainThread] || !content || !rules) {
        done(false);
        return;
    }
    [[WKContentRuleListStore defaultStore]
        compileContentRuleListForIdentifier:@"chimera-desktop-reader-offline"
        encodedContentRuleList:rules
        completionHandler:^(WKContentRuleList *list, NSError *error) {
            if (list && !error) [content addContentRuleList:list];
            done(list && !error);
        }];
}
