#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>

// Native behavior of the Notetaker's two windows on macOS. Coordinates are AppKit points with
// the origin at the bottom left of the main screen. Every entry point may be called from any
// thread: AppKit work runs on the main thread.

static void onMain(dispatch_block_t block) {
    if (NSThread.isMainThread) block(); else dispatch_sync(dispatch_get_main_queue(), block);
}

// kind 0: the Notepad. It follows the user to the Space they are on (a full-screen meeting app
// included) instead of pulling them back to another Space.
// kind 1: the recording pill. It is on every Space, beside full-screen apps, above other
// windows, left out of Cmd-Tab and Mission Control, and a click on it does not bring the app
// forward where macOS allows that.
static void dh_nt_style_impl(void *ptr, int kind) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    window.hidesOnDeactivate = NO;
    if (kind == 0) {
        window.collectionBehavior = (window.collectionBehavior
            & ~(NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorStationary))
            | NSWindowCollectionBehaviorMoveToActiveSpace | NSWindowCollectionBehaviorFullScreenAuxiliary;
        return;
    }
    window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces
        | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorStationary
        | NSWindowCollectionBehaviorIgnoresCycle;
    window.level = NSStatusWindowLevel;
    SEL prevents = NSSelectorFromString(@"_setPreventsActivation:");
    if ([window respondsToSelector:prevents]) {
        void (*set)(id, SEL, BOOL) = (void (*)(id, SEL, BOOL))[window methodForSelector:prevents];
        set(window, prevents, YES);
    }
}

// Puts the window on screen above other apps' windows without making this app active, so the
// keyboard stays in the meeting app.
static void dh_nt_order_front_impl(void *ptr) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    [window orderFrontRegardless];
}

static void put(NSRect r, double *out) {
    out[0] = r.origin.x; out[1] = r.origin.y; out[2] = r.size.width; out[3] = r.size.height;
}

// The screen the user is on: the main window's when it is showing, else the one under the
// pointer, else the main screen. `visible` gets the part not taken by the menu bar (and a
// notch), the Dock and the Stage Manager strip: NSScreen.visibleFrame. `frame` gets the whole
// screen. Returns false when there is no screen at all.
static bool dh_nt_screen_impl(void *mainPtr, double *visible, double *frame) {
    NSScreen *screen = nil;
    if (mainPtr) {
        NSWindow *main = (__bridge NSWindow *)mainPtr;
        if (main.isVisible && !main.isMiniaturized) screen = main.screen;
    }
    if (!screen) {
        NSPoint mouse = NSEvent.mouseLocation;
        for (NSScreen *candidate in NSScreen.screens) {
            if (NSMouseInRect(mouse, candidate.frame, NO)) { screen = candidate; break; }
        }
    }
    if (!screen) screen = NSScreen.mainScreen ?: NSScreen.screens.firstObject;
    if (!screen) return false;
    put(screen.visibleFrame, visible);
    put(screen.frame, frame);
    return true;
}

// The window's frame, or false when it is not on any screen.
static bool dh_nt_frame_impl(void *ptr, double *frame) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    if (!window.screen) return false;
    put(window.frame, frame);
    return true;
}

static void dh_nt_set_frame_impl(void *ptr, double x, double y, double w, double h) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    [window setFrame:NSMakeRect(x, y, w, h) display:YES];
}

// Whether other apps' windows hide most of this one: two of three points down its middle are
// under a normal window above it. Window bounds need no Screen Recording permission.
static bool dh_nt_covered_impl(void *ptr) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    if (!window.isVisible || window.windowNumber <= 0) return false;
    CFArrayRef above = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenAboveWindow | kCGWindowListExcludeDesktopElements,
        (CGWindowID)window.windowNumber);
    if (!above) return false;
    // CGWindowList uses top-left coordinates on the main screen.
    CGFloat top = NSMaxY(NSScreen.screens.firstObject.frame);
    NSRect f = window.frame;
    CGFloat x = NSMidX(f);
    int hidden = 0;
    pid_t own = getpid();
    for (int i = 1; i <= 3; i++) {
        CGPoint p = CGPointMake(x, top - (NSMaxY(f) - f.size.height * i / 4));
        for (NSDictionary *info in (__bridge NSArray *)above) {
            NSNumber *layer = info[(__bridge NSString *)kCGWindowLayer];
            NSNumber *pid = info[(__bridge NSString *)kCGWindowOwnerPID];
            NSNumber *alpha = info[(__bridge NSString *)kCGWindowAlpha];
            if (layer.intValue != 0 || pid.intValue == own || alpha.doubleValue < 0.5) continue;
            CGRect bounds;
            if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)info[(__bridge NSString *)kCGWindowBounds], &bounds)) continue;
            if (CGRectContainsPoint(bounds, p)) { hidden++; break; }
        }
    }
    CFRelease(above);
    return hidden >= 2;
}

// Whether the window is kept out of screenshots and screen sharing (NSWindowSharingNone).
static bool dh_nt_protected_impl(void *ptr) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    return window.sharingType == NSWindowSharingNone;
}

void dh_nt_style(void *ptr, int kind) { onMain(^{ dh_nt_style_impl(ptr, kind); }); }
void dh_nt_order_front(void *ptr) { onMain(^{ dh_nt_order_front_impl(ptr); }); }
bool dh_nt_screen(void *mainPtr, double *visible, double *frame) {
    __block bool ok = false;
    onMain(^{ ok = dh_nt_screen_impl(mainPtr, visible, frame); });
    return ok;
}
bool dh_nt_frame(void *ptr, double *frame) {
    __block bool ok = false;
    onMain(^{ ok = dh_nt_frame_impl(ptr, frame); });
    return ok;
}
void dh_nt_set_frame(void *ptr, double x, double y, double w, double h) {
    onMain(^{ dh_nt_set_frame_impl(ptr, x, y, w, h); });
}
bool dh_nt_covered(void *ptr) {
    __block bool covered = false;
    onMain(^{ covered = dh_nt_covered_impl(ptr); });
    return covered;
}
bool dh_nt_protected(void *ptr) {
    __block bool hidden = false;
    onMain(^{ hidden = dh_nt_protected_impl(ptr); });
    return hidden;
}
