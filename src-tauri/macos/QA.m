// Debug builds only (see build.rs and src/qa.rs): runs a script in a WKWebView and hands back
// its result, so tests can drive the real app the way a person would.
#import <AppKit/AppKit.h>
#import <WebKit/WebKit.h>

typedef void (*dh_qa_done)(void *ctx, const char *text, bool ok);

void dh_qa_eval(void *webview, const char *script, dh_qa_done done, void *ctx) {
    NSString *body = [NSString stringWithUTF8String:script];
    dispatch_async(dispatch_get_main_queue(), ^{
        WKWebView *view = (__bridge WKWebView *)webview;
        [view callAsyncJavaScript:body arguments:@{} inFrame:nil inContentWorld:WKContentWorld.pageWorld
                completionHandler:^(id result, NSError *error) {
            if (error) {
                NSString *message = error.userInfo[@"WKJavaScriptExceptionMessage"] ?: error.localizedDescription;
                done(ctx, message.UTF8String ?: "error", false);
                return;
            }
            NSString *text = [result isKindOfClass:NSString.class] ? result : @"null";
            done(ctx, text.UTF8String ?: "", true);
        }];
    });
}

// Native facts about a window for layout and focus checks: frame (AppKit points), its screen's
// frame and visible frame, level, whether it is key, visible, kept out of capture, and its
// collection behavior. Also whether the app is active and which app is frontmost.
void dh_qa_window(void *ptr, char *out, size_t size) {
    dispatch_sync(dispatch_get_main_queue(), ^{
        NSWindow *w = (__bridge NSWindow *)ptr;
        NSRect f = w.frame, s = w.screen.frame, v = w.screen.visibleFrame;
        NSString *front = NSWorkspace.sharedWorkspace.frontmostApplication.bundleIdentifier ?: @"";
        NSString *json = [NSString stringWithFormat:
            @"{\"frame\":[%g,%g,%g,%g],\"screen\":[%g,%g,%g,%g],\"visible\":[%g,%g,%g,%g],\"level\":%ld,"
            "\"key\":%s,\"onscreen\":%s,\"protected\":%s,\"behavior\":%lu,\"app_active\":%s,\"frontmost\":\"%@\","
            "\"window_number\":%ld,\"screens\":%lu}",
            f.origin.x, f.origin.y, f.size.width, f.size.height,
            s.origin.x, s.origin.y, s.size.width, s.size.height,
            v.origin.x, v.origin.y, v.size.width, v.size.height,
            (long)w.level, w.isKeyWindow ? "true" : "false", w.isVisible ? "true" : "false",
            w.sharingType == NSWindowSharingNone ? "true" : "false", (unsigned long)w.collectionBehavior,
            NSApp.isActive ? "true" : "false", front, (long)w.windowNumber, (unsigned long)NSScreen.screens.count];
        strlcpy(out, json.UTF8String, size);
    });
}

// The same request as Quit in the app menu, Command-Q, logging out or a quit Apple event. It is
// sent from a run loop timer, as a menu item is, not from inside a main queue block: AppKit waits
// for the answer inside the call, and a block would hold the main queue for that whole time.
void dh_qa_terminate(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    [NSApp performSelector:@selector(terminate:) withObject:nil afterDelay:0];
  });
}
