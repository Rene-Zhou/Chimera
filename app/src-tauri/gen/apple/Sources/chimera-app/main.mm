#import <UIKit/UIKit.h>
#import <WebKit/WebKit.h>
#include "bindings/bindings.h"

// Wry 把主 WebView 直接挂到根视图。让 UIKit 跟踪旋转、分屏和状态栏变化，
// 不修改页面脚本，也不改变系统文件选择器等临时控制器的布局。
static void constrainReader(UIWindow *window) {
    UIView *root = window.rootViewController.viewIfLoaded;
    for (UIView *view in root.subviews) {
        if (![view isKindOfClass:WKWebView.class] || !view.translatesAutoresizingMaskIntoConstraints) {
            continue;
        }
        UILayoutGuide *safe = root.safeAreaLayoutGuide;
        view.translatesAutoresizingMaskIntoConstraints = NO;
        [NSLayoutConstraint activateConstraints:@[
            [view.leadingAnchor constraintEqualToAnchor:safe.leadingAnchor],
            [view.trailingAnchor constraintEqualToAnchor:safe.trailingAnchor],
            [view.topAnchor constraintEqualToAnchor:safe.topAnchor],
            [view.bottomAnchor constraintEqualToAnchor:safe.bottomAnchor]
        ]];
    }
}

int main() {
    @autoreleasepool {
        NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
        [center addObserverForName:UIWindowDidBecomeKeyNotification object:nil queue:nil
                        usingBlock:^(NSNotification *note) {
            // 首次成为主窗口时，Wry 可能尚未挂载视图。
            UIWindow *window = note.object;
            dispatch_async(dispatch_get_main_queue(), ^{ constrainReader(window); });
        }];
        [center addObserverForName:UISceneDidActivateNotification object:nil queue:nil
                        usingBlock:^(NSNotification *note) {
            if ([note.object isKindOfClass:UIWindowScene.class]) {
                constrainReader(((UIWindowScene *)note.object).keyWindow);
            }
        }];
    }
    ffi::start_app();
    return 0;
}
